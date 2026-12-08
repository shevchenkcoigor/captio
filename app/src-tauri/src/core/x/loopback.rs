//! The one-time web server on 127.0.0.1 that X redirects the browser to.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use url::form_urlencoded;

use super::{Error, oauth};

const CALLBACK_PATH: &str = "/callback";
/// How soon a cancel or a request is noticed.
const POLL: Duration = Duration::from_millis(20);
/// Browsers open spare connections that send nothing; they are read side by side and dropped after this.
const IDLE: Duration = Duration::from_secs(10);
/// More than a browser opens. The oldest makes room for a new one.
const MAX_CONNECTIONS: usize = 16;
/// Far above a callback with its headers (cookies of other 127.0.0.1 apps are sent too).
const MAX_REQUEST: usize = 32 * 1024;

pub(super) fn callback_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

pub(super) struct Loopback {
    listener: TcpListener,
    port: u16,
}

struct Connection {
    stream: TcpStream,
    request: Vec<u8>,
    since: Instant,
}

/// What a request means for the login; `None` leaves it waiting.
type Outcome = Option<Result<String, Error>>;

impl Loopback {
    pub fn bind(port: u16) -> Result<Self, Error> {
        let failed = |error: std::io::Error| match error.kind() {
            ErrorKind::AddrInUse => Error::PortBusy(port),
            _ => Error::Listen(port, error),
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        Ok(Self { listener, port })
    }

    pub fn redirect_uri(&self) -> String {
        callback_url(self.port)
    }

    /// Returns the authorization code. The port is free once this returns.
    pub fn wait(self, state: &str, timeout: Duration, cancelled: &AtomicBool) -> Result<String, Error> {
        let deadline = Instant::now() + timeout;
        let mut connections: Vec<Connection> = Vec::new();
        loop {
            // Bounded, so a stream of connections cannot keep the loop from reading or noticing a cancel. It also
            // means that making room (oldest first) never drops one accepted in this poll, which is still unread.
            for _ in 0..MAX_CONNECTIONS {
                // an accept error concerns one connection; the next poll tries again
                let Ok((stream, _)) = self.listener.accept() else { break };
                if stream.set_nonblocking(true).is_err() {
                    continue;
                }
                if connections.len() == MAX_CONNECTIONS {
                    connections.remove(0);
                }
                connections.push(Connection { stream, request: Vec::new(), since: Instant::now() });
            }
            let mut index = 0;
            while index < connections.len() {
                let connection = &mut connections[index];
                let open = connection.receive();
                if connection.request.windows(4).any(|window| window == b"\r\n\r\n") {
                    if let Some(outcome) = connections.remove(index).answer(state) {
                        return outcome;
                    }
                } else if !open || connection.since.elapsed() > IDLE {
                    connections.remove(index);
                } else {
                    index += 1;
                }
            }
            if cancelled.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::TimedOut);
            }
            std::thread::sleep(POLL);
        }
    }
}

impl Connection {
    /// Reads what has arrived; `false` when nothing more will be accepted.
    fn receive(&mut self) -> bool {
        let mut chunk = [0u8; 2048];
        while self.request.len() <= MAX_REQUEST {
            match self.stream.read(&mut chunk) {
                Ok(0) => return false,
                Ok(read) => self.request.extend_from_slice(&chunk[..read]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return true,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        false
    }

    fn answer(mut self, state: &str) -> Outcome {
        let request = String::from_utf8_lossy(&self.request);
        let (status, text, outcome) = reply(request.lines().next().unwrap_or_default(), state);
        let page = format!("<!doctype html><meta charset=\"utf-8\"><title>Captio</title><p>{text}</p>");
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        // the page is a courtesy: the login goes on even if the browser has gone
        let sent = self
            .stream
            .set_nonblocking(false)
            .and_then(|()| self.stream.set_write_timeout(Some(Duration::from_secs(1))))
            .and_then(|()| self.stream.write_all(response.as_bytes()))
            .and_then(|()| self.stream.shutdown(Shutdown::Write));
        drop(sent);
        outcome
    }
}

/// Status line, page text and outcome for a request line such as `GET /callback?code=1&state=2 HTTP/1.1`.
fn reply(request_line: &str, state: &str) -> (&'static str, &'static str, Outcome) {
    let mut parts = request_line.split(' ');
    let (method, target) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if method != "GET" || path != CALLBACK_PATH {
        return ("404 Not Found", "Здесь ничего нет.", None);
    }
    let value = |name: &str| {
        form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == name).map(|(_, value)| value.into_owned())
    };
    // anyone on this computer can call the port: only X knows the state
    if value("state").as_deref() != Some(state) {
        return ("400 Bad Request", "Эта ссылка не относится к текущему входу.", None);
    }
    if let Some(error) = value("error") {
        let error = if error == "access_denied" {
            Error::Denied
        } else {
            Error::Rejected(oauth::sanitized(&error).unwrap_or_else(|| "ошибка авторизации".into()))
        };
        return ("200 OK", "Доступ не выдан. Вернитесь в Captio.", Some(Err(error)));
    }
    match value("code").filter(|code| !code.is_empty()) {
        Some(code) => ("200 OK", "Ответ получен. Вернитесь в Captio.", Some(Ok(code))),
        None => ("400 Bad Request", "В ответе нет кода входа.", None),
    }
}
