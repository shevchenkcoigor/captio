//! The account against a fake Pinterest on this machine. Nothing here reaches the real one.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};

use base64::engine::general_purpose::STANDARD;
use url::{Url, form_urlencoded};

use super::*;
use crate::core::auth::MemoryStore;

const APP_ID: &str = "1234567";
const SECRET: &str = "the-secret-key";
const TOKEN: &str = "/v5/oauth/token";
const ME: &str = "/v5/user_account";
const MONTH_SECS: u64 = 30 * DAY_SECS;

#[derive(Debug, Clone)]
struct Request {
    path: String,
    authorization: String,
    form: HashMap<String, String>,
}

type Answers = Box<dyn Fn(&Request) -> (u16, String) + Send + Sync>;

struct Fake {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    fn start(answers: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let answers: Arc<Answers> = Arc::new(Box::new(answers));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (log, answers) = (Arc::clone(&log), Arc::clone(&answers));
                std::thread::spawn(move || serve(stream, &log, answers.as_ref()));
            }
        });
        Self { url, seen }
    }

    fn requests(&self, path: &str) -> Vec<Request> {
        lock(&self.seen).iter().filter(|request| request.path == path).cloned().collect()
    }
}

fn serve(stream: TcpStream, log: &Mutex<Vec<Request>>, answers: &Answers) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let (mut length, mut authorization) = (0, String::new());
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim().split_once(':') else { break };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap(),
            "authorization" => value.trim().clone_into(&mut authorization),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let request = Request { path, authorization, form: form_urlencoded::parse(&body).into_owned().collect() };
    lock(log).push(request.clone());
    let (status, body) = answers(&request);
    let response = format!(
        "HTTP/1.1 {status} P\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // the client may have given up
    drop(reader.get_mut().write_all(response.as_bytes()));
}

fn grant(number: usize) -> String {
    format!(
        r#"{{"token_type":"bearer","expires_in":{MONTH_SECS},"refresh_token_expires_in":5184000,"access_token":"access-{number}","refresh_token":"refresh-{number}"}}"#
    )
}

fn answer(request: &Request, number: usize) -> (u16, String) {
    match request.path.as_str() {
        TOKEN => (200, grant(number)),
        ME => (200, r#"{"id":"1","username":"captio_test"}"#.into()),
        _ => (404, "{}".into()),
    }
}

/// A Pinterest that agrees to everything and numbers the tokens it gives out.
fn willing() -> Fake {
    let issued = AtomicUsize::new(0);
    Fake::start(move |request| {
        let number = if request.path == TOKEN { issued.fetch_add(1, Ordering::SeqCst) + 1 } else { 0 };
        answer(request, number)
    })
}

fn answering(status: u16, body: &'static str) -> Fake {
    Fake::start(move |_| (status, body.into()))
}

/// Memory that counts the writes and can be told to refuse them.
#[derive(Default)]
struct Store {
    memory: MemoryStore,
    writes: AtomicUsize,
    /// Writes with a number (from 1) in this range fail.
    broken: Mutex<Option<std::ops::RangeInclusive<usize>>>,
    undeletable: AtomicBool,
}

impl Store {
    fn text(&self) -> Option<String> {
        self.memory.load().unwrap().map(|blob| String::from_utf8(blob).unwrap())
    }

    fn break_writes(&self, numbers: std::ops::RangeInclusive<usize>) {
        *lock(&self.broken) = Some(numbers);
    }
}

#[derive(Clone)]
struct Shared(Arc<Store>);

impl TokenStore for Shared {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        self.0.memory.load()
    }

    fn save(&self, blob: &[u8]) -> Result<(), StoreError> {
        let number = self.0.writes.fetch_add(1, Ordering::SeqCst) + 1;
        if lock(&self.0.broken).as_ref().is_some_and(|broken| broken.contains(&number)) {
            return Err(StoreError("locked".into()));
        }
        self.0.memory.save(blob)
    }

    fn delete(&self) -> Result<(), StoreError> {
        if self.0.undeletable.load(Ordering::SeqCst) {
            return Err(StoreError("locked".into()));
        }
        self.0.memory.delete()
    }
}

struct Setup {
    account: Arc<Account>,
    app: Arc<Store>,
    tokens: Arc<Store>,
    access: Arc<Store>,
    /// The authorize URLs the account asked the browser to open.
    opened: Receiver<String>,
    config: Config,
    _dir: tempfile::TempDir,
}

fn credentials() -> Credentials {
    Credentials { app_id: APP_ID.into(), app_secret: SECRET.into() }
}

impl Setup {
    /// A login with `access-0` that has this long to live.
    fn put(&self, expires_in: u64) {
        let tokens = Tokens {
            app: credentials(),
            access: "access-0".into(),
            refresh: "refresh-0".into(),
            expires_at: now() + expires_in,
            username: Some("captio_test".into()),
        };
        // past the counters, so that a test can number the writes of the account
        let record = Record {
            app: tokens.app,
            access_digest: digest(&tokens.access),
            refresh: tokens.refresh,
            expires_at: tokens.expires_at,
            username: tokens.username,
        };
        self.tokens.memory.save(&serde_json::to_vec(&record).unwrap()).unwrap();
        self.access.memory.save(tokens.access.as_bytes()).unwrap();
    }

    fn record(&self) -> Option<Record> {
        self.tokens.text().map(|text| serde_json::from_str(&text).unwrap())
    }

    fn refresh_token(&self) -> Option<String> {
        self.record().map(|record| record.refresh)
    }
}

fn setup(url: &str) -> Setup {
    setup_with(url, |_| {})
}

fn setup_with(url: &str, change: impl FnOnce(&mut Config)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config {
        endpoints: Endpoints::at(url),
        port: 0,
        login_timeout: Duration::from_secs(20),
        data_dir: dir.path().join("data"),
    };
    change(&mut config);
    let (app, tokens, access) = (Arc::new(Store::default()), Arc::default(), Arc::default());
    let stores = Stores {
        app: Box::new(Shared(Arc::clone(&app))),
        tokens: Box::new(Shared(Arc::clone(&tokens))),
        access: Box::new(Shared(Arc::clone(&access))),
    };
    let (sender, opened) = mpsc::channel();
    let opener: Opener = Box::new(move |url| {
        sender.send(url.to_owned()).unwrap();
        Ok(())
    });
    let account = Arc::new(Account::new(config.clone(), stores, opener));
    Setup { account, app, tokens, access, opened, config, _dir: dir }
}

type Login = std::thread::JoinHandle<Result<Status, Error>>;

fn connect_with(account: &Arc<Account>, app_id: &str, secret: &str) -> Login {
    let attempt = account.begin_connect(app_id, secret).unwrap();
    let account = Arc::clone(account);
    std::thread::spawn(move || account.finish_connect(attempt))
}

fn connect(account: &Arc<Account>) -> Login {
    connect_with(account, APP_ID, SECRET)
}

struct Authorize {
    redirect_uri: String,
    state: String,
    query: HashMap<String, String>,
}

fn authorize(opened: &Receiver<String>) -> Authorize {
    let url = Url::parse(&opened.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    Authorize { redirect_uri: query["redirect_uri"].clone(), state: query["state"].clone(), query }
}

/// What the browser does after the user answered; returns the status of the page.
fn visit(url: &str) -> u16 {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).proxy(None).build().into();
    agent.get(url).call().unwrap().status().as_u16()
}

fn approve(login: &Authorize) {
    assert_eq!(visit(&format!("{}?state={}&code=the-code", login.redirect_uri, login.state)), 200);
}

fn log_in(setup: &Setup) -> Result<Status, Error> {
    let login = connect(&setup.account);
    approve(&authorize(&setup.opened));
    login.join().unwrap()
}

fn message(result: Result<Status, Error>) -> String {
    result.unwrap_err().to_string()
}

/// A port that was free a moment ago.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn basic(app_id: &str, secret: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{app_id}:{secret}")))
}

#[test]
fn a_login_stores_the_tokens_and_asks_for_the_name_once() {
    let fake = willing();
    let setup = setup(&fake.url);
    let login = connect(&setup.account);
    let page = authorize(&setup.opened);

    assert_eq!(page.query["response_type"], "code");
    assert_eq!(page.query["client_id"], APP_ID);
    assert_eq!(page.query["scope"], "user_accounts:read,boards:read,pins:read,pins:write");
    assert!(page.redirect_uri.starts_with("http://localhost:"));
    assert_eq!(page.query.len(), 5, "no PKCE and nothing secret");
    approve(&page);
    let status = login.join().unwrap().unwrap();

    assert!(status.connected && status.has_secret);
    assert_eq!(status.username.as_deref(), Some("captio_test"));
    let exchange = &fake.requests(TOKEN)[0];
    assert_eq!(exchange.authorization, basic(APP_ID, SECRET));
    assert_eq!(exchange.form["grant_type"], "authorization_code");
    assert_eq!(exchange.form["code"], "the-code");
    assert_eq!(exchange.form["redirect_uri"], page.redirect_uri);
    assert_eq!(exchange.form["continuous_refresh"], "true");
    assert_eq!(exchange.form.len(), 4, "the secret goes only into the header");
    assert_eq!(fake.requests(ME)[0].authorization, "Bearer access-1");
    assert_eq!(setup.refresh_token().as_deref(), Some("refresh-1"));
    assert_eq!(setup.access.text().as_deref(), Some("access-1"));
    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(setup.account.status().unwrap(), status);
    assert_eq!(fake.requests(ME).len(), 1);
    assert_eq!(fake.requests(TOKEN).len(), 1);
}

#[test]
fn the_status_has_this_shape_and_no_secret() {
    let fake = willing();
    let setup = setup_with(&fake.url, |config| config.port = CALLBACK_PORT);
    setup.account.begin_connect(APP_ID, SECRET).unwrap();
    setup.put(MONTH_SECS);

    let status = serde_json::to_value(setup.account.status().unwrap()).unwrap();

    assert_eq!(
        status,
        serde_json::json!({
            "appId": APP_ID,
            "callbackUrl": "http://localhost:8766/callback",
            "hasSecret": false,
            "connected": true,
            "username": "captio_test",
        })
    );
}

#[test]
fn a_login_succeeds_without_the_name() {
    let fake = Fake::start(|request| if request.path == TOKEN { (200, grant(1)) } else { (403, "{}".into()) });
    let setup = setup(&fake.url);

    let status = log_in(&setup).unwrap();

    assert!(status.connected);
    assert_eq!(status.username, None);
}

#[test]
fn the_callback_is_answered_on_both_addresses_of_localhost() {
    for host in ["127.0.0.1", "[::1]"] {
        // a computer without IPv6 has only one of them
        if host == "[::1]" && TcpListener::bind("[::1]:0").is_err() {
            continue;
        }
        let fake = willing();
        let setup = setup(&fake.url);
        let login = connect(&setup.account);
        let mut page = authorize(&setup.opened);
        page.redirect_uri = page.redirect_uri.replace("localhost", host);
        approve(&page);

        assert!(login.join().unwrap().unwrap().connected, "{host}");
    }
}

#[test]
fn a_port_taken_on_either_address_is_reported() {
    let fake = willing();
    for address in ["127.0.0.1:0", "[::1]:0"] {
        let Ok(taken) = TcpListener::bind(address) else { continue };
        let port = taken.local_addr().unwrap().port();
        let setup = setup_with(&fake.url, |config| config.port = port);

        assert_eq!(message(connect(&setup.account).join().unwrap()), Error::PortBusy(port).to_string());
        assert!(setup.opened.try_recv().is_err());
    }
}

#[test]
fn only_the_callback_with_the_right_state_ends_the_login() {
    let fake = willing();
    let setup = setup(&fake.url);
    let login = connect(&setup.account);
    let page = authorize(&setup.opened);
    let base = &page.redirect_uri;

    assert_eq!(visit(&format!("{base}?state=wrong&code=stolen")), 400);
    assert_eq!(visit(&format!("{base}?code=stolen")), 400);
    assert!(fake.requests(TOKEN).is_empty());
    approve(&page);

    assert!(login.join().unwrap().unwrap().connected);
    assert_eq!(fake.requests(TOKEN)[0].form["code"], "the-code");
}

#[test]
fn a_denied_or_unanswered_login_says_so() {
    let fake = willing();
    let denied = setup(&fake.url);
    let login = connect(&denied.account);
    let page = authorize(&denied.opened);
    visit(&format!("{}?error=access_denied&state={}", page.redirect_uri, page.state));
    assert_eq!(message(login.join().unwrap()), Error::Denied.to_string());

    let unanswered = setup_with(&fake.url, |config| config.login_timeout = Duration::from_millis(100));
    assert_eq!(message(connect(&unanswered.account).join().unwrap()), Error::TimedOut.to_string());
    assert!(fake.requests(TOKEN).is_empty());
}

#[test]
fn a_cancelled_or_replaced_login_frees_the_port() {
    let fake = willing();
    let port = free_port();
    let setup = setup_with(&fake.url, |config| config.port = port);
    let first = connect(&setup.account);
    authorize(&setup.opened);
    setup.account.cancel_connect();
    assert_eq!(message(first.join().unwrap()), Error::Cancelled.to_string());

    let second = connect(&setup.account);
    authorize(&setup.opened);
    let third = connect(&setup.account);

    assert_eq!(message(second.join().unwrap()), Error::Cancelled.to_string());
    approve(&authorize(&setup.opened));
    assert!(third.join().unwrap().unwrap().connected);
    TcpListener::bind(("127.0.0.1", port)).unwrap();
}

#[test]
fn a_failed_exchange_never_repeats_what_pinterest_wrote() {
    let refusing = answering(401, r#"{"code":2,"message":"bad secret the-secret-key"}"#);
    let oauth = answering(400, r#"{"error":"invalid_grant"}"#);
    let nothing = format!("http://127.0.0.1:{}", free_port());
    let busy = answering(503, "");
    for (url, expected) in [
        (&refusing.url, Error::Rejected("HTTP 401, код 2".into())),
        (&oauth.url, Error::Rejected("HTTP 400, invalid_grant".into())),
        (&nothing, Error::Network),
        (&busy.url, Error::Unavailable(503)),
    ] {
        let setup = setup(url);

        let error = message(log_in(&setup));

        assert_eq!(error, expected.to_string());
        assert!(!error.contains(SECRET));
        assert!(setup.record().is_none());
    }
}

#[test]
fn a_login_without_a_refresh_token_is_rejected() {
    let fake = answering(200, r#"{"access_token":"access-1","expires_in":100}"#);
    let setup = setup(&fake.url);

    assert!(matches!(log_in(&setup), Err(Error::Rejected(_))));
    assert!(setup.record().is_none());
}

#[test]
fn a_keychain_failure_at_login_keeps_the_earlier_one() {
    for broken in ["access", "tokens"] {
        let fake = willing();
        let setup = setup(&fake.url);
        setup.put(MONTH_SECS);
        let store = if broken == "access" { &setup.access } else { &setup.tokens };
        store.break_writes(1..=1);

        assert!(matches!(log_in(&setup), Err(Error::Keychain(_))), "{broken}");
        assert_eq!(setup.refresh_token().as_deref(), Some("refresh-0"), "{broken}");
        // a replaced access token is noticed and renewed with the earlier refresh token
        let expected = if broken == "access" { "access-0" } else { "access-2" };
        assert_eq!(setup.account.access_token().unwrap(), expected, "{broken}");
    }
}

#[test]
fn a_first_login_that_cannot_be_recorded_leaves_no_access_token() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.tokens.break_writes(1..=1);

    assert!(matches!(log_in(&setup), Err(Error::Keychain(_))));

    assert!(!setup.account.status().unwrap().connected);
    assert!(setup.access.text().is_none());
}

#[test]
fn a_disconnect_that_cannot_remove_the_access_token_stays_connected() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.put(MONTH_SECS);
    setup.access.undeletable.store(true, Ordering::SeqCst);

    assert!(matches!(setup.account.disconnect(), Err(Error::Keychain(_))));
    assert!(setup.account.status().unwrap().connected);
    assert_eq!(setup.account.access_token().unwrap(), "access-0");

    setup.access.undeletable.store(false, Ordering::SeqCst);
    assert!(!setup.account.disconnect().unwrap().connected);
    assert!(setup.record().is_none() && setup.access.text().is_none());
}

#[test]
fn the_typed_values_are_trimmed_and_checked() {
    let fake = willing();
    let setup = setup(&fake.url);
    let begin = |app_id: &str, secret: &str| setup.account.begin_connect(app_id, secret).map(|_| ());
    assert!(matches!(begin("  ", SECRET), Err(Error::EmptyAppId)));
    assert!(matches!(begin("12 34", SECRET), Err(Error::InvalidAppId)));
    assert!(matches!(begin("12:34", SECRET), Err(Error::InvalidAppId)));
    assert!(matches!(begin(APP_ID, "two words"), Err(Error::InvalidSecret)));
    assert_eq!(setup.account.status().unwrap().app_id, "");

    let login = connect_with(&setup.account, " 1234567\n", "\tthe-secret-key ");
    approve(&authorize(&setup.opened));
    login.join().unwrap().unwrap();

    assert_eq!(fake.requests(TOKEN)[0].authorization, basic(APP_ID, SECRET));
    assert_eq!(setup.account.status().unwrap().app_id, APP_ID);
}

#[test]
fn a_login_needs_a_secret_for_this_app_id() {
    let fake = willing();
    let setup = setup(&fake.url);

    assert_eq!(message(connect_with(&setup.account, APP_ID, "").join().unwrap()), Error::MissingSecret.to_string());
    assert!(setup.opened.try_recv().is_err());
    log_in(&setup).unwrap();
    assert_eq!(message(connect_with(&setup.account, "999", " ").join().unwrap()), Error::MissingSecret.to_string());
    assert!(!setup.account.status().unwrap().has_secret);
    assert!(setup.opened.try_recv().is_err());
}

#[test]
fn the_secret_outlives_a_disconnect_and_a_failed_login() {
    let fake = willing();
    let setup = setup(&fake.url);
    let login = connect(&setup.account);
    authorize(&setup.opened);
    setup.account.cancel_connect();
    login.join().unwrap().unwrap_err();
    assert!(setup.account.status().unwrap().has_secret);
    assert!(!setup.app.text().unwrap().is_empty());

    let login = connect_with(&setup.account, APP_ID, "");
    approve(&authorize(&setup.opened));
    login.join().unwrap().unwrap();
    let status = setup.account.disconnect().unwrap();
    assert_eq!((status.connected, status.has_secret, status.app_id.as_str()), (false, true, APP_ID));

    let again = connect_with(&setup.account, APP_ID, "");
    approve(&authorize(&setup.opened));
    again.join().unwrap().unwrap();

    let exchanges = fake.requests(TOKEN);
    assert_eq!(exchanges.len(), 2);
    assert!(exchanges.iter().all(|request| request.authorization == basic(APP_ID, SECRET)));
}

#[test]
fn a_refresh_uses_the_app_of_its_tokens() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.put(0);
    let other = connect_with(&setup.account, "999", "other-secret");
    authorize(&setup.opened);
    setup.account.cancel_connect();
    other.join().unwrap().unwrap_err();

    setup.account.access_token().unwrap();

    let refresh = &fake.requests(TOKEN)[0];
    assert_eq!(refresh.authorization, basic(APP_ID, SECRET));
    assert_eq!(refresh.form["grant_type"], "refresh_token");
    assert_eq!(refresh.form["refresh_token"], "refresh-0");
    assert_eq!(refresh.form.len(), 2);
}

/// A willing Pinterest that holds back its answer on one path until told to go on.
struct Gated {
    fake: Fake,
    arrived: Receiver<()>,
    release: mpsc::Sender<()>,
}

fn gated(path: &'static str) -> Gated {
    let (arrive, arrived) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let fake = Fake::start(move |request| {
        if request.path == path {
            arrive.send(()).unwrap();
            lock(&released).recv_timeout(Duration::from_secs(10)).unwrap();
        }
        answer(request, 1)
    });
    Gated { fake, arrived, release }
}

#[test]
fn a_login_stopped_while_pinterest_answers_stores_no_tokens() {
    let cancel: fn(&Account) = Account::cancel_connect;
    let disconnect: fn(&Account) = |account| assert!(!account.disconnect().unwrap().connected);
    for path in [TOKEN, ME] {
        for stop in [cancel, disconnect] {
            let gated = gated(path);
            let setup = setup(&gated.fake.url);
            let login = connect(&setup.account);
            approve(&authorize(&setup.opened));
            gated.arrived.recv_timeout(Duration::from_secs(10)).unwrap();

            stop(&setup.account);
            gated.release.send(()).unwrap();

            assert_eq!(message(login.join().unwrap()), Error::Cancelled.to_string(), "{path}");
            assert!(setup.record().is_none() && setup.access.text().is_none(), "{path}");
        }
    }
}

#[test]
fn a_disconnect_during_a_refresh_waits_and_removes_the_new_pair() {
    let gated = gated(TOKEN);
    let setup = setup(&gated.fake.url);
    setup.put(0);

    std::thread::scope(|scope| {
        let refresh = scope.spawn(|| setup.account.access_token());
        gated.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
        let disconnect = scope.spawn(|| setup.account.disconnect());
        std::thread::sleep(Duration::from_millis(100));
        assert!(!disconnect.is_finished());
        gated.release.send(()).unwrap();

        assert_eq!(refresh.join().unwrap().unwrap(), "access-1");
        assert!(!disconnect.join().unwrap().unwrap().connected);
    });

    assert!(setup.record().is_none() && setup.access.text().is_none());
}

#[test]
fn a_disconnect_tells_pinterest_nothing() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.put(MONTH_SECS);

    assert!(!setup.account.disconnect().unwrap().connected);

    assert!(setup.record().is_none() && setup.access.text().is_none());
    assert!(lock(&fake.seen).is_empty());
    assert!(matches!(setup.account.access_token(), Err(Error::NotConnected)));
}

#[test]
fn a_token_is_renewed_once_it_is_a_day_old() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.put(MONTH_SECS - DAY_SECS + 60);
    assert_eq!(setup.account.access_token().unwrap(), "access-0");
    assert!(lock(&fake.seen).is_empty());

    setup.put(MONTH_SECS - DAY_SECS - 60);
    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(fake.requests(TOKEN).len(), 1);
}

#[test]
fn concurrent_callers_cause_one_refresh() {
    let fake = Fake::start(|_| {
        std::thread::sleep(Duration::from_millis(200));
        (200, grant(1))
    });
    let setup = setup(&fake.url);
    setup.put(0);

    std::thread::scope(|scope| {
        let callers: Vec<_> = (0..8).map(|_| scope.spawn(|| setup.account.access_token().unwrap())).collect();
        for caller in callers {
            assert_eq!(caller.join().unwrap(), "access-1");
        }
    });

    assert_eq!(fake.requests(TOKEN).len(), 1);
}

#[test]
fn a_refresh_without_a_new_refresh_token_keeps_the_old_one() {
    let fake = answering(200, r#"{"access_token":"access-1","expires_in":2592000}"#);
    let setup = setup(&fake.url);
    setup.put(0);

    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(setup.refresh_token().as_deref(), Some("refresh-0"));
}

#[test]
fn a_new_pair_that_cannot_be_saved_is_not_lost() {
    for broken in ["tokens", "access"] {
        let fake = willing();
        let setup = setup(&fake.url);
        setup.put(0);
        // the check before the refresh succeeds, saving the new pair fails twice
        let store = if broken == "access" { &setup.access } else { &setup.tokens };
        store.break_writes(2..=3);

        assert!(matches!(setup.account.access_token(), Err(Error::Keychain(_))), "{broken}");
        assert!(matches!(setup.account.access_token(), Err(Error::Keychain(_))), "{broken}");

        assert_eq!(setup.account.access_token().unwrap(), "access-1", "{broken}");
        assert_eq!(setup.refresh_token().as_deref(), Some("refresh-1"), "{broken}");
        assert_eq!(setup.access.text().as_deref(), Some("access-1"), "{broken}");
        assert_eq!(fake.requests(TOKEN).len(), 1, "{broken}");
    }
}

#[test]
fn an_access_token_of_another_pair_is_renewed() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.put(MONTH_SECS);
    // as after the app stopped between the two writes
    setup.access.memory.save(b"access-of-another-pair").unwrap();

    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(fake.requests(TOKEN)[0].form["refresh_token"], "refresh-0");

    setup.access.memory.delete().unwrap();
    assert_eq!(setup.account.access_token().unwrap(), "access-2");
}

#[test]
fn a_keychain_that_cannot_be_written_stops_the_refresh() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.put(0);
    setup.tokens.break_writes(1..=1);

    assert!(matches!(setup.account.access_token(), Err(Error::Keychain(_))));
    // a token that still works is handed out instead
    setup.put(DAY_SECS);
    setup.tokens.break_writes(2..=2);
    assert_eq!(setup.account.access_token().unwrap(), "access-0");
    assert!(fake.requests(TOKEN).is_empty());
}

#[test]
fn passing_failures_keep_the_tokens() {
    let nothing = format!("http://127.0.0.1:{}", free_port());
    let busy = answering(429, "");
    let broken = answering(500, r#"{"error":"invalid_grant"}"#);
    let garbled = answering(200, "<html>");
    for (url, expected) in [
        (&nothing, Error::Network),
        (&busy.url, Error::Unavailable(429)),
        (&broken.url, Error::Unavailable(500)),
        (&garbled.url, Error::BadResponse),
    ] {
        let setup = setup(url);
        setup.put(0);
        assert_eq!(setup.account.access_token().unwrap_err().to_string(), expected.to_string());
        assert!(setup.account.check().unwrap().connected);
        assert_eq!(setup.refresh_token().as_deref(), Some("refresh-0"));

        // the refresh was early: the stored token still works
        setup.put(DAY_SECS);
        assert_eq!(setup.account.access_token().unwrap(), "access-0");
    }
}

#[test]
fn a_refused_refresh_token_is_removed_and_the_secret_stays() {
    for status in [400, 401] {
        let fake = answering(status, r#"{"code":2,"message":"no"}"#);
        let setup = setup(&fake.url);
        let attempt = setup.account.begin_connect(APP_ID, SECRET).unwrap();
        setup.account.credentials(&attempt).unwrap();
        setup.put(0);

        assert_eq!(message(setup.account.check()), "Доступ к Pinterest истёк, подключите аккаунт снова.");

        assert!(setup.record().is_none() && setup.access.text().is_none());
        let kept = setup.account.check().unwrap();
        assert_eq!((kept.connected, kept.has_secret), (false, true));
    }
}

#[test]
fn a_check_asks_nothing_without_an_account_and_keeps_the_name() {
    let fake = willing();
    let setup = setup(&fake.url);
    assert!(!setup.account.check().unwrap().connected);
    assert!(lock(&fake.seen).is_empty());

    setup.put(0);
    let status = setup.account.check().unwrap();

    assert_eq!((status.connected, status.username.as_deref()), (true, Some("captio_test")));
    assert!(fake.requests(ME).is_empty());
}

#[test]
fn the_app_id_is_remembered() {
    let fake = willing();
    let setup = setup(&fake.url);
    setup.account.begin_connect(APP_ID, "").unwrap();

    let stores = Stores {
        app: Box::new(MemoryStore::default()),
        tokens: Box::new(MemoryStore::default()),
        access: Box::new(MemoryStore::default()),
    };
    let reopened = Account::new(setup.config.clone(), stores, Box::new(|_| Ok(())));

    assert_eq!(reopened.status().unwrap().app_id, APP_ID);
}

#[test]
fn long_tokens_fit_the_windows_credential_limit() {
    let fake = willing();
    let setup = setup(&fake.url);
    let longest = "s".repeat(MAX_CREDENTIAL);
    let tokens = Tokens {
        app: Credentials { app_id: "1".repeat(20), app_secret: longest },
        access: "a".repeat(2560),
        refresh: "r".repeat(2000),
        expires_at: u64::MAX,
        username: Some("u".repeat(100)),
    };

    setup.account.save(&tokens).unwrap();

    assert!(setup.tokens.text().unwrap().len() <= 2560);
    assert!(setup.access.text().unwrap().len() <= 2560);
}
