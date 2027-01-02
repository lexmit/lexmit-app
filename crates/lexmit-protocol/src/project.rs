use crate::{Engine, Error, engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

const CONFIG_FILE: &str = "lexmit.config.json";

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn locale_filename(locale: &str) -> Option<String> {
    (!locale.is_empty()
        && locale
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then(|| format!("{locale}.json"))
}

#[derive(Debug, Clone)]
pub struct Project {
    root: PathBuf,
    git: PathBuf,
    admitted_head: Arc<Mutex<Option<(String, &'static Engine)>>>,
}

fn project_error(message: impl Into<String>) -> Error {
    Error::new("project-invalid", message)
}

/// `canonicalize`, but on Windows without the `\\?\` prefix for ordinary drive paths. Child
/// processes get these paths as their working directory and Git as its executable, and not
/// every program accepts the verbatim form. Other verbatim paths, such as UNC shares, stay as
/// they are.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let path = path.canonicalize()?;
    #[cfg(windows)]
    if let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\"))
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return Ok(PathBuf::from(rest));
    }
    Ok(path)
}

/// Where a checkout's history comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Identity {
    /// The `origin` remote as `host/path`, without scheme, user, password, port or `.git`.
    Remote(String),
    /// The checkout has no network remote: its first root commit.
    RootCommit(String),
}

impl Identity {
    /// The identity of a remote URL in the same form used for local checkouts.
    pub fn from_remote(url: &str) -> Option<Self> {
        remote_identity(url).map(Self::Remote)
    }

    /// The repository's own name, when its remote says it.
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Remote(remote) => remote.rsplit('/').next(),
            Self::RootCommit(_) => None,
        }
    }
}

/// `https://user:token@GitHub.com/owner/repo.git`, `ssh://git@github.com:22/owner/repo` and
/// `git@github.com:owner/repo.git` all become `github.com/owner/repo`. Local paths and
/// `file://` URLs name no shared repository and give `None`.
fn remote_identity(url: &str) -> Option<String> {
    let (authority, path) = if let Some((scheme, rest)) = url.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return None;
        }
        rest.split_once('/')?
    } else {
        // scp-like syntax: `[user@]host:path`, but not a Windows drive such as `C:\repo`.
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') || authority.contains('\\') || authority.len() < 2 {
            return None;
        }
        (authority, path)
    };
    let host = authority.rsplit('@').next()?;
    let host = match host.rsplit_once(':') {
        // An IPv6 literal keeps its colons inside brackets.
        Some((name, port)) if !name.is_empty() && !port.contains(']') => name,
        _ => host,
    };
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    (!host.is_empty() && !path.is_empty()).then(|| format!("{}/{path}", host.to_ascii_lowercase()))
}

/// A child process for `executable` in `cwd`, with only the environment it needs. Git finds no
/// system or global configuration and never prompts. `git` must be a canonical absolute path:
/// its folder is the whole `PATH`, so neither Git nor the sidecar can pick up a program from
/// the checkout.
fn child(executable: &Path, cwd: &Path, git: &Path) -> Command {
    let mut cmd = Command::new(executable);
    cmd.current_dir(cwd)
        .env_clear()
        .env(
            "PATH",
            git.parent().expect("canonical executable has a parent"),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8");
    #[cfg(unix)]
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("TMPDIR", "/tmp");
    // The bundled Git for macOS can run from any folder, so it does not know its helpers' path.
    #[cfg(target_os = "macos")]
    if let Some(helpers) = git
        .parent()
        .and_then(Path::parent)
        .map(|root| root.join("libexec/git-core"))
        .filter(|helpers| helpers.is_dir())
    {
        cmd.env("GIT_EXEC_PATH", helpers);
    }
    #[cfg(windows)]
    {
        cmd.env("GIT_CONFIG_GLOBAL", "NUL")
            .env("NoDefaultCurrentDirectoryInExePath", "1");
        for key in ["SystemRoot", "TEMP", "TMP", "USERPROFILE"] {
            if let Some(path) = std::env::var_os(key).filter(|p| Path::new(p).is_absolute()) {
                cmd.env(key, path);
            }
        }
    }
    cmd
}

fn run_git(
    git: &Path,
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
) -> Result<Vec<u8>, Error> {
    let output = child(git, cwd, git)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::new("git-failed", format!("Could not start Git: {e}")))?;
    if !output.status.success() {
        return Err(Error::new(
            "git-failed",
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(output.stdout)
}

/// The trusted Git executable, for the app's own Git work outside Lexmit. It runs with the
/// same environment as the Git that Lexmit uses.
#[derive(Debug, Clone)]
pub struct Git {
    path: PathBuf,
}

impl Git {
    pub fn new(path: &Path) -> Result<Self, Error> {
        Ok(Self {
            path: executable(path)?,
        })
    }

    /// Runs Git in `cwd` and returns its standard output.
    pub fn run(&self, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
        self.run_with_env(cwd, args, &[])
    }

    /// Adds command-specific settings to the same isolated environment.
    pub fn run_with_env(
        &self,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &OsStr)],
    ) -> Result<Vec<u8>, Error> {
        run_git(&self.path, cwd, args, env)
    }

    /// Like [`Git::run`], for a command that prints one line, such as a commit ID or a path.
    pub fn line(&self, cwd: &Path, args: &[&str]) -> Result<String, Error> {
        self.line_with_env(cwd, args, &[])
    }

    pub fn line_with_env(
        &self,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &OsStr)],
    ) -> Result<String, Error> {
        let raw = self.run_with_env(cwd, args, env)?;
        String::from_utf8(raw)
            .map(|text| text.trim_end_matches(['\n', '\r']).to_owned())
            .map_err(|_| Error::new("git-failed", "Git printed text that is not UTF-8"))
    }
}

pub(crate) fn executable(path: &Path) -> Result<PathBuf, Error> {
    if !path.is_absolute() || !path.is_file() {
        return Err(Error::new(
            "tool-missing",
            format!(
                "Expected an absolute executable path, got {}",
                path.display()
            ),
        ));
    }
    canonical(path).map_err(|e| Error::new("tool-missing", e.to_string()))
}

impl Project {
    /// Opens a trusted local checkout. Both the worktree and its Git metadata must be trusted.
    pub fn open(root: &Path, git: &Path) -> Result<Self, Error> {
        let project = Self::discover(root, git)?;
        project.check_config()?;
        project.engine()?;
        Ok(project)
    }

    /// Finds a checkout for the library, which can list projects without an admitted engine.
    pub fn discover(root: &Path, git: &Path) -> Result<Self, Error> {
        let root = canonical(root).map_err(|e| project_error(e.to_string()))?;
        if !Self::has_config(&root) || !root.join(".git").exists() {
            return Err(project_error(
                "Choose a Git checkout root containing lexmit.config.json",
            ));
        }
        Ok(Self {
            root,
            git: executable(git)?,
            admitted_head: Arc::default(),
        })
    }

    /// Recognizes a checkout for the library without following its config entry.
    /// A checkout with an unsafe config can still be listed and explain its refusal on open.
    pub fn has_config(root: &Path) -> bool {
        fs::symlink_metadata(root.join(CONFIG_FILE)).is_ok()
    }

    #[cfg(test)]
    pub(crate) fn unborn_test_fixture(root: &Path, git: &Path) -> Self {
        Self {
            root: root.into(),
            git: git.into(),
            admitted_head: Arc::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn command(&self, executable: &Path) -> Command {
        child(executable, &self.root, &self.git)
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        run_git(&self.git, &self.root, args, &[])
    }

    // Read every manifest from the same commit even if a branch moves during discovery.
    pub fn engine(&self) -> Result<&'static Engine, Error> {
        let raw_head = self.git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
        let head = std::str::from_utf8(&raw_head)
            .map_err(|e| project_error(e.to_string()))?
            .trim();
        let mut last = self.admitted_head.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((admitted, engine)) = &*last
            && admitted == head
        {
            return Ok(engine);
        }
        let tree = self.git(&["ls-tree", "-rz", head])?;
        let packages = engine::packages();
        let mut declarations = Vec::new();
        let mut issues = Vec::new();
        for row in tree.split(|b| *b == 0).filter(|row| !row.is_empty()) {
            let tab = row
                .iter()
                .position(|b| *b == b'\t')
                .ok_or_else(|| project_error("Unexpected Git tree record"))?;
            let path = &row[tab + 1..];
            if path.rsplit(|b| *b == b'/').next() != Some(b"package.json".as_slice()) {
                continue;
            }
            let path = String::from_utf8_lossy(path);
            let metadata =
                std::str::from_utf8(&row[..tab]).map_err(|e| project_error(e.to_string()))?;
            let mut fields = metadata.split_whitespace();
            if !matches!(fields.next(), Some("100644" | "100755")) || fields.next() != Some("blob")
            {
                issues.push(format!("{path} must be a regular tracked file"));
                continue;
            }
            let oid = fields
                .next()
                .ok_or_else(|| project_error("Git omitted blob ID"))?;
            let raw = self.git(&["cat-file", "blob", oid])?;
            let manifest: Value = match serde_json::from_slice(&raw) {
                Ok(Value::Object(object)) => Value::Object(object),
                _ => {
                    issues.push(format!("{path} must contain a JSON object"));
                    continue;
                }
            };
            for section in ["dependencies", "devDependencies"] {
                for package in &packages {
                    if let Some(value) = manifest.get(section).and_then(|s| s.get(*package)) {
                        declarations.push((format!("{path} ({section})"), *package, value.clone()));
                    }
                }
            }
        }
        if !issues.is_empty() {
            return Err(engine::pin_error(
                "unsupported-project-version",
                "The project's tracked package.json files cannot be used to resolve its Lexmit pin.",
                "",
                &issues.join("\n"),
            ));
        }
        let Some((_, package, first)) = declarations.first() else {
            return Err(engine::pin_error(
                "missing-project-version",
                &format!(
                    "No tracked package.json declares {}.",
                    packages.join(" or ")
                ),
                "",
                "",
            ));
        };
        if declarations
            .iter()
            .any(|(_, name, value)| name != package || value != first)
        {
            let locations = declarations
                .iter()
                .map(|(path, name, value)| format!("{path} = {name} {value}"))
                .collect::<Vec<_>>()
                .join("\n");
            return Err(engine::pin_error(
                "conflicting-project-version",
                "The project's tracked package.json files disagree on the Lexmit pin.",
                "",
                &locations,
            ));
        }
        let engine = match first.as_str() {
            Some(version) => {
                let engine = engine::resolve(version)?;
                if engine.package != *package {
                    return Err(engine::pin_error(
                        "unsupported-project-version",
                        &format!(
                            "The project declares {package} {version}, but Lexmit {version} is published as {}.",
                            engine.package
                        ),
                        version,
                        "",
                    ));
                }
                engine
            }
            None => {
                return Err(engine::pin_error(
                    "unsupported-project-version",
                    &format!("The Lexmit pin {first} must be an exact version string."),
                    &first.to_string(),
                    "",
                ));
            }
        };
        *last = Some((head.to_owned(), engine));
        Ok(engine)
    }

    /// Which repository this checkout belongs to, so two folders of one project can be
    /// recognised as the same project.
    pub fn identity(&self) -> Result<Identity, Error> {
        // `git config` fails when the key is absent, which only means there is no remote.
        if let Ok(raw) = self.git(&["config", "--get", "remote.origin.url"])
            && let Some(identity) = std::str::from_utf8(&raw)
                .ok()
                .and_then(|url| Identity::from_remote(url.trim()))
        {
            return Ok(identity);
        }
        // A merged history can have several roots; the smallest ID is stable for all clones.
        let roots = self.git(&["rev-list", "--max-parents=0", "HEAD"])?;
        String::from_utf8_lossy(&roots)
            .lines()
            .min()
            .map(|commit| Identity::RootCommit(commit.to_owned()))
            .ok_or_else(|| project_error("The checkout has no commits"))
    }

    fn unsafe_path(&self, path: &Path, reason: &str) -> Error {
        let path = path
            .strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy();
        let mut error = Error::new(
            "project-unsafe-path",
            format!("Cannot use {path}. {reason}"),
        );
        error.details = Some(serde_json::json!({ "path": path }));
        error
    }

    fn unlinked_metadata(&self, path: &Path) -> Result<Option<fs::Metadata>, Error> {
        match fs::symlink_metadata(path) {
            Ok(metadata) if is_link(&metadata) => {
                Err(self.unsafe_path(path, "Links and reparse points are not allowed."))
            }
            Ok(metadata) => Ok(Some(metadata)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(self.unsafe_path(path, &format!("Could not inspect this path: {err}"))),
        }
    }

    pub(crate) fn check_config(&self) -> Result<(), Error> {
        let path = self.root.join(CONFIG_FILE);
        if !self
            .unlinked_metadata(&path)?
            .is_some_and(|metadata| metadata.is_file())
        {
            return Err(self.unsafe_path(&path, "Expected a regular file."));
        }
        Ok(())
    }

    fn read_locale_dir(&self) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Layout {
            #[serde(rename = "localeDir")]
            locale_dir: String,
        }
        self.check_config()?;
        let raw =
            fs::read(self.root.join(CONFIG_FILE)).map_err(|e| project_error(e.to_string()))?;
        let layout: Layout =
            serde_json::from_slice(&raw).map_err(|e| project_error(e.to_string()))?;
        let path = Path::new(&layout.locale_dir);
        if layout
            .locale_dir
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
            || layout.locale_dir.contains('\\')
            || path
                .components()
                .any(|p| !matches!(p, Component::Normal(_)))
        {
            return Err(project_error(
                "localeDir must be a repository-relative path",
            ));
        }
        Ok(layout.locale_dir)
    }

    fn check_locale_dir(&self, dir: &str) -> Result<PathBuf, Error> {
        let prefixes = dir.match_indices('/').map(|(index, _)| &dir[..index]);
        for prefix in prefixes.chain(std::iter::once(dir)) {
            let path = self.root.join(prefix);
            if !self
                .unlinked_metadata(&path)?
                .is_some_and(|metadata| metadata.is_dir())
            {
                return Err(self.unsafe_path(&path, "Expected a directory."));
            }
        }
        let path = self.root.join(dir);
        #[cfg(windows)]
        {
            // Windows can normalize path components before opening them.
            let resolved =
                canonical(&path).map_err(|err| self.unsafe_path(&path, &err.to_string()))?;
            if !resolved.starts_with(&self.root) {
                return Err(self.unsafe_path(&path, "Expected a directory inside the checkout."));
            }
        }
        Ok(path)
    }

    fn check_locale_file(&self, path: &Path) -> Result<(), Error> {
        // Lexmit reports missing locales itself. A dangling link still has metadata.
        if self
            .unlinked_metadata(path)?
            .is_some_and(|metadata| !metadata.is_file())
        {
            return Err(self.unsafe_path(path, "Expected a regular file."));
        }
        Ok(())
    }

    /// One-shot staged verification reads the working config and the Git index.
    /// For legacy Lexmit, also check the directory named by that config.
    pub(crate) fn check_worktree_paths(&self, legacy: bool) -> Result<Option<PathBuf>, Error> {
        if legacy {
            let dir = self.read_locale_dir()?;
            self.check_locale_dir(&dir).map(Some)
        } else {
            self.check_config()?;
            Ok(None)
        }
    }

    pub(crate) fn check_request_paths(
        &self,
        legacy: bool,
        method: &str,
        locale: Option<&str>,
    ) -> Result<(), Error> {
        let Some(dir) = self.check_worktree_paths(legacy)? else {
            return Ok(());
        };
        if method.starts_with("review.") {
            self.check_locale_file(&dir.join("en.json"))?;
            if let Some(filename) = locale.and_then(locale_filename) {
                self.check_locale_file(&dir.join(filename))?;
            }
        } else {
            // Translate preflight enumerates every direct JSON file, even for one target.
            for entry in
                fs::read_dir(&dir).map_err(|err| self.unsafe_path(&dir, &err.to_string()))?
            {
                let entry = entry.map_err(|err| self.unsafe_path(&dir, &err.to_string()))?;
                if entry.file_name().to_string_lossy().ends_with(".json") {
                    self.check_locale_file(&entry.path())?;
                }
            }
        }
        Ok(())
    }

    fn locale_dir(&self, engine: &Engine) -> Result<String, Error> {
        let locale_dir = self.read_locale_dir()?;
        if engine.legacy_path_check {
            self.check_locale_dir(&locale_dir)?;
            return Ok(locale_dir);
        }
        let dir =
            canonical(&self.root.join(&locale_dir)).map_err(|e| project_error(e.to_string()))?;
        if !dir.starts_with(&self.root) {
            return Err(project_error("localeDir resolves outside the checkout"));
        }
        Ok(locale_dir)
    }

    /// The repository-relative file Lexmit writes for a target language.
    pub fn locale_path(&self, locale: &str) -> Result<String, Error> {
        let Some(filename) = locale_filename(locale).filter(|_| locale != "en") else {
            return Err(project_error("Invalid target language"));
        };
        let engine = self.engine()?;
        let path = format!("{}/{filename}", self.locale_dir(engine)?);
        let file = self.root.join(&path);
        if engine.legacy_path_check {
            self.check_locale_file(&file)?;
        }
        let resolved = canonical(&file).map_err(|e| project_error(e.to_string()))?;
        if resolved != file || !resolved.is_file() {
            return Err(project_error(
                "The translation must be a regular file in this folder",
            ));
        }
        Ok(path)
    }

    pub fn locales(&self) -> Result<Vec<String>, Error> {
        let dir = self.root.join(self.locale_dir(self.engine()?)?);
        let mut locales = Vec::new();
        for item in fs::read_dir(dir).map_err(|e| project_error(e.to_string()))? {
            let path = item.map_err(|e| project_error(e.to_string()))?.path();
            if path.extension() == Some(OsStr::new("json"))
                && path.file_name() != Some(OsStr::new("en.json"))
            {
                let locale = path
                    .file_stem()
                    .and_then(OsStr::to_str)
                    .ok_or_else(|| project_error("A locale filename is not valid Unicode"))?;
                locales.push(locale.to_owned());
            }
        }
        locales.sort();
        Ok(locales)
    }
}

#[cfg(test)]
mod remote_tests {
    use super::remote_identity;

    #[test]
    fn remotes_normalise_to_host_and_path_without_credentials() {
        for url in [
            "https://github.com/modrexio/modrex",
            "https://github.com/modrexio/modrex.git",
            "https://github.com/modrexio/modrex/",
            "https://someone:ghp_secret@GitHub.com/modrexio/modrex.git",
            "ssh://git@github.com:22/modrexio/modrex.git",
            "git@github.com:modrexio/modrex.git",
            "github.com:modrexio/modrex",
        ] {
            assert_eq!(
                remote_identity(url).as_deref(),
                Some("github.com/modrexio/modrex"),
                "{url}"
            );
        }
        assert_eq!(
            remote_identity("https://[::1]:8080/team/app").as_deref(),
            Some("[::1]/team/app")
        );
    }

    #[test]
    fn local_remotes_name_no_repository() {
        for url in [
            "/home/someone/modrex",
            "../modrex",
            "file:///home/someone/modrex",
            r"C:\Users\someone\modrex",
            "C:/Users/someone/modrex",
            "https://github.com",
        ] {
            assert_eq!(remote_identity(url), None, "{url}");
        }
    }
}
