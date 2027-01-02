use gpui_kit::{
    component::{
        button::{Button, ButtonVariants},
        input::{InputEvent, Textarea, TextareaState},
        *,
    },
    prelude::*,
    *,
};
use lexmit_protocol::{
    AcceptedList, DraftProblem, Error, Git, Identity, PlanResult, Project, Remediation,
    ReviewEntry, ReviewList, SaveResult, SidecarClient, SyncSummary, TranslateList,
};
use lexmit_session::{Change, Check, Filter, Item, QueryCounts, Session, missing_count, word_diff};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

type Client = Arc<Mutex<SidecarClient>>;
mod checkouts;
mod contributions;
mod downloads;
mod github;
#[cfg(target_os = "macos")]
mod macos;
mod projects;
mod search;
use checkouts::FolderUse;
use contributions::{Author, Contributions, SavedFile};
use projects::{CheckoutState, ProjectCard, Projects};

static CATALOGS: LazyLock<BTreeMap<String, BTreeMap<String, String>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/catalogs.json")))
        .expect("catalog build produced invalid JSON")
});

fn text(language: &str, key: &str) -> String {
    CATALOGS
        .get(language)
        .and_then(|strings| strings.get(key))
        .or_else(|| CATALOGS["en"].get(key))
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

static LANGUAGE_NAMES: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/language-names.json"
    )))
    .expect("catalog build produced invalid language names")
});

fn language_name(locale: &str) -> String {
    display_name(&LANGUAGE_NAMES, locale)
}

static ENGLISH_LANGUAGE_NAMES: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/english-language-names.json"
    )))
    .expect("catalog build produced invalid English language names")
});

fn english_language_name(locale: &str) -> String {
    display_name(&ENGLISH_LANGUAGE_NAMES, locale)
}

fn display_name(names: &BTreeMap<String, String>, locale: &str) -> String {
    if let Some(name) = names.get(locale) {
        return name.clone();
    }
    if let Some((base, _)) = locale.split_once(['-', '_'])
        && let Some(name) = names.get(base)
    {
        return format!("{name} ({locale})");
    }
    locale.to_owned()
}

fn catalog_for(language: &str) -> Option<&'static str> {
    let base = language.split('-').next().unwrap_or("en");
    [language, base]
        .into_iter()
        .find_map(|tag| CATALOGS.keys().find(|id| id.eq_ignore_ascii_case(tag)))
        .map(String::as_str)
}

/// Apps opened from Finder get no `LANG`, so ask for the languages chosen in System Settings.
#[cfg(target_os = "macos")]
fn system_language() -> &'static str {
    sys_locale::get_locales()
        .find_map(|language| catalog_for(&language))
        .unwrap_or("en")
}

#[cfg(not(target_os = "macos"))]
fn system_language() -> &'static str {
    let preference = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "en".into());
    let language = preference
        .split(['.', '@'])
        .next()
        .unwrap_or("en")
        .replace('_', "-");
    catalog_for(&language).unwrap_or("en")
}

// gpui-kit's default asset source serves only the icons its own components use.
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        BookOpenText,
        Github,
        Languages,
        Link,
        PanelLeftClose,
        PanelLeftOpen,
        Pencil,
        X
    ]
);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match ExtraIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}

/// The Lexmit sidecar and the Git it runs with. A package keeps them in `sidecar/` beside
/// the executable, with Git in a folder of its own on Windows and macOS. A development build falls back to the
/// workspace's `sidecar/bin/`.
struct Tools {
    sidecar: PathBuf,
    git: PathBuf,
}

fn tools() -> Tools {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("sidecar")))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/bin"));
    Tools {
        sidecar: dir.join(if cfg!(windows) {
            "lexmit-sidecar.exe"
        } else {
            "lexmit-sidecar"
        }),
        git: dir.join(if cfg!(windows) {
            "git/cmd/git.exe"
        } else if cfg!(target_os = "macos") {
            "git/bin/git"
        } else {
            "git"
        }),
    }
}

fn open_client(root: &Path) -> Result<SidecarClient, Error> {
    let tools = tools();
    SidecarClient::new(Project::open(root, &tools.git)?, &tools.sidecar)
}

fn language_copy(anchor: &Path, locale: &str, create: bool) -> Result<Option<PathBuf>, Error> {
    let store = checkouts::data_dir()
        .ok_or_else(|| Error::new("record-no-data", "The app's data folder is unavailable"))?;
    checkouts::language_worktree(&Git::new(&tools().git)?, anchor, &store, locale, create)
}

/// Identifies a checkout for the library before admitting its engine into the editor.
fn admit(root: &Path) -> Result<Identity, Error> {
    Project::discover(root, &tools().git)?.identity()
}

/// Both of Lexmit's worklists for one locale. Review needs full history, so it can fail
/// while translation still works.
struct Lists {
    missing: Result<TranslateList, Error>,
    review: Result<ReviewList, Error>,
    /// Only for the language in the editor, and only from engines that offer it.
    accepted: Option<Result<AcceptedList, Error>>,
}

impl Lists {
    fn checkout_error(&self) -> Option<&Error> {
        self.missing
            .as_ref()
            .err()
            .into_iter()
            .chain(self.review.as_ref().err())
            .chain(self.accepted.as_ref().and_then(|list| list.as_ref().err()))
            .find(|error| blocks_editing(error))
    }
}

fn blocks_editing(error: &Error) -> bool {
    error.is_project_version() || error.code() == "project-unsafe-path"
}

fn list_both(client: &mut SidecarClient, locale: &str) -> Lists {
    let missing = client.list(locale);
    let review = match &missing {
        Err(err) if err.is_transport() || blocks_editing(err) => Err(err.clone()),
        _ => client.review_list(locale),
    };
    Lists {
        missing,
        review,
        accepted: None,
    }
}

/// The lists the editor shows: Missing, Review and, from Lexmit 0.4.0, Accepted.
fn list_editor(client: &mut SidecarClient, locale: &str) -> Lists {
    let mut lists = list_both(client, locale);
    let usable = |err: Option<&Error>| err.is_none_or(|e| !e.is_transport() && !blocks_editing(e));
    if !client.supports("accepted.list") {
        return lists;
    }
    // A skipped Accepted list must not leave an older snapshot usable.
    let blocked = [lists.missing.as_ref().err(), lists.review.as_ref().err()]
        .into_iter()
        .flatten()
        .find(|err| !usable(Some(err)))
        .cloned();
    lists.accepted = Some(match blocked {
        Some(error) => Err(error),
        None => client.accepted_list(locale),
    });
    lists
}

struct OpenedCheckout {
    client: Client,
    scoped_sync: bool,
    identity: Option<Identity>,
    ids: Vec<String>,
    locale: String,
    lists: Option<Lists>,
    workdir: PathBuf,
}

fn load_checkout(
    path: &Path,
    managed: bool,
    preferences: &[String],
) -> Result<OpenedCheckout, Error> {
    let mut client = open_client(path)?;
    let ids = client.project().locales()?;
    // The library can name the project without it, so a failure here is not fatal.
    let identity = client.project().identity().ok();
    let locale = preferences
        .iter()
        .find(|preferred| ids.contains(preferred))
        .cloned()
        // Nothing counted yet, as in a project just downloaded: open the language with the
        // most work rather than one that is already done. Language copies start from this
        // folder, so its counts are theirs.
        .or_else(|| {
            ids.iter()
                .map(|id| {
                    let lists = list_both(&mut client, id);
                    let missing = lists.missing.map_or(0, |list| missing_count(&list));
                    let review = lists.review.map_or(0, |list| list.entries.len());
                    (id, missing + review)
                })
                .filter(|(_, work)| *work > 0)
                .max_by_key(|(_, work)| *work)
                .map(|(id, _)| id.clone())
        })
        .or_else(|| ids.first().cloned());
    if let Some(id) = &locale
        && managed
        && let Some(copy) = language_copy(path, id, true)?
    {
        client = open_client(&copy)?;
    }
    let lists = locale.as_ref().map(|id| list_editor(&mut client, id));
    if let Some(error) = lists.as_ref().and_then(Lists::checkout_error) {
        return Err(error.clone());
    }
    Ok(OpenedCheckout {
        workdir: client.project().root().to_owned(),
        scoped_sync: client.supports_scoped_sync(),
        client: Arc::new(Mutex::new(client)),
        identity,
        ids,
        locale: locale.unwrap_or_default(),
        lists,
    })
}

/// Per-language counts for a project the library shows but the editor has not opened.
struct LibraryStatus {
    ids: Vec<String>,
    counts: BTreeMap<String, Result<usize, String>>,
    review_counts: BTreeMap<String, Result<usize, String>>,
}

fn list_for_count(client: &mut SidecarClient, anchor: &Path, id: &str, managed: bool) -> Lists {
    if !managed {
        return list_both(client, id);
    }
    match language_copy(anchor, id, false) {
        Ok(Some(path)) => open_client(&path).map(|mut own| list_both(&mut own, id)),
        Ok(None) => Ok(list_both(client, id)),
        Err(error) => Err(error),
    }
    .unwrap_or_else(|error| Lists {
        missing: Err(error.clone()),
        review: Err(error),
        accepted: None,
    })
}

fn library_status(root: &Path, managed: bool) -> Result<LibraryStatus, Error> {
    let mut client = open_client(root)?;
    let ids = client.project().locales()?;
    let mut counts = BTreeMap::new();
    let mut review_counts = BTreeMap::new();
    for id in &ids {
        let lists = list_for_count(&mut client, root, id, managed);
        if !managed && let Some(error) = lists.checkout_error() {
            return Err(error.clone());
        }
        counts.insert(
            id.clone(),
            lists
                .missing
                .map(|list| missing_count(&list))
                .map_err(|err| err.to_string()),
        );
        review_counts.insert(
            id.clone(),
            lists
                .review
                .map(|list| list.entries.len())
                .map_err(|err| err.to_string()),
        );
    }
    Ok(LibraryStatus {
        ids,
        counts,
        review_counts,
    })
}

/// Work that blocks editing. Saving also blocks leaving the checkout, since its reply
/// decides which drafts are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    Loading,
    Downloading,
    /// Creating the app's worktree for a project.
    Preparing,
    Saving,
    Recording,
    PreparingReview,
}

impl Busy {
    fn editor_label(self) -> Option<&'static str> {
        match self {
            Self::Loading => Some("status.loading"),
            Self::Downloading => Some("status.downloading"),
            Self::Preparing => Some("status.preparing"),
            Self::Saving => Some("status.saving"),
            Self::Recording | Self::PreparingReview => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Recording {
    Translations,
    PrepareReview,
}

enum ReviewPreparation {
    Unchanged,
    Recorded(Option<SyncSummary>),
}

/// The answers to "How should the app use this folder?".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FolderChoice {
    Worktree,
    Direct,
}

/// Recoverable conditions the editor explains while it reloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notice {
    Reconnecting,
    Stale,
    Uncertain,
}

impl Notice {
    fn label(self) -> &'static str {
        match self {
            Self::Reconnecting => "status.reconnecting",
            Self::Stale => "status.stale",
            Self::Uncertain => "status.uncertain",
        }
    }
}

/// A translation this window wrote. Saved rows leave the queue, so this is the only
/// place a translator can still see what a save did.
struct Saved {
    checkout: PathBuf,
    locale: String,
    key: String,
    /// `None` when Keep accepted the existing translation unchanged.
    text: Option<String>,
}

struct Field {
    key: String,
    state: Entity<TextareaState>,
    _events: Subscription,
}

/// Frames a reveal may take: one to lay the row out open, one to scroll to it, and spares
/// for a row that was not measured yet.
const REVEAL_FRAMES: u8 = 4;

struct Editor {
    language: &'static str,
    focus: FocusHandle,
    grid: ListState,
    // The rows the grid last measured: checkout, locale and the session's row revision.
    grid_rows: Option<(Option<PathBuf>, String, u64)>,
    grid_open: Option<usize>,
    // Frames left to bring the open row fully into view, while a reveal is pending.
    grid_reveal: Option<u8>,
    /// How the window's size arranges the editor, decided once per frame.
    layout: view::Layout,
    sidebar: view::Sidebar,
    initial_locale: Option<String>,
    checkout: Option<PathBuf>,
    projects: Projects,
    contributions: Contributions,
    github: view::Account,
    github_task: Option<Task<()>>,
    locale_ids: Vec<String>,
    project_generation: u64,
    search: Option<search::SearchField>,
    client: Option<Client>,
    scoped_sync: bool,
    locale_workdir: Option<PathBuf>,
    sessions: BTreeMap<String, Session>,
    counts: BTreeMap<String, Result<usize, String>>,
    review_counts: BTreeMap<String, Result<usize, String>>,
    locale: String,
    fields: Vec<Field>,
    validation_task: Option<Task<()>>,
    busy: Option<Busy>,
    notice: Option<Notice>,
    error: Option<String>,
    confirming: bool,
    saved: Vec<Saved>,
    recorded: bool,
    /// The full Lexmit diagnostic under the All view's one-line warning.
    diagnostic_open: bool,
    review_preparation: Option<ReviewPreparation>,
    library_errors: BTreeMap<PathBuf, String>,
    // A slow response may arrive after a checkout or entry change.
    generation: u64,
}

impl Editor {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            editor
                .update(cx, |this, cx| this.may_close(window, cx))
                .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            language: system_language(),
            focus,
            grid: ListState::new(0, ListAlignment::Top, px(400.)),
            grid_rows: None,
            grid_open: None,
            grid_reveal: None,
            layout: view::Layout::default(),
            sidebar: view::Sidebar::default(),
            initial_locale: None,
            checkout: None,
            projects: Projects::load(),
            contributions: Contributions::load(),
            github: view::Account::SignedOut,
            github_task: None,
            locale_ids: Vec::new(),
            project_generation: 0,
            search: None,
            client: None,
            scoped_sync: false,
            locale_workdir: None,
            sessions: BTreeMap::new(),
            counts: BTreeMap::new(),
            review_counts: BTreeMap::new(),
            locale: String::new(),
            fields: vec![],
            validation_task: None,
            busy: None,
            notice: None,
            error: None,
            confirming: false,
            saved: Vec::new(),
            recorded: false,
            diagnostic_open: false,
            review_preparation: None,
            library_errors: BTreeMap::new(),
            generation: 0,
        }
    }

    fn t(&self, key: &str) -> String {
        text(self.language, key)
    }

    fn error_message(&self, error: &Error) -> String {
        let field = |name| {
            error
                .details
                .as_ref()
                .and_then(|details| details.get(name))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        };
        let key = match error.code() {
            "unsupported-project-version" if field("version").is_empty() => "error.versionManifest",
            "unsupported-project-version" => "error.versionUnsupported",
            "newer-project-version" => "error.versionNewer",
            "retired-project-version" => "error.versionRetired",
            "withdrawn-project-version" => "error.versionWithdrawn",
            "conflicting-project-version" => "error.versionConflict",
            "missing-project-version" => "error.versionMissing",
            "missing-project-engine" => "error.versionEngineMissing",
            "project-version-changed" => "error.versionChanged",
            "sidecar-version-mismatch" => "error.versionMismatch",
            "project-unsafe-path" => "error.unsafeProjectPath",
            _ => return error.to_string(),
        };
        let mut message = self
            .t(key)
            .replace("{available}", field("available"))
            .replace("{actual}", field("actual"))
            .replace("{version}", field("version"))
            .replace("{path}", field("path"));
        let detail = field("detail");
        if !detail.is_empty() {
            message.push('\n');
            message.push_str(detail);
        }
        message
    }

    fn handle_checkout_error(
        &mut self,
        error: &Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let message = self.error_message(error);
        for session in self.sessions.values_mut() {
            session.fail_list();
        }
        if error.code() == "project-version-changed" {
            self.client = None;
            self.scoped_sync = false;
            self.counts.clear();
            self.review_counts.clear();
            self.project_generation += 1;
            self.reload_locale(window, cx);
        } else {
            let root = self.checkout.clone();
            self.show_home(window, cx);
            if let Some(root) = root {
                self.library_errors.insert(root, message.clone());
            }
        }
        self.error = Some(message);
        cx.notify();
    }
    fn writing_work(&self) -> bool {
        matches!(
            self.busy,
            Some(Busy::Downloading | Busy::Saving | Busy::Recording | Busy::PreparingReview)
        )
    }
    fn session(&self) -> Option<&Session> {
        self.sessions.get(&self.locale)
    }
    fn has_drafts(&self) -> bool {
        self.sessions.values().any(Session::has_drafts)
            || self
                .projects
                .parked
                .values()
                .any(|state| state.sessions.values().any(Session::has_drafts))
    }

    /// Whether the window can close now. Unsaved drafts ask first, and the prompt closes
    /// the window itself if the user discards them.
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.has_drafts() && !self.writing_work() {
            return true;
        }
        self.confirm_discard(window, cx, |_, window, _| window.remove_window());
        false
    }

    fn confirm_discard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        discard: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.confirming || self.writing_work() {
            return;
        }
        self.confirming = true;
        let keep = self.t("action.keepEditing");
        let lose = self.t("action.discard");
        let reply = window.prompt(
            PromptLevel::Warning,
            &self.t("status.unsaved"),
            None,
            &[keep.as_str(), lose.as_str()],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = reply.await;
            this.update_in(cx, |view, window, cx| {
                view.confirming = false;
                if choice == Ok(1) {
                    discard(view, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn add_link(&mut self, link: downloads::Link, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Some(index) = self.projects.index_of_link(&link) {
            self.open_card(index, window, cx);
            return;
        }
        let Some(store) = checkouts::data_dir() else {
            self.error = Some(self.t("error.downloadNoData"));
            cx.notify();
            return;
        };
        self.show_home(window, cx);
        self.busy = Some(Busy::Downloading);
        let work = cx.background_executor().spawn(async move {
            let result = link.download(&tools().git, &store);
            (link, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (link, result) = work.await;
            this.update_in(cx, |view, window, cx| {
                view.busy = None;
                match result {
                    Ok(root) => {
                        let index = view.projects.register_download(&root, link.identity);
                        view.open_card(index, window, cx);
                    }
                    Err(err) => {
                        view.error = Some(view.t(match err.code() {
                            "project-invalid" => "error.downloadProject",
                            _ => "error.downloadFailed",
                        }));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn locate_card(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .projects
            .cards
            .get(index)
            .is_some_and(|card| !card.downloaded())
        {
            self.choose_checkout(Some(index), window, cx);
        }
    }

    fn choose_checkout(
        &mut self,
        locating: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing_work() {
            return;
        }
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.t("action.open").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = pick.await;
            this.update_in(cx, |view, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        view.open_path(path, locating, window, cx);
                    }
                }
                Ok(Err(err)) => {
                    view.error = Some(err.to_string());
                    cx.notify();
                }
                _ => {}
            })
            .ok();
        })
        .detach();
    }

    fn active_card(&self) -> Option<&ProjectCard> {
        self.checkout
            .as_ref()
            .and_then(|p| self.projects.index_of_workdir(p))
            .map(|i| &self.projects.cards[i])
    }

    fn managed(&self) -> bool {
        self.active_card()
            .is_some_and(ProjectCard::uses_language_copies)
    }

    fn project_has_drafts(&self, index: usize) -> bool {
        let Some(workdir) = self.projects.cards.get(index).map(ProjectCard::workdir) else {
            return false;
        };
        if self.checkout.as_deref() == Some(workdir) {
            return self.sessions.values().any(Session::has_drafts);
        }
        self.projects
            .parked
            .get(workdir)
            .is_some_and(|state| state.sessions.values().any(Session::has_drafts))
    }

    /// Opens a library project, first asking how the app may use its folder if the user has
    /// not said yet.
    fn open_card(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.projects.cards.get(index) else {
            return;
        };
        if !Project::has_config(&card.root) {
            if card.downloaded() {
                self.error = Some(self.t("error.downloadMissing"));
                cx.notify();
            } else {
                self.locate_card(index, window, cx);
            }
            return;
        }
        match &card.folder {
            None => self.ask_folder_use(card.root.clone(), window, cx),
            Some(FolderUse::Direct | FolderUse::Downloaded) => {
                self.open_checkout(card.root.clone(), window, cx)
            }
            Some(FolderUse::Worktree(path)) if Project::has_config(path) => {
                self.open_checkout(path.clone(), window, cx)
            }
            // The worktree was deleted. Make it again.
            Some(FolderUse::Worktree(_)) => self.prepare_worktree(card.root.clone(), window, cx),
        }
    }

    fn choose_folder_use(
        &mut self,
        root: PathBuf,
        choice: FolderChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            FolderChoice::Worktree => self.prepare_worktree(root, window, cx),
            FolderChoice::Direct => {
                self.projects.set_folder(&root, Some(FolderUse::Direct));
                if let Some(index) = self.projects.index(&root) {
                    self.open_card(index, window, cx);
                }
            }
        }
    }

    /// Creates (or finds) the app's worktree for a project, then opens it.
    fn prepare_worktree(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = checkouts::data_dir() else {
            self.error = Some(self.t("error.noDataFolder"));
            cx.notify();
            return;
        };
        self.busy = Some(Busy::Preparing);
        self.error = None;
        self.project_generation += 1;
        let epoch = self.project_generation;
        let source = root.clone();
        let work = cx.background_executor().spawn(async move {
            let git = lexmit_protocol::Git::new(&tools().git)?;
            checkouts::worktree(&git, &source, &store)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |view, window, cx| {
                if view.project_generation != epoch {
                    return;
                }
                view.busy = None;
                match result {
                    Ok(path) => {
                        view.projects
                            .set_folder(&root, Some(FolderUse::Worktree(path)));
                        if let Some(index) = view.projects.index(&root) {
                            view.open_card(index, window, cx);
                        }
                    }
                    Err(err) => view.error = Some(err.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Lets the user choose again how the app uses a project's folder. Unsaved drafts belong
    /// to the folder they were typed in, so the choice waits until they are saved.
    fn change_folder_use(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_has_drafts(index) || self.busy.is_some() {
            return;
        }
        if let Some(card) = self
            .projects
            .cards
            .get(index)
            .filter(|card| !card.downloaded())
        {
            let root = card.root.clone();
            self.ask_folder_use(root, window, cx);
        }
    }

    /// Adds a folder the user chose (or passed on launch) to the library, then tries
    /// to open it. `locating` is the row whose folder the user is choosing again.
    fn open_path(
        &mut self,
        path: PathBuf,
        locating: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing_work() {
            return;
        }
        let root = match lexmit_protocol::canonical(&path) {
            Ok(root) => root,
            Err(err) => {
                self.error = Some(format!("{}: {err}", path.display()));
                cx.notify();
                return;
            }
        };
        if locating.is_none()
            && let Some(index) = self.projects.index(&root)
        {
            self.open_card(index, window, cx);
            return;
        }
        self.busy = Some(Busy::Loading);
        self.error = None;
        self.project_generation += 1;
        let epoch = self.project_generation;
        let lookup = root.clone();
        let work = cx.background_executor().spawn(async move {
            let identity = admit(&lookup)?;
            let downloaded = checkouts::data_dir()
                .is_some_and(|store| downloads::is_download(&lookup, &store, &identity));
            Ok::<_, Error>((identity, downloaded))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |view, window, cx| {
                if view.project_generation != epoch {
                    return;
                }
                view.busy = None;
                match result {
                    Ok((identity, downloaded)) => {
                        view.library_errors.remove(&root);
                        if downloaded {
                            let index = view.projects.register_download(&root, identity);
                            view.open_card(index, window, cx);
                        } else {
                            view.projects.register(&root, Some(identity), locating);
                            if let Some(index) = view.projects.index(&root) {
                                view.open_card(index, window, cx);
                            }
                        }
                    }
                    Err(err) => view.error = Some(err.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn park_current(&mut self) {
        self.grid_rows = None;
        self.validation_task = None;
        self.search = None;
        self.fields.clear();
        self.locale_workdir = None;
        self.recorded = false;
        self.scoped_sync = false;
        self.review_preparation = None;
        self.generation += 1;
        if let Some(root) = self.checkout.take() {
            self.client.take();
            self.projects.parked.insert(
                root,
                CheckoutState {
                    sessions: std::mem::take(&mut self.sessions),
                    counts: std::mem::take(&mut self.counts),
                    review_counts: std::mem::take(&mut self.review_counts),
                    locale_ids: std::mem::take(&mut self.locale_ids),
                    locale: std::mem::take(&mut self.locale),
                },
            );
        }
    }

    fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing_work() {
            return;
        }
        self.project_generation += 1;
        self.park_current();
        self.busy = None;
        self.error = None;
        self.notice = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Fill the library in the background: first add any Lexmit checkouts in the user's
    /// home that it does not list yet, then ask Lexmit for every project's counts, one
    /// project at a time, so the library can say where work is waiting before anything
    /// opens.
    fn load_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let candidates = executor.spawn(async { projects::scan_home() }).await;
            for root in candidates {
                let Ok(known) = this.update(cx, |view, _| view.projects.knows(&root)) else {
                    return;
                };
                if known {
                    continue;
                }
                let lookup = root.clone();
                if let Ok(identity) = executor.spawn(async move { admit(&lookup) }).await
                    && this
                        .update(cx, |view, cx| {
                            view.projects.discovered(root, identity);
                            cx.notify();
                        })
                        .is_err()
                {
                    return;
                }
            }
            let Ok(roots) = this.update(cx, |view, _| {
                view.projects
                    .cards
                    .iter()
                    .filter(|card| card.found && Project::has_config(card.workdir()))
                    .map(|card| (card.workdir().to_owned(), card.uses_language_copies()))
                    .collect::<Vec<_>>()
            }) else {
                return;
            };
            for (root, managed) in roots {
                let lookup = root.clone();
                let status = executor
                    .spawn(async move { library_status(&lookup, managed) })
                    .await;
                let alive = this.update(cx, |view, cx| {
                    // The open checkout keeps its own, fresher counts.
                    if view.checkout.as_ref() == Some(&root) {
                        return;
                    }
                    match status {
                        Ok(status) => {
                            view.library_errors.remove(&root);
                            let state = view.projects.parked.entry(root).or_default();
                            state.locale_ids = status.ids;
                            state.counts = status.counts;
                            state.review_counts = status.review_counts;
                        }
                        Err(err) => {
                            view.library_errors.insert(root, view.error_message(&err));
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Take a project out of the library, asking first if it holds unsaved drafts.
    fn remove_card(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.projects.cards.get(index).map(|card| card.root.clone()) else {
            return;
        };
        let remove = move |view: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            // The prompt is asynchronous; find the row again in case the list changed.
            if let Some(index) = view.projects.index(&root) {
                let workdir = view.projects.cards[index].workdir().to_owned();
                view.projects.remove(index);
                view.library_errors.remove(&workdir);
                cx.notify();
            }
        };
        if self.project_has_drafts(index) {
            self.confirm_discard(window, cx, remove);
        } else {
            remove(self, window, cx);
        }
    }

    /// Loads the folder Lexmit works in for a library project.
    fn open_checkout(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing_work() {
            return;
        }
        let root = match lexmit_protocol::canonical(&path) {
            Ok(p) => p,
            Err(err) => {
                self.error = Some(format!("{}: {err}", path.display()));
                cx.notify();
                return;
            }
        };
        let previous = self.projects.parked.get(&root);
        // A new worktree has no counts of its own yet; the library counted the user's folder.
        let counted = previous
            .filter(|state| !state.locale_ids.is_empty())
            .or_else(|| {
                self.projects
                    .index_of_workdir(&root)
                    .and_then(|i| self.projects.parked.get(&self.projects.cards[i].root))
            });
        let same = self.checkout.as_ref() == Some(&root);
        let managed = self
            .projects
            .index_of_workdir(&root)
            .is_some_and(|index| self.projects.cards[index].uses_language_copies());
        let selected = self
            .initial_locale
            .take()
            .or_else(|| {
                if same {
                    Some(self.locale.clone())
                } else {
                    previous.map(|s| s.locale.clone())
                }
            })
            .filter(|id| !id.is_empty())
            .or_else(|| {
                self.projects
                    .index_of_workdir(&root)
                    .and_then(|i| self.projects.cards[i].locale.clone())
            });
        // A first visit has no language to return to. Guess the interface language, then
        // the language with the most work the library counted.
        let mut busiest: Vec<(&String, usize)> = counted
            .map(|state| {
                state
                    .locale_ids
                    .iter()
                    .map(|id| {
                        let count = |counts: &BTreeMap<String, Result<usize, String>>| {
                            counts.get(id).and_then(|c| c.as_ref().ok()).copied()
                        };
                        let work = count(&state.counts).unwrap_or(0)
                            + count(&state.review_counts).unwrap_or(0);
                        (id, work)
                    })
                    .filter(|(_, work)| *work > 0)
                    .collect()
            })
            .unwrap_or_default();
        busiest.sort_by_key(|(_, work)| std::cmp::Reverse(*work));
        let preferences: Vec<String> = selected
            .into_iter()
            .chain([self.language.to_owned()])
            .chain(busiest.into_iter().map(|(id, _)| id.clone()))
            .collect();
        self.busy = Some(Busy::Loading);
        self.validation_task = None;
        self.generation += 1;
        self.project_generation += 1;
        let epoch = self.project_generation;
        self.error = None;
        self.notice = None;
        let work = cx.background_executor().spawn(async move {
            let result = load_checkout(&root, managed, &preferences);
            (root, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (root, result) = work.await;
            this.update_in(cx, |view, window, cx| {
                if view.project_generation != epoch {
                    return;
                }
                view.busy = None;
                match result {
                    Ok(opened) => {
                        view.park_current();
                        view.library_errors.remove(&root);
                        if let Some(index) = view.projects.index_of_workdir(&root) {
                            let source = view.projects.cards[index].root.clone();
                            view.projects.register(&source, opened.identity, None);
                        }
                        view.projects.set_locale(&root, &opened.locale);
                        let parked = view.projects.parked.remove(&root).unwrap_or_default();
                        view.sessions = parked.sessions;
                        // A project opens on its list, from the top, whatever was open before.
                        for session in view.sessions.values_mut() {
                            session.deselect();
                        }
                        view.client = Some(opened.client);
                        view.scoped_sync = opened.scoped_sync;
                        view.locale_workdir = Some(opened.workdir);
                        view.checkout = Some(root);
                        view.locale = opened.locale;
                        view.locale_ids = opened.ids;
                        view.counts.clear();
                        view.review_counts.clear();
                        // A removed locale can still own unsaved text.
                        for (id, session) in &mut view.sessions {
                            if !view.locale_ids.contains(id) && session.has_drafts() {
                                session.fail_list();
                                view.locale_ids.push(id.clone());
                                view.counts.insert(
                                    id.clone(),
                                    Err(text(view.language, "status.unavailable")),
                                );
                            }
                        }
                        if let Some(lists) = opened.lists {
                            view.apply_lists(view.locale.clone(), lists);
                        }
                        view.bind_fields(window, cx, true);
                        view.load_remaining_counts(window, cx);
                    }
                    Err(err) => {
                        let message = view.error_message(&err);
                        if blocks_editing(&err) {
                            view.library_errors.insert(root, message.clone());
                            if same {
                                view.handle_checkout_error(&err, window, cx);
                                return;
                            }
                        }
                        view.error = Some(message);
                        if same {
                            for session in view.sessions.values_mut() {
                                session.fail_list();
                            }
                            for id in &view.locale_ids {
                                view.counts.insert(id.clone(), Err(err.to_string()));
                            }
                            view.bind_fields(window, cx, false);
                        } else {
                            view.validate(window, cx);
                            view.load_remaining_counts(window, cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn apply_lists(&mut self, id: String, lists: Lists) {
        let missing = lists.missing.map_err(|error| self.error_message(&error));
        let review = lists.review.map_err(|error| self.error_message(&error));
        let accepted = lists
            .accepted
            .map(|list| list.map_err(|error| self.error_message(&error)));
        let session = self
            .sessions
            .entry(id.clone())
            .or_insert_with(|| Session::new(id.clone()));
        let count = match missing {
            Ok(list) => {
                let count = missing_count(&list);
                session.replace_list(list);
                Ok(count)
            }
            Err(err) => {
                session.fail_list();
                Err(err)
            }
        };
        let reviews = match review {
            Ok(list) => {
                let count = list.entries.len();
                session.replace_reviews(list);
                Ok(count)
            }
            Err(err) => {
                session.fail_reviews(err.clone());
                Err(err)
            }
        };
        match accepted {
            Some(Ok(list)) => {
                session.replace_accepted(list);
            }
            Some(Err(err)) => session.fail_accepted(err),
            None => session.clear_accepted(),
        }
        self.counts.insert(id.clone(), count);
        self.review_counts.insert(id, reviews);
    }

    fn load_remaining_counts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(anchor)) = (self.client.clone(), self.checkout.clone()) else {
            return;
        };
        let managed = self.managed();
        let missing: Vec<_> = self
            .locale_ids
            .iter()
            .filter(|id| !self.counts.contains_key(*id))
            .cloned()
            .collect();
        let epoch = self.project_generation;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            for id in missing {
                let active = this.update(cx, |view, _| {
                    (view.project_generation == epoch, view.locale == id)
                });
                match active {
                    Ok((true, true)) => continue,
                    Ok((true, false)) => {}
                    _ => break,
                };
                let client = client.clone();
                let anchor = anchor.clone();
                let lookup = id.clone();
                let lists = executor
                    .spawn(async move {
                        list_for_count(
                            &mut client.lock().expect("sidecar lock"),
                            &anchor,
                            &lookup,
                            managed,
                        )
                    })
                    .await;
                let valid = this.update_in(cx, |view, window, cx| {
                    if view.project_generation != epoch {
                        return false;
                    }
                    if !managed
                        && view.busy.is_none()
                        && let Some(error) = lists.checkout_error()
                    {
                        view.handle_checkout_error(error, window, cx);
                        return false;
                    }
                    if view.locale != id {
                        let reviews = lists
                            .review
                            .map(|list| list.entries.len())
                            .map_err(|err| view.error_message(&err));
                        view.review_counts.entry(id.clone()).or_insert(reviews);
                        let count = lists
                            .missing
                            .map(|list| missing_count(&list))
                            .map_err(|err| view.error_message(&err));
                        view.counts.entry(id).or_insert(count);
                    }
                    cx.notify();
                    true
                });
                if !matches!(valid, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn select_locale(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.locale == id || !self.locale_ids.contains(&id) {
            return;
        }
        if let Some(root) = &self.checkout {
            self.projects.set_locale(root, &id);
        }
        // A language opens on its list, even one visited before with a row open.
        if let Some(session) = self.sessions.get_mut(&id) {
            session.deselect();
        }
        self.locale = id;
        self.recorded = false;
        self.review_preparation = None;
        if self.managed() {
            self.client = None;
            self.scoped_sync = false;
            self.locale_workdir = None;
        }
        self.notice = None;
        self.error = None;
        self.search = None;
        // The open row's fields belong to the previous locale.
        self.fields.clear();
        self.reload_locale(window, cx);
    }

    fn reload_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(anchor) = self.checkout.clone() else {
            return;
        };
        let previous = self.client.clone();
        let managed = self.managed();
        self.busy = Some(Busy::Loading);
        self.validation_task = None;
        self.generation += 1;
        let generation = self.generation;
        let id = self.locale.clone();
        let query = id.clone();
        // Keep the open row's fields until the new list binds fresh ones, so a save or a
        // reconnect does not collapse the row. They are disabled while loading.
        let work = cx.background_executor().spawn(async move {
            let client = match previous {
                Some(client) => client,
                None => {
                    let path = if managed {
                        language_copy(&anchor, &query, true)?.unwrap_or(anchor)
                    } else {
                        anchor
                    };
                    Arc::new(Mutex::new(open_client(&path)?))
                }
            };
            let mut locked = client.lock().expect("sidecar lock");
            let workdir = locked.project().root().to_owned();
            let scoped_sync = locked.supports_scoped_sync();
            let lists = list_editor(&mut locked, &query);
            drop(locked);
            Ok::<_, Error>((client, workdir, scoped_sync, lists))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |view, window, cx| {
                if view.generation != generation {
                    return;
                }
                view.busy = None;
                match result {
                    Ok((client, workdir, scoped_sync, lists)) => {
                        view.client = Some(client);
                        view.scoped_sync = scoped_sync;
                        view.locale_workdir = Some(workdir);
                        if let Some(error) = lists.checkout_error() {
                            view.handle_checkout_error(error, window, cx);
                            return;
                        }
                        let recount = view.counts.is_empty();
                        view.apply_lists(id, lists);
                        if recount {
                            view.load_remaining_counts(window, cx);
                        }
                    }
                    Err(error) => {
                        if blocks_editing(&error) {
                            view.handle_checkout_error(&error, window, cx);
                            return;
                        }
                        view.error = Some(error.to_string());
                        // Only a session whose engine listed Accepted keeps that tab.
                        let accepted = view
                            .sessions
                            .get(&id)
                            .filter(|s| s.wants_accepted())
                            .map(|_| Err(error.clone()));
                        view.apply_lists(
                            id,
                            Lists {
                                missing: Err(error.clone()),
                                review: Err(error),
                                accepted,
                            },
                        );
                    }
                }
                view.bind_fields(window, cx, true);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
    fn bind_fields(&mut self, window: &mut Window, cx: &mut Context<Self>, focus: bool) {
        // Rebinding drops the old fields. If one of them had focus, nothing in the
        // window would receive keys and every shortcut would stop until the next click.
        let lost = self.fields.iter().any(|field| {
            field
                .state
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        }) || window.focused(cx).is_none();
        self.generation += 1;
        self.validation_task = None;
        self.fields.clear();
        self.sync_search(window, cx);
        // Review and Accepted rows have their own lists and snapshots, so they stay
        // editable when the Missing list failed.
        let listed = self.counts.get(&self.locale).is_some_and(Result::is_ok)
            || self.session().is_some_and(Session::current_listed);
        if listed {
            let drafts: Vec<_> = self
                .session()
                .into_iter()
                .flat_map(|s| {
                    s.current_item().into_iter().flat_map(|item| {
                        item.keys()
                            .into_iter()
                            .map(|key| (key.to_owned(), s.field_text(key).to_owned()))
                    })
                })
                .collect();
            for (key, value) in drafts {
                let state = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(1, 5)
                        .default_value(value)
                });
                let input_key = key.clone();
                let events =
                    cx.subscribe_in(&state, window, move |this, state, event, window, cx| {
                        if !matches!(event, InputEvent::Change) {
                            return;
                        }
                        let value = state.read(cx).value().to_string();
                        if let Some(s) = this.sessions.get_mut(&this.locale)
                            && s.set_text(&input_key, value)
                        {
                            this.notice = None;
                            this.error = None;
                            this.validate(window, cx);
                            cx.notify();
                        }
                    });
                self.fields.push(Field {
                    key,
                    state,
                    _events: events,
                });
            }
        }
        if (focus || lost)
            && let Some(field) = self.fields.first()
        {
            field.state.read(cx).focus_handle(cx).focus(window, cx);
        } else if lost {
            self.focus.focus(window, cx);
        }
        self.reveal_selection();
        self.validate(window, cx);
        cx.notify();
    }

    /// Put a placeholder token at the caret of one form's field and check the result.
    fn insert_placeholder(
        &mut self,
        key: &str,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(state) = self
            .fields
            .iter()
            .find(|field| field.key == key)
            .map(|field| field.state.clone())
        else {
            return;
        };
        let value = state.update(cx, |input, cx| {
            input.focus(window, cx);
            input.insert(token, window, cx);
            input.value().to_string()
        });
        if let Some(s) = self.sessions.get_mut(&self.locale)
            && s.set_text(key, value)
        {
            self.notice = None;
            self.error = None;
            self.validate(window, cx);
        }
        cx.notify();
    }

    /// Scroll the grid to the selection once its rows are laid out.
    fn reveal_selection(&mut self) {
        self.grid_reveal = Some(REVEAL_FRAMES);
    }

    fn validate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.validation_task = None;
        if self.busy.is_some() || self.fields.is_empty() {
            return;
        }
        let (Some(client), Some(request)) = (
            self.client.clone(),
            self.session().and_then(Session::validation_request),
        ) else {
            return;
        };
        let executor = cx.background_executor().clone();
        let generation = self.generation;
        self.validation_task = Some(cx.spawn_in(window, async move |this, cx| {
            executor.timer(Duration::from_millis(220)).await;
            let pending = request.clone();
            let result = executor
                .spawn(async move {
                    let mut client = client.lock().expect("sidecar lock");
                    match &pending.check {
                        Check::Translate(drafts) => client.validate(&pending.locale, drafts),
                        Check::Review { key, action, text } => {
                            client.review_validate(&pending.locale, key, *action, text.as_deref())
                        }
                        Check::Accepted { key, text } => {
                            client.accepted_validate(&pending.locale, key, text)
                        }
                    }
                })
                .await;
            this.update_in(cx, |view, window, cx| {
                if view.generation != generation {
                    return;
                }
                let Some(session) = view.sessions.get_mut(&request.locale) else {
                    return;
                };
                match result {
                    Ok(plan) => {
                        if session.apply_validation(&request, plan)
                            && view.notice == Some(Notice::Reconnecting)
                        {
                            view.notice = None;
                        }
                    }
                    Err(err) if blocks_editing(&err) => {
                        view.handle_checkout_error(&err, window, cx);
                    }
                    Err(err)
                        if (err.is_transport() || err.code() == "entry-not-found")
                            && view.notice.is_none() =>
                    {
                        session.invalidate_list();
                        view.notice = Some(if err.is_transport() {
                            Notice::Reconnecting
                        } else {
                            Notice::Stale
                        });
                        view.reload_locale(window, cx);
                    }
                    Err(err) => {
                        view.error = Some(err.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.review_record_pending() {
            return;
        }
        let (Some(client), Some(request)) = (
            self.client.clone(),
            self.sessions
                .get_mut(&self.locale)
                .and_then(Session::save_request),
        ) else {
            return;
        };
        self.busy = Some(Busy::Saving);
        self.error = None;
        self.notice = None;
        self.recorded = false;
        self.review_preparation = None;
        self.validation_task = None;
        let pending = request.clone();
        let mut receipts = self.contributions.clone();
        let work = cx.background_executor().spawn(async move {
            let mut client = client.lock().expect("sidecar lock");
            // Serialize writes with review preparation in any other window. Its receipt
            // has to be recorded separately before this file can contain translator edits.
            let _lock = if client.supports_scoped_sync()
                && let Some(data) = checkouts::data_dir()
            {
                let lock = contributions::lock_recording(&data)?;
                if receipts.refresh().is_ok()
                    && receipts
                        .get(client.project().root(), &pending.locale)
                        .is_some_and(contributions::Contribution::prepared_review)
                {
                    return Err(Error::new(
                        "sync-pending",
                        "Record the prepared review changes first.",
                    ));
                }
                Some(lock)
            } else {
                None
            };
            let result = match &pending.check {
                Check::Translate(drafts) => client.save(&pending.locale, &pending.snapshot, drafts),
                Check::Review { key, action, text } => client.review_save(
                    &pending.locale,
                    &pending.snapshot,
                    key,
                    *action,
                    text.as_deref(),
                ),
                Check::Accepted { key, text } => {
                    client.accepted_save(&pending.locale, &pending.snapshot, key, text)
                }
            }?;
            let receipt = matches!(result, SaveResult::Saved { .. })
                .then(|| SavedFile::read(&Git::new(&tools().git)?, &client, &pending.locale));
            Ok::<_, Error>((result, receipt))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |view, window, cx| {
                view.busy = None;
                let session = view
                    .sessions
                    .get_mut(&request.locale)
                    .expect("pending save session");
                match result {
                    Ok((result, receipt)) => {
                        if let (
                            SaveResult::Saved { keys, .. },
                            Some(receipt),
                            Some(card),
                            Some(workdir),
                        ) = (
                            &result,
                            receipt,
                            view.active_card(),
                            view.locale_workdir.clone(),
                        ) {
                            let project = card.root.clone();
                            let persisted = receipt
                                .map_err(|err| view.error_message(&err))
                                .and_then(|file| {
                                    view.contributions
                                        .saved(project, workdir, request.locale.clone(), file, keys)
                                        .map_err(|err| err.to_string())
                                });
                            if let Err(err) = persisted {
                                view.error =
                                    Some(format!("{} {err}", view.t("error.recordStorage")));
                            }
                        }
                        if let (SaveResult::Saved { keys, .. }, Some(checkout)) =
                            (&result, view.checkout.clone())
                        {
                            let sent: Vec<(String, Option<String>)> = match &request.check {
                                Check::Translate(drafts) => drafts
                                    .iter()
                                    .map(|d| (d.key.clone(), Some(d.text.clone())))
                                    .collect(),
                                Check::Review { key, text, .. } => {
                                    vec![(key.clone(), text.clone())]
                                }
                                Check::Accepted { key, text } => {
                                    vec![(key.clone(), Some(text.clone()))]
                                }
                            };
                            for (key, text) in sent {
                                if keys.contains(&key) {
                                    view.saved.push(Saved {
                                        checkout: checkout.clone(),
                                        locale: request.locale.clone(),
                                        key,
                                        text,
                                    });
                                }
                            }
                        }
                        let session = view
                            .sessions
                            .get_mut(&request.locale)
                            .expect("pending save session");
                        session.finish_save(&request, &result);
                        if session.needs_refresh() {
                            view.reload_locale(window, cx);
                        }
                    }
                    Err(err) => {
                        session.fail_save(&request);
                        if blocks_editing(&err) {
                            view.handle_checkout_error(&err, window, cx);
                            return;
                        }
                        view.reload_locale(window, cx);
                        if err.code() == "sync-pending" {
                            let _ = view.contributions.refresh();
                            view.error = Some(view.t("error.reviewPending"));
                        } else if err.is_stale() {
                            view.notice = Some(Notice::Stale);
                        } else if err.is_transport() {
                            view.notice = Some(Notice::Uncertain);
                        } else {
                            view.error = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn waiting_to_record(&self) -> usize {
        self.active_contribution()
            .map_or(0, contributions::Contribution::waiting)
    }

    fn active_contribution(&self) -> Option<&contributions::Contribution> {
        self.locale_workdir
            .as_deref()
            .and_then(|path| self.contributions.get(path, &self.locale))
    }

    fn review_record_pending(&self) -> bool {
        self.active_contribution()
            .is_some_and(contributions::Contribution::prepared_review)
    }

    fn needs_review_preparation(&self) -> bool {
        self.scoped_sync
            && self.session().is_some_and(|session| {
                session.current_review().is_some_and(|entry| {
                    !session.is_edited(&entry.key)
                        && !entry.keep.available
                        && entry.keep.remediation == Some(Remediation::SyncAndCommit)
                }) || matches!(session.validation(), Some(PlanResult::Invalid { problems })
                if problems.iter().any(|problem| matches!(
                    problem.problem,
                    DraftProblem::NoAcceptanceDiff { remediation: Remediation::SyncAndCommit }
                )))
            })
    }

    fn record_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.waiting_to_record() == 0 {
            return;
        }
        let Some(author) = self.contributions.author().cloned() else {
            self.ask_author(Some(Recording::Translations), window, cx);
            return;
        };
        self.record_with_author(Recording::Translations, author, window, cx);
    }

    fn prepare_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || !self.needs_review_preparation() {
            return;
        }
        let Some(author) = self.contributions.author().cloned() else {
            self.ask_author(Some(Recording::PrepareReview), window, cx);
            return;
        };
        self.record_with_author(Recording::PrepareReview, author, window, cx);
    }

    fn record_with_author(
        &mut self,
        action: Recording,
        author: Author,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let (Some(client), Some(checkout), Some(card)) = (
            self.client.clone(),
            self.locale_workdir.clone(),
            self.active_card(),
        ) else {
            return;
        };
        let contribution = match action {
            Recording::Translations => {
                let Some(contribution) = self
                    .active_contribution()
                    .filter(|entry| entry.waiting() > 0)
                else {
                    return;
                };
                contribution.clone()
            }
            Recording::PrepareReview if self.needs_review_preparation() => {
                if self.waiting_to_record() > 0 {
                    self.error = Some(self.t("error.reviewUnrecorded"));
                    cx.notify();
                    return;
                }
                contributions::Contribution::new(card.root.clone(), checkout, self.locale.clone())
            }
            Recording::PrepareReview => return,
        };
        let Some(store) = checkouts::data_dir() else {
            self.error = Some(self.t("error.recordNoData"));
            cx.notify();
            return;
        };
        let managed = self.managed();
        self.busy = Some(match action {
            Recording::Translations => Busy::Recording,
            Recording::PrepareReview => Busy::PreparingReview,
        });
        self.recorded = false;
        self.review_preparation = None;
        self.error = None;
        self.notice = None;
        self.validation_task = None;
        let locale = contribution.locale.clone();
        let mut receipts = self.contributions.clone();
        let work = cx.background_executor().spawn(async move {
            let mut client = client.lock().expect("sidecar lock");
            let result = Git::new(&tools().git).and_then(|git| match action {
                Recording::Translations => {
                    let language = english_language_name(&contribution.locale);
                    let retrying_review = contribution.prepared_review();
                    let recorded = contributions::record(
                        &git,
                        &mut client,
                        &contribution,
                        managed,
                        &store,
                        &author,
                        &language,
                    )?;
                    let prepared = retrying_review.then_some(ReviewPreparation::Recorded(None));
                    Ok((Some((contribution, recorded)), prepared))
                }
                Recording::PrepareReview => {
                    let prepared = contributions::prepare_review(
                        &git,
                        &mut client,
                        contribution,
                        managed,
                        &store,
                        &author,
                        &mut receipts,
                    )?;
                    let summary = if prepared.recorded.is_some() {
                        ReviewPreparation::Recorded(prepared.summary)
                    } else {
                        ReviewPreparation::Unchanged
                    };
                    Ok((prepared.recorded, Some(summary)))
                }
            });
            let lists = result
                .as_ref()
                .ok()
                .map(|_| list_editor(&mut client, &locale));
            (locale, receipts, result, lists)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (locale, receipts, result, lists) = work.await;
            this.update_in(cx, |view, window, cx| {
                view.busy = None;
                if action == Recording::PrepareReview {
                    view.contributions = receipts;
                }
                match result {
                    Ok((receipt, prepared)) => {
                        view.review_preparation = prepared;
                        if let Some((contribution, mut recorded)) = receipt {
                            view.recorded = !contribution.prepared_review();
                            if let Some(error) = recorded.index_warning.take() {
                                if contribution.prepared_review() {
                                    eprintln!("{error}");
                                    view.error = Some(view.t("error.reviewRecordedIndex"));
                                } else {
                                    view.error = Some(error.to_string());
                                }
                            }
                            if let Err(error) = view.contributions.recorded(&contribution, recorded)
                            {
                                eprintln!("{error}");
                                view.error = Some(view.t("error.recordStorage"));
                            }
                        }
                    }
                    Err(error) => {
                        if blocks_editing(&error) {
                            view.handle_checkout_error(&error, window, cx);
                            return;
                        }
                        view.error = Some(match error.code() {
                            "record-conflict" => view.t("error.recordConflict"),
                            "record-detached" => view.t("error.recordDetached"),
                            "record-changed" => view.t("error.recordChanged"),
                            "sync-unrecorded" => view.t("error.reviewUnrecorded"),
                            "sync-dirty" => view.t("error.reviewDirty"),
                            "sync-storage" => view.t("error.recordStorage"),
                            _ if action == Recording::PrepareReview
                                || view.review_record_pending() =>
                            {
                                eprintln!("{error}");
                                if view.review_record_pending() {
                                    view.t("error.reviewNotRecorded")
                                } else {
                                    view.t("error.reviewPreparation")
                                }
                            }
                            _ => error.to_string(),
                        });
                    }
                }
                if let Some(lists) = lists {
                    if let Some(error) = lists.checkout_error() {
                        view.handle_checkout_error(error, window, cx);
                        return;
                    }
                    view.apply_lists(locale, lists);
                    view.bind_fields(window, cx, false);
                } else {
                    view.validate(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

mod view;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let project = args.next().map(PathBuf::from);
    let locale = args.next().and_then(|s| s.into_string().ok());
    #[cfg(target_os = "macos")]
    macos::ask_before_quitting();
    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // Linux distributions ship Noto Serif, and fontconfig adds the CJK fallback.
            // Windows and macOS do not ship it, so the app brings its own copy.
            #[cfg(not(target_os = "linux"))]
            cx.text_system()
                .add_fonts(vec![
                    include_bytes!("../fonts/NotoSerif-Regular.ttf")
                        .as_slice()
                        .into(),
                    include_bytes!("../fonts/NotoSerif-Bold.ttf")
                        .as_slice()
                        .into(),
                ])
                .expect("bundled fonts load");
            gpui_kit::component::set_locale(system_language());
            view::apply_theme(cx);
            let bounds = Bounds::centered(None, size(px(1060.), px(730.)), cx);
            // The app draws its own title bar. GNOME on Wayland offers no server-side
            // decorations, so without one the window had no controls and could not be moved.
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(780.), px(480.))),
                window_decorations: Some(WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    title: Some(text(system_language(), "app.title").into()),
                    // For the first frame. The view then follows the height of its bar.
                    traffic_light_position: Some(point(px(16.), px(17.))),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            let window = gpui_kit::open_window(options, cx, move |window, cx| {
                let editor = cx.new(|cx| Editor::new(window, cx));
                #[cfg(target_os = "macos")]
                macos::init(&editor, window, cx);
                let view = editor.clone();
                // Opening a project can ask a question, and dialogs need the finished window.
                window.defer(cx, move |window, cx| {
                    view.update(cx, |view, cx| {
                        if github::remembered() {
                            view.github_job(github::Job::Restore, window, cx);
                        }
                        if let Some(path) = project {
                            view.initial_locale = locale;
                            view.open_path(path, None, window, cx);
                        }
                        view.load_library(window, cx);
                    });
                });
                editor
            });
            // The window opens asynchronously. Without one the app would keep running unseen.
            cx.spawn(async move |_| {
                window.await.expect("open Lexmit window");
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
