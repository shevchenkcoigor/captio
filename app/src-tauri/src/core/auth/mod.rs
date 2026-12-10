//! What the logins of all networks share: the secret store, the callback server and the token requests.

pub mod login;
pub mod loopback;
#[cfg(test)]
pub mod testing;

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use ureq::tls::{RootCerts, TlsConfig};

/// For a token request. Long, because giving up on a refresh that was already performed loses the login.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
/// For the requests the app can do without (name, revoke): the user is waiting.
pub const OPTIONAL_TIMEOUT: Duration = Duration::from_secs(10);
/// 32 bytes are 43 base64url characters, the shortest PKCE verifier allowed (RFC 7636).
const RANDOM_BYTES: usize = 32;

/// Makes an error reach the frontend as the message for the user.
macro_rules! serialize_as_message {
    ($error:ty) => {
        impl serde::Serialize for $error {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }
    };
}
pub(crate) use serialize_as_message;

/// Why the secret store failed, in the words of the platform.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

/// Holds one secret blob: the OS keychain in the app, memory in tests.
pub trait TokenStore: Send + Sync {
    /// `None` when nothing is stored.
    ///
    /// # Errors
    /// The store cannot be read.
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError>;

    /// Replaces the blob in one write.
    ///
    /// # Errors
    /// The store cannot be written.
    fn save(&self, blob: &[u8]) -> Result<(), StoreError>;

    /// Succeeds when nothing is stored.
    ///
    /// # Errors
    /// The blob cannot be removed.
    fn delete(&self) -> Result<(), StoreError>;
}

/// A store that forgets everything on exit.
#[cfg(any(test, feature = "e2e"))]
#[derive(Default)]
pub struct MemoryStore(Mutex<Option<Vec<u8>>>);

#[cfg(any(test, feature = "e2e"))]
impl TokenStore for MemoryStore {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(lock(&self.0).clone())
    }

    fn save(&self, blob: &[u8]) -> Result<(), StoreError> {
        *lock(&self.0) = Some(blob.to_vec());
        Ok(())
    }

    fn delete(&self) -> Result<(), StoreError> {
        *lock(&self.0) = None;
        Ok(())
    }
}

/// Opens a URL in a browser. It must return without waiting for the login, which is answered after it returns.
pub type Opener = Box<dyn Fn(&str) -> std::io::Result<()> + Send + Sync>;

/// None of the guarded values can be left half-changed by a panic.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Unix seconds.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// An unguessable value for a URL; `None` when the system gives no randomness.
pub fn random() -> Option<String> {
    let mut bytes = [0u8; RANDOM_BYTES];
    getrandom::fill(&mut bytes).ok()?;
    Some(URL_SAFE_NO_PAD.encode(bytes))
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TOKEN_TIMEOUT))
        .http_status_as_error(false)
        // a redirect must not carry a token anywhere else
        .max_redirects(0)
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// OAuth error codes are short lowercase words; anything else is not repeated to the user.
pub fn sanitized(code: &str) -> Option<String> {
    let word = !code.is_empty() && code.len() <= 40 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    word.then(|| code.to_owned())
}

/// A successful token answer. Not `Debug`, so that it cannot be printed.
#[derive(Deserialize)]
pub struct Grant {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// No answer.
    Network,
    Status {
        status: u16,
        code: Option<String>,
    },
    /// Success status with a body that is not a grant.
    Malformed,
}

impl Failure {
    /// Whether the answer says the refresh token is no good, as opposed to being unable to answer now.
    pub fn refuses_token(&self) -> bool {
        match self {
            Self::Status { status: 400 | 401, .. } => true,
            Self::Status { status, code } => {
                *status < 500 && *status != 429 && code.as_deref() == Some("invalid_grant")
            }
            Self::Network | Self::Malformed => false,
        }
    }
}

/// Reads the answer to a token request. `error_code` takes from the body of a refusal what may be repeated to
/// the user.
pub fn read_grant(
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    error_code: impl FnOnce(&str) -> Option<String>,
) -> Result<Grant, Failure> {
    let mut response = sent.map_err(|_| Failure::Network)?;
    let status = response.status();
    let body = response.body_mut().read_to_string().map_err(|_| Failure::Network)?;
    if !status.is_success() {
        return Err(Failure::Status { status: status.as_u16(), code: error_code(&body) });
    }
    serde_json::from_str::<Grant>(&body).ok().filter(|grant| !grant.access_token.is_empty()).ok_or(Failure::Malformed)
}

/// Settings that are not secret. A missing or damaged file only means typing them again.
pub fn read_settings<T: Default + DeserializeOwned>(dir: &Path, file: &str) -> T {
    std::fs::read(dir.join(file)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// # Errors
/// The directory or the file cannot be written.
pub fn write_settings(dir: &Path, file: &str, settings: &impl Serialize) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec(settings)?;
    let partial = dir.join(format!("{file}.part"));
    std::fs::write(&partial, bytes)?;
    std::fs::rename(partial, dir.join(file))
}
