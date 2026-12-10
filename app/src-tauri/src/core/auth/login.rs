//! The part of a browser login that is the same for every network: only the newest attempt goes on, one at a
//! time listens for the answer, and why it can fail.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::loopback::Loopback;
use super::{Failure, Opener, lock};

/// Why a login or a token request failed. Each network words these for the user itself.
#[derive(Debug)]
pub enum LoginError {
    PortBusy(u16),
    Listen(u16, std::io::Error),
    Browser(std::io::Error),
    Denied,
    Cancelled,
    TimedOut,
    /// What the network said, safe to show.
    Rejected(String),
    Network,
    Unavailable(u16),
    BadResponse,
}

impl Failure {
    /// What a failed code exchange means.
    pub fn at_login(self) -> LoginError {
        match self {
            Self::Network => LoginError::Network,
            Self::Status { status, .. } if status == 429 || status >= 500 => LoginError::Unavailable(status),
            Self::Status { status, code: Some(code) } => LoginError::Rejected(format!("HTTP {status}, {code}")),
            Self::Status { status, code: None } => LoginError::Rejected(format!("HTTP {status}")),
            Self::Malformed => LoginError::BadResponse,
        }
    }

    /// What a failed refresh means when it keeps the tokens.
    pub fn at_refresh(self) -> LoginError {
        match self {
            Self::Network => LoginError::Network,
            Self::Status { status, .. } => LoginError::Unavailable(status),
            Self::Malformed => LoginError::BadResponse,
        }
    }
}

/// Cancels the attempt in `latest` and puts a new one there. Returns its cancel flag.
pub fn begin(latest: &Mutex<Arc<AtomicBool>>) -> Arc<AtomicBool> {
    let cancelled = Arc::new(AtomicBool::new(false));
    std::mem::replace(&mut *lock(latest), Arc::clone(&cancelled)).store(true, Ordering::SeqCst);
    cancelled
}

pub fn cancel(latest: &Mutex<Arc<AtomicBool>>) {
    lock(latest).store(true, Ordering::SeqCst);
}

/// # Errors
/// The attempt was cancelled.
pub fn check(cancelled: &AtomicBool) -> Result<(), LoginError> {
    if cancelled.load(Ordering::SeqCst) { Err(LoginError::Cancelled) } else { Ok(()) }
}

/// Opens the login page and waits for the code. `prepare` gives the callback server, the URL of that page and
/// whatever the caller needs afterwards. It runs under `listening`, so that there is never a second listener;
/// a cancelled attempt lets go of it within one poll.
///
/// # Errors
/// The attempt was cancelled or denied, nothing came in time, the browser did not open, or `prepare` failed.
pub fn wait_for_code<T, E: From<LoginError>>(
    listening: &Mutex<()>,
    cancelled: &AtomicBool,
    state: &str,
    timeout: Duration,
    open_url: &Opener,
    prepare: impl FnOnce() -> Result<(Loopback, String, T), E>,
) -> Result<(String, T), E> {
    let _listening = lock(listening);
    check(cancelled)?;
    let (loopback, url, kept) = prepare()?;
    open_url(&url).map_err(LoginError::Browser)?;
    Ok((loopback.wait(state, timeout, cancelled)?, kept))
}

/// Takes the lock on a login's tokens, first writing the rotated pair that could not be saved before.
///
/// # Errors
/// That pair still cannot be saved.
pub fn lock_saved<T, E>(
    unsaved: &Mutex<Option<T>>,
    save: impl FnOnce(&T) -> Result<(), E>,
) -> Result<MutexGuard<'_, Option<T>>, E> {
    let mut unsaved = lock(unsaved);
    if let Some(tokens) = unsaved.as_ref() {
        save(tokens)?;
        *unsaved = None;
    }
    Ok(unsaved)
}

/// The status of an account after renewing its access, for the start of the app. Only an error for which `lost`
/// holds is reported: nothing else says the login is lost, and whatever needs the token next reports it.
///
/// # Errors
/// The login is lost, or the status cannot be read at all.
pub fn checked_status<S, E>(
    status: impl Fn() -> Result<S, E>,
    connected: impl FnOnce(&S) -> bool,
    renew: impl FnOnce() -> Result<String, E>,
    lost: impl FnOnce(&E) -> bool,
) -> Result<S, E> {
    let before = status()?;
    if !connected(&before) {
        return Ok(before);
    }
    match renew() {
        Err(error) if lost(&error) => Err(error),
        Ok(_) | Err(_) => Ok(status().unwrap_or(before)),
    }
}
