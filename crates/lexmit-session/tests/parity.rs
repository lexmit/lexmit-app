//! Step 2's done criterion: saving the same Italian entries in the app and in
//! `lexmit translate it` writes byte-identical `it.json` files.
//!
//! The test needs a full-history Modrex checkout (github.com/modrexio/modrex), Node, and
//! the npm Lexmit package of the version that checkout pins as the reference, so it is
//! ignored by default:
//!
//! ```sh
//! npm install --prefix /tmp/lexmit-cli @lexmit/lexmit@0.5.0
//! LEXMIT_PARITY_REPO=/absolute/path/to/modrex \
//! LEXMIT_PARITY_CLI=/tmp/lexmit-cli/node_modules/@lexmit/lexmit/dist/cli.mjs \
//! cargo test -p lexmit-session --test parity -- --ignored --nocapture
//! ```
//!
//! It clones the repository twice at the same commit. One clone is saved through the app's
//! own session and sidecar client, the same calls the window makes; the other through the
//! reference CLI, one answer per prompt and every other entry skipped.
//!
//! To check a save made by hand in the window instead, set `LEXMIT_PARITY_APP_CHECKOUT` to
//! a clone where the app saved exactly these entries with exactly this text. The test then
//! clones only the reference, at that checkout's commit, and compares against it.

use std::{
    collections::HashMap,
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

use lexmit_protocol::{PlanResult, Project, SaveResult, SidecarClient};
use lexmit_session::Session;

const LOCALE: &str = "it";
const SINGLE: (&str, &str) = ("common.checkAgain", "Controlla di nuovo");
const PAIR: [(&str, &str); 2] = [
    (
        "installed.profiles.share.leftOutSingle",
        "{count} mod installata a mano è esclusa, perché non ha una pagina da cui scaricarla.",
    ),
    (
        "installed.profiles.share.leftOut",
        "{count} mod installate a mano sono escluse, perché non hanno una pagina da cui scaricarle.",
    ),
];
const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);

fn answers() -> HashMap<&'static str, &'static str> {
    [SINGLE].into_iter().chain(PAIR).collect()
}

fn required(name: &str) -> PathBuf {
    let value = env::var_os(name).unwrap_or_else(|| panic!("Set {name}; see the file header"));
    let path = PathBuf::from(value);
    assert!(path.is_absolute(), "{name} must be an absolute path");
    path
}

fn bin(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../sidecar/bin")
        .join(match name {
            "git" if cfg!(windows) => "git/cmd/git.exe",
            "git" if cfg!(target_os = "macos") => "git/bin/git",
            "lexmit-sidecar" if cfg!(windows) => "lexmit-sidecar.exe",
            _ => name,
        })
}

fn node() -> PathBuf {
    env::var_os("LEXMIT_PARITY_NODE")
        .map(PathBuf::from)
        .or_else(|| {
            env::split_paths(&env::var_os("PATH")?)
                .map(|dir| dir.join(if cfg!(windows) { "node.exe" } else { "node" }))
                .find(|path| path.is_absolute() && path.is_file())
        })
        .expect("Node on PATH, or LEXMIT_PARITY_NODE")
}

/// The environment the app gives its sidecar, so neither side reads the user's Git config.
fn clean<'a>(command: &'a mut Command, home: &Path) -> &'a mut Command {
    command
        .env_clear()
        .env("PATH", bin("git").canonicalize().unwrap().parent().unwrap())
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
}

fn git(dir: &Path, home: &Path, args: &[&str]) -> String {
    let output = clean(&mut Command::new(bin("git")), home)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn clone(source: &Path, commit: &str, into: &Path, home: &Path) {
    let parent = into.parent().unwrap();
    let target = into.to_str().unwrap();
    git(
        parent,
        home,
        &[
            "clone",
            "--quiet",
            "--no-hardlinks",
            source.to_str().unwrap(),
            target,
        ],
    );
    git(into, home, &["checkout", "--quiet", "--detach", commit]);
    assert_eq!(
        git(into, home, &["rev-parse", "--is-shallow-repository"]).trim(),
        "false"
    );
}

fn locale_file(root: &Path, home: &Path) -> PathBuf {
    let config = std::fs::read(root.join("lexmit.config.json")).unwrap();
    let config: serde_json::Value = serde_json::from_slice(&config).unwrap();
    let dir = config["localeDir"]
        .as_str()
        .expect("localeDir in lexmit.config.json");
    let path = root.join(dir).join(format!("{LOCALE}.json"));
    git(
        root,
        home,
        &["ls-files", "--error-unmatch", path.to_str().unwrap()],
    );
    path
}

/// The only working-tree change after a save must be the locale file.
fn changed_files(root: &Path, home: &Path) -> Vec<String> {
    git(
        root,
        home,
        &["status", "--porcelain", "--untracked-files=all"],
    )
    .lines()
    .map(|line| line[3..].to_owned())
    .collect()
}

/// Save through the same session and client calls as the window: list, select the row,
/// type every field, validate, save, and list again.
fn save_in_app(root: &Path) {
    let project = Project::open(root, &bin("git")).unwrap();
    let mut client = SidecarClient::new(project, &bin("lexmit-sidecar")).unwrap();
    let mut session = Session::new(LOCALE);
    assert!(session.replace_list(client.list(LOCALE).unwrap()));

    for unit in [vec![SINGLE], PAIR.to_vec()] {
        let index = (0..)
            .map_while(|i| session.item(i).map(|item| (i, item)))
            .find(|(_, item)| item.keys().contains(&unit[0].0))
            .map(|(i, _)| i)
            .unwrap_or_else(|| panic!("{} is not missing in {LOCALE}", unit[0].0));
        assert!(session.select(index));
        let mut keys = session.current_item().unwrap().keys();
        keys.sort_unstable();
        let mut wanted: Vec<_> = unit.iter().map(|(key, _)| *key).collect();
        wanted.sort_unstable();
        assert_eq!(keys, wanted, "Lexmit groups these keys differently");

        for (key, text) in &unit {
            assert!(session.set_text(key, (*text).to_owned()));
        }
        let request = session.validation_request().unwrap();
        let plan = client.validate(LOCALE, request.drafts()).unwrap();
        assert!(session.apply_validation(&request, plan));
        assert_eq!(session.validation(), Some(&PlanResult::Write));

        let save = session.save_request().unwrap();
        let lexmit_session::Check::Translate(drafts) = &save.check else {
            unreachable!("a missing entry saves as a translation");
        };
        let result = client.save(LOCALE, &save.snapshot, drafts).unwrap();
        assert!(matches!(result, SaveResult::Saved { .. }), "{result:?}");
        assert!(session.finish_save(&save, &result));
        assert!(!session.has_drafts());
        assert!(session.needs_refresh());
        assert!(session.replace_list(client.list(LOCALE).unwrap()));
    }
}

/// Answer `lexmit translate` one prompt at a time. readline drops lines that arrive before
/// it asks, so each answer waits for its prompt.
fn save_in_cli(root: &Path, cli: &Path, home: &Path) -> String {
    let mut child = clean(&mut Command::new(node()), home)
        .current_dir(root)
        .arg(cli)
        .args(["translate", LOCALE])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let (chunks, received) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        while let Ok(n @ 1..) = output.read(&mut buffer) {
            if chunks.send(buffer[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let answers = answers();
    let mut transcript = Vec::new();
    let mut unread = 0;
    let mut unit: Vec<String> = Vec::new();
    let mut answered = 0;
    loop {
        match received.recv_timeout(PROMPT_TIMEOUT) {
            Ok(chunk) => transcript.extend(chunk),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!(
                "lexmit translate stopped responding:\n{}",
                String::from_utf8_lossy(&transcript)
            ),
        }
        if !transcript.ends_with(b"> ") {
            continue;
        }
        let fresh = String::from_utf8_lossy(&transcript[unread..]).into_owned();
        unread = transcript.len();
        assert!(!fresh.contains("Invalid translation"), "{fresh}");
        // Headers read `[12/340] key`, or `[160-161/340] single / plural` for a pair.
        if let Some(header) = fresh.lines().rev().find(|line| line.starts_with('[')) {
            let keys = header.split_once("] ").expect("unit header").1;
            unit = keys.split(" / ").map(str::to_owned).collect();
            answered = 0;
        }
        let key = unit.get(answered).expect("a prompt past the unit's keys");
        answered += 1;
        let answer = answers.get(key.as_str()).copied().unwrap_or("");
        writeln!(input, "{answer}").unwrap();
    }
    drop(input);
    let mut errors = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .unwrap();
    let status = child.wait().unwrap();
    let transcript = String::from_utf8(transcript).unwrap();
    assert!(status.success(), "{status}: {errors}\n{transcript}");
    transcript
}

fn lexmit_ok(root: &Path, cli: &Path, home: &Path, args: &[&str]) {
    let output = clean(&mut Command::new(node()), home)
        .current_dir(root)
        .arg(cli)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "lexmit {args:?} in {}: {}{}",
        root.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "needs a Modrex checkout, Node and the npm Lexmit package it pins"]
fn app_and_cli_write_identical_bytes() {
    let source = required("LEXMIT_PARITY_REPO");
    let cli = required("LEXMIT_PARITY_CLI");
    let by_hand = env::var_os("LEXMIT_PARITY_APP_CHECKOUT").map(PathBuf::from);
    let work = tempfile::tempdir().unwrap();
    let home = work.path().join("home");
    std::fs::create_dir(&home).unwrap();

    let commit = match &by_hand {
        Some(app) => git(app, &home, &["rev-parse", "HEAD"]),
        None => match env::var("LEXMIT_PARITY_COMMIT") {
            Ok(commit) => commit,
            Err(_) => git(&source, &home, &["rev-parse", "HEAD"]),
        },
    };
    let commit = commit.trim();

    let reference = work.path().join("cli");
    clone(&source, commit, &reference, &home);
    let start = std::fs::read(locale_file(&reference, &home)).unwrap();

    let app = match by_hand {
        Some(app) => app.canonicalize().unwrap(),
        None => {
            let app = work.path().join("app");
            clone(&source, commit, &app, &home);
            assert_eq!(std::fs::read(locale_file(&app, &home)).unwrap(), start);
            save_in_app(&app);
            app
        }
    };

    let transcript = save_in_cli(&reference, &cli, &home);
    assert!(transcript.contains("\nSaved: 2\n"), "{transcript}");

    let app_bytes = std::fs::read(locale_file(&app, &home)).unwrap();
    let cli_bytes = std::fs::read(locale_file(&reference, &home)).unwrap();
    assert_ne!(cli_bytes, start, "the reference save changed nothing");
    assert!(
        app_bytes == cli_bytes,
        "it.json differs between the app and the CLI"
    );

    for root in [&app, &reference] {
        let relative = locale_file(root, &home);
        let relative = relative.strip_prefix(root).unwrap().to_str().unwrap();
        assert_eq!(changed_files(root, &home), [relative], "{}", root.display());
        lexmit_ok(root, &cli, &home, &["check"]);
        lexmit_ok(root, &cli, &home, &["check", LOCALE]);
        lexmit_ok(root, &cli, &home, &["verify"]);
    }
    println!(
        "{commit}: {LOCALE}.json is byte-identical in both clones ({} bytes, {} at the start)",
        cli_bytes.len(),
        start.len()
    );
}
