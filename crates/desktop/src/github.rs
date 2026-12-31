//! One optional GitHub account per desktop profile. Only the OS vault stores tokens.
mod api;
use super::{Author, checkouts};
pub(crate) use api::VERIFY;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Network,
    Expired,
    Denied,
    Permissions,
    Storage,
    Busy,
}

impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Self::Network => "github.network",
            Self::Expired => "github.expired",
            Self::Denied => "github.denied",
            Self::Permissions => "github.permissions",
            Self::Storage => "github.storage",
            Self::Busy => "github.busy",
        }
    }
}
type Result<T> = std::result::Result<T, Error>;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    user_id: Option<u64>,
}

impl Session {
    fn refresh_in(&self) -> Duration {
        Duration::from_secs(self.expires_at.saturating_sub(now() + 60))
    }
}

#[derive(Deserialize)]
pub(crate) struct User {
    id: u64,
    pub login: String,
}

impl User {
    pub fn profile_url(&self) -> String {
        format!("https://github.com/{}", self.login)
    }

    pub fn credit(&self) -> Option<Author> {
        Author::new(
            &self.login,
            &format!("{}+{}@users.noreply.github.com", self.id, self.login),
        )
    }
}

// The length of this lock file tells us whether to consult the vault on startup.
// Never prompt offline editors to unlock their keyring before they choose sign-in.
const MARKER: &str = "github-session.lock";
pub(crate) fn remembered() -> bool {
    checkouts::data_dir()
        .and_then(|d| fs::metadata(d.join(MARKER)).ok())
        .is_some_and(|m| m.len() != 0)
}

struct Vault {
    marker: File,
    entry: keyring::Entry,
}

fn lock(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir).map_err(|_| Error::Storage)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(MARKER))
        .map_err(|_| Error::Storage)?;
    file.try_lock().map_err(|_| Error::Busy)?;
    Ok(file)
}

impl Vault {
    fn open() -> Result<Self> {
        let marker = lock(&checkouts::data_dir().ok_or(Error::Storage)?)?;
        let entry = keyring::Entry::new("Lexmit", "github.com").map_err(|_| Error::Storage)?;
        Ok(Self { marker, entry })
    }

    fn load(&self) -> Result<Option<Session>> {
        match self.entry.get_secret() {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| Error::Expired),
            Err(keyring::Error::NoEntry) => {
                self.marker.set_len(0).map_err(|_| Error::Storage)?;
                Ok(None)
            }
            Err(_) => Err(Error::Storage),
        }
    }

    fn save(&self, session: &Session) -> Result<()> {
        let bytes = serde_json::to_vec(session).map_err(|_| Error::Storage)?;
        self.marker.set_len(1).map_err(|_| Error::Storage)?;
        self.entry.set_secret(&bytes).map_err(|_| Error::Storage)
    }

    fn forget(&self) -> Result<()> {
        match self.entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {
                self.marker.set_len(0).map_err(|_| Error::Storage)
            }
            Err(_) => Err(Error::Storage),
        }
    }
}

// A refresh rotates both credentials. Save the replacement before any further network
// request so a failed profile lookup cannot lose the only valid refresh token.
fn restore(
    mut session: Session,
    refresh: impl FnOnce(&Session) -> Result<Session>,
    save: impl FnOnce(&Session) -> Result<()>,
    profile: impl Fn(&Session) -> Result<User>,
) -> Result<(User, Duration)> {
    let user = if session.refresh_in().is_zero() {
        Err(Error::Expired)
    } else {
        profile(&session)
    };
    let user = match user {
        Err(Error::Expired) => {
            session = refresh(&session)?;
            save(&session)?;
            profile(&session)?
        }
        other => other?,
    };
    if session.user_id != Some(user.id) {
        return Err(Error::Expired);
    }
    Ok((user, session.refresh_in()))
}

pub(crate) enum Job {
    Begin,
    Poll(api::Pending),
    Finish(Session),
    Restore,
    Forget,
}

pub(crate) enum Update {
    SignedOut,
    Waiting(api::Pending),
    Approved(Session),
    SignedIn(User, Option<Vec<u8>>, Duration),
}

impl Job {
    pub fn run(self) -> Result<Update> {
        let (user, refresh_in) = match self {
            Job::Begin => return api::begin().map(Update::Waiting),
            Job::Poll(mut pending) => {
                return Ok(match pending.poll()? {
                    Some(session) => Update::Approved(session),
                    None => Update::Waiting(pending),
                });
            }
            Job::Finish(mut session) => {
                let user = api::profile(&session)?;
                session.user_id = Some(user.id);
                Vault::open()?.save(&session)?;
                (user, session.refresh_in())
            }
            Job::Restore => {
                let vault = Vault::open()?;
                let Some(session) = vault.load()? else {
                    return Ok(Update::SignedOut);
                };
                restore(session, api::refresh, |next| vault.save(next), api::profile)?
            }
            Job::Forget => {
                if remembered() {
                    Vault::open()?.forget()?;
                }
                return Ok(Update::SignedOut);
            }
        };
        let avatar = api::avatar(user.id);
        Ok(Update::SignedIn(user, avatar, refresh_in))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn session() -> Session {
        Session {
            access_token: "test-access".into(),
            refresh_token: "test-refresh".into(),
            user_id: Some(42),
            expires_at: now() + 28800,
        }
    }

    fn user() -> User {
        serde_json::from_str(r#"{"login":"translator","id":42,"email":"ignored@example.invalid"}"#)
            .unwrap()
    }

    #[test]
    fn profile_url_uses_the_public_login() {
        assert_eq!(user().profile_url(), "https://github.com/translator");
    }

    #[test]
    fn credit_uses_the_account_id_and_login_only() {
        let author = user().credit().unwrap();
        assert_eq!(author.name(), "translator");
        assert_eq!(author.email(), "42+translator@users.noreply.github.com");
    }

    #[test]
    fn sign_out_removes_the_vault_secret_and_leaves_local_work_alone() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        fs::write(&work, b"translation").unwrap();
        let credential = keyring_core::mock::Cred {
            specifiers: ("test".into(), "account".into()),
            inner: Default::default(),
        };
        let vault = Vault {
            marker: lock(dir.path()).unwrap(),
            entry: keyring::Entry {
                inner: keyring_core::Entry::new_with_credential(std::sync::Arc::new(credential)),
            },
        };
        assert_eq!(lock(dir.path()).unwrap_err(), Error::Busy);
        assert!(vault.load().unwrap().is_none());
        vault.save(&session()).unwrap();
        assert_eq!(vault.load().unwrap().unwrap().user_id, Some(42));
        assert_eq!(vault.marker.metadata().unwrap().len(), 1);
        vault.forget().unwrap();
        assert_eq!(vault.marker.metadata().unwrap().len(), 0);
        assert!(vault.load().unwrap().is_none());
        vault.forget().unwrap();
        assert_eq!(fs::read(work).unwrap(), b"translation");
    }

    #[test]
    fn refresh_saves_the_rotated_pair_before_looking_up_the_profile() {
        let saved = Cell::new(false);
        let old = Session {
            expires_at: 0,
            ..session()
        };
        let result = restore(
            old,
            |_| {
                Ok(Session {
                    refresh_token: "replacement".into(),
                    ..session()
                })
            },
            |s| {
                assert_eq!(s.refresh_token, "replacement");
                saved.set(true);
                Ok(())
            },
            |_| {
                assert!(saved.get());
                Err(Error::Network)
            },
        );
        assert!(matches!(result, Err(Error::Network)));
        assert!(saved.get());
    }

    #[test]
    fn unauthorized_profile_refreshes_once_and_rechecks_account_id() {
        let calls = Cell::new(0);
        let result = restore(
            session(),
            |_| Ok(session()),
            |_| Ok(()),
            |_| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    Err(Error::Expired)
                } else {
                    Ok(User { id: 43, ..user() })
                }
            },
        );
        assert!(matches!(result, Err(Error::Expired)));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn active_sessions_do_not_rotate_on_restart_or_network_errors() {
        let active = restore(session(), |_| panic!(), |_| panic!(), |_| Ok(user())).unwrap();
        assert_eq!(active.0.id, 42);
        let offline = restore(
            session(),
            |_| panic!(),
            |_| panic!(),
            |_| Err(Error::Network),
        );
        assert!(matches!(offline, Err(Error::Network)));
    }
}
