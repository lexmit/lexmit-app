mod engine;
mod project;
mod types;

pub use engine::Engine;
pub use project::{Git, Identity, Project, canonical};
pub use types::*;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::Duration,
};

// Review lists walk Git history, so allow slow repositories, but never wait forever:
// a hung sidecar would hold the client lock and block every later request.
#[cfg(not(test))]
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg(test)]
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

struct Connection {
    child: Child,
    input: ChildStdin,
    lines: Receiver<io::Result<String>>,
    wire_version: u64,
}

/// Read replies on their own thread so a request can stop waiting. The thread ends at EOF,
/// which killing the child guarantees.
fn read_lines(output: ChildStdout) -> Receiver<io::Result<String>> {
    let (sender, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut output = BufReader::new(output);
        loop {
            let mut line = String::new();
            let read = output.read_line(&mut line);
            let finished = !matches!(read, Ok(n) if n > 0);
            if sender.send(read.map(|_| line)).is_err() || finished {
                break;
            }
        }
    });
    lines
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Launch {
    executable: PathBuf,
    prefix_args: Vec<String>,
}

/// The stdio methods of an engine that predates `info` (Lexmit 0.3.0).
const V1_METHODS: [&str; 6] = [
    "translate.list",
    "translate.validate",
    "translate.save",
    "review.list",
    "review.validate",
    "review.save",
];

pub struct SidecarClient {
    project: Project,
    engine: &'static Engine,
    launch: Launch,
    connection: Option<Connection>,
    sequence: u64,
    /// The stdio methods the running engine offers: from `info`, or the known 0.3.0 set.
    methods: BTreeSet<String>,
}

/// Counts reported by the pinned CLI. An unrecognized summary still allows recording.
pub struct SyncSummary {
    pub scaffolds_added: usize,
    pub scaffolds_refreshed: usize,
    pub scaffolds_removed: usize,
    pub review_requests: usize,
    pub review_markers_cleared: usize,
}

impl SyncSummary {
    fn parse(locale: &str, output: &str) -> Option<Self> {
        let prefix = format!("{locale}: ");
        let line = output
            .lines()
            .find_map(|line| line.trim_start().strip_prefix(&prefix))?;
        let (_, counts) = line.split_once("; ")?;
        let mut counts = counts.split(", ");
        let mut count = |suffix| counts.next()?.strip_suffix(suffix)?.parse().ok();
        Some(Self {
            scaffolds_added: count(" scaffolds added")?,
            scaffolds_refreshed: count(" refreshed")?,
            scaffolds_removed: count(" removed")?,
            review_requests: count(" review requests added")?,
            review_markers_cleared: count(" source-return markers cleared")?,
        })
    }
}

impl SidecarClient {
    pub fn new(project: Project, sidecar: &Path) -> Result<Self, Error> {
        let engine = project.engine()?;
        let executable = project::executable(sidecar).map_err(|error| {
            engine::pin_error(
                "missing-project-engine",
                &format!("Could not find the Lexmit {} sidecar.", engine.version),
                &engine.version,
                &error.message,
            )
        })?;
        let mut client = Self {
            project,
            engine,
            launch: Launch {
                executable,
                prefix_args: vec![engine.version.clone()],
            },
            connection: None,
            sequence: 0,
            methods: BTreeSet::new(),
        };
        client.restart()?;
        Ok(client)
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn engine(&self) -> &'static Engine {
        self.engine
    }

    /// A client stays bound to its original engine so a request built from an old
    /// snapshot cannot run on a different release.
    pub fn check_engine(&mut self) -> Result<(), Error> {
        let result = self.project.engine().and_then(|current| {
            if current.version == self.engine.version {
                Ok(())
            } else {
                Err(engine::pin_error(
                    "project-version-changed",
                    &format!(
                        "The project now pins Lexmit {}. Check your drafts before saving again.",
                        current.version
                    ),
                    &current.version,
                    "",
                ))
            }
        });
        if result.is_err() {
            self.connection.take();
        }
        result
    }

    fn command(&self) -> std::process::Command {
        let mut cmd = self.project.command(&self.launch.executable);
        cmd.args(&self.launch.prefix_args);
        cmd
    }

    fn one_shot(&self, no_hooks: &Path) -> std::process::Command {
        let mut cmd = self.command();
        cmd.env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "core.hooksPath")
            .env("GIT_CONFIG_VALUE_0", no_hooks)
            .stdin(Stdio::null());
        cmd
    }

    /// Runs Lexmit's one-shot pre-commit check against the proposed index.
    pub fn verify_staged(&mut self, index: &Path, no_hooks: &Path) -> Result<(), Error> {
        self.check_engine()?;
        let _ = self
            .project
            .check_worktree_paths(self.engine.legacy_path_check)?;
        let output = self
            .one_shot(no_hooks)
            .env("GIT_INDEX_FILE", index)
            .args(["verify", "--staged"])
            .output()
            .map_err(|e| Error::new(OFFLINE, format!("Could not launch Lexmit: {e}")))?;
        if output.status.success() {
            return Ok(());
        }
        let diagnostic = if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        Err(Error::new(
            "lexmit-check-failed",
            format!("Lexmit: {}", String::from_utf8_lossy(diagnostic).trim()),
        ))
    }

    /// Prepares one language for review. Only engines with scoped sync may run this.
    pub fn sync_locale(
        &mut self,
        locale: &str,
        no_hooks: &Path,
    ) -> Result<Option<SyncSummary>, Error> {
        self.check_engine()?;
        if !self.supports_scoped_sync() {
            return Err(Error::new(
                "sync-unsupported",
                "This engine does not support scoped sync.",
            ));
        }
        self.project
            .check_worktree_paths(self.engine.legacy_path_check)?;
        self.project.locale_path(locale)?;
        let output = self
            .one_shot(no_hooks)
            .args(["sync", locale])
            .output()
            .map_err(|e| Error::new("sync-failed", format!("Could not launch Lexmit: {e}")))?;
        if !output.status.success() {
            return Err(Error::new(
                "sync-failed",
                String::from_utf8_lossy(&output.stderr).trim(),
            ));
        }
        Ok(SyncSummary::parse(
            locale,
            &String::from_utf8_lossy(&output.stdout),
        ))
    }

    pub fn restart(&mut self) -> Result<(), Error> {
        self.connection.take();
        self.check_engine()?;
        self.project.check_config()?;
        let mut child = self
            .command()
            .args(["serve", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                Error::new(OFFLINE, format!("Could not launch the Lexmit sidecar: {e}"))
            })?;
        let input = child.stdin.take().expect("piped stdin");
        let lines = read_lines(child.stdout.take().expect("piped stdout"));
        let wire_version = self.engine.protocol_adapter.wire_version();
        let mut connection = Connection {
            child,
            input,
            lines,
            wire_version,
        };
        let methods = if self.engine.info {
            let info: Info = connection.exchange(
                "info",
                json!({
                    "v": wire_version,
                    "id": "info",
                    "method": "info",
                }),
            )?;
            if info.version != self.engine.version {
                let mut error = engine::pin_error(
                    "sidecar-version-mismatch",
                    &format!(
                        "The Lexmit sidecar reports version {}, while the project pins {}.",
                        info.version, self.engine.version
                    ),
                    &self.engine.version,
                    "",
                );
                if let Some(details) = &mut error.details {
                    details["actual"] = info.version.into();
                }
                return Err(error);
            }
            info.methods.into_iter().collect()
        } else {
            V1_METHODS.into_iter().map(str::to_owned).collect()
        };
        self.methods = methods;
        self.connection = Some(connection);
        Ok(())
    }

    /// Whether the running engine offers a stdio method, such as `accepted.list`.
    pub fn supports(&self, method: &str) -> bool {
        self.methods.contains(method)
    }

    /// Whether the engine's CLI can limit `lexmit sync` to one locale. `info` describes only
    /// stdio methods, so this comes from the bundled engine manifest.
    pub fn supports_scoped_sync(&self) -> bool {
        self.engine.scoped_sync
    }

    fn require(&self, method: &str) -> Result<(), Error> {
        if self.supports(method) {
            Ok(())
        } else {
            Err(Error::new(
                "unsupported-method",
                format!("Lexmit {} does not offer {method}.", self.engine.version),
            ))
        }
    }

    fn request<T: DeserializeOwned>(&mut self, method: &str, params: Value) -> Result<T, Error> {
        if self.connection.is_none() {
            self.restart()?;
        } else {
            self.check_engine()?;
        }
        self.project.check_request_paths(
            self.engine.legacy_path_check,
            method,
            params.get("locale").and_then(Value::as_str),
        )?;
        self.sequence = self.sequence.wrapping_add(1);
        let id = self.sequence.to_string();
        let conn = self.connection.as_mut().expect("running sidecar");
        let request = json!({"v":conn.wire_version, "id":id, "method":method, "params":params});
        let result = conn.exchange(&id, request);
        if let Err(error) = &result
            && error.is_transport()
        {
            // Discard a damaged stream. A save may already have written, so never replay it.
            self.connection.take();
        }
        result
    }

    pub fn list(&mut self, locale: &str) -> Result<TranslateList, Error> {
        self.request("translate.list", json!({"locale":locale}))
    }

    pub fn validate(&mut self, locale: &str, drafts: &[Draft]) -> Result<PlanResult, Error> {
        self.request(
            "translate.validate",
            json!({"locale":locale, "drafts":drafts}),
        )
    }

    pub fn save(
        &mut self,
        locale: &str,
        snapshot: &str,
        drafts: &[Draft],
    ) -> Result<SaveResult, Error> {
        self.request(
            "translate.save",
            json!({"locale":locale, "snapshot":snapshot, "drafts":drafts}),
        )
    }
}

impl SidecarClient {
    pub fn review_list(&mut self, locale: &str) -> Result<ReviewList, Error> {
        self.request("review.list", json!({"locale":locale}))
    }

    pub fn review_validate(
        &mut self,
        locale: &str,
        key: &str,
        action: ReviewAction,
        text: Option<&str>,
    ) -> Result<PlanResult, Error> {
        let mut params = json!({"locale":locale, "key":key, "action":action});
        if let Some(text) = text {
            params["text"] = text.into();
        }
        let plan: ReviewPlan = self.request("review.validate", params)?;
        Ok(plan.keyed(key))
    }

    pub fn review_save(
        &mut self,
        locale: &str,
        snapshot: &str,
        key: &str,
        action: ReviewAction,
        text: Option<&str>,
    ) -> Result<SaveResult, Error> {
        // Lexmit treats an absent text as no text, but rejects null.
        let mut params = json!({"locale":locale, "snapshot":snapshot, "key":key, "action":action});
        if let Some(text) = text {
            params["text"] = text.into();
        }
        let saved: ReviewSave = self.request("review.save", params)?;
        Ok(saved.keyed(key))
    }
}

/// Accepted translations, from Lexmit 0.4.0. Older engines answer `unsupported-method`
/// without a request.
impl SidecarClient {
    pub fn accepted_list(&mut self, locale: &str) -> Result<AcceptedList, Error> {
        self.require("accepted.list")?;
        self.request("accepted.list", json!({"locale":locale}))
    }

    pub fn accepted_validate(
        &mut self,
        locale: &str,
        key: &str,
        text: &str,
    ) -> Result<PlanResult, Error> {
        self.require("accepted.validate")?;
        let plan: ReviewPlan = self.request(
            "accepted.validate",
            json!({"locale":locale, "key":key, "text":text}),
        )?;
        Ok(plan.keyed(key))
    }

    pub fn accepted_save(
        &mut self,
        locale: &str,
        snapshot: &str,
        key: &str,
        text: &str,
    ) -> Result<SaveResult, Error> {
        self.require("accepted.save")?;
        let saved: ReviewSave = self.request(
            "accepted.save",
            json!({"locale":locale, "snapshot":snapshot, "key":key, "text":text}),
        )?;
        Ok(saved.keyed(key))
    }
}

impl Connection {
    fn exchange<T: DeserializeOwned>(&mut self, id: &str, request: Value) -> Result<T, Error> {
        let offline = |e: io::Error| Error::new(OFFLINE, format!("Lost the Lexmit sidecar: {e}"));
        let protocol =
            |e: serde_json::Error| Error::new(PROTOCOL, format!("Invalid Lexmit response: {e}"));
        writeln!(self.input, "{request}")
            .and_then(|()| self.input.flush())
            .map_err(offline)?;
        let closed = || Error::new(OFFLINE, "The Lexmit sidecar closed its output");
        let line = match self.lines.recv_timeout(REPLY_TIMEOUT) {
            Ok(read) => read.map_err(offline)?,
            Err(RecvTimeoutError::Timeout) => {
                return Err(Error::new(
                    OFFLINE,
                    format!(
                        "The Lexmit sidecar did not answer within {} seconds",
                        REPLY_TIMEOUT.as_secs()
                    ),
                ));
            }
            Err(RecvTimeoutError::Disconnected) => return Err(closed()),
        };
        if line.is_empty() {
            return Err(closed());
        }
        let response: Value = serde_json::from_str(&line).map_err(protocol)?;
        if response["v"].as_u64() != Some(self.wire_version) || response["id"].as_str() != Some(id)
        {
            return Err(Error::new(
                PROTOCOL,
                "Lexmit response version or request ID did not match",
            ));
        }
        match (response.get("result"), response.get("error")) {
            (Some(result), None) => serde_json::from_value(result.clone()).map_err(protocol),
            (None, Some(err)) => Err(serde_json::from_value(err.clone()).map_err(protocol)?),
            _ => Err(Error::new(PROTOCOL, "Expected a Lexmit result or error")),
        }
    }
}

#[cfg(test)]
mod tests;
