//! Only GitHub receives OAuth credentials. Browser and avatar destinations are fixed here.
use super::{Error, Result, Session, User, now};
use serde::{Deserialize, de::DeserializeOwned};
use std::time::{Duration, Instant};

const CLIENT_ID: &str = "Ov23lidDI8XcWHTkzOoo";
const DEVICE: &str = "https://github.com/login/device/code";
const TOKEN: &str = "https://github.com/login/oauth/access_token";
pub(crate) const VERIFY: &str = "https://github.com/login/device";

fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent("Lexmit-App")
        .build()
        .into()
}

fn json<T: DeserializeOwned>(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T> {
    let mut response = match response {
        Err(ureq::Error::StatusCode(401)) => return Err(Error::Expired),
        Ok(response) if response.status().is_success() => response,
        _ => return Err(Error::Network),
    };
    let body = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_vec()
        .map_err(|_| Error::Network)?;
    serde_json::from_slice(&body).map_err(|_| Error::Network)
}

fn post<T: DeserializeOwned>(url: &str, fields: &[(&str, &str)]) -> Result<T> {
    json(
        client()
            .post(url)
            .header("Accept", "application/json")
            .send_form(fields.iter().copied()),
    )
}

#[derive(Deserialize)]
struct Device {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: u64,
}

pub(crate) struct Pending {
    device: Device,
    deadline: Instant,
}

impl Pending {
    fn new(device: Device, start: Instant) -> Result<Self> {
        if device.verification_uri != VERIFY
            || device.device_code.is_empty()
            || device.user_code.is_empty()
            || device.user_code.len() > 32
            || !device
                .user_code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || device.interval == 0
            || device.expires_in == 0
        {
            return Err(Error::Network);
        }
        let deadline = start
            .checked_add(Duration::from_secs(device.expires_in))
            .ok_or(Error::Network)?;
        Ok(Self { device, deadline })
    }

    pub(crate) fn code(&self) -> &str {
        &self.device.user_code
    }

    pub(crate) fn delay(&self) -> Duration {
        Duration::from_secs(self.device.interval)
            .min(self.deadline.saturating_duration_since(Instant::now()))
    }

    pub(super) fn poll(&mut self) -> Result<Option<Session>> {
        if Instant::now() >= self.deadline {
            return Err(Error::Expired);
        }
        self.accept(post(
            TOKEN,
            &[
                ("client_id", CLIENT_ID),
                ("device_code", &self.device.device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )?)
    }

    // GitHub returns the new minimum interval on slow_down. Keep it for all later polls.
    fn accept(&mut self, reply: Reply) -> Result<Option<Session>> {
        match reply {
            Reply::Problem { error, .. } if error == "authorization_pending" => Ok(None),
            Reply::Problem { error, interval } if error == "slow_down" => {
                self.device.interval = self
                    .device
                    .interval
                    .saturating_add(5)
                    .max(interval.unwrap_or_default());
                Ok(None)
            }
            other => other.session().map(Some),
        }
    }
}

pub(super) fn begin() -> Result<Pending> {
    let start = Instant::now();
    let device = post(
        DEVICE,
        &[("client_id", CLIENT_ID), ("scope", "offline_access")],
    )?;
    Pending::new(device, start)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Reply {
    Problem {
        error: String,
        interval: Option<u64>,
    },
    Grant {
        access_token: String,
        refresh_token: String,
        expires_in: u64,
        scope: String,
    },
}

impl Reply {
    fn session(self) -> Result<Session> {
        match self {
            Self::Problem { error, .. } => Err(match error.as_str() {
                "access_denied" => Error::Denied,
                "expired_token"
                | "incorrect_device_code"
                | "bad_refresh_token"
                | "invalid_grant" => Error::Expired,
                _ => Error::Network,
            }),
            Self::Grant {
                access_token,
                refresh_token,
                expires_in,
                scope,
            } => {
                if scope
                    .split([',', ' '])
                    .any(|s| !s.is_empty() && s != "offline_access")
                {
                    return Err(Error::Permissions);
                }
                if access_token.is_empty() || refresh_token.is_empty() || expires_in <= 60 {
                    return Err(Error::Network);
                }
                Ok(Session {
                    access_token,
                    refresh_token,
                    expires_at: now().checked_add(expires_in).ok_or(Error::Network)?,
                    user_id: None,
                })
            }
        }
    }
}

pub(super) fn refresh(session: &Session) -> Result<Session> {
    let reply: Reply = post(
        TOKEN,
        &[
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", &session.refresh_token),
        ],
    )?;
    let mut next = reply.session()?;
    next.user_id = session.user_id;
    Ok(next)
}

pub(super) fn profile(session: &Session) -> Result<User> {
    json(
        client()
            .get("https://api.github.com/user")
            .header("Accept", "application/vnd.github+json")
            .header("Authorization", format!("Bearer {}", session.access_token))
            .call(),
    )
}

pub(super) fn avatar(id: u64) -> Option<Vec<u8>> {
    let mut response = client()
        .get(format!(
            "https://avatars.githubusercontent.com/u/{id}?s=80&v=4"
        ))
        .call()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_vec()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Device {
        Device {
            device_code: "device".into(),
            user_code: "ABCD-EFGH".into(),
            verification_uri: VERIFY.into(),
            interval: 5,
            expires_in: 900,
        }
    }

    fn reply(json: &str) -> Reply {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn polling_respects_the_server_minimum_and_slow_down() {
        let mut pending = Pending::new(device(), Instant::now()).unwrap();
        assert_eq!(pending.code(), "ABCD-EFGH");
        assert_eq!(pending.delay(), Duration::from_secs(5));
        for (json, seconds) in [
            (r#"{"error":"authorization_pending"}"#, 5),
            (r#"{"error":"slow_down","interval":12}"#, 12),
            (r#"{"error":"slow_down"}"#, 17),
            (r#"{"error":"authorization_pending"}"#, 17),
        ] {
            assert!(pending.accept(reply(json)).unwrap().is_none());
            assert_eq!(pending.delay(), Duration::from_secs(seconds));
        }
        assert!(matches!(
            pending.accept(reply(r#"{"error":"access_denied"}"#)),
            Err(Error::Denied)
        ));
    }

    #[test]
    fn expired_codes_stop_before_network_access() {
        let mut pending = Pending::new(device(), Instant::now()).unwrap();
        pending.deadline = Instant::now();
        assert_eq!(pending.delay(), Duration::ZERO);
        assert!(matches!(pending.poll(), Err(Error::Expired)));
    }

    #[test]
    fn refuses_a_different_host_or_invalid_device_details() {
        for invalid in [
            Device {
                verification_uri: "https://example.org/".into(),
                ..device()
            },
            Device {
                user_code: "unexpected\ntext".into(),
                ..device()
            },
            Device {
                interval: 0,
                ..device()
            },
        ] {
            assert!(Pending::new(invalid, Instant::now()).is_err());
        }
    }

    #[test]
    fn accepts_only_public_profile_grants_with_refresh_tokens() {
        for scope in [
            "",
            "offline_access",
            "public_repo",
            "offline_access,repo",
            "user:email",
        ] {
            let json = serde_json::json!({"access_token":"test-access","refresh_token":"test-refresh","scope":scope,"expires_in":28800,"token_type":"bearer"});
            let result = reply(&json.to_string()).session();
            if matches!(scope, "" | "offline_access") {
                let session = result.unwrap();
                assert!(session.refresh_in() > Duration::ZERO);
                assert!(session.user_id.is_none());
            } else {
                assert!(matches!(result, Err(Error::Permissions)));
            }
        }
        assert!(matches!(
            reply(r#"{"error":"bad_refresh_token"}"#).session(),
            Err(Error::Expired)
        ));
    }
}
