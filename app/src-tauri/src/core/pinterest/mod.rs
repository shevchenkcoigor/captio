//! The Pinterest account: login (OAuth 2.0 with the user's own app and its secret), the stored tokens and their
//! refresh.
//!
//! Every call here blocks. No secret, code or token goes into an error message or a log.

mod oauth;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::core::auth::loopback::{self, Loopback};
use crate::core::auth::{Failure, Grant, Opener, StoreError, TokenStore, lock, now};

/// Where a user creates the app that gives an App ID and a secret key.
pub const CONSOLE_URL: &str = "https://developers.pinterest.com/apps/";

/// Registered by every user in their Pinterest app. Pinterest compares the redirect URI exactly, so the port
/// cannot move.
const CALLBACK_PORT: u16 = 8766;
/// Time for a person to sign in to Pinterest and approve; the message of [`Error::TimedOut`] names it.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const DAY_SECS: u64 = 24 * 60 * 60;
/// An access token lives 30 days, the refresh token 60 days from the last refresh. Refreshing once the access
/// token is a day old keeps the login of anyone who opens the app at least every other month.
const REFRESH_AHEAD_SECS: u64 = 29 * DAY_SECS;
/// A token with less life than this is not handed out when it cannot be refreshed.
const EXPIRY_MARGIN_SECS: u64 = 5 * 60;
/// Far above a real App ID or secret key; only stops a pasted document.
const MAX_CREDENTIAL: usize = 256;
const SETTINGS_FILE: &str = "pinterest.json";

/// Messages are shown to the user as they are.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Введите App ID.")]
    EmptyAppId,
    #[error("App ID содержит недопустимые символы. Скопируйте его с developers.pinterest.com целиком.")]
    InvalidAppId,
    #[error("Введите App secret key.")]
    MissingSecret,
    #[error("App secret key содержит недопустимые символы. Скопируйте его целиком.")]
    InvalidSecret,
    #[error("Порт {0} занят другой программой. Закройте её и попробуйте снова.")]
    PortBusy(u16),
    #[error("Не удалось открыть порт {0} для ответа Pinterest: {1}")]
    Listen(u16, std::io::Error),
    /// The cause is left out of the message: it can repeat the whole login URL.
    #[error("Не удалось открыть браузер.")]
    Browser(std::io::Error),
    #[error("Вы отклонили доступ на странице Pinterest.")]
    Denied,
    #[error("Вход отменён.")]
    Cancelled,
    #[error("Время ожидания входа истекло (5 минут). Попробуйте снова.")]
    TimedOut,
    #[error("Pinterest отклонил вход ({0}). Проверьте App ID, App secret key и настройки приложения.")]
    Rejected(String),
    #[error("Нет связи с Pinterest. Проверьте подключение к интернету и попробуйте снова.")]
    Network,
    #[error("Pinterest не выполнил запрос (HTTP {0}). Попробуйте позже.")]
    Unavailable(u16),
    #[error("Pinterest прислал непонятный ответ. Попробуйте позже.")]
    BadResponse,
    #[error("Не удалось обратиться к связке ключей: {0}")]
    Keychain(#[from] StoreError),
    #[error("Не удалось сохранить настройки: {0}")]
    Settings(std::io::Error),
    #[error("Аккаунт Pinterest не подключён.")]
    NotConnected,
    #[error("Доступ к Pinterest истёк, подключите аккаунт снова.")]
    ReconnectRequired,
    #[error("Внутренняя ошибка приложения.")]
    Internal,
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl From<loopback::Error> for Error {
    fn from(error: loopback::Error) -> Self {
        match error {
            loopback::Error::PortBusy(port) => Self::PortBusy(port),
            loopback::Error::Listen(port, cause) => Self::Listen(port, cause),
            loopback::Error::Denied => Self::Denied,
            loopback::Error::Cancelled => Self::Cancelled,
            loopback::Error::TimedOut => Self::TimedOut,
            loopback::Error::Rejected(code) => Self::Rejected(code),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub user_account: String,
}

impl Endpoints {
    pub fn real() -> Self {
        Self {
            authorize: "https://www.pinterest.com/oauth/".into(),
            token: "https://api.pinterest.com/v5/oauth/token".into(),
            user_account: "https://api.pinterest.com/v5/user_account".into(),
        }
    }

    /// A stand-in for Pinterest. Does not exist in a normal build.
    #[cfg(any(test, feature = "e2e"))]
    pub fn at(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            authorize: format!("{base}/oauth/"),
            token: format!("{base}/v5/oauth/token"),
            user_account: format!("{base}/v5/user_account"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub endpoints: Endpoints,
    /// 0 takes any free port (tests only: Pinterest accepts just the registered one).
    pub port: u16,
    pub login_timeout: Duration,
    /// Where the App ID, which is not secret, is kept.
    pub data_dir: PathBuf,
}

impl Config {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { endpoints: Endpoints::real(), port: CALLBACK_PORT, login_timeout: LOGIN_TIMEOUT, data_dir }
    }
}

/// Where the secrets are kept.
/// The tokens take two entries: Pinterest does not document their length, and Windows allows 2560 bytes in one.
pub struct Stores {
    /// The app's secret key with its App ID. Outlives a disconnect.
    pub app: Box<dyn TokenStore>,
    /// Everything about the login but the access token.
    pub tokens: Box<dyn TokenStore>,
    pub access: Box<dyn TokenStore>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub app_id: String,
    pub callback_url: String,
    /// A secret key for `app_id` is stored, so a login may leave it empty.
    pub has_secret: bool,
    pub connected: bool,
    pub username: Option<String>,
}

/// One login, from [`Account::begin_connect`] to [`Account::finish_connect`].
pub struct Attempt {
    app_id: String,
    /// `None` takes the stored one.
    app_secret: Option<String>,
    cancelled: Arc<AtomicBool>,
}

impl Attempt {
    fn check(&self) -> Result<(), Error> {
        if self.cancelled.load(Ordering::SeqCst) { Err(Error::Cancelled) } else { Ok(()) }
    }
}

/// Not `Debug`, so that it cannot be printed.
#[derive(Clone, Serialize, Deserialize)]
struct Credentials {
    app_id: String,
    app_secret: String,
}

/// What [`Stores::tokens`] holds. Not `Debug`, so that it cannot be printed.
#[derive(Serialize, Deserialize)]
struct Record {
    /// The app that issued the pair: a refresh needs it even after the user types another one.
    #[serde(flatten)]
    app: Credentials,
    refresh: String,
    /// Tells whether the other entry holds the access token of this refresh token.
    access_digest: String,
    /// Unix seconds.
    expires_at: u64,
    username: Option<String>,
}

/// The two entries of a login put together.
struct Tokens {
    app: Credentials,
    access: String,
    refresh: String,
    expires_at: u64,
    username: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    app_id: String,
}

pub struct Account {
    config: Config,
    stores: Stores,
    open_url: Opener,
    http: ureq::Agent,
    /// Held for every change of the stored tokens. Contains a rotated pair that could not be saved yet:
    /// Pinterest has replaced the stored one, so this is the only copy.
    unsaved: Mutex<Option<Tokens>>,
    /// Cancel flag of the newest login.
    latest: Mutex<Arc<AtomicBool>>,
    /// Held while a login listens for its callback, so there is never a second listener.
    listening: Mutex<()>,
}

impl Account {
    pub fn new(config: Config, stores: Stores, open_url: Opener) -> Self {
        Self {
            config,
            stores,
            open_url,
            http: crate::core::auth::agent(),
            unsaved: Mutex::default(),
            latest: Mutex::default(),
            listening: Mutex::default(),
        }
    }

    /// What is known locally; makes no network request.
    ///
    /// # Errors
    /// The store cannot be read.
    pub fn status(&self) -> Result<Status, Error> {
        let record = self.record()?;
        let app_id = self.app_id();
        let has_secret = self.stored_app()?.is_some_and(|app| app.app_id == app_id);
        Ok(Status {
            app_id,
            callback_url: loopback::localhost_callback_url(self.config.port),
            has_secret,
            connected: record.is_some(),
            username: record.and_then(|record| record.username),
        })
    }

    /// [`Self::status`] after renewing the access if it is due, for the start of the app.
    ///
    /// # Errors
    /// Pinterest refused the refresh token (the tokens are removed), or the store cannot be read at all. Any
    /// other failure of the refresh leaves the account connected.
    pub fn check(&self) -> Result<Status, Error> {
        let before = self.status()?;
        if !before.connected {
            return Ok(before);
        }
        match self.access_token() {
            Err(Error::ReconnectRequired) => Err(Error::ReconnectRequired),
            // nothing else says the login is lost; whatever needs the token next reports it
            Ok(_) | Err(_) => Ok(self.status().unwrap_or(before)),
        }
    }

    /// Saves the App ID and cancels the login that is still pending, if any. Returns at once, so a
    /// [`Self::cancel_connect`] that follows always finds this attempt. An empty `app_secret` means the stored
    /// one.
    ///
    /// # Errors
    /// The App ID is empty, a value is malformed, or the App ID cannot be saved.
    pub fn begin_connect(&self, app_id: &str, app_secret: &str) -> Result<Attempt, Error> {
        let (app_id, app_secret) = (app_id.trim(), app_secret.trim());
        if app_id.is_empty() {
            return Err(Error::EmptyAppId);
        }
        // a colon would end the user name of HTTP Basic early
        if !is_credential(app_id) || app_id.contains(':') {
            return Err(Error::InvalidAppId);
        }
        if !app_secret.is_empty() && !is_credential(app_secret) {
            return Err(Error::InvalidSecret);
        }
        self.save_app_id(app_id).map_err(Error::Settings)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        std::mem::replace(&mut *lock(&self.latest), Arc::clone(&cancelled)).store(true, Ordering::SeqCst);
        let app_secret = (!app_secret.is_empty()).then(|| app_secret.to_owned());
        Ok(Attempt { app_id: app_id.to_owned(), app_secret, cancelled })
    }

    /// Keeps the secret key, opens the browser, waits for Pinterest to call back and stores the tokens. Blocks
    /// for as long as the user takes.
    ///
    /// # Errors
    /// No secret key for this App ID, the user denied or cancelled, nothing came in time, the port is busy, or
    /// Pinterest or the store failed.
    pub fn finish_connect(&self, attempt: Attempt) -> Result<Status, Error> {
        let state = crate::core::auth::random().ok_or(Error::Internal)?;
        let (app, code, redirect_uri) = {
            // a cancelled login lets go of this within one poll
            let _listening = lock(&self.listening);
            attempt.check()?;
            let app = self.credentials(&attempt)?;
            let loopback = Loopback::bind_localhost(self.config.port)?;
            let redirect_uri = loopback::localhost_callback_url(loopback.port());
            let url = oauth::authorize_url(&self.config.endpoints, &app.app_id, &redirect_uri, &state)?;
            (self.open_url)(&url).map_err(Error::Browser)?;
            let code = loopback.wait(&state, self.config.login_timeout, &attempt.cancelled)?;
            (app, code, redirect_uri)
        };
        attempt.check()?;

        let grant =
            oauth::exchange(&self.http, &self.config.endpoints, &app, &code, &redirect_uri).map_err(login_error)?;
        let Grant { access_token, refresh_token, expires_in } = grant;
        let Some(refresh) = refresh_token else {
            return Err(Error::Rejected("нет refresh token".into()));
        };
        let mut tokens =
            Tokens { app, access: access_token, refresh, expires_at: now().saturating_add(expires_in), username: None };
        // asked once per login, which stands without the name
        if attempt.check().is_ok() {
            tokens.username = oauth::username(&self.http, &self.config.endpoints, &tokens.access);
        }

        {
            let mut unsaved = lock(&self.unsaved);
            // checked under the lock: a disconnect sets the flag before it takes the lock
            attempt.check()?;
            // The record last: if either write fails, an earlier login is still there and renews its access.
            self.save_access(&tokens)?;
            if let Err(error) = self.save_record(&tokens) {
                // without a login the app offers no disconnect, so no token may stay behind
                if matches!(self.record(), Ok(None)) {
                    drop(self.stores.access.delete());
                }
                return Err(error);
            }
            *unsaved = None;
        }
        Ok(Status {
            app_id: tokens.app.app_id,
            callback_url: loopback::localhost_callback_url(self.config.port),
            has_secret: true,
            connected: true,
            username: tokens.username,
        })
    }

    /// Makes the pending login fail with [`Error::Cancelled`] and free the port. Does nothing without one.
    pub fn cancel_connect(&self) {
        lock(&self.latest).store(true, Ordering::SeqCst);
    }

    /// Removes the tokens. The App ID and the secret key stay. Pinterest is not told: it revokes only the
    /// tokens of system users.
    ///
    /// # Errors
    /// The tokens cannot be removed from the store.
    pub fn disconnect(&self) -> Result<Status, Error> {
        self.cancel_connect();
        {
            let mut unsaved = lock(&self.unsaved);
            self.delete_tokens()?;
            *unsaved = None;
        }
        self.status()
    }

    /// A token that is valid for a while yet. The only place that refreshes: Pinterest replaces the refresh
    /// token, so two refreshes of one token, or a lost answer, can end the login.
    ///
    /// # Errors
    /// Not connected; Pinterest refused the refresh token (the tokens are removed); a new pair cannot be saved;
    /// or the token has expired and Pinterest, the network or the store failed (the tokens are kept).
    pub fn access_token(&self) -> Result<String, Error> {
        let mut unsaved = lock(&self.unsaved);
        if let Some(tokens) = unsaved.as_ref() {
            self.save(tokens)?;
            *unsaved = None;
        }
        // read under the lock: whoever held it before may have refreshed
        let Some(tokens) = self.load()? else { return Err(Error::NotConnected) };
        if tokens.expires_at > now().saturating_add(REFRESH_AHEAD_SECS) {
            return Ok(tokens.access);
        }
        // the refresh is early, so a failure that keeps the tokens need not stop the caller
        let usable = tokens.expires_at > now().saturating_add(EXPIRY_MARGIN_SECS);
        let or_current = |error: Error, current: String| if usable { Ok(current) } else { Err(error) };
        // a store that cannot be written must be found out before Pinterest replaces the stored token
        if let Err(error) = self.save(&tokens) {
            return or_current(error, tokens.access);
        }
        let grant = match oauth::refresh(&self.http, &self.config.endpoints, &tokens.app, &tokens.refresh) {
            Ok(grant) => grant,
            Err(failure) if failure.refuses_token() => {
                // the user must hear this even if the dead pair cannot be removed; a new login replaces it
                drop(self.delete_tokens());
                return Err(Error::ReconnectRequired);
            }
            Err(failure) => return or_current(refresh_error(failure), tokens.access),
        };
        let new = Tokens {
            access: grant.access_token,
            refresh: grant.refresh_token.unwrap_or(tokens.refresh),
            expires_at: now().saturating_add(grant.expires_in),
            ..tokens
        };
        if let Err(error) = self.save(&new) {
            *unsaved = Some(new);
            return Err(error);
        }
        Ok(new.access)
    }

    /// The app to log in with. A typed secret key is kept at once, so that a failed login need not ask again.
    fn credentials(&self, attempt: &Attempt) -> Result<Credentials, Error> {
        let app_id = attempt.app_id.clone();
        if let Some(app_secret) = attempt.app_secret.clone() {
            let app = Credentials { app_id, app_secret };
            let blob = serde_json::to_vec(&app).map_err(|_| Error::Internal)?;
            self.stores.app.save(&blob)?;
            return Ok(app);
        }
        self.stored_app()?.filter(|app| app.app_id == app_id).ok_or(Error::MissingSecret)
    }

    fn stored_app(&self) -> Result<Option<Credentials>, Error> {
        Ok(self.stores.app.load()?.and_then(|blob| serde_json::from_slice(&blob).ok()))
    }

    /// A blob that cannot be parsed counts as nothing: only a new login can help.
    fn record(&self) -> Result<Option<Record>, Error> {
        Ok(self.stores.tokens.load()?.and_then(|blob| serde_json::from_slice(&blob).ok()))
    }

    /// An access token that is missing or belongs to another pair counts as expired.
    fn load(&self) -> Result<Option<Tokens>, Error> {
        let Some(record) = self.record()? else { return Ok(None) };
        let access = self
            .stores
            .access
            .load()?
            .and_then(|blob| String::from_utf8(blob).ok())
            .filter(|access| digest(access) == record.access_digest);
        let expires_at = if access.is_some() { record.expires_at } else { 0 };
        Ok(Some(Tokens {
            app: record.app,
            access: access.unwrap_or_default(),
            refresh: record.refresh,
            expires_at,
            username: record.username,
        }))
    }

    /// The record first: after a refresh, its new refresh token is the part that cannot be had again.
    fn save(&self, tokens: &Tokens) -> Result<(), Error> {
        self.save_record(tokens)?;
        self.save_access(tokens)
    }

    fn save_record(&self, tokens: &Tokens) -> Result<(), Error> {
        let record = Record {
            app: tokens.app.clone(),
            refresh: tokens.refresh.clone(),
            access_digest: digest(&tokens.access),
            expires_at: tokens.expires_at,
            username: tokens.username.clone(),
        };
        let blob = serde_json::to_vec(&record).map_err(|_| Error::Internal)?;
        Ok(self.stores.tokens.save(&blob)?)
    }

    fn save_access(&self, tokens: &Tokens) -> Result<(), Error> {
        // empty only when `load` found none for this pair
        if tokens.access.is_empty() {
            return Ok(());
        }
        Ok(self.stores.access.save(tokens.access.as_bytes())?)
    }

    /// The access token first: while it cannot be removed, the account stays connected and can be disconnected.
    fn delete_tokens(&self) -> Result<(), Error> {
        self.stores.access.delete()?;
        Ok(self.stores.tokens.delete()?)
    }

    fn app_id(&self) -> String {
        // a missing or damaged file only means typing the App ID again
        std::fs::read(self.config.data_dir.join(SETTINGS_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
            .unwrap_or_default()
            .app_id
    }

    fn save_app_id(&self, app_id: &str) -> std::io::Result<()> {
        let dir = &self.config.data_dir;
        std::fs::create_dir_all(dir)?;
        let bytes = serde_json::to_vec(&Settings { app_id: app_id.to_owned() })?;
        let partial = dir.join(format!("{SETTINGS_FILE}.part"));
        std::fs::write(&partial, bytes)?;
        std::fs::rename(partial, dir.join(SETTINGS_FILE))
    }
}

fn is_credential(value: &str) -> bool {
    value.len() <= MAX_CREDENTIAL && value.bytes().all(|byte| byte.is_ascii_graphic())
}

fn digest(access: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(access.as_bytes()))
}

fn login_error(failure: Failure) -> Error {
    match failure {
        Failure::Network => Error::Network,
        Failure::Status { status, .. } if status == 429 || status >= 500 => Error::Unavailable(status),
        Failure::Status { status, code: Some(code) } => Error::Rejected(format!("HTTP {status}, {code}")),
        Failure::Status { status, code: None } => Error::Rejected(format!("HTTP {status}")),
        Failure::Malformed => Error::BadResponse,
    }
}

/// For the failures that keep the tokens.
fn refresh_error(failure: Failure) -> Error {
    match failure {
        Failure::Network => Error::Network,
        Failure::Status { status, .. } => Error::Unavailable(status),
        Failure::Malformed => Error::BadResponse,
    }
}
