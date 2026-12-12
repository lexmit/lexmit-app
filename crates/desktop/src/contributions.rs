//! Saved Lexmit work and its local history, kept outside the project.

use super::{checkouts, projects};
use lexmit_protocol::{Error, Git, SidecarClient, SyncSummary, canonical};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Author {
    name: String,
    email: String,
}

impl Author {
    pub fn new(name: &str, email: &str) -> Option<Self> {
        let (name, email) = (name.trim(), email.trim());
        let plain =
            |value: &str| !value.contains(['<', '>']) && !value.chars().any(char::is_control);
        let (local, domain) = email.split_once('@')?;
        (!name.is_empty()
            && plain(name)
            && plain(email)
            && !email.chars().any(char::is_whitespace)
            && !local.is_empty()
            && !domain.is_empty()
            && !domain.contains('@'))
        .then(|| Self {
            name: name.into(),
            email: email.into(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn email(&self) -> &str {
        &self.email
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SavedFile {
    path: String,
    hash: String,
}

impl SavedFile {
    pub fn read(git: &Git, client: &SidecarClient, locale: &str) -> Result<Self, Error> {
        let path = client.project().locale_path(locale)?;
        let hash = git.line(
            client.project().root(),
            &["hash-object", "--no-filters", "--", &path],
        )?;
        Ok(Self { path, hash })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ReviewBase {
    head: String,
    branch: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Contribution {
    pub project: PathBuf,
    pub checkout: PathBuf,
    pub locale: String,
    pub branch: Option<String>,
    pub last_recorded: Option<String>,
    file: Option<SavedFile>,
    keys: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_base: Option<ReviewBase>,
}

impl Contribution {
    pub fn new(project: PathBuf, checkout: PathBuf, locale: String) -> Self {
        Self {
            project,
            checkout,
            locale,
            branch: None,
            last_recorded: None,
            file: None,
            keys: BTreeSet::new(),
            review_base: None,
        }
    }

    pub fn waiting(&self) -> usize {
        self.keys.len() + usize::from(self.prepared_review())
    }

    pub fn prepared_review(&self) -> bool {
        self.review_base.is_some()
    }
}

const VERSION: u32 = 1;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedState {
    author: Option<Author>,
    contributions: Vec<Contribution>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    version: u32,
    #[serde(flatten)]
    state: SavedState,
}

#[derive(Clone)]
pub(super) struct Contributions {
    path: Option<PathBuf>,
    state: SavedState,
}

impl Contributions {
    pub fn load() -> Self {
        Self::load_from(
            projects::store_path().map(|path| path.with_file_name("contributions.json")),
        )
    }

    fn load_from(path: Option<PathBuf>) -> Self {
        let mut store = Self {
            path,
            state: SavedState::default(),
        };
        let Some(file) = &store.path else {
            return store;
        };
        let bytes = match fs::read(file) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return store,
            Err(err) => {
                eprintln!("Could not read {}: {err}", file.display());
                store.path = None;
                return store;
            }
        };
        // Read the version before the rest of the schema so a newer file stays in place.
        let value = serde_json::from_slice::<serde_json::Value>(&bytes);
        if let Ok(value) = &value
            && let Some(version) = value["version"].as_u64()
            && version != u64::from(VERSION)
        {
            eprintln!(
                "{} uses contribution file version {version}",
                file.display()
            );
            store.path = None;
            return store;
        }
        match value.and_then(serde_json::from_value::<Stored>) {
            Ok(stored) => store.state = stored.state,
            Err(err) => {
                let aside = file.with_extension("json.unreadable");
                eprintln!("Could not read {}: {err}", file.display());
                if fs::rename(file, aside).is_err() {
                    store.path = None;
                }
            }
        }
        store
    }

    pub fn author(&self) -> Option<&Author> {
        self.state.author.as_ref()
    }

    pub fn set_author(&mut self, author: Author) -> io::Result<()> {
        self.update(|state| state.author = Some(author))
    }

    pub fn get(&self, checkout: &Path, locale: &str) -> Option<&Contribution> {
        self.state
            .contributions
            .iter()
            .find(|entry| entry.checkout == checkout && entry.locale == locale)
    }

    pub fn saved(
        &mut self,
        project: PathBuf,
        checkout: PathBuf,
        locale: String,
        file: SavedFile,
        keys: &[String],
    ) -> io::Result<()> {
        self.update(|state| {
            let entry = state.entry(Contribution::new(project, checkout, locale));
            entry.file = Some(file);
            entry.keys.extend(keys.iter().cloned());
        })
    }

    fn prepared_review(&mut self, contribution: &Contribution) -> io::Result<()> {
        self.update(|state| {
            let entry = state.entry(contribution.clone());
            entry.file.clone_from(&contribution.file);
            entry.review_base.clone_from(&contribution.review_base);
        })
    }

    pub fn recorded(&mut self, contribution: &Contribution, result: Recorded) -> io::Result<()> {
        self.update(|state| {
            if let Some(entry) = state.contributions.iter_mut().find(|entry| {
                entry.checkout == contribution.checkout && entry.locale == contribution.locale
            }) {
                entry.branch = Some(result.branch);
                entry.last_recorded = Some(result.commit);
                if entry.file == contribution.file && entry.review_base == contribution.review_base
                {
                    entry.file = None;
                    entry.keys.clear();
                    entry.review_base = None;
                }
            }
        })
    }

    pub fn refresh(&mut self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Err(io::Error::other(
                "The app's contribution file is unavailable",
            ));
        };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        let stored = serde_json::from_slice::<Stored>(&bytes).map_err(io::Error::other)?;
        if stored.version != VERSION {
            return Err(io::Error::other("The contribution file version changed"));
        }
        self.state = stored.state;
        Ok(())
    }

    fn update(&mut self, update: impl FnOnce(&mut SavedState)) -> io::Result<()> {
        let Some(path) = &self.path else {
            update(&mut self.state);
            return Err(io::Error::other(
                "The app's contribution file is unavailable",
            ));
        };
        let dir = path.parent().expect("contribution file has a parent");
        // Re-read under the lock so separate windows do not overwrite each other's receipts.
        let mut changed_in_memory = Some(update);
        let result = (|| {
            fs::create_dir_all(dir)?;
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("lock"))?;
            lock.lock()?;
            let mut stored = match fs::read(path) {
                Ok(bytes) => serde_json::from_slice::<Stored>(&bytes).map_err(io::Error::other)?,
                Err(err) if err.kind() == io::ErrorKind::NotFound => Stored {
                    version: VERSION,
                    state: self.state.clone(),
                },
                Err(err) => return Err(err),
            };
            if stored.version != VERSION {
                return Err(io::Error::other("The contribution file version changed"));
            }
            changed_in_memory.take().expect("one update")(&mut stored.state);
            self.state = stored.state.clone();
            let mut partial = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer_pretty(&mut partial, &stored).map_err(io::Error::other)?;
            partial.as_file().sync_all()?;
            partial.persist(path)?;
            Ok(())
        })();
        if let Some(update) = changed_in_memory {
            update(&mut self.state);
        }
        result
    }
}

impl SavedState {
    fn entry(&mut self, contribution: Contribution) -> &mut Contribution {
        let index = self
            .contributions
            .iter()
            .position(|entry| {
                entry.checkout == contribution.checkout && entry.locale == contribution.locale
            })
            .unwrap_or_else(|| {
                self.contributions.push(contribution);
                self.contributions.len() - 1
            });
        &mut self.contributions[index]
    }
}

/// The name and email in the user's own Git settings. The app reads them only when the
/// user asks, and only to fill in the credit form for them to check.
///
/// This reads the per-user files Git itself uses, `$XDG_CONFIG_HOME/git/config` (or
/// `~/.config/git/config`) and then `~/.gitconfig`, where a later value wins. A project's
/// own settings are left out: they can name whoever set up that folder.
pub(super) fn git_identity(
    git: &Git,
    home: &Path,
    xdg_config: Option<&Path>,
) -> (Option<String>, Option<String>) {
    let xdg = xdg_config.map_or_else(|| home.join(".config"), Path::to_path_buf);
    let files = [xdg.join("git").join("config"), home.join(".gitconfig")];
    let read = |key: &str| {
        // The last file Git reads wins, so look from the end.
        files
            .iter()
            .rev()
            .filter(|file| file.is_file())
            .filter_map(|file| {
                let file = file.to_str()?;
                // `~` in an include path means this home folder.
                git.line_with_env(
                    home,
                    &["config", "--file", file, "--includes", "--get", key],
                    &[("HOME", home.as_os_str())],
                )
                .ok()
            })
            .map(|value| value.trim().to_owned())
            .find(|value| !value.is_empty())
    };
    (read("user.name"), read("user.email"))
}

pub(super) struct Recorded {
    pub branch: String,
    pub commit: String,
    pub index_warning: Option<Error>,
}

fn record_error(code: &str, message: &str) -> Error {
    Error::new(code, message)
}

fn current_branch(git: &Git, root: &Path) -> Result<String, Error> {
    git.line(root, &["rev-parse", "--symbolic-full-name", "HEAD"])
}

fn check_conflict(git: &Git, root: &Path, path: &str) -> Result<(), Error> {
    let conflict = || {
        record_error(
            "record-conflict",
            "Resolve the unfinished changes in this folder before recording translations.",
        )
    };
    let git_dir = git.line(root, &["rev-parse", "--absolute-git-dir"])?;
    for state in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
    ] {
        if Path::new(&git_dir).join(state).exists() {
            return Err(conflict());
        }
    }
    if !git
        .run(
            root,
            &[
                "--literal-pathspecs",
                "ls-files",
                "--unmerged",
                "-z",
                "--",
                path,
            ],
        )?
        .is_empty()
    {
        return Err(conflict());
    }
    Ok(())
}

pub(super) fn lock_recording(store: &Path) -> Result<fs::File, Error> {
    fs::create_dir_all(store).map_err(|err| Error::new("record-failed", err.to_string()))?;
    // Two app windows must not attach different branches to the same language copy.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join("record.lock"))
        .map_err(|err| Error::new("record-failed", err.to_string()))?;
    lock.lock()
        .map_err(|err| Error::new("record-failed", err.to_string()))?;
    Ok(lock)
}

pub(super) struct ReviewPrepared {
    pub recorded: Option<(Contribution, Recorded)>,
    pub summary: Option<SyncSummary>,
}

pub(super) fn prepare_review(
    git: &Git,
    client: &mut SidecarClient,
    mut contribution: Contribution,
    managed: bool,
    store: &Path,
    author: &Author,
    receipts: &mut Contributions,
) -> Result<ReviewPrepared, Error> {
    client.check_engine()?;
    if !client.supports_scoped_sync() {
        return Err(record_error(
            "sync-unsupported",
            "Scoped sync is unavailable.",
        ));
    }
    let _lock = lock_recording(store)?;
    receipts
        .refresh()
        .map_err(|err| Error::new("sync-storage", err.to_string()))?;
    if let Some(existing) = receipts.get(&contribution.checkout, &contribution.locale) {
        if existing.waiting() != 0 {
            return Err(record_error("sync-unrecorded", "Record saved work first."));
        }
        contribution = existing.clone();
    }
    let root = client.project().root();
    let locale = &contribution.locale;
    let before = SavedFile::read(git, client, locale)?;
    check_conflict(git, root, &before.path)?;
    let branch = recording_branch(git, root, &contribution, managed)?;
    let head = git.line(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let tracked = git.run(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "-v",
            "-z",
            "--",
            &before.path,
        ],
    )?;
    let status = git.run(
        root,
        &[
            "-c",
            "core.fsmonitor=false",
            "--no-optional-locks",
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "--no-renames",
            "-z",
            "--",
            &before.path,
        ],
    )?;
    // A skip-worktree or assume-unchanged entry can hide edits from status.
    if tracked != format!("H {}\0", before.path).as_bytes() || !status.is_empty() {
        return Err(record_error(
            "sync-dirty",
            "The language file has unrecorded changes.",
        ));
    }
    let no_hooks = checkouts::no_hooks(store)?;
    if before != SavedFile::read(git, client, locale)?
        || current_branch(git, root)? != branch
        || git.line(root, &["rev-parse", "HEAD"])? != head
    {
        return Err(record_error(
            "record-changed",
            "The working folder changed.",
        ));
    }
    let summary = client.sync_locale(locale, &no_hooks)?;
    let after = SavedFile::read(git, client, locale)?;
    if before == after {
        return Ok(ReviewPrepared {
            recorded: None,
            summary: None,
        });
    }
    contribution.file = Some(after);
    contribution.review_base = Some(ReviewBase { head, branch });
    let persisted = receipts.prepared_review(&contribution);
    let language = crate::english_language_name(&contribution.locale);
    // Keep the receipt even if verification or the ref update fails, so Record can retry.
    // Attempt the commit even if storing the receipt failed. A successful commit can
    // still be registered by the caller and the in-memory receipt survives a failure.
    if let Err(error) = persisted {
        eprintln!("Could not save prepared review receipt: {error}");
    }
    let result = record_locked(
        git,
        client,
        &contribution,
        managed,
        store,
        author,
        &language,
    )?;
    Ok(ReviewPrepared {
        recorded: Some((contribution, result)),
        summary,
    })
}

fn recording_branch(
    git: &Git,
    root: &Path,
    contribution: &Contribution,
    managed: bool,
) -> Result<String, Error> {
    let branch = current_branch(git, root)?;
    if !managed && branch == "HEAD" {
        return Err(record_error(
            "record-detached",
            "This folder is open at an earlier version. Return it to a line of work before recording.",
        ));
    }
    let prefix = format!("refs/heads/lexmit/{}-", contribution.locale);
    if managed
        && (branch != "HEAD" && !branch.starts_with(&prefix)
            || contribution
                .branch
                .as_ref()
                .is_some_and(|expected| expected != &branch))
    {
        return Err(record_error(
            "record-changed",
            "The language's working folder changed.",
        ));
    }
    Ok(branch)
}

pub(super) fn record(
    git: &Git,
    client: &mut SidecarClient,
    contribution: &Contribution,
    managed: bool,
    store: &Path,
    author: &Author,
    language: &str,
) -> Result<Recorded, Error> {
    let _lock = lock_recording(store)?;
    record_locked(git, client, contribution, managed, store, author, language)
}

fn record_locked(
    git: &Git,
    client: &mut SidecarClient,
    contribution: &Contribution,
    managed: bool,
    store: &Path,
    author: &Author,
    language: &str,
) -> Result<Recorded, Error> {
    client.check_engine()?;
    let checkout = client.project().root().to_owned();
    let root = checkout.as_path();
    let locale = &contribution.locale;
    let saved = contribution
        .file
        .as_ref()
        .filter(|_| root == contribution.checkout)
        .ok_or_else(|| record_error("record-changed", "The saved translation file changed."))?;
    let no_hooks = checkouts::no_hooks(store)?;
    let hooks = format!("core.hooksPath={}", no_hooks.display());
    check_conflict(git, root, &saved.path)?;
    if &SavedFile::read(git, client, locale)? != saved {
        return Err(record_error(
            "record-changed",
            "The saved translation file changed.",
        ));
    }
    let mut branch = recording_branch(git, root, contribution, managed)?;
    let head = git.line(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let scratch = tempfile::Builder::new()
        .prefix("record-")
        .rand_bytes(10)
        .tempdir_in(store)
        .map_err(|err| Error::new("record-failed", err.to_string()))?;
    let scratch_path =
        canonical(scratch.path()).map_err(|err| Error::new("record-failed", err.to_string()))?;
    let index = scratch_path.join("index");
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    // The proposed index starts at HEAD, so validation sees exactly one working file.
    git.run_with_env(root, &["-c", &hooks, "read-tree", &head], &env)?;
    let path = &saved.path;
    git.run_with_env(
        root,
        &[
            "--literal-pathspecs",
            "-c",
            &hooks,
            "add",
            "--force",
            "--",
            path,
        ],
        &env,
    )?;
    let tree = git.line_with_env(root, &["-c", &hooks, "write-tree"], &env)?;
    let unchanged = tree == git.line(root, &["rev-parse", &format!("{head}^{{tree}}")])?;
    if let Some(base) = &contribution.review_base
        && !unchanged
        && (base.head != head || (base.branch != branch && !(managed && base.branch == "HEAD")))
    {
        return Err(record_error(
            "record-changed",
            "The working folder changed.",
        ));
    }
    if !unchanged {
        client.verify_staged(&index, &no_hooks)?;
    }
    check_conflict(git, root, path)?;
    if &SavedFile::read(git, client, locale)? != saved
        || current_branch(git, root)? != branch
        || git.line(root, &["rev-parse", "HEAD"])? != head
    {
        return Err(record_error(
            "record-changed",
            "The saved translation file or working folder changed.",
        ));
    }
    if branch == "HEAD" {
        let suffix = scratch
            .path()
            .file_name()
            .and_then(OsStr::to_str)
            .and_then(|name| name.strip_prefix("record-"))
            .expect("temporary folder name");
        let short = format!("lexmit/{locale}-{suffix}");
        git.run(
            root,
            &[
                "-c",
                &hooks,
                "switch",
                "--quiet",
                "--no-guess",
                "--create",
                &short,
                &head,
            ],
        )?;
        branch = format!("refs/heads/{short}");
    }
    let commit = if unchanged {
        // The previous attempt can have reached the ref update before its receipt was saved.
        head
    } else {
        let message = if contribution.prepared_review() {
            format!("Prepare {language} translations for review")
        } else {
            format!("Update {language} translations")
        };
        let commit = git.line_with_env(
            root,
            &[
                "-c",
                &hooks,
                "commit-tree",
                "--no-gpg-sign",
                &tree,
                "-p",
                &head,
                "-m",
                &message,
            ],
            &[
                ("GIT_AUTHOR_NAME", OsStr::new(author.name())),
                ("GIT_AUTHOR_EMAIL", OsStr::new(author.email())),
                ("GIT_COMMITTER_NAME", OsStr::new(author.name())),
                ("GIT_COMMITTER_EMAIL", OsStr::new(author.email())),
            ],
        )?;
        if current_branch(git, root)? != branch {
            return Err(record_error(
                "record-changed",
                "The working folder changed.",
            ));
        }
        git.run(
            root,
            &[
                "-c",
                &hooks,
                "update-ref",
                "-m",
                "Record translations",
                &branch,
                &commit,
                &head,
            ],
        )?;
        commit
    };

    // Bring just the recorded path in the working index up to date. The new history is
    // already durable, so a locked index here is a warning rather than a failed record.
    let index_warning = git
        .run(
            root,
            &[
                "--literal-pathspecs",
                "-c",
                &hooks,
                "reset",
                "--quiet",
                "--no-refresh",
                &commit,
                "--",
                path,
            ],
        )
        .err();
    Ok(Recorded {
        branch,
        commit,
        index_warning,
    })
}

#[cfg(test)]
mod tests;
