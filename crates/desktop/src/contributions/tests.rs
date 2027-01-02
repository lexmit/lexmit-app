use super::*;
use crate::tools;
use lexmit_protocol::{PlanResult, Project, Remediation, ReviewAction, SaveResult};
use lexmit_session::{Check, Filter, Session, missing_count};
use std::process::Command;

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    git: Git,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let dir = canonical(temp.path()).unwrap();
        let root = dir.join("source");
        let data = dir.join("app-data");
        fs::create_dir_all(root.join("i18n")).unwrap();
        let git = Git::new(&tools().git).unwrap();
        let fixture = Self {
            _temp: temp,
            root,
            data,
            git,
        };
        fixture.git(&["init", "-q", "-b", "main"]);
        fixture.git(&["config", "user.name", "Repository Owner"]);
        fixture.git(&["config", "user.email", "owner@example.test"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        for (file, contents) in [
            (
                "package.json",
                r#"{"dependencies":{"@shulha/lexmit":"0.3.0"}}"#,
            ),
            (
                "lexmit.config.json",
                r#"{"localeDir":"i18n","contributorsFile":"credits.json"}"#,
            ),
            ("i18n/en.json", r#"{"hello":"Hello","bye":"Goodbye"}"#),
            ("i18n/it.json", "{}"),
            ("i18n/uk.json", "{}"),
            ("staged.txt", "initial\n"),
            ("working.txt", "initial\n"),
        ] {
            fs::write(fixture.root.join(file), format!("{contents}\n")).unwrap();
        }
        fixture.git(&["add", "--all"]);
        fixture.git(&["commit", "-qm", "Adopt Lexmit"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> String {
        self.git.line(&self.root, args).unwrap()
    }

    fn client(&self, root: &Path) -> SidecarClient {
        let tools = tools();
        SidecarClient::new(Project::open(root, &tools.git).unwrap(), &tools.sidecar).unwrap()
    }

    fn store(&self) -> Contributions {
        Contributions::load_from(Some(self.data.join("contributions.json")))
    }

    fn save(
        &self,
        store: &mut Contributions,
        client: &mut SidecarClient,
        locale: &str,
        key: &str,
        text: &str,
    ) {
        let mut session = Session::new(locale);
        session.replace_list(client.list(locale).unwrap());
        let index = (0..)
            .map_while(|i| session.item(i).map(|item| (i, item)))
            .find(|(_, item)| item.keys().contains(&key))
            .unwrap()
            .0;
        assert!(session.select(index));
        assert!(session.set_text(key, text.into()));
        let validation = session.validation_request().unwrap();
        let plan = client.validate(locale, validation.drafts()).unwrap();
        assert_eq!(plan, PlanResult::Write);
        assert!(session.apply_validation(&validation, plan));
        let save = session.save_request().unwrap();
        let Check::Translate(drafts) = &save.check else {
            panic!("expected a missing translation");
        };
        let result = client.save(locale, &save.snapshot, drafts).unwrap();
        assert!(session.finish_save(&save, &result));
        let SaveResult::Saved { keys, .. } = result else {
            panic!("expected a save, got {result:?}");
        };
        let receipt = SavedFile::read(&self.git, client, locale).unwrap();
        store
            .saved(
                self.root.clone(),
                client.project().root().into(),
                locale.into(),
                receipt,
                &keys,
            )
            .unwrap();
    }

    fn record(
        &self,
        client: &mut SidecarClient,
        state: &mut Contributions,
        locale: &str,
        managed: bool,
    ) -> Result<(String, String), Error> {
        let entry = state.get(client.project().root(), locale).unwrap().clone();
        let result = record(
            &self.git,
            client,
            &entry,
            managed,
            &self.data,
            &author(),
            &crate::english_language_name(locale),
        )?;
        assert!(result.index_warning.is_none(), "{:?}", result.index_warning);
        let ids = (result.branch.clone(), result.commit.clone());
        state.recorded(&entry, result).unwrap();
        Ok(ids)
    }

    fn assert_only_locale(&self, root: &Path, locale: &str) {
        let changed = self
            .git
            .line(
                root,
                &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"],
            )
            .unwrap();
        assert_eq!(changed, format!("i18n/{locale}.json"));
    }
}

fn author() -> Author {
    Author::new("Olena Rossi", "olena@users.noreply.github.com").unwrap()
}

#[test]
fn record_uses_selected_author_and_scopes_files() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-qc", "local-edits"]);
    let mut client = fixture.client(&fixture.root);
    let mut state = fixture.store();
    fixture.save(&mut state, &mut client, "it", "hello", "Ciao");
    fixture.save(&mut state, &mut client, "uk", "hello", "Привіт");
    fs::write(fixture.root.join("staged.txt"), "staged change\n").unwrap();
    fixture.git(&["add", "--", "staged.txt", "i18n/uk.json"]);
    // Lexmit's check must see the English from HEAD even when the user's index is invalid.
    fs::write(fixture.root.join("i18n/en.json"), "invalid staged JSON\n").unwrap();
    fixture.git(&["add", "--", "i18n/en.json"]);
    fs::write(fixture.root.join("staged.txt"), "also a working change\n").unwrap();
    fs::write(fixture.root.join("working.txt"), "working change\n").unwrap();
    for hook in [
        "pre-commit",
        "prepare-commit-msg",
        "post-commit",
        "post-index-change",
        "reference-transaction",
    ] {
        let hooks = fixture.root.join(".git/hooks");
        // Git without its templates, as bundled on macOS, creates no hooks folder.
        fs::create_dir_all(&hooks).unwrap();
        let path = hooks.join(hook);
        fs::write(&path, "#!/bin/sh\necho \"$0\" >> hook-ran\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    fixture.git(&["config", "commit.gpgSign", "true"]);
    let staged = fixture.git(&[
        "ls-files",
        "--stage",
        "--",
        "staged.txt",
        "i18n/en.json",
        "i18n/uk.json",
    ]);
    let untouched = fixture.git(&[
        "--no-optional-locks",
        "status",
        "--porcelain=v1",
        "--",
        "staged.txt",
        "working.txt",
        "i18n/en.json",
        "i18n/uk.json",
    ]);

    let (branch, commit) = fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();
    let hook_log = fixture.root.join("hook-ran");
    assert!(!hook_log.exists(), "{:?}", fs::read_to_string(&hook_log));
    assert_eq!(branch, "refs/heads/local-edits");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), commit);
    assert_eq!(fixture.git(&["symbolic-ref", "HEAD"]), branch);
    fixture.assert_only_locale(&fixture.root, "it");
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%an%n%ae%n%cn%n%ce%n%G?%n%s", "HEAD"]),
        "Olena Rossi\nolena@users.noreply.github.com\nOlena Rossi\nolena@users.noreply.github.com\nN\nUpdate Italian translations"
    );
    assert_eq!(
        fixture.git(&[
            "ls-files",
            "--stage",
            "--",
            "staged.txt",
            "i18n/en.json",
            "i18n/uk.json"
        ]),
        staged
    );
    assert_eq!(
        fixture.git(&[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "--",
            "staged.txt",
            "working.txt",
            "i18n/en.json",
            "i18n/uk.json"
        ]),
        untouched
    );
    assert_eq!(
        fixture.git(&[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "--",
            "i18n/it.json"
        ]),
        ""
    );
    assert_eq!(state.get(&fixture.root, "uk").unwrap().waiting(), 1);

    fixture
        .record(&mut client, &mut state, "uk", false)
        .unwrap();
    fixture.assert_only_locale(&fixture.root, "uk");
    assert!(!fixture.root.join("hook-ran").exists());
}

#[test]
fn record_ignores_inherited_git_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("gitconfig");
    fs::write(
        &config,
        "[user]\nname = Global Owner\nemail = global@example.test\n",
    )
    .unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .env("HOME", temp.path())
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_AUTHOR_NAME", "Inherited Name")
        .env("GIT_AUTHOR_EMAIL", "inherited@example.test")
        .env("GIT_COMMITTER_NAME", "Inherited Committer")
        .env("GIT_COMMITTER_EMAIL", "inherited@example.test")
        .args([
            "--exact",
            "contributions::tests::record_uses_selected_author_and_scopes_files",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn detached_direct_folder_and_conflicted_locale_are_refused() {
    let fixture = Fixture::new();
    let mut client = fixture.client(&fixture.root);
    let mut state = fixture.store();
    fixture.save(&mut state, &mut client, "it", "hello", "Ciao");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "--detach", "-q", &head]);
    assert_eq!(
        fixture
            .record(&mut client, &mut state, "it", false)
            .unwrap_err()
            .code(),
        "record-detached"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    fixture.git(&["switch", "-q", "main"]);

    fs::write(fixture.root.join(".git/MERGE_HEAD"), format!("{head}\n")).unwrap();
    assert_eq!(
        fixture
            .record(&mut client, &mut state, "it", false)
            .unwrap_err()
            .code(),
        "record-conflict"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(state.get(&fixture.root, "it").unwrap().waiting(), 1);
    assert!(
        fs::read_to_string(fixture.root.join("i18n/it.json"))
            .unwrap()
            .contains("Ciao")
    );
}

#[test]
fn worktrees_record_two_languages_independently_and_resume() {
    let fixture = Fixture::new();
    let start = fixture.git(&["rev-parse", "HEAD"]);
    let anchor = checkouts::worktree(&fixture.git, &fixture.root, &fixture.data).unwrap();
    let copy = |locale| {
        checkouts::language_worktree(&fixture.git, &anchor, &fixture.data, locale, true)
            .unwrap()
            .unwrap()
    };
    let it_dir = copy("it");
    let uk_dir = copy("uk");
    let mut it = fixture.client(&it_dir);
    let mut uk = fixture.client(&uk_dir);
    let mut state = fixture.store();
    state.set_author(author()).unwrap();
    fixture.save(&mut state, &mut it, "it", "hello", "Ciao");
    fixture.save(&mut state, &mut uk, "uk", "hello", "Привіт");
    assert_eq!(current_branch(&fixture.git, &it_dir).unwrap(), "HEAD");

    let (it_branch, first) = fixture.record(&mut it, &mut state, "it", true).unwrap();
    assert!(it_branch.starts_with("refs/heads/lexmit/it-"));
    fixture.git(&["check-ref-format", &it_branch]);
    assert_eq!(current_branch(&fixture.git, &it_dir).unwrap(), it_branch);
    fixture.assert_only_locale(&it_dir, "it");
    assert_eq!(state.get(&uk_dir, "uk").unwrap().waiting(), 1);

    let (uk_branch, _) = fixture.record(&mut uk, &mut state, "uk", true).unwrap();
    fixture.assert_only_locale(&uk_dir, "uk");
    assert!(uk_branch.starts_with("refs/heads/lexmit/uk-"));
    assert_eq!(
        fixture.git.line(&uk_dir, &["rev-parse", "HEAD^"]).unwrap(),
        start
    );
    assert_eq!(
        fixture.git.line(&it_dir, &["rev-parse", "HEAD^"]).unwrap(),
        start
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), start);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");

    let mut resumed = fixture.store();
    assert_eq!(resumed.author(), Some(&author()));
    assert_eq!(
        resumed
            .get(&copy("it"), "it")
            .unwrap()
            .last_recorded
            .as_deref(),
        Some(first.as_str())
    );
    assert_eq!(resumed.get(&copy("uk"), "uk").unwrap().waiting(), 0);
    let mut it = fixture.client(&copy("it"));
    fixture.save(&mut resumed, &mut it, "it", "bye", "Arrivederci");
    let (branch, second) = fixture.record(&mut it, &mut resumed, "it", true).unwrap();
    assert_eq!(branch, it_branch);
    assert_ne!(first, second);
    assert_eq!(
        fixture.git.line(&it_dir, &["rev-parse", "HEAD^"]).unwrap(),
        first
    );
}

#[test]
fn a_download_keeps_full_history_and_can_be_reused_without_the_source() {
    let fixture = Fixture::new();
    let first = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["branch", "another"]);
    fs::write(
        fixture.root.join(".gitmodules"),
        "[submodule \"dependency\"]\n\tpath = dependency\n\turl = ../absent\n",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../outside", fixture.root.join("link")).unwrap();
    fixture.git(&["add", "--all"]);
    fixture.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{first},dependency"),
    ]);
    fixture.git(&["commit", "-qm", "Add a submodule and a link"]);
    let second = fixture.git(&["rev-parse", "HEAD"]);
    let link = crate::downloads::Link::parse("github.com/Team/Project").unwrap();
    let git_path = tools().git;
    let root = link
        .download_local(&git_path, &fixture.data, &fixture.root)
        .unwrap();
    let git = |args: &[&str]| fixture.git.line(&root, args).unwrap();
    assert_eq!(git(&["rev-parse", "HEAD"]), second);
    assert_eq!(git(&["rev-parse", "HEAD^"]), first);
    assert_eq!(git(&["rev-parse", "refs/remotes/origin/another"]), first);
    assert_eq!(git(&["rev-parse", "--is-shallow-repository"]), "false");
    assert!(!root.join(".git/objects/info/alternates").exists());
    assert!(!root.join("dependency/.git").exists());
    #[cfg(unix)]
    {
        assert!(!root.join("link").is_symlink());
        assert_eq!(fs::read_to_string(root.join("link")).unwrap(), "../outside");
    }
    assert!(crate::downloads::is_download(
        &root,
        &fixture.data,
        &link.identity
    ));
    assert_eq!(
        Project::open(&root, &git_path).unwrap().identity().unwrap(),
        link.identity
    );
    let same =
        crate::downloads::Link::parse("https://github.com/team/project.git/tree/main").unwrap();
    assert_eq!(
        same.download_local(&git_path, &fixture.data, &fixture.data.join("absent"))
            .unwrap(),
        root
    );
    let other = crate::downloads::Link::parse("github.com/other/project").unwrap();
    let other = other
        .download_local(&git_path, &fixture.data, &fixture.root)
        .unwrap();
    let languages = |root| {
        checkouts::language_worktree(&fixture.git, root, &fixture.data, "uk", true)
            .unwrap()
            .unwrap()
    };
    assert_ne!(languages(&root), languages(&other));
}

#[test]
fn rejected_and_failed_downloads_leave_no_checkout_or_temporary_folder() {
    let fixture = Fixture::new();
    let link = crate::downloads::Link::parse("github.com/team/project").unwrap();
    let git_path = tools().git;
    let download = |source: &Path| {
        let error = link
            .download_local(&git_path, &fixture.data, source)
            .unwrap_err();
        let parent = fixture.data.join("projects/_github.com/_team");
        assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
        error.code
    };
    assert_eq!(download(&fixture.root.join("absent")), "download-failed");
    fixture.git(&["rm", "lexmit.config.json"]);
    fixture.git(&["commit", "-qm", "Remove config"]);
    assert_eq!(download(&fixture.root), "project-invalid");
}

#[test]
fn downloaded_checkouts_stay_listed_when_the_pin_cannot_open() {
    let fixture = Fixture::new();
    let link = crate::downloads::Link::parse("github.com/team/project").unwrap();
    let git_path = tools().git;
    fs::write(
        fixture.root.join("package.json"),
        r#"{"dependencies":{"@lexmit/lexmit":"0.6.0"}}"#,
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Change version"]);
    let root = link
        .download_local(&git_path, &fixture.data, &fixture.root)
        .unwrap();
    assert_eq!(
        link.download_local(&git_path, &fixture.data, &fixture.root)
            .unwrap(),
        root
    );
    assert_eq!(
        crate::load_checkout(&root, false, &[])
            .err()
            .unwrap()
            .code(),
        "newer-project-version"
    );
}

#[test]
fn the_editor_opens_projects_with_each_supported_engine() {
    let fixture = Fixture::new();
    let open = || crate::load_checkout(&fixture.root, false, &["uk".into()]).unwrap();
    let opened = open();
    assert_eq!(opened.client.lock().unwrap().engine().version, "0.3.0");
    assert!(opened.lists.unwrap().missing.is_ok());
    fs::write(
        fixture.root.join("package.json"),
        r#"{"dependencies":{"@shulha/lexmit":"0.4.0"}}"#,
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Change version"]);
    let opened = open();
    assert_eq!(opened.client.lock().unwrap().engine().version, "0.4.0");
    assert!(opened.lists.unwrap().missing.is_ok());
    fs::write(
        fixture.root.join("package.json"),
        r#"{"dependencies":{"@lexmit/lexmit":"0.5.0"}}"#,
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Change version"]);
    let opened = open();
    assert_eq!(opened.client.lock().unwrap().engine().version, "0.5.0");
    assert!(opened.lists.unwrap().missing.is_ok());
}

#[test]
fn changing_the_engine_preserves_drafts_and_requires_fresh_validation() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("i18n/en.json"),
        r#"{"hello":"Hello {name}","bye":"Goodbye"}"#,
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Add a source placeholder"]);

    let mut client = fixture.client(&fixture.root);
    let mut session = Session::new("it");
    assert!(session.replace_list(client.list("it").unwrap()));
    assert!(session.reveal("hello"));
    let draft = "Ciao {{name}}";
    assert!(session.set_text("hello", draft.into()));
    let old_validation = session.validation_request().unwrap();
    let plan = client.validate("it", old_validation.drafts()).unwrap();
    assert_eq!(plan, PlanResult::Write);
    assert!(session.apply_validation(&old_validation, plan));
    let save = session.save_request().unwrap();
    let Check::Translate(drafts) = &save.check else {
        panic!("expected a translation save");
    };

    fs::write(
        fixture.root.join("package.json"),
        r#"{"dependencies":{"@shulha/lexmit":"0.4.0"}}"#,
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Change version"]);
    let error = client.save("it", &save.snapshot, drafts).unwrap_err();
    assert_eq!(error.code(), "project-version-changed");
    assert!(session.fail_save(&save));
    session.fail_list();
    assert!(session.validation_request().is_none());
    assert_eq!(session.draft_text("hello"), draft);

    let mut client = fixture.client(&fixture.root);
    assert_eq!(client.engine().version, "0.4.0");
    assert!(session.replace_list(client.list("it").unwrap()));
    assert!(!session.apply_validation(&old_validation, PlanResult::Write));
    assert!(session.save_request().is_none());

    let fresh = session.validation_request().unwrap();
    assert_eq!(fresh.drafts()[0].text, draft);
    let plan = client.validate("it", fresh.drafts()).unwrap();
    assert!(matches!(plan, PlanResult::Invalid { .. }));
    assert!(session.apply_validation(&fresh, plan));
    assert_eq!(session.draft_text("hello"), draft);
    assert!(session.save_request().is_none());
}

#[test]
fn downloaded_project_records_in_its_language_copy_without_running_hooks() {
    let fixture = Fixture::new();
    let install_hook = |path: &Path| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\nexit 99\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    };
    install_hook(&fixture.root.join(".git/hooks/post-checkout"));
    install_hook(&fixture.root.join("hooks/post-checkout"));
    fixture.git(&["config", "core.hooksPath", "hooks"]);
    fixture.git(&["add", "hooks"]);
    fixture.git(&["commit", "-qm", "Add a project hook"]);
    let link = crate::downloads::Link::parse("github.com/team/app").unwrap();
    let root = link
        .download_local(&tools().git, &fixture.data, &fixture.root)
        .unwrap();
    assert!(!root.join(".git/hooks/post-checkout").exists());
    install_hook(&root.join(".git/hooks/post-checkout"));
    install_hook(&root.join(".git/hooks/pre-commit"));
    // Even a later checkout without per-command overrides uses the empty hooks path.
    fixture
        .git
        .run(&root, &["checkout", "--quiet", "main"])
        .unwrap();
    let fixture = Fixture { root, ..fixture };
    let start = fixture.git(&["rev-parse", "HEAD"]);
    let copy = checkouts::language_worktree(&fixture.git, &fixture.root, &fixture.data, "it", true)
        .unwrap()
        .unwrap();
    let mut client = fixture.client(&copy);
    let mut state = fixture.store();
    assert_eq!(missing_count(&client.list("it").unwrap()), 2);
    fixture.save(&mut state, &mut client, "it", "hello", "Ciao");
    // Drop in-memory state to exercise the same saved receipt the next app launch uses.
    let mut state = fixture.store();
    assert_eq!(state.get(&copy, "it").unwrap().waiting(), 1);
    let (branch, _) = fixture.record(&mut client, &mut state, "it", true).unwrap();
    assert!(branch.starts_with("refs/heads/lexmit/it-"));
    fixture.assert_only_locale(&copy, "it");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), start);
    assert_eq!(fixture.git(&["branch", "--show-current"]), "main");
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    let listed = client.list("it").unwrap();
    assert_eq!(missing_count(&listed), 1);
    assert_eq!(listed.entries[0].keys, ["bye"]);
    assert!(client.review_list("it").unwrap().entries.is_empty());

    let tools = tools();
    for check in ["check", "verify"] {
        let output = Command::new(&tools.sidecar)
            .env_clear()
            .env("PATH", canonical(&tools.git).unwrap().parent().unwrap())
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .current_dir(&copy)
            .args([client.engine().version.as_str(), check])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{check}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn review_edits_record_through_the_same_language_path() {
    let fixture = Fixture::new();
    let mut client = fixture.client(&fixture.root);
    let mut state = fixture.store();
    fixture.save(&mut state, &mut client, "it", "hello", "Ciao");
    fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();

    fs::write(
        fixture.root.join("i18n/en.json"),
        r#"{"hello":"Hello and welcome","bye":"Goodbye"}"#,
    )
    .unwrap();
    fixture.git(&["add", "--", "i18n/en.json"]);
    fixture.git(&["commit", "-qm", "Update English"]);
    let review = client.review_list("it").unwrap();
    assert_eq!(review.entries[0].key, "hello");
    let SaveResult::Saved { keys, .. } = client
        .review_save(
            "it",
            &review.snapshot,
            "hello",
            ReviewAction::Edit,
            Some("Ciao e benvenuti"),
        )
        .unwrap()
    else {
        panic!("expected the review edit to be saved");
    };
    state
        .saved(
            fixture.root.clone(),
            fixture.root.clone(),
            "it".into(),
            SavedFile::read(&fixture.git, &client, "it").unwrap(),
            &keys,
        )
        .unwrap();
    fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();
    fixture.assert_only_locale(&fixture.root, "it");
    assert!(client.review_list("it").unwrap().entries.is_empty());
}

#[test]
fn accepted_edits_on_zero_four_record_and_pass_staged_verification() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("package.json"),
        r#"{"dependencies":{"@shulha/lexmit":"0.4.0"}}"#,
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Use Lexmit 0.4.0"]);
    let mut client = fixture.client(&fixture.root);
    let mut state = fixture.store();
    fixture.save(&mut state, &mut client, "it", "hello", "Ciao");
    fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();

    let mut session = Session::new("it");
    assert!(session.replace_list(client.list("it").unwrap()));
    assert!(session.replace_accepted(client.accepted_list("it").unwrap()));
    assert!(session.set_filter(Filter::Accepted));
    assert!(session.select(session.visible_indices()[0]));
    assert_eq!(session.current_accepted().unwrap().key, "hello");
    assert!(session.set_text("hello", "Salve".into()));
    let validation = session.validation_request().unwrap();
    let Check::Accepted { key, text } = &validation.check else {
        panic!("expected an accepted check");
    };
    let plan = client.accepted_validate("it", key, text).unwrap();
    assert_eq!(plan, PlanResult::Write);
    assert!(session.apply_validation(&validation, plan));
    let save = session.save_request().unwrap();
    let result = client
        .accepted_save("it", &save.snapshot, "hello", "Salve")
        .unwrap();
    assert!(session.finish_save(&save, &result));
    let SaveResult::Saved { keys, .. } = result else {
        panic!("expected the accepted edit to be saved, got {result:?}");
    };
    state
        .saved(
            fixture.root.clone(),
            fixture.root.clone(),
            "it".into(),
            SavedFile::read(&fixture.git, &client, "it").unwrap(),
            &keys,
        )
        .unwrap();
    fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();
    fixture.assert_only_locale(&fixture.root, "it");
    let listed = client.accepted_list("it").unwrap();
    assert_eq!(listed.entries[0].target, "Salve");
    assert!(client.review_list("it").unwrap().entries.is_empty());
}

fn implicit_review(version: &str) -> Fixture {
    let fixture = Fixture::new();
    let package = match version {
        "0.3.0" | "0.4.0" => "@shulha/lexmit",
        _ => "@lexmit/lexmit",
    };
    for (path, contents) in [
        (
            "package.json",
            format!("{{\"dependencies\":{{\"{package}\":\"{version}\"}}}}\n"),
        ),
        ("i18n/it.json", "{\"hello\":\"Ciao\"}\n".into()),
        ("i18n/uk.json", "{\"hello\":\"Привіт\"}\n".into()),
    ] {
        fs::write(fixture.root.join(path), contents).unwrap();
    }
    fixture.git(&["commit", "-qam", "Accept greetings"]);
    fs::write(
        fixture.root.join("i18n/en.json"),
        "{\"hello\":\"Hello and welcome\",\"bye\":\"Goodbye\"}\n",
    )
    .unwrap();
    fixture.git(&["commit", "-qam", "Update greeting in English"]);
    fixture
}

impl Fixture {
    fn prepare(
        &self,
        client: &mut SidecarClient,
        receipts: &mut Contributions,
        managed: bool,
    ) -> Result<ReviewPrepared, Error> {
        let contribution = Contribution::new(
            self.root.clone(),
            client.project().root().to_owned(),
            "it".into(),
        );
        prepare_review(
            &self.git,
            client,
            contribution,
            managed,
            &self.data,
            &author(),
            receipts,
        )
    }
}

#[test]
fn prepares_implicit_review_in_the_active_language_checkout() {
    for managed in [false, true] {
        let fixture = implicit_review("0.4.0");
        let start = fixture.git(&["rev-parse", "HEAD"]);
        let workdir = if managed {
            checkouts::language_worktree(&fixture.git, &fixture.root, &fixture.data, "it", true)
                .unwrap()
                .unwrap()
        } else {
            fixture.root.clone()
        };
        let mut client = fixture.client(&workdir);
        let run = |args: &[&str]| fixture.git.line(&workdir, args).unwrap();
        let other = fs::read(workdir.join("i18n/uk.json")).unwrap();
        fs::write(workdir.join("staged.txt"), "unrelated staged change\n").unwrap();
        run(&["add", "staged.txt"]);
        let before = client.review_list("it").unwrap();
        assert_eq!(before.entries[0].key, "hello");
        assert!(!before.entries[0].keep.available);
        assert_eq!(
            before.entries[0].keep.remediation,
            Some(Remediation::SyncAndCommit)
        );
        let mut session = Session::new("it");
        session.replace_list(client.list("it").unwrap());
        assert!(session.set_filter(Filter::Missing));
        assert!(session.select(session.visible_indices()[0]));
        assert!(session.set_text("bye", "Arrivederci".into()));
        session.replace_reviews(before);
        assert!(session.set_filter(Filter::Review));
        assert!(session.select(session.visible_indices()[0]));
        let blocked = session.validation_request().unwrap();
        let plan = client
            .review_validate("it", "hello", ReviewAction::Keep, None)
            .unwrap();
        assert!(matches!(plan, PlanResult::Invalid { .. }));
        assert!(session.apply_validation(&blocked, plan));
        assert!(session.save_request().is_none());

        let mut receipts = fixture.store();
        let prepared = fixture
            .prepare(&mut client, &mut receipts, managed)
            .unwrap();
        assert_eq!(prepared.summary.unwrap().review_requests, 1);
        let (receipt, recorded) = prepared.recorded.unwrap();
        assert!(recorded.index_warning.is_none());
        assert_eq!(run(&["rev-parse", "HEAD^"]), start);
        assert_eq!(
            run(&["log", "-1", "--format=%an <%ae>"]),
            "Olena Rossi <olena@users.noreply.github.com>"
        );
        assert_eq!(
            run(&["log", "-1", "--format=%s"]),
            "Prepare Italian translations for review"
        );
        fixture.assert_only_locale(&workdir, "it");
        assert_eq!(run(&["diff", "--cached", "--name-only"]), "staged.txt");
        assert_eq!(fs::read(workdir.join("i18n/uk.json")).unwrap(), other);
        if managed {
            assert!(recorded.branch.starts_with("refs/heads/lexmit/it-"));
            assert_eq!(fixture.git(&["rev-parse", "HEAD"]), start);
        }
        receipts.recorded(&receipt, recorded).unwrap();
        assert_eq!(fixture.store().get(&workdir, "it").unwrap().waiting(), 0);
        assert!(
            fixture
                .prepare(&mut client, &mut receipts, managed)
                .unwrap()
                .recorded
                .is_none()
        );

        let after = client.review_list("it").unwrap();
        assert!(after.entries[0].keep.available);
        assert_eq!(after.entries[0].target, "Ciao");
        session.replace_list(client.list("it").unwrap());
        session.replace_reviews(after);
        assert_eq!(session.draft_text("bye"), "Arrivederci");
        assert_eq!(session.current_review().unwrap().key, "hello");
        let validation = session.validation_request().unwrap();
        let plan = client
            .review_validate("it", "hello", ReviewAction::Keep, None)
            .unwrap();
        assert_eq!(plan, PlanResult::Write);
        assert!(session.apply_validation(&validation, plan));
        let keep = session.save_request().unwrap();
        let SaveResult::Saved { keys, .. } = client
            .review_save("it", &keep.snapshot, "hello", ReviewAction::Keep, None)
            .unwrap()
        else {
            panic!("Keep was not saved");
        };
        receipts
            .saved(
                fixture.root.clone(),
                workdir.clone(),
                "it".into(),
                SavedFile::read(&fixture.git, &client, "it").unwrap(),
                &keys,
            )
            .unwrap();
        fixture
            .record(&mut client, &mut receipts, "it", managed)
            .unwrap();
        fixture.assert_only_locale(&workdir, "it");
        assert!(client.review_list("it").unwrap().entries.is_empty());
        let tools = tools();
        let output = Command::new(&tools.sidecar)
            .env_clear()
            .env("PATH", canonical(&tools.git).unwrap().parent().unwrap())
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("NoDefaultCurrentDirectoryInExePath", "1")
            .current_dir(&workdir)
            .args(["0.4.0", "verify"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read(workdir.join("i18n/uk.json")).unwrap(), other);
    }
}

#[test]
fn review_preparation_refuses_unrecorded_work_and_legacy_engines() {
    for version in ["0.3.0", "0.4.0", "0.5.0"] {
        let fixture = implicit_review(version);
        let start = fixture.git(&["rev-parse", "HEAD"]);
        let mut client = fixture.client(&fixture.root);
        let mut receipts = fixture.store();
        let target = fixture.root.join("i18n/it.json");
        let original = fs::read(&target).unwrap();
        let review = client.review_list("it").unwrap();
        assert_eq!(
            review.entries[0].keep.remediation,
            Some(Remediation::SyncAndCommit)
        );
        if version == "0.3.0" {
            assert!(!client.supports_scoped_sync());
            assert_eq!(
                fixture
                    .prepare(&mut client, &mut receipts, false)
                    .err()
                    .unwrap()
                    .code(),
                "sync-unsupported"
            );
            assert_eq!(fs::read(target).unwrap(), original);
        } else {
            fixture.save(&mut receipts, &mut client, "it", "bye", "Arrivederci");
            let saved = fs::read(&target).unwrap();
            assert_eq!(
                fixture
                    .prepare(&mut client, &mut receipts, false)
                    .err()
                    .unwrap()
                    .code(),
                "sync-unrecorded"
            );
            assert_eq!(fs::read(&target).unwrap(), saved);
            fixture.git(&["add", "i18n/it.json"]);
            fs::write(&target, original).unwrap();
            let mut empty_receipts =
                Contributions::load_from(Some(fixture.data.join("other.json")));
            assert_eq!(
                fixture
                    .prepare(&mut client, &mut empty_receipts, false)
                    .err()
                    .unwrap()
                    .code(),
                "sync-dirty"
            );
        }
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), start);
    }
}

#[test]
fn prepared_review_can_be_recorded_after_a_ref_update_fails() {
    let fixture = implicit_review("0.4.0");
    let start = fixture.git(&["rev-parse", "HEAD"]);
    let mut client = fixture.client(&fixture.root);
    let lock = fixture.root.join(".git/refs/heads/main.lock");
    fs::write(&lock, "").unwrap();
    let mut receipts = fixture.store();
    assert!(fixture.prepare(&mut client, &mut receipts, false).is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), start);
    let mut receipts = fixture.store();
    assert!(receipts.get(&fixture.root, "it").unwrap().prepared_review());
    assert!(!client.review_list("it").unwrap().entries[0].keep.available);
    fs::remove_file(lock).unwrap();
    fixture
        .record(&mut client, &mut receipts, "it", false)
        .unwrap();
    fixture.assert_only_locale(&fixture.root, "it");
    assert!(client.review_list("it").unwrap().entries[0].keep.available);
    assert_eq!(
        fixture.store().get(&fixture.root, "it").unwrap().waiting(),
        0
    );
}

#[test]
fn an_unmerged_locale_is_refused_even_without_a_merge_in_progress() {
    let fixture = Fixture::new();
    let mut client = fixture.client(&fixture.root);
    let mut state = fixture.store();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "-qc", "theirs"]);
    fixture.save(&mut state, &mut client, "it", "hello", "Salve");
    let (_, theirs) = fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();
    fixture.git(&["switch", "-q", "main"]);
    fixture.save(&mut state, &mut client, "it", "hello", "Ciao");
    let (_, ours) = fixture
        .record(&mut client, &mut state, "it", false)
        .unwrap();
    fixture.save(&mut state, &mut client, "it", "bye", "Arrivederci");

    fixture.git(&["read-tree", "-i", "-m", &base, &ours, &theirs]);
    let unmerged = fixture.git(&["ls-files", "--unmerged", "--", "i18n/it.json"]);
    assert!(!unmerged.is_empty());
    assert_eq!(
        fixture
            .record(&mut client, &mut state, "it", false)
            .unwrap_err()
            .code(),
        "record-conflict"
    );
    assert_eq!(
        fixture.git(&["ls-files", "--unmerged", "--", "i18n/it.json"]),
        unmerged
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), ours);
}

#[test]
fn lexmit_rejects_an_invalid_candidate_without_writing_history() {
    let fixture = Fixture::new();
    let mut client = fixture.client(&fixture.root);
    let mut state = fixture.store();
    let path = fixture.root.join("i18n/it.json");
    fs::write(&path, "invalid JSON\n").unwrap();
    let file = SavedFile::read(&fixture.git, &client, "it").unwrap();
    state
        .saved(
            fixture.root.clone(),
            fixture.root.clone(),
            "it".into(),
            file,
            &["hello".into()],
        )
        .unwrap();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        fixture
            .record(&mut client, &mut state, "it", false)
            .unwrap_err()
            .code(),
        "lexmit-check-failed"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["diff", "--cached", "--name-only"]), "");
    assert_eq!(fs::read_to_string(path).unwrap(), "invalid JSON\n");
    assert_eq!(state.get(&fixture.root, "it").unwrap().waiting(), 1);
}

#[test]
fn malformed_state_is_moved_aside_and_newer_state_is_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("contributions.json");
    fs::write(&path, "{incomplete").unwrap();
    let mut store = Contributions::load_from(Some(path.clone()));
    assert!(store.author().is_none());
    assert_eq!(
        fs::read_to_string(path.with_extension("json.unreadable")).unwrap(),
        "{incomplete"
    );
    store.set_author(author()).unwrap();
    assert_eq!(
        Contributions::load_from(Some(path.clone())).author(),
        Some(&author())
    );

    let newer = r#"{"version":2,"newSchema":true}"#;
    fs::write(&path, newer).unwrap();
    let mut store = Contributions::load_from(Some(path.clone()));
    assert!(store.author().is_none());
    assert!(store.set_author(author()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let mut store = Contributions::load_from(Some(path.clone()));
    assert!(store.author().is_none());
    assert!(store.set_author(author()).is_err());
    assert!(path.is_dir());
}

#[test]
fn git_identity_reads_only_the_users_own_files_with_includes() {
    let temp = tempfile::tempdir().unwrap();
    let home = canonical(temp.path()).unwrap();
    let git = Git::new(&tools().git).unwrap();
    assert_eq!(git_identity(&git, &home, None), (None, None));

    fs::create_dir_all(home.join(".config/git")).unwrap();
    fs::write(
        home.join(".config/git/config"),
        "[user]\n\tname = From XDG\n\temail = xdg@example.invalid\n",
    )
    .unwrap();
    assert_eq!(
        git_identity(&git, &home, None),
        (Some("From XDG".into()), Some("xdg@example.invalid".into()))
    );

    // ~/.gitconfig is read after the XDG file, and `~` in an include means this home.
    fs::write(
        home.join("identity"),
        "[user]\n\temail = included@example.invalid\n",
    )
    .unwrap();
    fs::write(
        home.join(".gitconfig"),
        "[user]\n\tname = Home Name\n[include]\n\tpath = ~/identity\n",
    )
    .unwrap();
    assert_eq!(
        git_identity(&git, &home, None),
        (
            Some("Home Name".into()),
            Some("included@example.invalid".into())
        )
    );

    // A project's own settings are not the user's identity.
    let project = home.join("project");
    fs::create_dir_all(&project).unwrap();
    Command::new(tools().git.clone())
        .current_dir(&project)
        .args(["init", "--quiet"])
        .status()
        .unwrap();
    Command::new(tools().git.clone())
        .current_dir(&project)
        .args(["config", "user.name", "Someone Else"])
        .status()
        .unwrap();
    assert_eq!(git_identity(&git, &home, None).0, Some("Home Name".into()));
}
