use super::*;
use std::{fs, process::Command};
use tempfile::TempDir;

struct Repo {
    dir: TempDir,
    git: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(if cfg!(windows) { "git.exe" } else { "git" }))
            .find(|path| path.is_absolute() && path.is_file())
            .expect("Git installed")
            .canonicalize()
            .unwrap();
        let repo = Self { dir, git };
        repo.run(&["init", "--quiet", "--initial-branch=main"]);
        fs::create_dir(repo.dir.path().join("locales")).unwrap();
        repo.write(
            "lexmit.config.json",
            r#"{"localeDir":"locales","contributorsFile":"contributors.json"}"#,
        );
        repo.write(
            "locales/en.json",
            r#"{"title":"Mods for {game}","count":"{count} mods","countSingle":"One mod"}"#,
        );
        repo.write("locales/de.json", "{}");
        fs::create_dir_all(repo.dir.path().join("apps/desktop")).unwrap();
        repo.write(
            "apps/desktop/package.json",
            r#"{"devDependencies":{"@shulha/lexmit":"0.3.0"}}"#,
        );
        repo
    }

    fn run(&self, args: &[&str]) {
        let output = Command::new(&self.git)
            .current_dir(self.dir.path())
            .args([
                "-c",
                "user.name=Lexmit Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write(&self, relative: &str, text: &str) {
        fs::write(self.dir.path().join(relative), text).unwrap();
    }
    fn commit(&self) {
        self.run(&["add", "-A"]);
        self.run(&["commit", "-qm", "fixture"]);
    }
    /// Pins `version` under the name it was published as.
    fn pin(&self, version: &str) {
        let package = match version {
            "0.3.0" | "0.4.0" => "@shulha/lexmit",
            _ => "@lexmit/lexmit",
        };
        self.pin_as(package, version);
    }
    fn pin_as(&self, package: &str, version: &str) {
        self.write(
            "apps/desktop/package.json",
            &json!({"devDependencies":{package:version}}).to_string(),
        );
    }
    fn open(&self) -> Result<Project, Error> {
        Project::open(self.dir.path(), &self.git)
    }
    fn sidecar(&self) -> PathBuf {
        let name = if cfg!(windows) {
            "lexmit-sidecar.exe"
        } else {
            "lexmit-sidecar"
        };
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../sidecar/bin")
            .join(name)
    }
}

#[cfg(unix)]
mod path_guard {
    use super::*;
    use std::os::unix::fs::symlink;

    fn replace_with_link(repo: &Repo, relative: &str) -> PathBuf {
        let path = repo.dir.path().join(relative);
        let target = path.with_extension("fixture");
        fs::rename(&path, &target).unwrap();
        symlink(&target, &path).unwrap();
        target
    }

    fn assert_refused(error: Error, path: &str) {
        assert_eq!(error.code(), "project-unsafe-path", "{error}");
        assert!(error.message.contains(path));
        assert_eq!(error.details.unwrap()["path"], path);
    }

    #[test]
    fn every_engine_requires_a_regular_config_at_open_and_on_later_commands() {
        for version in ["0.3.0", "0.4.0", "0.5.0"] {
            let repo = Repo::new();
            repo.pin(version);
            repo.commit();
            let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
            let root = repo.dir.path();
            let config = "lexmit.config.json";
            replace_with_link(&repo, config);
            let discovered = Project::discover(root, &repo.git).unwrap();
            assert_refused(discovered.locales().unwrap_err(), config);
            assert_refused(repo.open().unwrap_err(), config);
            assert_refused(client.list("de").unwrap_err(), config);
            assert_refused(
                client
                    .verify_staged(&root.join(".git/index"), root)
                    .unwrap_err(),
                config,
            );
        }
    }

    #[test]
    fn a_link_in_an_intermediate_locale_directory_component_is_refused() {
        for version in ["0.3.0", "0.4.0", "0.5.0"] {
            let repo = Repo::new();
            let root = repo.dir.path();
            fs::create_dir(root.join("nested")).unwrap();
            fs::rename(root.join("locales"), root.join("nested/locales")).unwrap();
            repo.write(
                "lexmit.config.json",
                r#"{"localeDir":"nested/locales","contributorsFile":"contributors.json"}"#,
            );
            repo.pin(version);
            repo.commit();
            let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
            replace_with_link(&repo, "nested");
            let list = client.list("de").unwrap_err();
            let staged = client
                .verify_staged(&root.join(".git/index"), root)
                .unwrap_err();
            if version == "0.3.0" {
                assert_refused(client.project().locales().unwrap_err(), "nested");
                assert_refused(list, "nested");
                assert_refused(staged, "nested");
            } else {
                assert_eq!(list.code(), "error");
                assert!(list.message.contains("symbolic link"), "{list}");
                assert_eq!(staged.code(), "lexmit-check-failed");
                assert!(staged.message.contains("symbolic link"), "{staged}");
            }
        }
    }

    #[test]
    fn every_engine_refuses_a_linked_english_source() {
        for version in ["0.3.0", "0.4.0", "0.5.0"] {
            let repo = Repo::new();
            repo.pin(version);
            repo.commit();
            let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
            replace_with_link(&repo, "locales/en.json");
            let list = client.list("de").unwrap_err();
            let review = client.review_list("de").unwrap_err();
            if version == "0.3.0" {
                assert_refused(list, "locales/en.json");
                assert_refused(review, "locales/en.json");
            } else {
                assert_eq!(list.code(), "inspection-failed");
                assert_eq!(review.code(), "error");
                assert!(list.message.contains("en.json"), "{list}");
                assert!(review.message.contains("en.json"), "{review}");
            }
        }
    }

    #[test]
    fn legacy_translate_checks_other_locales_but_legacy_review_is_scoped() {
        for version in ["0.3.0", "0.4.0", "0.5.0"] {
            let repo = Repo::new();
            repo.write("locales/fr.json", "{}");
            repo.pin(version);
            repo.commit();
            let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
            replace_with_link(&repo, "locales/fr.json");
            assert!(client.review_list("de").unwrap().entries.is_empty());
            if version == "0.3.0" {
                assert_refused(client.list("de").unwrap_err(), "locales/fr.json");
                assert_refused(client.review_list("fr").unwrap_err(), "locales/fr.json");
                let root = repo.dir.path();
                // Staged verification takes locale data from the index.
                client
                    .verify_staged(&root.join(".git/index"), root)
                    .unwrap();
            } else {
                assert!(!client.list("de").unwrap().entries.is_empty());
                assert_eq!(client.list("fr").unwrap_err().code(), "locale-invalid");
            }
        }
    }

    #[test]
    fn a_target_link_introduced_after_listing_prevents_validation_and_save() {
        for version in ["0.3.0", "0.4.0", "0.5.0"] {
            let repo = Repo::new();
            repo.pin(version);
            repo.commit();
            let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
            let before = client.list("de").unwrap();
            let target = replace_with_link(&repo, "locales/de.json");
            let drafts = [Draft {
                key: "title".into(),
                text: "Mods für {game}".into(),
            }];
            let validation = client.validate("de", &drafts).unwrap_err();
            let save = client.save("de", &before.snapshot, &drafts).unwrap_err();
            if version == "0.3.0" {
                assert_refused(validation, "locales/de.json");
                assert_refused(save, "locales/de.json");
            } else {
                assert_eq!(validation.code(), "locale-invalid");
                assert_eq!(save.code(), "snapshot-stale");
            }
            assert_eq!(fs::read_to_string(&target).unwrap(), "{}");
            let path = repo.dir.path().join("locales/de.json");
            assert!(path.is_symlink());
            fs::remove_file(&path).unwrap();
            fs::rename(target, path).unwrap();
            assert_eq!(client.list("de").unwrap(), before);
        }
    }
}

#[test]
fn checks_tracked_manifests_at_one_head_and_rechecks_after_commit() {
    let repo = Repo::new();
    repo.commit();
    repo.write(
        "package.json",
        r#"{"dependencies":{"@shulha/lexmit":"latest"}}"#,
    );
    let project = repo.open().unwrap();
    assert_eq!(project.locales().unwrap(), vec!["de"]);
    repo.write(
        "apps/desktop/package.json",
        r#"{"devDependencies":{"@shulha/lexmit":"^0.3.0"}}"#,
    );
    repo.commit();
    let error = project.locales().unwrap_err();
    assert_eq!(error.code(), "conflicting-project-version");
    assert!(error.message.contains("apps/desktop/package.json"));
    assert!(error.message.contains("package.json (dependencies)"));
}

#[test]
fn rejects_missing_declaration() {
    let repo = Repo::new();
    repo.write("apps/desktop/package.json", "{}");
    repo.commit();
    let error = repo.open().unwrap_err();
    assert_eq!(error.code(), "missing-project-version");
    assert!(
        error
            .message
            .contains("No tracked package.json declares @lexmit/lexmit or @shulha/lexmit.")
    );
}

#[test]
fn resolves_both_exact_engines_and_distinguishes_other_pins() {
    let repo = Repo::new();
    repo.commit();
    let project = repo.open().unwrap();
    let engine = project.engine().unwrap();
    assert_eq!(engine.version, "0.3.0");
    assert!(engine.legacy_path_check);
    assert!(!engine.info);

    repo.pin("0.4.0");
    repo.commit();
    let engine = project.engine().unwrap();
    assert_eq!(engine.version, "0.4.0");
    assert!(!engine.legacy_path_check);
    assert!(engine.info);

    repo.pin("0.5.0");
    repo.commit();
    let engine = project.engine().unwrap();
    assert_eq!(engine.version, "0.5.0");
    assert_eq!(engine.package, "@lexmit/lexmit");
    assert!(engine.info && engine.scoped_sync);

    for (pin, code) in [
        ("0.6.0", "newer-project-version"),
        ("10.0.0", "newer-project-version"),
        ("0.2.0", "unsupported-project-version"),
        ("^0.4.0", "unsupported-project-version"),
        ("0.4.0-rc.1", "unsupported-project-version"),
        ("0.04.0", "unsupported-project-version"),
    ] {
        repo.pin(pin);
        repo.commit();
        let error = project.engine().unwrap_err();
        assert_eq!(error.code(), code, "{pin}");
        assert!(error.message.contains(pin));
        assert!(error.message.contains("0.3.0, 0.4.0, 0.5.0"));
    }
}

#[test]
fn a_pin_must_use_the_name_its_version_was_published_under() {
    let repo = Repo::new();
    for (package, version, published) in [
        ("@shulha/lexmit", "0.5.0", "@lexmit/lexmit"),
        ("@lexmit/lexmit", "0.4.0", "@shulha/lexmit"),
    ] {
        repo.pin_as(package, version);
        repo.commit();
        let error = repo.open().unwrap_err();
        assert_eq!(error.code(), "unsupported-project-version", "{package}");
        assert!(error.message.contains(&format!("published as {published}")));
    }

    // A project halfway through the rename lists both names: Lexmit itself asks to
    // remove the old one, so the app does not guess which pin counts.
    repo.write(
        "package.json",
        r#"{"devDependencies":{"@lexmit/lexmit":"0.5.0"}}"#,
    );
    repo.pin_as("@shulha/lexmit", "0.5.0");
    repo.commit();
    let error = repo.open().unwrap_err();
    assert_eq!(error.code(), "conflicting-project-version");
    assert!(error.message.contains("@shulha/lexmit"));
    assert!(error.message.contains("@lexmit/lexmit"));
}

#[test]
fn a_changed_pin_closes_the_child_and_reopening_uses_the_new_engine() {
    let repo = Repo::new();
    repo.commit();
    let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
    let drafts = [Draft {
        key: "title".into(),
        text: "Mods für {{game}}".into(),
    }];
    let before = client.list("de").unwrap();
    assert_eq!(client.validate("de", &drafts).unwrap(), PlanResult::Write);

    repo.pin("0.4.0");
    repo.commit();
    let error = client.save("de", &before.snapshot, &drafts).unwrap_err();
    assert_eq!(error.code(), "project-version-changed");
    assert!(client.connection.is_none());
    assert_eq!(
        fs::read_to_string(repo.dir.path().join("locales/de.json")).unwrap(),
        "{}"
    );

    let mut reopened = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
    assert_eq!(reopened.engine().version, "0.4.0");
    assert!(matches!(
        reopened.validate("de", &drafts).unwrap(),
        PlanResult::Invalid { .. }
    ));

    let index = repo.dir.path().join(".git/test-index");
    let no_hooks = repo.dir.path().join("no-hooks");
    fs::create_dir(&no_hooks).unwrap();
    let git = Git::new(&repo.git).unwrap();
    let at = repo.dir.path();
    let index_env = [("GIT_INDEX_FILE", index.as_os_str())];
    git.run_with_env(at, &["read-tree", "HEAD"], &index_env)
        .unwrap();
    repo.write("locales/de.json", r#"{"title":"Mods für {{game}}"}"#);
    git.run_with_env(at, &["add", "--", "locales/de.json"], &index_env)
        .unwrap();
    let error = reopened.verify_staged(&index, &no_hooks).unwrap_err();
    assert_eq!(error.code(), "lexmit-check-failed");
    repo.write("locales/de.json", r#"{"title":"Mods für {game}"}"#);
    git.run_with_env(at, &["add", "--", "locales/de.json"], &index_env)
        .unwrap();
    reopened.verify_staged(&index, &no_hooks).unwrap();

    repo.pin("0.6.0");
    repo.commit();
    let error = reopened.verify_staged(&index, &no_hooks).unwrap_err();
    assert_eq!(error.code(), "newer-project-version");
    assert!(reopened.connection.is_none());
}

#[cfg(unix)]
#[test]
fn handshake_refuses_a_sidecar_reporting_a_different_release() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    repo.pin("0.4.0");
    repo.commit();
    let fake = repo.dir.path().join("wrong-sidecar");
    fs::write(
        &fake,
        "#!/bin/sh\nread request\nprintf '%s\\n' '{\"v\":1,\"id\":\"info\",\"result\":{\"version\":\"0.3.0\"}}'\n",
    ).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let error = SidecarClient::new(repo.open().unwrap(), &fake)
        .err()
        .unwrap();
    assert_eq!(error.code(), "sidecar-version-mismatch");
    assert!(error.message.contains("0.3.0"));
    assert!(error.message.contains("0.4.0"));
}

#[test]
fn shipped_sidecar_lists_validates_saves_and_recovers() {
    let repo = Repo::new();
    repo.commit();
    let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar())
        .expect("build sidecar with sh sidecar/build.sh");
    let listed = client.list("de").unwrap();
    assert_eq!(listed.entries.len(), 2);
    assert_eq!(listed.entries[0].keys, ["title"]);
    assert_eq!(listed.entries[1].kind, EntryKind::Pair);
    assert_eq!(listed.entries[1].keys, ["countSingle", "count"]);
    let draft = |key: &str, text: &str| Draft {
        key: key.into(),
        text: text.into(),
    };
    assert_eq!(
        client.validate("de", &[draft("title", "Mods")]).unwrap(),
        PlanResult::Invalid {
            problems: vec![KeyProblem {
                key: "title".into(),
                problem: DraftProblem::MissingPlaceholder {
                    names: vec!["game".into()],
                    tokens: vec![],
                }
            }],
        }
    );
    assert_eq!(
        client
            .validate("de", &[draft("countSingle", "Ein Mod")])
            .unwrap(),
        PlanResult::PairIncomplete {
            missing: "count".into()
        }
    );
    let drafts = [
        draft("countSingle", "Ein Mod"),
        draft("count", "{count} Mods"),
    ];
    repo.write("locales/de.json", r#"{"title":"Mods für {game}"}"#);
    assert_eq!(
        client
            .save("de", &listed.snapshot, &drafts)
            .unwrap_err()
            .code(),
        "snapshot-stale"
    );
    let refreshed = client.list("de").unwrap();
    assert_eq!(client.validate("de", &drafts).unwrap(), PlanResult::Write);

    client.connection.as_mut().unwrap().child.kill().unwrap();
    client.connection.as_mut().unwrap().child.wait().unwrap();
    assert_eq!(client.list("de").unwrap_err().code(), "sidecar-offline");
    client.restart().unwrap();
    let reloaded = client.list("de").unwrap();
    assert_eq!(refreshed, reloaded);
    assert_eq!(client.validate("de", &drafts).unwrap(), PlanResult::Write);
    let SaveResult::Saved { snapshot, .. } =
        client.save("de", &reloaded.snapshot, &drafts).unwrap()
    else {
        panic!("expected a saved result")
    };
    assert_ne!(snapshot, reloaded.snapshot);
    let values: Value =
        serde_json::from_slice(&fs::read(repo.dir.path().join("locales/de.json")).unwrap())
            .unwrap();
    assert_eq!(
        values,
        json!({"title":"Mods für {game}","count":"{count} Mods","countSingle":"Ein Mod"})
    );
    assert!(client.list("de").unwrap().entries.is_empty());
}

#[test]
fn sidecar_can_serve_an_unborn_checkout_but_project_admission_requires_a_pin_at_head() {
    let repo = Repo::new();
    assert!(repo.open().is_err());
    // Exercise the raw wire client separately from the desktop's committed-pin admission rule.
    let project = Project::unborn_test_fixture(repo.dir.path(), &repo.git);
    let mut child = project
        .command(&repo.sidecar())
        .args(["0.3.0", "serve", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut conn = Connection {
        input: child.stdin.take().unwrap(),
        lines: read_lines(child.stdout.take().unwrap()),
        child,
        wire_version: 1,
    };
    let list: TranslateList = conn
        .exchange(
            "1",
            json!({"v":1,"id":"1","method":"translate.list","params":{"locale":"de"}}),
        )
        .unwrap();
    assert_eq!(list.entries.len(), 2);
}

#[test]
fn child_environment_only_contains_the_declared_entries() {
    let repo = Repo::new();
    repo.commit();
    let project = repo.open().unwrap();
    let cmd = project.command(&repo.sidecar());
    let env: std::collections::BTreeMap<_, _> = cmd
        .get_envs()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect();
    assert_eq!(
        env[std::ffi::OsStr::new("PATH")],
        repo.git.parent().unwrap()
    );
    // Command::get_envs lists overrides. Also inspect a real child so removing
    // env_clear() would fail even if those explicit overrides stayed identical.
    #[cfg(target_os = "linux")]
    {
        let child = project
            .command(Path::new("/usr/bin/env"))
            .arg("-0")
            .output()
            .unwrap();
        assert!(child.status.success());
        let actual = child
            .stdout
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty());
        let keys: std::collections::BTreeSet<_> = actual
            .map(|entry| {
                use std::os::unix::ffi::OsStrExt;
                std::ffi::OsStr::from_bytes(entry.split(|byte| *byte == b'=').next().unwrap())
            })
            .collect();
        assert!(
            keys.len() == env.len() && env.keys().all(|name| keys.contains(*name)),
            "child inherited unexpected environment entries"
        );
    }
    for name in [
        "BUN_OPTIONS",
        "BUN_BE_BUN",
        "NODE_OPTIONS",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
    ] {
        assert!(!env.contains_key(std::ffi::OsStr::new(name)));
    }
}

#[test]
fn shipped_sidecar_reviews_a_translation_whose_english_changed() {
    let repo = Repo::new();
    repo.write(
        "locales/de.json",
        r#"{"title":"Mods für {game}","count":"{count} Mods","countSingle":"Ein Mod"}"#,
    );
    repo.commit();
    repo.write(
        "locales/en.json",
        r#"{"title":"Mods for {game} today","count":"{n} mods","countSingle":"One mod"}"#,
    );
    repo.commit();
    // The status bot commits review markers after the English change. Keep then has a
    // diff that records acceptance.
    repo.write(
        "locales/de.json",
        r#"{"title":"? Mods für {game}","count":"? {count} Mods","countSingle":"Ein Mod"}"#,
    );
    repo.commit();
    let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar())
        .expect("build sidecar with sh sidecar/build.sh");

    let listed = client.review_list("de").unwrap();
    let keys: Vec<_> = listed.entries.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(keys, ["title", "count"]);
    let title = &listed.entries[0];
    assert_eq!(
        title.last_accepted_source.as_deref(),
        Some("Mods for {game}")
    );
    assert_eq!(title.source, "Mods for {game} today");
    assert_eq!(title.target, "Mods für {game}");
    assert!(title.keep.available);
    let count = &listed.entries[1];
    assert!(!count.keep.available);
    assert_eq!(count.placeholders.missing, ["n"]);

    assert_eq!(
        client
            .review_validate("de", "title", ReviewAction::Keep, None)
            .unwrap(),
        PlanResult::Write
    );
    assert_eq!(
        client
            .review_validate("de", "count", ReviewAction::Keep, None)
            .unwrap(),
        PlanResult::Invalid {
            problems: vec![KeyProblem {
                key: "count".into(),
                problem: DraftProblem::PlaceholderMismatch,
            }],
        }
    );
    assert_eq!(
        client
            .review_validate("de", "count", ReviewAction::Edit, Some("Mods"))
            .unwrap(),
        PlanResult::Invalid {
            problems: vec![KeyProblem {
                key: "count".into(),
                problem: DraftProblem::MissingPlaceholder {
                    names: vec!["n".into()],
                    tokens: vec![],
                },
            }],
        }
    );
    assert_eq!(
        client
            .review_validate("de", "count", ReviewAction::Edit, Some("  "))
            .unwrap(),
        PlanResult::Skip
    );

    let SaveResult::Saved { snapshot, keys } = client
        .review_save(
            "de",
            &listed.snapshot,
            "count",
            ReviewAction::Edit,
            Some("{n} Mods"),
        )
        .unwrap()
    else {
        panic!("expected a saved review edit")
    };
    assert_eq!(keys, ["count"]);
    assert_eq!(
        client
            .review_save("de", &listed.snapshot, "title", ReviewAction::Keep, None)
            .unwrap_err()
            .code(),
        "snapshot-stale"
    );
    assert!(matches!(
        client
            .review_save("de", &snapshot, "title", ReviewAction::Keep, None)
            .unwrap(),
        SaveResult::Saved { .. }
    ));
    let values: Value =
        serde_json::from_slice(&fs::read(repo.dir.path().join("locales/de.json")).unwrap())
            .unwrap();
    assert_eq!(
        values,
        json!({"title":"Mods für {game}","count":"{n} Mods","countSingle":"Ein Mod"})
    );
    repo.commit();
    assert!(client.review_list("de").unwrap().entries.is_empty());
}

#[cfg(unix)]
#[test]
fn a_sidecar_that_never_answers_times_out_and_is_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    repo.commit();
    let silent = repo.dir.path().join("silent-sidecar");
    fs::write(&silent, "#!/bin/sh\nwhile read line; do :; done\n").unwrap();
    fs::set_permissions(&silent, fs::Permissions::from_mode(0o755)).unwrap();
    let mut client = SidecarClient::new(repo.open().unwrap(), &silent).unwrap();

    let started = std::time::Instant::now();
    let error = client.list("de").unwrap_err();
    assert!(error.is_transport(), "{error:?}");
    assert!(started.elapsed() < REPLY_TIMEOUT * 3);
    // The silent process was discarded, so the next request starts a fresh one.
    assert!(client.connection.is_none());
}

#[test]
fn identity_prefers_the_origin_remote_and_falls_back_to_the_root_commit() {
    let repo = Repo::new();
    repo.commit();
    let project = repo.open().unwrap();
    let root = Command::new(&repo.git)
        .current_dir(repo.dir.path())
        .args(["rev-list", "--max-parents=0", "HEAD"])
        .output()
        .unwrap();
    let root = String::from_utf8(root.stdout).unwrap().trim().to_owned();
    assert_eq!(project.identity().unwrap(), Identity::RootCommit(root));
    repo.run(&[
        "remote",
        "add",
        "origin",
        "https://translator:secret@github.com/owner/app.git",
    ]);
    let identity = project.identity().unwrap();
    assert_eq!(identity, Identity::Remote("github.com/owner/app".into()));
    assert_eq!(identity.name(), Some("app"));
}

#[test]
fn an_engine_without_info_offers_only_the_translate_and_review_methods() {
    let repo = Repo::new();
    repo.commit();
    let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
    assert!(client.supports("translate.save"));
    assert!(client.supports("review.save"));
    assert!(!client.supports("accepted.list"));
    assert!(!client.supports_scoped_sync());
    let error = client.accepted_list("de").unwrap_err();
    assert_eq!(error.code(), "unsupported-method");
    // The refusal happens before a request, so the sidecar is still usable.
    assert!(client.list("de").is_ok());
}

#[test]
fn zero_four_lists_and_edits_accepted_entries_with_pairs_and_tokens() {
    let repo = Repo::new();
    repo.pin("0.4.0");
    repo.write(
        "locales/de.json",
        r#"{"title":"Mods für {game}","count":"{count} Mods","countSingle":"Ein Mod"}"#,
    );
    repo.commit();
    let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
    for method in ["accepted.list", "accepted.validate", "accepted.save"] {
        assert!(client.supports(method), "{method}");
    }
    assert!(client.supports_scoped_sync());

    let listed = client.accepted_list("de").unwrap();
    let entry = |key: &str| {
        listed
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .unwrap()
            .clone()
    };
    assert_eq!(listed.entries.len(), 3);
    assert_eq!(entry("title").placeholder_tokens, ["{game}"]);
    assert!(entry("title").pairs.is_empty());
    let pair = Pair {
        single: "countSingle".into(),
        plural: "count".into(),
    };
    assert_eq!(entry("count").pairs, std::slice::from_ref(&pair));
    assert_eq!(entry("countSingle").pairs, std::slice::from_ref(&pair));

    // Lexmit names the exact tokens, so `{{game}}` is not taken for `{game}`.
    assert_eq!(
        client
            .accepted_validate("de", "title", "Mods für {{game}}")
            .unwrap(),
        PlanResult::Invalid {
            problems: vec![
                KeyProblem {
                    key: "title".into(),
                    problem: DraftProblem::MissingPlaceholder {
                        names: vec!["game".into()],
                        tokens: vec!["{game}".into()],
                    },
                },
                KeyProblem {
                    key: "title".into(),
                    problem: DraftProblem::UnexpectedPlaceholder {
                        names: vec!["game".into()],
                        tokens: vec!["{{game}}".into()],
                    },
                },
            ],
        }
    );
    assert_eq!(
        client
            .accepted_validate("de", "title", "Mods für {game}")
            .unwrap(),
        PlanResult::Skip
    );
    assert_eq!(
        client
            .accepted_validate("de", "title", "Mods für das Spiel {game}")
            .unwrap(),
        PlanResult::Write
    );
    let SaveResult::Saved { keys, snapshot } = client
        .accepted_save("de", &listed.snapshot, "title", "Mods für das Spiel {game}")
        .unwrap()
    else {
        panic!("expected a saved edit");
    };
    assert_eq!(keys, ["title"]);
    assert_ne!(snapshot, listed.snapshot);
    let stored = fs::read_to_string(repo.dir.path().join("locales/de.json")).unwrap();
    assert!(stored.contains("Mods für das Spiel {game}"));
    assert_eq!(
        client
            .accepted_save("de", &listed.snapshot, "title", "Spiel {game}")
            .unwrap_err()
            .code(),
        "snapshot-stale"
    );
}

#[test]
fn zero_four_sends_tokens_and_pairs_in_translate_and_review_lists() {
    let repo = Repo::new();
    repo.pin("0.4.0");
    repo.write(
        "locales/de.json",
        r#"{"count":"{count} Mods","countSingle":"Ein Mod"}"#,
    );
    repo.commit();
    let mut client = SidecarClient::new(repo.open().unwrap(), &repo.sidecar()).unwrap();
    let missing = client.list("de").unwrap();
    assert_eq!(missing.entries[0].keys, ["title"]);
    assert_eq!(missing.entries[0].placeholder_tokens["title"], ["{game}"]);

    repo.write(
        "locales/en.json",
        r#"{"title":"Mods for {game}","count":"{count} mods installed","countSingle":"One mod"}"#,
    );
    repo.commit();
    let review = client.review_list("de").unwrap();
    let count = review.entries.iter().find(|e| e.key == "count").unwrap();
    assert_eq!(count.placeholder_tokens, ["{count}"]);
    assert_eq!(
        count.pairs,
        [Pair {
            single: "countSingle".into(),
            plural: "count".into(),
        }]
    );
    assert!(count.placeholders.compatible);
    assert!(count.placeholders.missing_tokens.is_empty());
}
