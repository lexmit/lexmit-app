//! Where the app translates a project. The user can let the app use their folder directly,
//! or keep it untouched and translate in a Git worktree: a second folder that shares the
//! folder's repository, so nothing is downloaded twice, but has its own checked-out commit,
//! so the user's branch, files and unsaved changes never change.

use lexmit_protocol::{Error, Git, canonical};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// How the app uses a project folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum FolderUse {
    /// Lexmit reads and saves in the user's folder, on whatever is checked out there.
    Direct,
    /// The app's project worktree is the starting point for its language copies.
    Worktree(PathBuf),
    /// The app's own download is the starting point for its language copies.
    Downloaded,
}

/// The per-user folder for the app's data: `$XDG_DATA_HOME` or `~/.local/share` on Linux,
/// `%LOCALAPPDATA%` on Windows and `~/Library/Application Support` on macOS.
pub(super) fn data_dir() -> Option<PathBuf> {
    let absolute = |key: &str| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        absolute("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|h| h.join(".local/share")))
    };
    Some(base?.join("lexmit-app"))
}

fn checkout_error(message: impl Into<String>) -> Error {
    Error::new("checkout-failed", message)
}

/// Returns the app's project worktree, reusing it with whatever it holds.
///
/// A new worktree starts at the commit the folder's `origin` remote last reported as its
/// default branch, so translations build on the project's main line rather than on a branch
/// the user is in the middle of. Without that, it starts at the folder's current commit.
/// It stays detached as the base of the language copies.
pub(super) fn worktree(git: &Git, source: &Path, store: &Path) -> Result<PathBuf, Error> {
    let source = canonical(source).map_err(|e| checkout_error(e.to_string()))?;
    let common = git_common_dir(git, &source)?;
    let base = git
        .line(
            &source,
            &[
                "rev-parse",
                "-q",
                "--verify",
                "refs/remotes/origin/HEAD^{commit}",
            ],
        )
        .or_else(|_| git.line(&source, &["rev-parse", "--verify", "HEAD^{commit}"]))?;
    let parent = store.join("worktrees");
    fs::create_dir_all(&parent).map_err(|e| checkout_error(e.to_string()))?;
    let name = folder_name(&source);
    for attempt in 1..100 {
        let candidate = if attempt == 1 {
            parent.join(&name)
        } else {
            parent.join(format!("{name}-{attempt}"))
        };
        if candidate.exists() {
            // Taken by another repository's worktree, or something the app did not make.
            if git_common_dir(git, &candidate).ok().as_ref() == Some(&common) {
                return canonical(&candidate).map_err(|e| checkout_error(e.to_string()));
            }
            continue;
        }
        return add_worktree(git, &source, store, &candidate, &base);
    }
    Err(checkout_error(format!(
        "No free folder name for a worktree of {}",
        source.display()
    )))
}

/// Languages share the project's starting point and repository, with their own files and HEAD.
pub(super) fn language_worktree(
    git: &Git,
    anchor: &Path,
    store: &Path,
    locale: &str,
    create: bool,
) -> Result<Option<PathBuf>, Error> {
    if locale.is_empty()
        || !locale
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(checkout_error("Invalid target language"));
    }
    let downloads = canonical(store).ok().map(|dir| dir.join("projects"));
    let parent = match downloads
        .as_ref()
        .and_then(|dir| anchor.strip_prefix(dir).ok())
    {
        // Downloads with the same name can belong to different owners or hosts.
        Some(project) => store.join("project-languages").join(project),
        None => store
            .join("languages")
            .join(anchor.file_name().expect("worktree has a folder name")),
    };
    let path = parent.join(locale);
    if path.exists() {
        if git_common_dir(git, &path)? != git_common_dir(git, anchor)? {
            return Err(checkout_error(
                "The language folder belongs to another project",
            ));
        }
        return canonical(&path)
            .map(Some)
            .map_err(|e| checkout_error(e.to_string()));
    }
    if !create {
        return Ok(None);
    }
    let base = git.line(anchor, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    add_worktree(git, anchor, store, &path, &base).map(Some)
}

/// Repository hooks are project code. Keep this setting on each mutating invocation.
pub(super) fn no_hooks(store: &Path) -> Result<PathBuf, Error> {
    let hooks = store.join("no-hooks");
    fs::create_dir_all(&hooks).map_err(|e| checkout_error(e.to_string()))?;
    canonical(&hooks).map_err(|e| checkout_error(e.to_string()))
}

fn add_worktree(
    git: &Git,
    source: &Path,
    store: &Path,
    target: &Path,
    base: &str,
) -> Result<PathBuf, Error> {
    let hooks = format!("core.hooksPath={}", no_hooks(store)?.display());
    git.run(
        source,
        &[
            "-c",
            &hooks,
            "worktree",
            "add",
            "--quiet",
            "--detach",
            // A worktree whose folder was deleted can still be registered.
            "--force",
            target
                .to_str()
                .ok_or_else(|| checkout_error("The working folder path is not Unicode"))?,
            base,
        ],
    )?;
    canonical(target).map_err(|e| checkout_error(e.to_string()))
}

/// The repository folder that a checkout and all its worktrees share.
fn git_common_dir(git: &Git, checkout: &Path) -> Result<PathBuf, Error> {
    let path = git.line(
        checkout,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    canonical(Path::new(&path)).map_err(|e| checkout_error(e.to_string()))
}

/// The source folder's name, reduced to characters every file system accepts.
fn folder_name(source: &Path) -> String {
    let name: String = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches('.');
    if name.is_empty() {
        "project".into()
    } else {
        name.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn system_git() -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(if cfg!(windows) { "git.exe" } else { "git" }))
            .find(|path| path.is_file())
            .expect("Git installed")
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let output = Command::new(system_git())
            .current_dir(dir)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn repo(dir: &Path) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        sh(dir, &["init", "--quiet", "--initial-branch=main"]);
        fs::write(dir.join("file.txt"), "one").unwrap();
        sh(dir, &["add", "file.txt"]);
        sh(dir, &["commit", "-qm", "one"]);
        canonical(dir).unwrap()
    }

    #[test]
    fn a_worktree_leaves_the_folder_alone_and_is_reused() {
        let tmp = tempfile::tempdir().unwrap();
        let git = Git::new(&system_git().canonicalize().unwrap()).unwrap();
        let store = tmp.path().join("data");
        let source = repo(&tmp.path().join("my project"));
        let first = sh(&source, &["rev-parse", "HEAD"]);
        // The user is mid-work on a branch with an uncommitted edit and a hook that must
        // not run.
        sh(&source, &["switch", "-qc", "feature"]);
        fs::write(source.join("file.txt"), "two").unwrap();
        sh(&source, &["commit", "-qam", "two"]);
        fs::write(source.join("file.txt"), "unsaved").unwrap();
        let hooks = source.join(".git/hooks");
        fs::write(
            hooks.join("post-checkout"),
            "#!/bin/sh\ntouch \"$PWD/hook-ran\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                hooks.join("post-checkout"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        // A pretend upstream that last reported `main` as its default branch.
        sh(&source, &["update-ref", "refs/remotes/origin/main", &first]);
        sh(
            &source,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );

        let work = worktree(&git, &source, &store).unwrap();
        assert_eq!(work.file_name().unwrap(), "my-project");
        assert!(work.starts_with(canonical(&store).unwrap()));
        assert_eq!(sh(&work, &["rev-parse", "HEAD"]), first);
        assert_eq!(fs::read_to_string(work.join("file.txt")).unwrap(), "one");
        assert!(
            !work.join("hook-ran").exists(),
            "repository hooks must not run"
        );
        // The user's folder is exactly as it was.
        assert_eq!(sh(&source, &["branch", "--show-current"]), "feature");
        assert_eq!(
            fs::read_to_string(source.join("file.txt")).unwrap(),
            "unsaved"
        );

        assert_eq!(worktree(&git, &source, &store).unwrap(), work);
    }

    #[test]
    fn another_repository_with_the_same_folder_name_gets_its_own_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let git = Git::new(&system_git().canonicalize().unwrap()).unwrap();
        let store = tmp.path().join("data");
        let one = repo(&tmp.path().join("a/modrex"));
        let two = repo(&tmp.path().join("b/modrex"));
        // Without an origin default branch, the worktree starts at the folder's commit.
        let first = worktree(&git, &one, &store).unwrap();
        let second = worktree(&git, &two, &store).unwrap();
        assert_eq!(first.file_name().unwrap(), "modrex");
        assert_eq!(second.file_name().unwrap(), "modrex-2");
        assert_eq!(
            sh(&second, &["rev-parse", "HEAD"]),
            sh(&two, &["rev-parse", "HEAD"])
        );
    }

    #[test]
    fn a_deleted_worktree_is_made_again_in_the_same_place() {
        let tmp = tempfile::tempdir().unwrap();
        let git = Git::new(&system_git().canonicalize().unwrap()).unwrap();
        let store = tmp.path().join("data");
        let source = repo(&tmp.path().join("modrex"));
        let work = worktree(&git, &source, &store).unwrap();
        // Git still lists the folder after the user deletes it.
        fs::remove_dir_all(&work).unwrap();
        assert_eq!(worktree(&git, &source, &store).unwrap(), work);
        assert!(work.join("file.txt").is_file());
    }

    #[test]
    fn folder_names_are_safe_on_every_platform() {
        assert_eq!(folder_name(Path::new("/x/Refract_MC")), "Refract_MC");
        assert_eq!(folder_name(Path::new("/x/my: project?")), "my--project-");
        assert_eq!(folder_name(Path::new("/x/..")), "project");
    }
}
