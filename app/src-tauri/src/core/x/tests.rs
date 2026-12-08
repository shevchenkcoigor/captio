//! The account against a fake X on this machine. Nothing here reaches the real one.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};

use url::{Url, form_urlencoded};

use super::*;

mod post;

const CLIENT_ID: &str = "test-client";
const CONNECTION: &str = "connection-0";

#[derive(Debug, Clone)]
struct Request {
    path: String,
    authorization: String,
    content_type: String,
    form: HashMap<String, String>,
    body: String,
}

struct Reply {
    /// 0 closes the connection without an answer.
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: String,
}

type Answers = Box<dyn Fn(&Request) -> Reply + Send + Sync>;

struct FakeX {
    url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl FakeX {
    fn start(answers: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
        Self::replying(move |request| {
            let (status, body) = answers(request);
            Reply { status, headers: Vec::new(), body }
        })
    }

    fn replying(answers: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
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
    let (mut length, mut authorization, mut content_type) = (0, String::new(), String::new());
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim().split_once(':') else { break };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap(),
            "authorization" => value.trim().clone_into(&mut authorization),
            "content-type" => value.trim().clone_into(&mut content_type),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let form = form_urlencoded::parse(&body).into_owned().collect();
    let body = String::from_utf8_lossy(&body).into_owned();
    let request = Request { path, authorization, content_type, form, body };
    lock(log).push(request.clone());
    let Reply { status, headers, body } = answers(&request);
    if status == 0 {
        return;
    }
    let headers: String = headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
    let response = format!(
        "HTTP/1.1 {status} X\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // the client may have given up
    drop(reader.get_mut().write_all(response.as_bytes()));
}

fn grant(number: usize) -> String {
    format!(
        r#"{{"token_type":"bearer","expires_in":7200,"access_token":"access-{number}","refresh_token":"refresh-{number}"}}"#
    )
}

/// An X that agrees to everything and numbers the tokens it gives out.
fn willing_x() -> FakeX {
    let issued = AtomicUsize::new(0);
    FakeX::start(move |request| match request.path.as_str() {
        "/2/oauth2/token" => (200, grant(issued.fetch_add(1, Ordering::SeqCst) + 1)),
        "/2/users/me" => (200, r#"{"data":{"username":"captio_test"}}"#.into()),
        _ => (200, "{}".into()),
    })
}

fn x_answering(status: u16, body: &'static str) -> FakeX {
    FakeX::start(move |_| (status, body.into()))
}

/// Memory that records every write and can be told to refuse them.
#[derive(Default)]
struct Store {
    memory: MemoryStore,
    writes: AtomicUsize,
    /// Writes with a number (from 1) in this range fail.
    broken: Mutex<Option<std::ops::RangeInclusive<usize>>>,
}

impl TokenStore for Arc<Store> {
    fn load(&self) -> Result<Option<Vec<u8>>, StoreError> {
        self.memory.load()
    }

    fn save(&self, blob: &[u8]) -> Result<(), StoreError> {
        let number = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        if lock(&self.broken).as_ref().is_some_and(|broken| broken.contains(&number)) {
            return Err(StoreError("locked".into()));
        }
        self.memory.save(blob)
    }

    fn delete(&self) -> Result<(), StoreError> {
        self.memory.delete()
    }
}

impl Store {
    fn put(&self, expires_in: u64) {
        let tokens = Tokens {
            client_id: CLIENT_ID.into(),
            access: "access-0".into(),
            refresh: "refresh-0".into(),
            expires_at: now() + expires_in,
            username: Some("captio_test".into()),
            connection_id: CONNECTION.into(),
        };
        self.memory.save(&serde_json::to_vec(&tokens).unwrap()).unwrap();
    }

    fn stored(&self) -> Option<Tokens> {
        self.memory.load().unwrap().map(|blob| serde_json::from_slice(&blob).unwrap())
    }
}

struct Setup {
    account: Arc<Account>,
    store: Arc<Store>,
    /// The authorize URLs the account asked the browser to open.
    opened: Receiver<String>,
    config: Config,
    _dir: tempfile::TempDir,
}

fn setup(x: &str) -> Setup {
    setup_with(x, |_| {})
}

fn setup_with(x: &str, change: impl FnOnce(&mut Config)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config {
        endpoints: Endpoints::at(x),
        port: 0,
        login_timeout: Duration::from_secs(20),
        post_timeout: Duration::from_secs(20),
        data_dir: dir.path().join("data"),
    };
    change(&mut config);
    let store = Arc::new(Store::default());
    let (sender, opened) = mpsc::channel();
    let opener: Opener = Box::new(move |url| {
        sender.send(url.to_owned()).unwrap();
        Ok(())
    });
    let account = Arc::new(Account::new(config.clone(), Box::new(Arc::clone(&store)), opener));
    Setup { account, store, opened, config, _dir: dir }
}

type Login = std::thread::JoinHandle<Result<Status, Error>>;

fn connect(account: &Arc<Account>) -> Login {
    let attempt = account.begin_connect(CLIENT_ID).unwrap();
    let account = Arc::clone(account);
    std::thread::spawn(move || account.finish_connect(attempt))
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

fn message(result: Result<Status, Error>) -> String {
    result.unwrap_err().to_string()
}

/// A port that was free a moment ago.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[test]
fn pkce_challenge_is_the_s256_of_the_verifier() {
    // the example of RFC 7636, appendix B
    assert_eq!(
        oauth::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let (first, second) = (oauth::Pkce::new().unwrap(), oauth::Pkce::new().unwrap());
    assert_eq!(first.verifier.len(), 43);
    assert_ne!(first.verifier, second.verifier);
}

#[test]
fn a_login_stores_the_tokens_and_asks_for_the_name_once() {
    let x = willing_x();
    let setup = setup(&x.url);
    let login = connect(&setup.account);
    let page = authorize(&setup.opened);

    assert_eq!(page.query["response_type"], "code");
    assert_eq!(page.query["client_id"], CLIENT_ID);
    assert_eq!(page.query["scope"], "tweet.read tweet.write users.read media.write offline.access");
    assert_eq!(page.query["code_challenge_method"], "S256");
    approve(&page);
    let status = login.join().unwrap().unwrap();

    assert!(status.connected);
    assert_eq!(status.username.as_deref(), Some("captio_test"));
    let exchange = &x.requests("/2/oauth2/token")[0];
    assert_eq!(exchange.form["grant_type"], "authorization_code");
    assert_eq!(exchange.form["code"], "the-code");
    assert_eq!(exchange.form["client_id"], CLIENT_ID);
    assert_eq!(exchange.form["redirect_uri"], page.redirect_uri);
    assert_eq!(oauth::challenge(&exchange.form["code_verifier"]), page.query["code_challenge"]);
    assert_eq!(x.requests("/2/users/me")[0].authorization, "Bearer access-1");
    assert_eq!(setup.store.stored().unwrap().refresh, "refresh-1");
    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(setup.account.status().unwrap().username.as_deref(), Some("captio_test"));
    assert_eq!(x.requests("/2/users/me").len(), 1);
}

#[test]
fn a_login_succeeds_without_the_name() {
    let x = FakeX::start(|request| match request.path.as_str() {
        "/2/oauth2/token" => (200, grant(1)),
        _ => (402, "{}".into()),
    });
    let setup = setup(&x.url);
    let login = connect(&setup.account);
    approve(&authorize(&setup.opened));
    let status = login.join().unwrap().unwrap();

    assert!(status.connected);
    assert_eq!(status.username, None);
}

#[test]
fn only_the_callback_with_the_right_state_ends_the_login() {
    let x = willing_x();
    let setup = setup(&x.url);
    let login = connect(&setup.account);
    let page = authorize(&setup.opened);
    let base = &page.redirect_uri;

    assert_eq!(visit(&format!("{base}?state=wrong&code=stolen")), 400);
    assert_eq!(visit(&format!("{base}?code=stolen")), 400);
    assert_eq!(visit(&format!("{base}?state=wrong&error=access_denied")), 400);
    assert_eq!(visit(&format!("{base}?state={}", page.state)), 400);
    assert_eq!(visit(&base.replace("/callback", "/favicon.ico")), 404);
    // a spare connection of a browser, which never sends anything
    let address = Url::parse(base).unwrap();
    let _idle = TcpStream::connect((address.host_str().unwrap(), address.port().unwrap())).unwrap();
    assert!(x.requests("/2/oauth2/token").is_empty());
    approve(&page);

    assert!(login.join().unwrap().unwrap().connected);
    assert_eq!(x.requests("/2/oauth2/token")[0].form["code"], "the-code");
}

#[test]
fn a_denied_login_says_so() {
    let x = willing_x();
    let setup = setup(&x.url);
    let login = connect(&setup.account);
    let page = authorize(&setup.opened);
    visit(&format!("{}?error=access_denied&state={}", page.redirect_uri, page.state));

    assert_eq!(message(login.join().unwrap()), Error::Denied.to_string());
    assert!(setup.store.stored().is_none());
    assert!(x.requests("/2/oauth2/token").is_empty());
}

#[test]
fn an_unanswered_login_times_out() {
    let x = willing_x();
    let setup = setup_with(&x.url, |config| config.login_timeout = Duration::from_millis(100));

    assert_eq!(message(connect(&setup.account).join().unwrap()), Error::TimedOut.to_string());
}

#[test]
fn a_cancelled_login_frees_the_port_for_an_immediate_retry() {
    let x = willing_x();
    let port = free_port();
    let setup = setup_with(&x.url, |config| config.port = port);
    let first = connect(&setup.account);
    authorize(&setup.opened);

    setup.account.cancel_connect();
    let second = connect(&setup.account);

    assert_eq!(message(first.join().unwrap()), Error::Cancelled.to_string());
    approve(&authorize(&setup.opened));
    assert!(second.join().unwrap().unwrap().connected);
    // and nothing is left listening
    TcpListener::bind(("127.0.0.1", port)).unwrap();
}

#[test]
fn cancelling_with_nothing_pending_does_not_affect_the_next_login() {
    let x = willing_x();
    let setup = setup(&x.url);
    setup.account.cancel_connect();
    setup.account.cancel_connect();

    let login = connect(&setup.account);
    approve(&authorize(&setup.opened));
    assert!(login.join().unwrap().unwrap().connected);

    setup.account.cancel_connect();
    assert!(setup.account.status().unwrap().connected);
    let again = connect(&setup.account);
    approve(&authorize(&setup.opened));
    assert!(again.join().unwrap().unwrap().connected);
}

#[test]
fn a_second_login_replaces_the_pending_one() {
    let x = willing_x();
    let port = free_port();
    let setup = setup_with(&x.url, |config| config.port = port);
    let first = connect(&setup.account);
    authorize(&setup.opened);

    let second = connect(&setup.account);

    assert_eq!(message(first.join().unwrap()), Error::Cancelled.to_string());
    approve(&authorize(&setup.opened));
    assert!(second.join().unwrap().unwrap().connected);
}

#[test]
fn a_busy_port_is_reported() {
    let x = willing_x();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let setup = setup_with(&x.url, |config| config.port = port);

    assert_eq!(message(connect(&setup.account).join().unwrap()), Error::PortBusy(port).to_string());
    assert!(setup.opened.try_recv().is_err());
}

#[test]
fn a_failed_exchange_tells_a_refusal_from_a_lost_connection() {
    let refusing = x_answering(400, r#"{"error":"invalid_request","error_description":"code the-code"}"#);
    let nothing = format!("http://127.0.0.1:{}", free_port());
    let busy = x_answering(503, "");
    for (url, expected) in [
        (&refusing.url, Error::Rejected("HTTP 400, invalid_request".into())),
        (&nothing, Error::Network),
        (&busy.url, Error::Unavailable(503)),
    ] {
        let setup = setup(url);
        let login = connect(&setup.account);
        approve(&authorize(&setup.opened));
        assert_eq!(message(login.join().unwrap()), expected.to_string());
        assert!(setup.store.stored().is_none());
    }
}

#[test]
fn a_keychain_failure_at_login_revokes_what_was_issued() {
    let x = willing_x();
    let setup = setup(&x.url);
    *lock(&setup.store.broken) = Some(1..=1);
    let login = connect(&setup.account);
    approve(&authorize(&setup.opened));

    assert!(matches!(login.join().unwrap(), Err(Error::Keychain(_))));
    assert_eq!(x.requests("/2/oauth2/revoke").len(), 2);
}

#[test]
fn the_client_id_is_trimmed_checked_and_kept() {
    let x = willing_x();
    let setup = setup(&x.url);
    assert!(matches!(setup.account.begin_connect("  "), Err(Error::EmptyClientId)));
    assert!(matches!(setup.account.begin_connect("two words"), Err(Error::InvalidClientId)));
    assert_eq!(setup.account.status().unwrap().client_id, "");

    setup.account.begin_connect(" abc:1:ci \n").unwrap();

    let reopened = Account::new(setup.config.clone(), Box::new(MemoryStore::default()), Box::new(|_| Ok(())));
    assert_eq!(reopened.status().unwrap().client_id, "abc:1:ci");
}

/// A willing X that holds back its answer on one path until told to go on.
struct Gated {
    x: FakeX,
    arrived: Receiver<()>,
    release: mpsc::Sender<()>,
}

fn gated_x(path: &'static str) -> Gated {
    let (arrive, arrived) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let x = FakeX::start(move |request| {
        if request.path == path {
            arrive.send(()).unwrap();
            lock(&released).recv_timeout(Duration::from_secs(10)).unwrap();
        }
        match request.path.as_str() {
            "/2/oauth2/token" => (200, grant(1)),
            "/2/users/me" => (200, r#"{"data":{"username":"captio_test"}}"#.into()),
            _ => (200, "{}".into()),
        }
    });
    Gated { x, arrived, release }
}

fn revoked(x: &FakeX) -> Vec<String> {
    x.requests("/2/oauth2/revoke").iter().map(|request| request.form["token"].clone()).collect()
}

#[test]
fn a_login_stopped_while_x_answers_stores_nothing_and_revokes() {
    let cancel: fn(&Account) = Account::cancel_connect;
    let disconnect: fn(&Account) = |account| assert!(!account.disconnect().unwrap().connected);
    for path in ["/2/oauth2/token", "/2/users/me"] {
        for stop in [cancel, disconnect] {
            let gated = gated_x(path);
            let setup = setup(&gated.x.url);
            let login = connect(&setup.account);
            approve(&authorize(&setup.opened));
            gated.arrived.recv_timeout(Duration::from_secs(10)).unwrap();

            stop(&setup.account);
            gated.release.send(()).unwrap();

            assert_eq!(message(login.join().unwrap()), Error::Cancelled.to_string(), "{path}");
            assert!(setup.store.stored().is_none(), "{path}");
            assert_eq!(revoked(&gated.x), ["refresh-1", "access-1"], "{path}");
        }
    }
}

#[test]
fn a_disconnect_during_a_refresh_waits_and_removes_the_new_pair() {
    let gated = gated_x("/2/oauth2/token");
    let setup = setup(&gated.x.url);
    setup.store.put(0);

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

    assert!(setup.store.stored().is_none());
    assert_eq!(revoked(&gated.x), ["refresh-1", "access-1"]);
}

#[test]
fn a_login_without_a_refresh_token_is_revoked_and_rejected() {
    let x = x_answering(200, r#"{"access_token":"access-1","expires_in":7200}"#);
    let setup = setup(&x.url);
    let login = connect(&setup.account);
    approve(&authorize(&setup.opened));

    assert!(matches!(login.join().unwrap(), Err(Error::Rejected(_))));
    assert!(setup.store.stored().is_none());
    assert_eq!(revoked(&x), ["access-1"]);
}

#[test]
fn a_crowd_of_silent_connections_does_not_displace_the_callback() {
    let loopback = loopback::Loopback::bind(0).unwrap();
    let url = Url::parse(&loopback.redirect_uri()).unwrap();
    let address = (url.host_str().unwrap(), url.port().unwrap());
    // everything is queued before the first poll: the callback first, then more silent ones than are kept
    let mut callback = TcpStream::connect(address).unwrap();
    write!(callback, "GET /callback?state=s&code=the-code HTTP/1.1\r\n\r\n").unwrap();
    let _silent: Vec<_> = (0..40).map(|_| TcpStream::connect(address).unwrap()).collect();

    let code = loopback.wait("s", Duration::from_secs(10), &AtomicBool::new(false));

    assert_eq!(code.unwrap(), "the-code");
}

#[test]
fn a_fresh_token_is_handed_out_without_a_request() {
    let x = willing_x();
    let setup = setup(&x.url);
    setup.store.put(REFRESH_AHEAD_SECS + 60);

    assert_eq!(setup.account.access_token().unwrap(), "access-0");
    assert!(x.requests("/2/oauth2/token").is_empty());
}

#[test]
fn concurrent_callers_cause_one_refresh() {
    let x = FakeX::start(|_| {
        std::thread::sleep(Duration::from_millis(200));
        (200, grant(1))
    });
    let setup = setup(&x.url);
    setup.store.put(REFRESH_AHEAD_SECS - 60);

    std::thread::scope(|scope| {
        let callers: Vec<_> = (0..8).map(|_| scope.spawn(|| setup.account.access_token().unwrap())).collect();
        for caller in callers {
            assert_eq!(caller.join().unwrap(), "access-1");
        }
    });

    let requests = x.requests("/2/oauth2/token");
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].form["grant_type"], "refresh_token");
    assert_eq!(requests[0].form["refresh_token"], "refresh-0");
    assert_eq!(requests[0].form["client_id"], CLIENT_ID);
}

#[test]
fn a_new_pair_is_saved_before_it_is_used() {
    let x = willing_x();
    let setup = setup(&x.url);
    setup.store.put(0);
    // the check before the refresh succeeds, saving the new pair fails
    *lock(&setup.store.broken) = Some(2..=3);

    assert!(matches!(setup.account.access_token(), Err(Error::Keychain(_))));
    assert_eq!(setup.store.stored().unwrap().refresh, "refresh-0");
    assert!(matches!(setup.account.access_token(), Err(Error::Keychain(_))));

    // the keychain works again: the rotated pair was not lost and X is not asked twice
    assert_eq!(setup.account.access_token().unwrap(), "access-1");
    assert_eq!(setup.store.stored().unwrap().refresh, "refresh-1");
    assert_eq!(setup.store.stored().unwrap().username.as_deref(), Some("captio_test"));
    assert_eq!(x.requests("/2/oauth2/token").len(), 1);
}

#[test]
fn a_keychain_that_cannot_be_written_stops_the_refresh() {
    let x = willing_x();
    let setup = setup(&x.url);
    setup.store.put(0);
    *lock(&setup.store.broken) = Some(1..=1);

    assert!(matches!(setup.account.access_token(), Err(Error::Keychain(_))));
    assert!(x.requests("/2/oauth2/token").is_empty());
}

#[test]
fn network_and_server_errors_keep_the_tokens() {
    let nothing = format!("http://127.0.0.1:{}", free_port());
    let busy = x_answering(429, "");
    let broken = x_answering(500, r#"{"error":"invalid_grant"}"#);
    let garbled = x_answering(200, "<html>");
    for (url, expected) in [
        (&nothing, Error::Network),
        (&busy.url, Error::Unavailable(429)),
        (&broken.url, Error::Unavailable(500)),
        (&garbled.url, Error::BadResponse),
    ] {
        let setup = setup(url);
        setup.store.put(0);

        assert_eq!(setup.account.access_token().unwrap_err().to_string(), expected.to_string());
        assert_eq!(setup.store.stored().unwrap().refresh, "refresh-0");
    }
}

#[test]
fn a_check_asks_x_nothing_without_an_account_or_with_a_fresh_token() {
    let x = willing_x();
    let setup = setup(&x.url);
    assert!(!setup.account.check().unwrap().connected);

    setup.store.put(REFRESH_AHEAD_SECS + 60);
    assert!(setup.account.check().unwrap().connected);

    assert!(lock(&x.seen).is_empty());
}

#[test]
fn a_check_refreshes_an_expired_token_without_asking_for_the_name() {
    let x = willing_x();
    let setup = setup(&x.url);
    setup.store.put(0);

    let status = setup.account.check().unwrap();

    assert_eq!((status.connected, status.username.as_deref()), (true, Some("captio_test")));
    assert_eq!(setup.store.stored().unwrap().refresh, "refresh-1");
    assert_eq!(x.requests("/2/oauth2/token").len(), 1);
    assert!(x.requests("/2/users/me").is_empty());
}

#[test]
fn a_check_reports_a_refused_refresh_token() {
    for status in [400, 401] {
        let x = x_answering(status, r#"{"error":"invalid_grant"}"#);
        let setup = setup(&x.url);
        setup.store.put(0);

        assert_eq!(message(setup.account.check()), "Доступ к X истёк, подключите аккаунт снова.");
        assert!(setup.store.stored().is_none());
        // said once: afterwards the account is simply not connected
        assert!(!setup.account.check().unwrap().connected);
    }
}

#[test]
fn a_check_stays_connected_through_passing_failures() {
    let nothing = format!("http://127.0.0.1:{}", free_port());
    let busy = x_answering(429, "");
    let down = x_answering(503, "");
    let forbidden = x_answering(403, "");
    let garbled = x_answering(200, "<html>");
    for url in [&nothing, &busy.url, &down.url, &forbidden.url, &garbled.url] {
        let setup = setup(url);
        setup.store.put(0);

        assert!(setup.account.check().unwrap().connected);
        assert_eq!(setup.store.stored().unwrap().refresh, "refresh-0");
    }

    // a keychain that cannot be written
    let x = willing_x();
    let setup = setup(&x.url);
    setup.store.put(0);
    *lock(&setup.store.broken) = Some(1..=1);
    assert!(setup.account.check().unwrap().connected);
    assert!(x.requests("/2/oauth2/token").is_empty());
}

#[test]
fn a_refused_refresh_token_is_removed() {
    for (status, body) in [(400, r#"{"error":"invalid_grant"}"#), (401, ""), (400, "")] {
        let x = x_answering(status, body);
        let setup = setup(&x.url);
        setup.account.begin_connect(CLIENT_ID).unwrap();
        setup.store.put(0);

        assert!(matches!(setup.account.access_token(), Err(Error::ReconnectRequired)));
        assert!(setup.store.stored().is_none());
        let kept = setup.account.status().unwrap();
        assert_eq!((kept.connected, kept.client_id.as_str()), (false, CLIENT_ID));
        assert!(matches!(setup.account.access_token(), Err(Error::NotConnected)));
    }
}

#[test]
fn disconnect_revokes_removes_and_keeps_the_client_id() {
    let x = willing_x();
    let setup = setup(&x.url);
    setup.account.begin_connect(CLIENT_ID).unwrap();
    setup.store.put(7200);

    let status = setup.account.disconnect().unwrap();

    assert_eq!((status.connected, status.username, status.client_id.as_str()), (false, None, CLIENT_ID));
    assert!(setup.store.stored().is_none());
    let revoked: Vec<String> = x.requests("/2/oauth2/revoke").iter().map(|r| r.form["token"].clone()).collect();
    assert_eq!(revoked, ["refresh-0", "access-0"]);
}

#[test]
fn disconnect_works_offline() {
    let setup = setup(&format!("http://127.0.0.1:{}", free_port()));
    setup.store.put(7200);

    assert!(!setup.account.disconnect().unwrap().connected);
    assert!(setup.store.stored().is_none());
}

#[test]
fn long_tokens_fit_the_windows_credential_limit() {
    let tokens = Tokens {
        client_id: "c".repeat(64),
        access: "a".repeat(1000),
        refresh: "r".repeat(1000),
        expires_at: u64::MAX,
        username: Some("u".repeat(15)),
        connection_id: oauth::random().unwrap(),
    };
    assert!(serde_json::to_vec(&tokens).unwrap().len() <= 2560);
}
