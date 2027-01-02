//! The project library: the checkouts this user has opened or the app found in their home
//! folder. Nothing here names a particular project. A checkout qualifies by what it
//! contains, and the list survives restarts in the user's configuration folder.

use super::{Session, checkouts::FolderUse};
use lexmit_protocol::{Identity, Project};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub(super) struct ProjectCard {
    /// The folder the user gave or the app found: the project's identity in the library.
    pub root: PathBuf,
    pub name: String,
    pub identity: Option<Identity>,
    /// The language last opened here, opened again next time.
    pub locale: Option<String>,
    /// Whether the folder still holds a Lexmit project. A moved or deleted checkout keeps
    /// its row so the user can locate it again.
    pub found: bool,
    /// `None` until the user chooses how the app may use their folder.
    pub folder: Option<FolderUse>,
}

impl ProjectCard {
    fn new(root: PathBuf, identity: Option<Identity>, locale: Option<String>) -> Self {
        let mut card = Self {
            name: String::new(),
            found: is_checkout(&root),
            root,
            identity,
            locale,
            folder: None,
        };
        card.rename();
        card
    }

    /// The remote's repository name, or the folder's name for a local-only repository.
    fn rename(&mut self) {
        self.name = self
            .identity
            .as_ref()
            .and_then(Identity::name)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.root
                    .file_name()
                    .unwrap_or(self.root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
    }

    /// The folder Lexmit works in: the app's worktree, or the user's folder.
    pub fn workdir(&self) -> &Path {
        match &self.folder {
            Some(FolderUse::Worktree(path)) => path,
            _ => &self.root,
        }
    }

    pub fn downloaded(&self) -> bool {
        self.folder == Some(FolderUse::Downloaded)
    }

    pub fn uses_language_copies(&self) -> bool {
        matches!(
            self.folder,
            Some(FolderUse::Worktree(_) | FolderUse::Downloaded)
        )
    }

    /// Where the project lives online, such as `github.com/owner/repo`.
    pub fn remote(&self) -> Option<&str> {
        match self.identity.as_ref()? {
            Identity::Remote(remote) => Some(remote),
            Identity::RootCommit(_) => None,
        }
    }
}

#[derive(Default)]
pub(super) struct CheckoutState {
    pub locale: String,
    pub sessions: BTreeMap<String, Session>,
    pub counts: BTreeMap<String, Result<usize, String>>,
    pub review_counts: BTreeMap<String, Result<usize, String>>,
    pub locale_ids: Vec<String>,
}

impl CheckoutState {
    fn has_drafts(&self) -> bool {
        self.sessions.values().any(Session::has_drafts)
    }
}

/// The on-disk form of the library.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    version: u32,
    projects: Vec<StoredProject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sidebar_width: Option<u16>,
    /// Folders the user removed, which discovery must not add back.
    #[serde(default)]
    removed: Vec<PathBuf>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredProject {
    root: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<FolderUse>,
}

const VERSION: u32 = 1;

pub(super) struct Projects {
    pub cards: Vec<ProjectCard>,
    pub sidebar_width: Option<u16>,
    pub parked: BTreeMap<PathBuf, CheckoutState>,
    removed: BTreeSet<PathBuf>,
    /// Where the library is saved; `None` keeps it in memory only.
    store: Option<PathBuf>,
}

impl Projects {
    /// The saved library. Discovery adds to it later, in the background.
    pub fn load() -> Self {
        Self::load_from(store_path())
    }

    fn load_from(store: Option<PathBuf>) -> Self {
        let mut projects = Self {
            cards: Vec::new(),
            sidebar_width: None,
            parked: BTreeMap::new(),
            removed: BTreeSet::new(),
            store,
        };
        let Some(path) = projects.store.clone() else {
            return projects;
        };
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return projects,
            Err(err) => {
                // Saving over a file that could not be read would lose it.
                eprintln!("Could not read {}: {err}", path.display());
                projects.store = None;
                return projects;
            }
        };
        match serde_json::from_slice::<Stored>(&raw) {
            Ok(stored) if stored.version == VERSION => {
                projects.sidebar_width = stored.sidebar_width;
                for saved in stored.projects {
                    if projects.index(&saved.root).is_none() {
                        let mut card = ProjectCard::new(saved.root, saved.identity, saved.locale);
                        card.folder = saved.folder;
                        projects.cards.push(card);
                    }
                }
                projects.removed = stored.removed.into_iter().collect();
            }
            Ok(stored) => {
                // A newer app wrote it. Leave it for that app.
                eprintln!(
                    "{} is version {}; this app reads version {VERSION} and will not change it",
                    path.display(),
                    stored.version
                );
                projects.store = None;
            }
            Err(err) => {
                let aside = path.with_extension("json.unreadable");
                eprintln!(
                    "{} is not a valid project list ({err}); moved it to {}",
                    path.display(),
                    aside.display()
                );
                if fs::rename(&path, &aside).is_err() {
                    projects.store = None;
                }
            }
        }
        projects
    }

    pub fn set_sidebar_width(&mut self, width: Option<u16>) {
        if self.sidebar_width != width {
            self.sidebar_width = width;
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.store else {
            return;
        };
        // JSON holds only Unicode paths. Such a folder still works for this run.
        let stored = Stored {
            version: VERSION,
            sidebar_width: self.sidebar_width,
            projects: self
                .cards
                .iter()
                .filter(|card| card.root.to_str().is_some())
                .map(|card| StoredProject {
                    root: card.root.clone(),
                    identity: card.identity.clone(),
                    locale: card.locale.clone(),
                    folder: card.folder.clone(),
                })
                .collect(),
            removed: self
                .removed
                .iter()
                .filter(|root| root.to_str().is_some())
                .cloned()
                .collect(),
        };
        let write = || -> io::Result<()> {
            let json = serde_json::to_vec_pretty(&stored).map_err(io::Error::other)?;
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            // Replace the file in one step, so a crash never leaves half a list.
            let partial = path.with_extension("json.partial");
            fs::write(&partial, json)?;
            fs::rename(&partial, path)
        };
        if let Err(err) = write() {
            eprintln!(
                "Could not save the project list to {}: {err}",
                path.display()
            );
        }
    }

    pub fn index(&self, root: &Path) -> Option<usize> {
        self.cards.iter().position(|card| card.root == root)
    }

    pub fn index_of_link(&self, link: &crate::downloads::Link) -> Option<usize> {
        self.cards.iter().position(|card| {
            card.identity
                .as_ref()
                .is_some_and(|identity| link.matches(identity))
                && (!card.downloaded() || is_checkout(&card.root))
        })
    }

    /// The project whose Lexmit folder this is.
    pub fn index_of_workdir(&self, workdir: &Path) -> Option<usize> {
        self.cards.iter().position(|card| card.workdir() == workdir)
    }

    /// Records how the app may use a project's folder.
    pub fn set_folder(&mut self, root: &Path, folder: Option<FolderUse>) {
        if let Some(index) = self.index(root)
            && self.cards[index].folder != folder
        {
            self.cards[index].folder = folder;
            self.save();
        }
    }

    /// Whether discovery should leave this folder alone: it is listed, or was removed.
    pub fn knows(&self, root: &Path) -> bool {
        self.index(root).is_some() || self.removed.contains(root)
    }

    /// Adds a checkout that discovery found and Lexmit accepted.
    pub fn discovered(&mut self, root: PathBuf, identity: Identity) {
        if self.knows(&root) {
            return;
        }
        self.cards
            .push(ProjectCard::new(root, Some(identity), None));
        self.save();
    }

    /// Records a checkout the user opened. `locating` is the row whose folder they chose
    /// again, which moves that row (and its remembered language) to the new folder. The
    /// caller supplies the canonical root returned by `Project::open`.
    pub fn register(&mut self, root: &Path, identity: Option<Identity>, locating: Option<usize>) {
        self.register_card(root, identity, locating);
        self.save();
    }

    pub fn register_download(&mut self, root: &Path, identity: Identity) -> usize {
        let index = self.register_card(root, Some(identity), None);
        self.cards[index].folder = Some(FolderUse::Downloaded);
        self.save();
        index
    }

    fn register_card(
        &mut self,
        root: &Path,
        identity: Option<Identity>,
        locating: Option<usize>,
    ) -> usize {
        self.removed.remove(root);
        let existing = self.index(root);
        let index = match (locating.filter(|i| *i < self.cards.len()), existing) {
            // The folder already has its own row; leave the row being located as it is.
            (_, Some(existing)) => existing,
            (Some(moving), None) => {
                let old = self.cards[moving].clone();
                let card = &mut self.cards[moving];
                card.root = root.to_owned();
                // A worktree belongs to the old folder's repository. Ask again.
                card.folder = None;
                // Unsaved text for the old folder must stay reachable from the library.
                if self
                    .parked
                    .get(old.workdir())
                    .is_some_and(CheckoutState::has_drafts)
                {
                    self.cards.push(old);
                } else {
                    self.removed.insert(old.root);
                }
                moving
            }
            (None, None) => {
                self.cards
                    .push(ProjectCard::new(root.to_owned(), None, None));
                self.cards.len() - 1
            }
        };
        let card = &mut self.cards[index];
        card.found = true;
        if identity.is_some() {
            card.identity = identity;
        }
        card.rename();
        index
    }

    /// Remembers the language last opened in a project, found by its Lexmit folder.
    pub fn set_locale(&mut self, workdir: &Path, locale: &str) {
        if locale.is_empty() {
            return;
        }
        if let Some(index) = self.index_of_workdir(workdir)
            && self.cards[index].locale.as_deref() != Some(locale)
        {
            self.cards[index].locale = Some(locale.to_owned());
            self.save();
        }
    }

    /// Takes a project out of the library, with any parked drafts, until the user adds it
    /// again.
    pub fn remove(&mut self, index: usize) {
        if index >= self.cards.len() {
            return;
        }
        // Keep downloads and worktrees on disk so saved work can be reopened.
        let card = self.cards.remove(index);
        self.parked.remove(card.workdir());
        self.removed.insert(card.root);
        self.save();
    }
}

fn is_checkout(root: &Path) -> bool {
    Project::has_config(root) && root.join(".git").exists()
}

pub(super) fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// `projects.json` in the platform's per-user configuration folder.
pub(super) fn store_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home().map(|home| home.join(".config")))
    };
    Some(base?.join("lexmit-app").join("projects.json"))
}

/// Folders under the user's home that look like Lexmit checkouts: the home folder's
/// children and grandchildren, so `~/project` and `~/Projects/project` are both found.
/// Lexmit still has to accept each one before it joins the library. On macOS it leaves out the
/// folders that only open after a permission prompt, which would otherwise greet a new user.
pub(super) fn scan_home() -> Vec<PathBuf> {
    home().map(|home| scan(&home)).unwrap_or_default()
}

fn scan(home: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for child in subfolders(home) {
        if cfg!(target_os = "macos") && asks_permission(&child) {
            continue;
        }
        if is_checkout(&child) {
            found.push(child);
            continue;
        }
        found.extend(subfolders(&child).into_iter().filter(|g| is_checkout(g)));
    }
    let mut found: Vec<PathBuf> = found
        .iter()
        .filter_map(|path| lexmit_protocol::canonical(path).ok())
        .collect();
    found.sort();
    found.dedup();
    found
}

fn asks_permission(folder: &Path) -> bool {
    [
        "Desktop",
        "Documents",
        "Downloads",
        "Library",
        "Movies",
        "Music",
        "Pictures",
    ]
    .iter()
    .any(|name| folder.file_name().is_some_and(|file| file == *name))
}

/// Real folders only: links could lead outside home or round in circles. Hidden folders
/// and dependency caches hold no projects of the user's own.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && !matches!(name.as_ref(), "node_modules" | "AppData")
        })
        .map(|entry| entry.path())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lexmit_protocol::{Entry, EntryKind, TranslateList};

    #[test]
    fn sidebar_width_survives_restart_and_can_return_to_auto() {
        let dir = tempfile::tempdir().unwrap();
        let load = || Projects::load_from(Some(dir.path().join("projects.json")));
        load().set_sidebar_width(Some(366));
        assert_eq!(load().sidebar_width, Some(366));
        load().set_sidebar_width(None);
        assert_eq!(load().sidebar_width, None);
    }

    fn draft(text: &str) -> CheckoutState {
        let mut s = Session::new("uk");
        s.replace_list(TranslateList {
            locale: "uk".into(),
            snapshot: "1".into(),
            entries: vec![Entry {
                kind: EntryKind::Single,
                keys: vec!["title".into()],
                positions: Default::default(),
                source: Default::default(),
                placeholders: Default::default(),
                placeholder_tokens: Default::default(),
                counterpart: None,
            }],
        });
        assert!(s.select(0));
        s.set_text("title", text.into());
        CheckoutState {
            locale: "uk".into(),
            sessions: BTreeMap::from([("uk".into(), s)]),
            ..Default::default()
        }
    }

    fn checkout(dir: &Path) -> PathBuf {
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("lexmit.config.json"), "{}").unwrap();
        lexmit_protocol::canonical(dir).unwrap()
    }

    fn remote(path: &str) -> Identity {
        Identity::Remote(format!("github.com/{path}"))
    }

    #[test]
    fn the_library_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("config/lexmit-app/projects.json");
        let modrex = checkout(&dir.path().join("modrex"));
        let gone = dir.path().join("moved-away");
        let mut projects = Projects::load_from(Some(store.clone()));
        assert!(projects.cards.is_empty());
        projects.discovered(modrex.clone(), remote("modrexio/modrex"));
        projects.register(&gone, None, None);
        projects.set_locale(&modrex, "it");
        projects.remove(1);

        let reloaded = Projects::load_from(Some(store.clone()));
        assert_eq!(reloaded.cards.len(), 1);
        let card = &reloaded.cards[0];
        assert_eq!(card.name, "modrex");
        assert_eq!(card.remote(), Some("github.com/modrexio/modrex"));
        assert_eq!(card.locale.as_deref(), Some("it"));
        assert!(card.found);
        assert!(reloaded.knows(&gone), "a removed folder stays removed");
        assert!(!store.with_extension("json.partial").exists());
    }

    #[test]
    fn downloads_round_trip_alongside_older_folder_choices() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("projects.json");
        let own = checkout(&dir.path().join("own"));
        let separate = checkout(&dir.path().join("separate"));
        let worktree = checkout(&dir.path().join("worktree"));
        let undecided = checkout(&dir.path().join("undecided"));
        let downloaded = checkout(&dir.path().join("downloaded"));
        let old = serde_json::json!({
            "version": 1,
            "projects": [
                {"root": own, "identity": {"remote": "github.com/team/Own"}, "folder": "direct"},
                {"root": separate, "folder": {"worktree": worktree}},
                {"root": undecided}
            ]
        });
        fs::write(&store, old.to_string()).unwrap();
        let mut projects = Projects::load_from(Some(store.clone()));
        assert_eq!(projects.cards.len(), 3);
        assert_eq!(projects.cards[0].folder, Some(FolderUse::Direct));
        assert_eq!(
            projects.cards[1].folder,
            Some(FolderUse::Worktree(worktree))
        );
        assert_eq!(projects.cards[2].folder, None);
        let own_link = crate::downloads::Link::parse("github.com/Team/own.git").unwrap();
        assert_eq!(projects.index_of_link(&own_link), Some(0));

        let link = crate::downloads::Link::parse("github.com/team/downloaded").unwrap();
        assert_eq!(projects.index_of_link(&link), None);
        let index = projects.register_download(&downloaded, link.identity.clone());
        projects.set_locale(&downloaded, "uk");
        let mut projects = Projects::load_from(Some(store));
        assert_eq!(projects.index_of_link(&link), Some(index));
        let card = &projects.cards[index];
        assert_eq!(card.folder, Some(FolderUse::Downloaded));
        assert!(card.uses_language_copies());
        assert_eq!(card.workdir(), downloaded);
        assert_eq!(card.locale.as_deref(), Some("uk"));
        assert_eq!(card.remote(), Some("github.com/team/downloaded"));
        projects.remove(index);
        assert!(!projects.cards.iter().any(ProjectCard::downloaded));
        assert!(downloaded.is_dir());
        assert_eq!(projects.index_of_link(&link), None);
        projects.register_download(&downloaded, link.identity);
        assert!(projects.cards[index].downloaded());
    }

    #[test]
    fn an_unreadable_list_is_set_aside_and_a_newer_one_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("projects.json");
        fs::write(&store, "not json").unwrap();
        let mut projects = Projects::load_from(Some(store.clone()));
        assert!(projects.cards.is_empty());
        assert!(store.with_extension("json.unreadable").exists());
        projects.register(&dir.path().join("a"), None, None);
        assert!(store.exists());

        let newer = r#"{"version":2,"projects":[]}"#;
        fs::write(&store, newer).unwrap();
        let mut projects = Projects::load_from(Some(store.clone()));
        projects.register(&dir.path().join("b"), None, None);
        assert_eq!(fs::read_to_string(&store).unwrap(), newer);
    }

    #[test]
    fn a_folder_without_a_remote_is_named_after_itself() {
        let card = ProjectCard::new(
            PathBuf::from("/work/Refract_MC"),
            Some(Identity::RootCommit("1220039".into())),
            None,
        );
        assert_eq!(card.name, "Refract_MC");
        assert_eq!(card.remote(), None);
        assert!(!card.found);
    }

    #[test]
    fn removed_and_listed_folders_are_not_rediscovered() {
        let mut projects = Projects::load_from(None);
        let a = PathBuf::from("/one/a");
        let b = PathBuf::from("/one/b");
        projects.discovered(a.clone(), remote("o/a"));
        projects.discovered(a.clone(), remote("o/a"));
        assert_eq!(projects.cards.len(), 1);
        projects.discovered(b.clone(), remote("o/b"));
        projects.remove(1);
        projects.discovered(b.clone(), remote("o/b"));
        assert_eq!(projects.cards.len(), 1);
        // Opening it on purpose brings it back.
        projects.register(&b, Some(remote("o/b")), None);
        assert_eq!(projects.cards.len(), 2);
        assert_eq!(projects.cards[1].name, "b");
    }

    #[test]
    fn locating_moves_a_row_and_keeps_the_old_folder_only_if_it_has_drafts() {
        let a = PathBuf::from("/one/project");
        let b = PathBuf::from("/two/project");
        let c = PathBuf::from("/three/project");
        let mut projects = Projects::load_from(None);
        projects.register(&a, Some(remote("o/project")), None);
        projects.set_locale(&a, "it");
        projects.parked.insert(a.clone(), draft("First"));
        projects.register(&b, None, None);
        projects.parked.insert(b.clone(), draft("Second"));

        // b already has a row, so locating a's row there changes nothing.
        projects.register(&b, None, Some(0));
        assert_eq!(projects.cards.len(), 2);
        assert_eq!(projects.index(&a), Some(0));

        // A new folder: a's row moves there with its language, and a keeps a row
        // because it holds drafts.
        projects.register(&c, None, Some(0));
        assert_eq!(projects.index(&c), Some(0));
        assert_eq!(projects.cards[0].locale.as_deref(), Some("it"));
        assert!(projects.index(&a).is_some());
        assert_eq!(
            projects.parked[&a].sessions["uk"].draft_text("title"),
            "First"
        );
        assert_eq!(
            projects.parked[&b].sessions["uk"].draft_text("title"),
            "Second"
        );

        // Without drafts the old folder is dropped and not rediscovered.
        let d = PathBuf::from("/four/project");
        projects.register(&d, None, Some(0));
        assert!(projects.index(&c).is_none());
        assert!(projects.knows(&c));
    }

    #[test]
    fn the_folder_choice_is_kept_and_asked_again_for_a_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("projects.json");
        let modrex = PathBuf::from("/home/me/modrex");
        let copy = PathBuf::from("/data/lexmit-app/worktrees/modrex");
        let mut projects = Projects::load_from(Some(store.clone()));
        projects.register(&modrex, Some(remote("modrexio/modrex")), None);
        projects.set_folder(&modrex, Some(FolderUse::Worktree(copy.clone())));
        // The editor knows the project by the folder Lexmit works in.
        projects.set_locale(&copy, "it");

        let mut reloaded = Projects::load_from(Some(store));
        let card = &reloaded.cards[0];
        assert_eq!(card.folder, Some(FolderUse::Worktree(copy.clone())));
        assert_eq!(card.workdir(), copy);
        assert_eq!(card.locale.as_deref(), Some("it"));
        assert_eq!(reloaded.index_of_workdir(&copy), Some(0));
        assert_eq!(reloaded.index_of_workdir(&modrex), None);

        // Opening the same folder again keeps the choice; moving the row to another
        // folder asks again, since the worktree belongs to the old repository.
        reloaded.register(&modrex, None, None);
        assert!(reloaded.cards[0].folder.is_some());
        reloaded.register(Path::new("/elsewhere/modrex"), None, Some(0));
        assert_eq!(reloaded.cards[0].folder, None);
        assert_eq!(reloaded.cards[0].locale.as_deref(), Some("it"));
    }

    #[test]
    fn scanning_finds_checkouts_two_levels_down_and_skips_hidden_folders() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let direct = checkout(&home.join("modrex"));
        let nested = checkout(&home.join("Projects/refract"));
        checkout(&home.join(".cache/clone"));
        checkout(&home.join("a/b/too-deep"));
        fs::create_dir_all(home.join("notes")).unwrap();
        fs::create_dir_all(home.join("config-only")).unwrap();
        fs::write(home.join("config-only/lexmit.config.json"), "{}").unwrap();
        // A checkout's own subfolders are not searched.
        checkout(&home.join("modrex/vendor"));
        let mut expected = vec![direct, nested];
        // macOS would ask for permission before the app could look in here.
        let documents = checkout(&home.join("Documents/project"));
        if !cfg!(target_os = "macos") {
            expected.push(documents);
        }
        expected.sort();
        assert_eq!(scan(home), expected);
    }
}
