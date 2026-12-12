use crate::checkouts;
use lexmit_protocol::{Error, Git, Identity, Project, canonical};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) struct Link {
    url: String,
    pub identity: Identity,
}

impl Link {
    /// Accepts a deliberately small subset of URLs that Git and the app interpret alike.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (host, path) = match text.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest.split_once('/')?,
            None => {
                let (host, path) = text.split_once('/')?;
                if !host.eq_ignore_ascii_case("github.com") {
                    return None;
                }
                (host, path)
            }
            _ => return None,
        };
        let host = host.to_ascii_lowercase();
        if !valid_host(&host) {
            return None;
        }
        let github = host == "github.com";
        let mut parts = path.strip_suffix('/').unwrap_or(path).split('/');
        let owner = parts.next()?;
        let repo = parts.next()?;
        if !valid_name(owner)
            || !valid_name(repo.strip_suffix(".git").unwrap_or(repo))
            || !parts.all(|part| {
                github
                    && !matches!(part, "" | "." | "..")
                    && part.bytes().all(|b| {
                        b.is_ascii_alphanumeric()
                            || matches!(b, b'-' | b'_' | b'.' | b'~' | b'+' | b'@')
                    })
            })
        {
            return None;
        }
        let url = format!("https://{host}/{owner}/{repo}");
        let identity = Identity::from_remote(&url)?;
        Some(Self { url, identity })
    }

    pub fn matches(&self, identity: &Identity) -> bool {
        let (Identity::Remote(wanted), Identity::Remote(other)) = (&self.identity, identity) else {
            return false;
        };
        wanted == other || (wanted.starts_with("github.com/") && wanted.eq_ignore_ascii_case(other))
    }

    pub fn download(&self, git_path: &Path, store: &Path) -> Result<PathBuf, Error> {
        self.acquire(git_path, store, Source::Https(&self.url))
    }

    #[cfg(test)]
    pub fn download_local(
        &self,
        git_path: &Path,
        store: &Path,
        source: &Path,
    ) -> Result<PathBuf, Error> {
        self.acquire(git_path, store, Source::Local(source))
    }

    fn acquire(&self, git_path: &Path, store: &Path, source: Source<'_>) -> Result<PathBuf, Error> {
        let destination = store.join("projects").join(storage_path(&self.identity));
        if let Some(root) = self.existing(&destination, git_path)? {
            return Ok(root);
        }
        let git = Git::new(git_path).map_err(download_error)?;
        let parent = destination.parent().expect("download has a parent");
        fs::create_dir_all(parent).map_err(download_error)?;
        let staging = tempfile::Builder::new()
            .prefix(".download-")
            .tempdir_in(parent)
            .map_err(download_error)?;
        let hooks = format!("core.hooksPath={}", checkouts::no_hooks(store)?.display());
        let args = [
            "clone",
            "--quiet",
            "--no-local",
            "--reject-shallow",
            "--no-recurse-submodules",
            "--template=",
            "-c",
            &hooks,
            "-c",
            "core.symlinks=false",
            "-c",
            "submodule.recurse=false",
        ];
        let mut command = vec![
            "-c",
            "credential.helper=",
            "-c",
            "credential.interactive=false",
            "-c",
            "transfer.fsckObjects=true",
            "-c",
            "http.sslVerify=true",
            "-c",
            "http.followRedirects=false",
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=60",
        ];
        // MinGit's system config is disabled. Use the Windows trust store directly.
        #[cfg(windows)]
        command.extend(["-c", "http.sslBackend=schannel"]);
        let (url, protocol) = match source {
            Source::Https(url) => (url, "https"),
            #[cfg(test)]
            Source::Local(path) => (
                path.to_str()
                    .ok_or_else(|| download_error("Invalid path"))?,
                "file",
            ),
        };
        command.extend(args);
        command.extend(["--", url, "checkout"]);
        let ceiling = canonical(parent).map_err(download_error)?;
        git.run_with_env(
            staging.path(),
            &command,
            &[
                ("GIT_ALLOW_PROTOCOL", OsStr::new(protocol)),
                ("GIT_CEILING_DIRECTORIES", ceiling.as_os_str()),
            ],
        )
        .map_err(download_error)?;
        let checkout = staging.path().join("checkout");
        #[cfg(test)]
        if matches!(source, Source::Local(_)) {
            git.run(&checkout, &["remote", "set-url", "origin", &self.url])
                .map_err(download_error)?;
        }
        admit(&checkout, git_path)?;

        // A second instance can finish the same download while this one is running.
        if let Err(err) = fs::rename(&checkout, &destination) {
            return self
                .existing(&destination, git_path)?
                .ok_or_else(|| download_error(err));
        }
        canonical(&destination).map_err(download_error)
    }

    fn existing(&self, path: &Path, git_path: &Path) -> Result<Option<PathBuf>, Error> {
        match fs::symlink_metadata(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(download_error(err)),
            Ok(info) if info.file_type().is_symlink() || !info.is_dir() => {
                return Err(download_error("The project folder is already in use"));
            }
            Ok(_) => {}
        }
        let project = admit(path, git_path)?;
        if !self.matches(&project.identity().map_err(download_error)?) {
            return Err(download_error("The project folder is already in use"));
        }
        Ok(Some(project.root().to_owned()))
    }
}

enum Source<'a> {
    Https(&'a str),
    #[cfg(test)]
    Local(&'a Path),
}

fn valid_host(host: &str) -> bool {
    // A numeric ending can be treated as an IP address by URL libraries.
    if host
        .rsplit('.')
        .next()
        .is_some_and(|label| label.bytes().all(|b| b.is_ascii_digit()) || label.starts_with("0x"))
    {
        return host.parse::<std::net::Ipv4Addr>().is_ok();
    }
    host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn storage_path(identity: &Identity) -> PathBuf {
    let Identity::Remote(remote) = identity else {
        unreachable!("a download link has a remote identity")
    };
    let github = remote.starts_with("github.com/");
    remote
        .split('/')
        .map(|part| {
            // The prefix avoids Windows device names. Escape case on hosts where it may matter.
            let mut folder = String::from("_");
            for c in part.chars() {
                if !github && c.is_ascii_uppercase() {
                    folder.push('~');
                }
                folder.push(c.to_ascii_lowercase());
            }
            folder
        })
        .collect()
}

/// A downloaded folder can also be opened explicitly from disk.
pub(super) fn is_download(root: &Path, store: &Path, identity: &Identity) -> bool {
    let Identity::Remote(remote) = identity else {
        return false;
    };
    // Identity can also come from an arbitrary local folder's configuration.
    let Some(link) = Link::parse(&format!("https://{remote}.git")) else {
        return false;
    };
    let destination = store.join("projects").join(storage_path(&link.identity));
    link.matches(identity) && canonical(&destination).is_ok_and(|path| path == root)
}

fn download_error(err: impl std::fmt::Display) -> Error {
    Error::new("download-failed", err.to_string())
}

fn admit(path: &Path, git_path: &Path) -> Result<Project, Error> {
    Project::discover(path, git_path).map_err(|err| match err.code() {
        "project-invalid" => err,
        _ => download_error(err),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_reduce_to_the_project_url_and_identity() {
        for (input, url, remote) in [
            (
                "https://github.com/team/app",
                "https://github.com/team/app",
                "github.com/team/app",
            ),
            (
                "  HTTPS://GitHub.com/Team/App.git/\n",
                "https://github.com/Team/App.git",
                "github.com/Team/App",
            ),
            (
                "github.com/team/app/tree/main",
                "https://github.com/team/app",
                "github.com/team/app",
            ),
            (
                "https://github.com/team/app/blob/feat/add+menu/src/main.rs",
                "https://github.com/team/app",
                "github.com/team/app",
            ),
            (
                "https://github.com/team/.github/",
                "https://github.com/team/.github",
                "github.com/team/.github",
            ),
            (
                "https://Code.example/team/app_1.2.git",
                "https://code.example/team/app_1.2.git",
                "code.example/team/app_1.2",
            ),
            (
                "https://192.0.2.12/team/app",
                "https://192.0.2.12/team/app",
                "192.0.2.12/team/app",
            ),
        ] {
            let link = Link::parse(input).unwrap_or_else(|| panic!("{input}"));
            assert_eq!(link.url, url);
            assert_eq!(link.identity, Identity::Remote(remote.into()));
        }
    }

    #[test]
    fn links_reject_ambiguous_or_unsupported_input() {
        for input in [
            "",
            "http://github.com/team/app",
            "ssh://git@github.com/team/app",
            "git://github.com/team/app",
            "git@github.com:team/app.git",
            "file:///tmp/team/app",
            "/tmp/team/app",
            "../team/app",
            r"C:\team\app",
            "https::https://github.com/team/app",
            "//github.com/team/app",
            "code.example/team/app",
            "https://code.example/team/app/tree/main",
            "https://github.com.evil",
            "https://github.com",
            "https://github.com/team",
            "https://github.com/team/",
            "https://github.com/team/.git",
            "https://github.com/team/..git",
            "https://github.com/team/app.",
            "https://github.com/team/app//",
            "https://github.com//team/app",
            "https:///github.com/team/app",
            "https://github.com/team//app",
            "https://github.com/team/app/../other",
            "https://github.com/../app",
            "https://github.com/team/%2e%2e",
            "https://github.com/team/app%2f..",
            "https://github.com/team/app/blob/main/a%20b",
            "https://github.com/team/app?public=true",
            "https://github.com/team/app#readme",
            "https://github.com/team/app/tree/main?test",
            "https://github.com/team/app/tree/main#test",
            "https://name:password@github.com/team/app",
            "https://github.com@code.example/team/app",
            "https://github.com:443/team/app",
            r"https://github.com\@code.example/team/app",
            r"https://github.com/team/app\..",
            "https://github.com/team/ap\np",
            "https://github.com/te am/app",
            "https://git_hub.com/team/app",
            "https://.example.com/team/app",
            "https://example..com/team/app",
            "https://example.com./team/app",
            "https://-example.com/team/app",
            "https://example-.com/team/app",
            "https://127.1/team/app",
            "https://127.0.0.01/team/app",
            "https://127.0.0.0x1/team/app",
        ] {
            assert!(Link::parse(input).is_none(), "{input:?}");
        }
        assert!(Link::parse(&format!("https://github.com/team/{}", "a".repeat(101))).is_none());
        assert!(Link::parse(&format!("https://{}.com/team/app", "a".repeat(64))).is_none());
    }

    #[test]
    fn identities_share_safe_paths_only_when_they_match() {
        let path = |url| storage_path(&Link::parse(url).unwrap().identity);
        assert_eq!(
            path("https://github.com/CON/NUL"),
            Path::new("_github.com/_con/_nul")
        );
        assert_eq!(
            path("github.com/Team/App.git"),
            path("https://github.com/team/app")
        );
        assert_ne!(
            path("https://code.example/Team/App"),
            path("https://code.example/team/app")
        );
        assert_ne!(
            path("https://github.com/team/app"),
            path("https://github.com/other/app")
        );
    }
}
