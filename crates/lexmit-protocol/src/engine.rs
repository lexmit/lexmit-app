use crate::Error;
use serde::Deserialize;
use serde_json::json;
use std::sync::LazyLock;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Supported,
    Retired,
    Withdrawn,
}

#[derive(Debug, Deserialize)]
pub(crate) enum ProtocolAdapter {
    #[serde(rename = "v1")]
    V1,
}

impl ProtocolAdapter {
    pub(crate) fn wire_version(&self) -> u64 {
        match self {
            Self::V1 => 1,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Engine {
    pub version: String,
    /// The npm name this version was published under: `@shulha/lexmit` up to 0.4.0,
    /// `@lexmit/lexmit` from 0.5.0.
    pub package: String,
    pub legacy_path_check: bool,
    pub info: bool,
    /// The CLI accepts `lexmit sync <locale>`.
    #[serde(default)]
    pub scoped_sync: bool,
    pub(crate) protocol_adapter: ProtocolAdapter,
    status: Status,
    advisory: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    engines: Vec<Engine>,
}

static MANIFEST: LazyLock<Manifest> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../sidecar/engines.json"))
        .expect("invalid bundled Lexmit engine manifest")
});

pub(crate) fn pin_error(code: &str, message: &str, version: &str, detail: &str) -> Error {
    MANIFEST.pin_error(code, message, version, detail)
}

pub(crate) fn resolve(version: &str) -> Result<&'static Engine, Error> {
    MANIFEST.resolve(version)
}

/// Every npm name a Lexmit pin can be declared under, newest first.
pub(crate) fn packages() -> Vec<&'static str> {
    let mut names: Vec<&str> = Vec::new();
    for engine in MANIFEST.engines.iter().rev() {
        if !names.contains(&engine.package.as_str()) {
            names.push(&engine.package);
        }
    }
    names
}

// A pin has three canonical decimal components. Compare component lengths first so
// even numbers that overflow a native integer are ordered correctly.
fn version_parts(version: &str) -> Option<[(usize, &str); 3]> {
    let mut parts = version.split('.');
    let mut key = [(0, ""); 3];
    for part in &mut key {
        let digits = parts.next()?;
        if digits.is_empty()
            || (digits.starts_with('0') && digits.len() > 1)
            || !digits.bytes().all(|digit| digit.is_ascii_digit())
        {
            return None;
        }
        *part = (digits.len(), digits);
    }
    parts.next().is_none().then_some(key)
}

impl Manifest {
    fn pin_error(&self, code: &str, message: &str, version: &str, detail: &str) -> Error {
        let available = self
            .engines
            .iter()
            .filter(|engine| engine.status == Status::Supported)
            .map(|engine| engine.version.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let mut error = Error::new(
            code,
            format!("{message} Available Lexmit versions: {available}."),
        );
        if !detail.is_empty() {
            error.message.push('\n');
            error.message.push_str(detail);
        }
        error.details = Some(json!({
            "version": version,
            "available": available,
            "detail": detail,
        }));
        error
    }

    fn resolve(&self, version: &str) -> Result<&Engine, Error> {
        if let Some(engine) = self.engines.iter().find(|engine| engine.version == version) {
            return match engine.status {
                Status::Supported => Ok(engine),
                Status::Retired => Err(self.pin_error(
                    "retired-project-version",
                    &format!("This project pins Lexmit {version}, which this app has retired."),
                    version,
                    "",
                )),
                Status::Withdrawn => Err(self.pin_error(
                    "withdrawn-project-version",
                    &format!("This project pins Lexmit {version}, which has been withdrawn."),
                    version,
                    engine.advisory.as_deref().unwrap_or_default(),
                )),
            };
        }
        let newest = self
            .engines
            .iter()
            .filter_map(|e| version_parts(&e.version))
            .max();
        if version_parts(version) > newest {
            Err(self.pin_error(
                "newer-project-version",
                &format!(
                    "This project pins Lexmit {version}, which is newer than this app supports."
                ),
                version,
                "",
            ))
        } else {
            Err(self.pin_error(
                "unsupported-project-version",
                &format!("This app does not support the project's Lexmit pin {version}."),
                version,
                "",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_retirement_and_withdrawal_from_the_manifest() {
        let mut manifest: Manifest =
            serde_json::from_str(include_str!("../../../sidecar/engines.json")).unwrap();
        let old = &mut manifest.engines[0];
        old.status = Status::Retired;
        assert_eq!(
            manifest.resolve("0.3.0").unwrap_err().code(),
            "retired-project-version"
        );
        let old = &mut manifest.engines[0];
        old.status = Status::Withdrawn;
        old.advisory = Some("Use Lexmit 0.4.0.".into());
        let error = manifest.resolve("0.3.0").unwrap_err();
        assert_eq!(error.code(), "withdrawn-project-version");
        assert!(error.message.contains("Use Lexmit 0.4.0."));
        let details = error.details.unwrap();
        assert_eq!(details["available"], "0.4.0, 0.5.0");
        assert_eq!(details["detail"], "Use Lexmit 0.4.0.");
    }
}
