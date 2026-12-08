//! The X account: login (OAuth 2.0 with PKCE as a public client), the stored tokens, their refresh and posting.
//!
//! Every call here blocks. No code, verifier or token goes into an error message or a log.

mod loopback;
mod oauth;
mod post;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize, Serializer};

use loopback::Loopback;
use oauth::{Failure, Grant};
pub use post::{Post, has_link};

/// The developer console, where a user creates the app that gives a Client ID.
pub const CONSOLE_URL: &str = "https://console.x.com";

/// Registered by every user in their X app. X compares the callback URL exactly, so the port cannot move.
const CALLBACK_PORT: u16 = 8765;
/// Time for a person to sign in to X and approve; the message of [`Error::TimedOut`] names it.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// A token is replaced this long before it expires (it lives two hours), so it cannot die during a request.
const REFRESH_AHEAD_SECS: u64 = 5 * 60;
/// Far above a real Client ID (about 35 characters); only stops a pasted document.
const MAX_CLIENT_ID: usize = 256;
/// For `POST /2/tweets`: giving up early leaves the user not knowing whether the post exists.
const POST_TIMEOUT: Duration = Duration::from_secs(60);
/// The connection id of tokens stored before there was one. A later login gets a random id, never this.
const FIRST_CONNECTION: &str = "first";
const SETTINGS_FILE: &str = "x.json";

/// Messages are shown to the user as they are.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Введите Client ID.")]
    EmptyClientId,
    #[error("Client ID содержит недопустимые символы. Скопируйте его из консоли X целиком.")]
    InvalidClientId,
    #[error("Порт {0} занят другой программой. Закройте её и попробуйте снова.")]
    PortBusy(u16),
    #[error("Не удалось открыть порт {0} для ответа X: {1}")]
    Listen(u16, std::io::Error),
    /// The cause is left out of the message: it can repeat the whole login URL.
    #[error("Не удалось открыть браузер.")]
    Browser(std::io::Error),
    #[error("Вы отклонили доступ на странице X.")]
    Denied,
    #[error("Вход отменён.")]
    Cancelled,
    #[error("Время ожидания входа истекло (5 минут). Попробуйте снова.")]
    TimedOut,
    #[error("X отклонил вход ({0}). Проверьте Client ID и настройки приложения в консоли X.")]
    Rejected(String),
    #[error("Нет связи с X. Проверьте подключение к интернету и попробуйте снова.")]
    Network,
    #[error("X не выполнил запрос (HTTP {0}). Попробуйте позже.")]
    Unavailable(u16),
    #[error("X прислал непонятный ответ. Попробуйте позже.")]
    BadResponse,
    #[error("Не удалось обратиться к связке ключей: {0}")]
    Keychain(#[from] StoreError),
    #[error("Не удалось сохранить настройки: {0}")]
    Settings(std::io::Error),
    #[error("Аккаунт X не подключён.")]
    NotConnected,
    #[error("Доступ к X истёк, подключите аккаунт снова.")]
    ReconnectRequired,
    #[error("Добавьте текст или изображение.")]
    EmptyPost,
    #[error("Не удалось прочитать изображение.")]
    UnreadableImage,
    #[error("Подходят только изображения JPG, PNG, WEBP или GIF.")]
    UnsupportedImage,
    #[error("Изображение больше 5 МБ.")]
    ImageTooLarge,
    #[error("Публикация уже идёт. Дождитесь её окончания.")]
    PublishInProgress,
    #[error("Аккаунт X сменился после подтверждения. Пост не опубликован: проверьте аккаунт и отправьте снова.")]
    AccountChanged,
    #[error("X не смог обработать изображение. Пост не опубликован.")]
    MediaFailed,
    #[error("X слишком долго обрабатывает изображение. Пост не опубликован, попробуйте позже.")]
    MediaNotReady,
    #[error("X не принял доступ к аккаунту. Отключите аккаунт и подключите его снова.")]
    AccessRejected,
    #[error("На счёте X API нет кредитов. Пополните баланс в консоли X.")]
    NoCredits,
    /// Seconds to wait, when X said.
    #[error("X ограничил частоту запросов. {}", post::retry_hint(*.0))]
    RateLimited(Option<u64>),
    #[error("X отклонил публикацию: {0}")]
    Refused(String),
    /// The request may have reached X, so it must not be repeated without looking.
    #[error("X не подтвердил публикацию. Пост, возможно, уже опубликован: проверьте X, прежде чем отправлять снова.")]
    PostUnconfirmed,
    #[error("Некорректный номер поста.")]
    InvalidPostId,
    #[error("Внутренняя ошибка приложения.")]
    Internal,
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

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

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    pub me: String,
    pub media_upload: String,
    pub tweets: String,
}

impl Endpoints {
    pub fn real() -> Self {
        Self {
            authorize: "https://x.com/i/oauth2/authorize".into(),
            token: "https://api.x.com/2/oauth2/token".into(),
            revoke: "https://api.x.com/2/oauth2/revoke".into(),
            me: "https://api.x.com/2/users/me".into(),
            media_upload: "https://api.x.com/2/media/upload".into(),
            tweets: "https://api.x.com/2/tweets".into(),
        }
    }

    /// A stand-in for X. Does not exist in a normal build.
    #[cfg(any(test, feature = "e2e"))]
    pub fn at(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            authorize: format!("{base}/i/oauth2/authorize"),
            token: format!("{base}/2/oauth2/token"),
            revoke: format!("{base}/2/oauth2/revoke"),
            me: format!("{base}/2/users/me"),
            media_upload: format!("{base}/2/media/upload"),
            tweets: format!("{base}/2/tweets"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub endpoints: Endpoints,
    /// 0 takes any free port (tests only: X accepts just the registered one).
    pub port: u16,
    pub login_timeout: Duration,
    /// How long to wait for the answer to a new post.
    pub post_timeout: Duration,
    /// Where the Client ID, which is not secret, is kept.
    pub data_dir: PathBuf,
}

impl Config {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            endpoints: Endpoints::real(),
            port: CALLBACK_PORT,
            login_timeout: LOGIN_TIMEOUT,
            post_timeout: POST_TIMEOUT,
            data_dir,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub client_id: String,
    pub callback_url: String,
    pub connected: bool,
    pub username: Option<String>,
    /// Names one login: the same through refreshes, new after the account is connected again.
    pub connection_id: Option<String>,
}

/// One login, from [`Account::begin_connect`] to [`Account::finish_connect`].
pub struct Attempt {
    client_id: String,
    cancelled: Arc<AtomicBool>,
}

impl Attempt {
    fn check(&self) -> Result<(), Error> {
        if self.cancelled.load(Ordering::SeqCst) { Err(Error::Cancelled) } else { Ok(()) }
    }
}

/// What the store holds. Not `Debug`, so that it cannot be printed.
#[derive(Serialize, Deserialize)]
struct Tokens {
    /// The app that issued the pair: a refresh must name it even after the user types another one.
    client_id: String,
    access: String,
    refresh: String,
    /// Unix seconds.
    expires_at: u64,
    username: Option<String>,
    #[serde(default = "first_connection")]
    connection_id: String,
}

fn first_connection() -> String {
    FIRST_CONNECTION.into()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    client_id: String,
}

pub struct Account {
    config: Config,
    store: Box<dyn TokenStore>,
    open_url: Opener,
    http: ureq::Agent,
    /// Held for every change of the stored tokens. Contains a rotated pair that could not be saved yet: X has
    /// already invalidated the stored one, so this is the only working copy.
    unsaved: Mutex<Option<Tokens>>,
    /// Cancel flag of the newest login.
    latest: Mutex<Arc<AtomicBool>>,
    /// Held while a login listens for its callback, so there is never a second listener.
    listening: Mutex<()>,
    /// Held while a post is being published.
    publishing: Mutex<()>,
}

impl Account {
    pub fn new(config: Config, store: Box<dyn TokenStore>, open_url: Opener) -> Self {
        Self {
            config,
            store,
            open_url,
            http: oauth::agent(),
            unsaved: Mutex::default(),
            latest: Mutex::default(),
            listening: Mutex::default(),
            publishing: Mutex::default(),
        }
    }

    /// What is known locally; makes no network request.
    ///
    /// # Errors
    /// The store cannot be read.
    pub fn status(&self) -> Result<Status, Error> {
        let tokens = self.load()?;
        Ok(Status {
            client_id: self.client_id(),
            callback_url: loopback::callback_url(self.config.port),
            connected: tokens.is_some(),
            connection_id: tokens.as_ref().map(|tokens| tokens.connection_id.clone()),
            username: tokens.and_then(|tokens| tokens.username),
        })
    }

    /// [`Self::status`] after making sure the access still works, for the start of the app. Asks X only to
    /// refresh a token that has expired or is about to.
    ///
    /// # Errors
    /// X refused the refresh token (the tokens are removed), or the store cannot be read at all. Any other
    /// failure of the refresh leaves the account connected.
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

    /// Saves the Client ID and cancels the login that is still pending, if any. Returns at once, so a
    /// [`Self::cancel_connect`] that follows always finds this attempt.
    ///
    /// # Errors
    /// The Client ID is empty or malformed, or cannot be saved.
    pub fn begin_connect(&self, client_id: &str) -> Result<Attempt, Error> {
        let client_id = client_id.trim();
        if client_id.is_empty() {
            return Err(Error::EmptyClientId);
        }
        if client_id.len() > MAX_CLIENT_ID || !client_id.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Error::InvalidClientId);
        }
        self.save_client_id(client_id).map_err(Error::Settings)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        std::mem::replace(&mut *lock(&self.latest), Arc::clone(&cancelled)).store(true, Ordering::SeqCst);
        Ok(Attempt { client_id: client_id.to_owned(), cancelled })
    }

    /// Opens the browser, waits for X to call back and stores the tokens. Blocks for as long as the user takes.
    ///
    /// # Errors
    /// The user denied or cancelled, nothing came in time, the port is busy, or X or the store failed.
    pub fn finish_connect(&self, attempt: Attempt) -> Result<Status, Error> {
        let pkce = oauth::Pkce::new()?;
        let state = oauth::random()?;
        let connection_id = oauth::random()?;
        let (code, redirect_uri) = {
            // a cancelled login lets go of this within one poll
            let _listening = lock(&self.listening);
            attempt.check()?;
            let loopback = Loopback::bind(self.config.port)?;
            let redirect_uri = loopback.redirect_uri();
            let url = oauth::authorize_url(
                &self.config.endpoints,
                &attempt.client_id,
                &redirect_uri,
                &state,
                &pkce.challenge,
            )?;
            (self.open_url)(&url).map_err(Error::Browser)?;
            (loopback.wait(&state, self.config.login_timeout, &attempt.cancelled)?, redirect_uri)
        };
        attempt.check()?;

        let grant = oauth::exchange(
            &self.http,
            &self.config.endpoints,
            &attempt.client_id,
            &code,
            &redirect_uri,
            &pkce.verifier,
        )
        .map_err(login_error)?;
        let Grant { access_token, refresh_token, expires_in } = grant;
        // without `offline.access` the login would last two hours
        let Some(refresh) = refresh_token else {
            oauth::revoke(&self.http, &self.config.endpoints, &attempt.client_id, &access_token);
            return Err(Error::Rejected("нет refresh token".into()));
        };
        let mut tokens = Tokens {
            client_id: attempt.client_id.clone(),
            access: access_token,
            refresh,
            expires_at: now().saturating_add(expires_in),
            username: None,
            connection_id,
        };
        // a paid call: made once per login, and the login stands without the name
        if attempt.check().is_ok() {
            tokens.username = oauth::username(&self.http, &self.config.endpoints, &tokens.access);
        }

        let saved = {
            let mut unsaved = lock(&self.unsaved);
            // checked under the lock: a disconnect sets the flag before it takes the lock
            attempt.check().and_then(|()| {
                self.save(&tokens)?;
                *unsaved = None;
                Ok(())
            })
        };
        if let Err(error) = saved {
            self.revoke(&tokens);
            return Err(error);
        }
        Ok(Status {
            client_id: attempt.client_id,
            callback_url: loopback::callback_url(self.config.port),
            connected: true,
            username: tokens.username,
            connection_id: Some(tokens.connection_id),
        })
    }

    /// Makes the pending login fail with [`Error::Cancelled`] and free the port. Does nothing without one.
    pub fn cancel_connect(&self) {
        lock(&self.latest).store(true, Ordering::SeqCst);
    }

    /// Removes the tokens, then asks X to revoke them (without insisting). The Client ID stays.
    ///
    /// # Errors
    /// The tokens cannot be removed from the store.
    pub fn disconnect(&self) -> Result<Status, Error> {
        self.cancel_connect();
        let (tokens, deleted) = {
            let mut unsaved = lock(&self.unsaved);
            // an unreadable store must not stop the removal
            let tokens = unsaved.take().or_else(|| self.load().ok().flatten());
            (tokens, self.store.delete())
        };
        if let Some(tokens) = tokens {
            self.revoke(&tokens);
        }
        deleted?;
        self.status()
    }

    /// A token that is valid for a while yet. The only place that refreshes: X replaces the refresh token on
    /// every use, so two refreshes of one token, or a lost answer, end the login.
    ///
    /// # Errors
    /// Not connected; X refused the refresh token (the tokens are removed); or X, the network or the store
    /// failed (the tokens are kept).
    pub fn access_token(&self) -> Result<String, Error> {
        self.current(None).map(|tokens| tokens.access)
    }

    /// What [`Self::access_token`] does, giving the whole pair as read under one lock. With a `connection`,
    /// the pair of any other login is left alone and reported as [`Error::AccountChanged`].
    fn current(&self, connection: Option<&str>) -> Result<Tokens, Error> {
        let mut unsaved = lock(&self.unsaved);
        if let Some(tokens) = unsaved.as_ref() {
            self.save(tokens)?;
            *unsaved = None;
        }
        // read under the lock: whoever held it before may have refreshed
        let Some(tokens) = self.load()? else { return Err(Error::NotConnected) };
        if connection.is_some_and(|connection| connection != tokens.connection_id) {
            return Err(Error::AccountChanged);
        }
        if tokens.expires_at > now().saturating_add(REFRESH_AHEAD_SECS) {
            return Ok(tokens);
        }
        // a store that cannot be written must be found out before X invalidates the stored token
        self.save(&tokens)?;
        let grant = match oauth::refresh(&self.http, &self.config.endpoints, &tokens.client_id, &tokens.refresh) {
            Ok(grant) => grant,
            Err(failure) if failure.refuses_token() => {
                // the user must hear this even if the dead pair cannot be removed; a new login replaces it
                drop(self.store.delete());
                return Err(Error::ReconnectRequired);
            }
            Err(failure) => return Err(refresh_error(failure)),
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
        Ok(new)
    }

    /// Marks an access token that X refused as expired, so that [`Self::access_token`] replaces it. Does
    /// nothing when that token has been replaced already.
    fn expire(&self, rejected: &str) -> Result<(), Error> {
        let unsaved = lock(&self.unsaved);
        // an unsaved pair is newer than anything X has seen, and the stored one is dead
        if unsaved.is_some() {
            return Ok(());
        }
        match self.load()? {
            Some(tokens) if tokens.access == rejected => self.save(&Tokens { expires_at: 0, ..tokens }),
            _ => Ok(()),
        }
    }

    fn revoke(&self, tokens: &Tokens) {
        for token in [&tokens.refresh, &tokens.access] {
            oauth::revoke(&self.http, &self.config.endpoints, &tokens.client_id, token);
        }
    }

    /// A blob that cannot be parsed counts as nothing: only a new login can help.
    fn load(&self) -> Result<Option<Tokens>, Error> {
        Ok(self.store.load()?.and_then(|blob| serde_json::from_slice(&blob).ok()))
    }

    fn save(&self, tokens: &Tokens) -> Result<(), Error> {
        let blob = serde_json::to_vec(tokens).map_err(|_| Error::Internal)?;
        Ok(self.store.save(&blob)?)
    }

    fn client_id(&self) -> String {
        // a missing or damaged file only means typing the Client ID again
        std::fs::read(self.config.data_dir.join(SETTINGS_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
            .unwrap_or_default()
            .client_id
    }

    fn save_client_id(&self, client_id: &str) -> std::io::Result<()> {
        let dir = &self.config.data_dir;
        std::fs::create_dir_all(dir)?;
        let bytes = serde_json::to_vec(&Settings { client_id: client_id.to_owned() })?;
        let partial = dir.join(format!("{SETTINGS_FILE}.part"));
        std::fs::write(&partial, bytes)?;
        std::fs::rename(partial, dir.join(SETTINGS_FILE))
    }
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

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// None of the guarded values can be left half-changed by a panic.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
