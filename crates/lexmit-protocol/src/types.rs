use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Error {
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
}

pub(crate) const OFFLINE: &str = "sidecar-offline";
pub(crate) const PROTOCOL: &str = "sidecar-protocol";

impl Error {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// The sidecar process or its stream failed. A write may or may not have happened.
    pub fn is_transport(&self) -> bool {
        matches!(self.code.as_str(), OFFLINE | PROTOCOL)
    }

    /// The list the request was based on no longer matches the checkout.
    pub fn is_stale(&self) -> bool {
        matches!(self.code.as_str(), "snapshot-stale" | "entry-not-found")
    }

    pub fn is_project_version(&self) -> bool {
        matches!(
            self.code.as_str(),
            "unsupported-project-version"
                | "newer-project-version"
                | "retired-project-version"
                | "withdrawn-project-version"
                | "conflicting-project-version"
                | "missing-project-version"
                | "missing-project-engine"
                | "project-version-changed"
                | "sidecar-version-mismatch"
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TranslateList {
    pub snapshot: String,
    pub locale: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Single,
    Pair,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    pub kind: EntryKind,
    pub keys: Vec<String>,
    pub positions: BTreeMap<String, usize>,
    pub source: BTreeMap<String, String>,
    pub placeholders: BTreeMap<String, Vec<String>>,
    /// The exact English tokens per key, such as `{{count}}`. Lexmit 0.4.0 and later.
    #[serde(default, rename = "placeholderTokens")]
    pub placeholder_tokens: BTreeMap<String, Vec<String>>,
    pub counterpart: Option<Counterpart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Counterpart {
    pub key: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub key: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeyProblem {
    pub key: String,
    pub problem: DraftProblem,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnicodeFinding {
    pub severity: String,
    pub description: String,
    pub code_point: Option<String>,
    pub name: Option<String>,
    pub position: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "code", rename_all = "kebab-case")]
pub enum DraftProblem {
    InvalidMarker {
        detail: String,
    },
    ReservedPrefix,
    MissingPlaceholder {
        names: Vec<String>,
        /// The exact tokens, such as `{{count}}`. Lexmit 0.4.0 and later.
        #[serde(default)]
        tokens: Vec<String>,
    },
    UnexpectedPlaceholder {
        names: Vec<String>,
        #[serde(default)]
        tokens: Vec<String>,
    },
    UnsafeUnicode {
        finding: UnicodeFinding,
    },
    // The next three come only from review validation and saves.
    EmptyTarget,
    PlaceholderMismatch,
    NoAcceptanceDiff {
        remediation: Remediation,
    },
    /// An Accepted edit that would put the key back in Review. Lexmit 0.4.0 and later.
    ReviewRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Remediation {
    SyncAndCommit,
    CommitExplicitMarker,
}

impl fmt::Display for DraftProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMarker { detail } => f.write_str(detail),
            Self::ReservedPrefix => {
                f.write_str("Translation starts with a reserved workflow marker")
            }
            Self::MissingPlaceholder { names, tokens } => {
                write!(f, "Missing placeholder: {}", written(names, tokens))
            }
            Self::UnexpectedPlaceholder { names, tokens } => {
                write!(f, "Unexpected placeholder: {}", written(names, tokens))
            }
            Self::UnsafeUnicode { finding } => f.write_str(&finding.description),
            Self::EmptyTarget => f.write_str("Target text must not be empty"),
            Self::PlaceholderMismatch => {
                f.write_str("The translation's placeholders no longer match the English")
            }
            Self::ReviewRequired => {
                f.write_str("This edit would send the translation back to Review")
            }
            Self::NoAcceptanceDiff { remediation } => f.write_str(match remediation {
                Remediation::SyncAndCommit => "Run lexmit sync and commit the review marker first",
                Remediation::CommitExplicitMarker => {
                    "Commit an explicit review marker for this key first"
                }
            }),
        }
    }
}

/// Exact tokens when Lexmit sends them, otherwise the bare names.
fn written(names: &[String], tokens: &[String]) -> String {
    if tokens.is_empty() {
        names.join(", ")
    } else {
        tokens.join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PlanResult {
    Write,
    Skip,
    Invalid { problems: Vec<KeyProblem> },
    PairIncomplete { missing: String },
    Rejected { errors: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SaveResult {
    Saved {
        keys: Vec<String>,
        snapshot: String,
    },
    Skip {
        snapshot: String,
    },
    Invalid {
        problems: Vec<KeyProblem>,
        snapshot: String,
    },
    PairIncomplete {
        missing: String,
        snapshot: String,
    },
    Rejected {
        errors: Vec<String>,
        snapshot: String,
    },
}

/// Accepted translations whose English changed, from one snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReviewList {
    pub snapshot: String,
    pub locale: String,
    pub entries: Vec<ReviewEntry>,
}

/// A translation whose English changed after it was accepted.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewEntry {
    pub key: String,
    pub position: usize,
    pub source: String,
    pub last_accepted_source: Option<String>,
    pub target: String,
    /// The exact English tokens. Lexmit 0.4.0 and later.
    #[serde(default)]
    pub placeholder_tokens: Vec<String>,
    pub placeholders: ReviewPlaceholders,
    pub unicode: Vec<UnicodeFinding>,
    pub keep: KeepAvailability,
    /// The English singular and plural pairs this key belongs to. Lexmit 0.4.0 and later.
    #[serde(default)]
    pub pairs: Vec<Pair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewPlaceholders {
    pub missing: Vec<String>,
    pub unexpected: Vec<String>,
    /// The exact tokens behind `missing` and `unexpected`. Lexmit 0.4.0 and later.
    #[serde(default)]
    pub missing_tokens: Vec<String>,
    #[serde(default)]
    pub unexpected_tokens: Vec<String>,
    pub compatible: bool,
}

/// An English singular and plural pair: `single` is the key ending in `Single`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pair {
    pub single: String,
    pub plural: String,
}

/// Accepted translations whose English has not changed since, from one snapshot.
/// Lexmit 0.4.0 and later.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AcceptedList {
    pub snapshot: String,
    pub locale: String,
    pub entries: Vec<AcceptedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedEntry {
    pub key: String,
    pub position: usize,
    pub source: String,
    pub target: String,
    pub placeholder_tokens: Vec<String>,
    pub unicode: Vec<UnicodeFinding>,
    #[serde(default)]
    pub pairs: Vec<Pair>,
}

/// What the running engine reports about itself. Lexmit 0.4.0 and later.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Info {
    pub version: String,
    /// Read leniently so a wrong release is reported by its version, not as a bad reply.
    #[serde(default)]
    pub methods: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KeepAvailability {
    pub available: bool,
    pub reason: Option<String>,
    pub remediation: Option<Remediation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewAction {
    Keep,
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum ReviewPlan {
    Write,
    Skip,
    Invalid { problems: Vec<DraftProblem> },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum ReviewSave {
    Saved {
        keys: Vec<String>,
        snapshot: String,
    },
    Skipped {
        snapshot: String,
    },
    Invalid {
        problems: Vec<DraftProblem>,
        snapshot: String,
    },
}

fn keyed(key: &str, problems: Vec<DraftProblem>) -> Vec<KeyProblem> {
    problems
        .into_iter()
        .map(|problem| KeyProblem {
            key: key.to_owned(),
            problem,
        })
        .collect()
}

impl ReviewPlan {
    // Review problems are flat for one key. Keying them lets one result type serve both flows.
    pub(crate) fn keyed(self, key: &str) -> PlanResult {
        match self {
            Self::Write => PlanResult::Write,
            Self::Skip => PlanResult::Skip,
            Self::Invalid { problems } => PlanResult::Invalid {
                problems: keyed(key, problems),
            },
        }
    }
}

impl ReviewSave {
    pub(crate) fn keyed(self, key: &str) -> SaveResult {
        match self {
            Self::Saved { keys, snapshot } => SaveResult::Saved { keys, snapshot },
            Self::Skipped { snapshot } => SaveResult::Skip { snapshot },
            Self::Invalid { problems, snapshot } => SaveResult::Invalid {
                problems: keyed(key, problems),
                snapshot,
            },
        }
    }
}
