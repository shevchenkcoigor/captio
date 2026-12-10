//! What the account tests of every network share: a fake server on this machine, a secret store that can fail
//! and the browser's side of a login.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use url::{Url, form_urlencoded};

use super::{MemoryStore, StoreError, TokenStore, lock};

#[derive(Debug, Clone)]
pub struct Request {
    pub path: String,
    pub authorization: String,
    pub content_type: String,
    pub form: HashMap<String, String>,
    pub body: String,
}

pub struct Reply {
    /// 0 closes the connection without an answer.
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

type Answers = Box<dyn Fn(&Request) -> Reply + Send + Sync>;

pub struct Fake {
    pub url: String,
    pub seen: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    pub fn start(answers: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
        Self::replying(move |request| {
            let (status, body) = answers(request);
            Reply { status, headers: Vec::new(), body }
        })
    }

    pub fn replying(answers: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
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

    pub fn requests(&self, path: &str) -> Vec<Request> {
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

/// Memory that counts the writes and can be told to refuse them.
#[derive(Default)]
pub struct Store {
    pub memory: MemoryStore,
    pub writes: AtomicUsize,
    /// Writes with a number (from 1) in this range fail.
    pub broken: Mutex<Option<std::ops::RangeInclusive<usize>>>,
    pub undeletable: AtomicBool,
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
        if self.undeletable.load(Ordering::SeqCst) {
            return Err(StoreError("locked".into()));
        }
        self.memory.delete()
    }
}

pub struct Authorize {
    pub redirect_uri: String,
    pub state: String,
    pub query: HashMap<String, String>,
}

/// The login page the account asked the browser to open.
pub fn authorize(opened: &Receiver<String>) -> Authorize {
    let url = Url::parse(&opened.recv_timeout(Duration::from_secs(10)).unwrap()).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    Authorize { redirect_uri: query["redirect_uri"].clone(), state: query["state"].clone(), query }
}

/// What the browser does after the user answered; returns the status of the page.
pub fn visit(url: &str) -> u16 {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).proxy(None).build().into();
    agent.get(url).call().unwrap().status().as_u16()
}

pub fn approve(login: &Authorize) {
    assert_eq!(visit(&format!("{}?state={}&code=the-code", login.redirect_uri, login.state)), 200);
}

/// A port that was free a moment ago.
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A server that holds back its answer on one path until told to go on.
pub struct Gated {
    pub fake: Fake,
    pub arrived: Receiver<()>,
    pub release: mpsc::Sender<()>,
}

pub fn gated(path: &'static str, answers: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Gated {
    let (arrive, arrived) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let fake = Fake::start(move |request| {
        if request.path == path {
            arrive.send(()).unwrap();
            lock(&released).recv_timeout(Duration::from_secs(10)).unwrap();
        }
        answers(request)
    });
    Gated { fake, arrived, release }
}

/// Runs `disconnect` while the server still holds the answer to `refresh`: it has to wait for it.
pub fn disconnect_during_refresh<R: Send, D: Send>(
    gated: &Gated,
    refresh: impl FnOnce() -> R + Send,
    disconnect: impl FnOnce() -> D + Send,
) -> (R, D) {
    std::thread::scope(|scope| {
        let refresh = scope.spawn(refresh);
        gated.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
        let disconnect = scope.spawn(disconnect);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!disconnect.is_finished());
        gated.release.send(()).unwrap();
        (refresh.join().unwrap(), disconnect.join().unwrap())
    })
}

/// Approves the login and runs `stop` while the server still holds an answer it waits for. Returns what the
/// login got.
pub fn stop_while_held<R>(
    gated: &Gated,
    opened: &Receiver<String>,
    login: std::thread::JoinHandle<R>,
    stop: impl FnOnce(),
) -> R {
    approve(&authorize(opened));
    gated.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    stop();
    gated.release.send(()).unwrap();
    login.join().unwrap()
}
