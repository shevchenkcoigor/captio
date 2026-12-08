//! The one-time web server on this computer that a network redirects the browser to after a login.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use url::form_urlencoded;

use super::sanitized;

const CALLBACK_PATH: &str = "/callback";
/// How soon a cancel or a request is noticed.
const POLL: Duration = Duration::from_millis(20);
/// Browsers open spare connections that send nothing; they are read side by side and dropped after this.
const IDLE: Duration = Duration::from_secs(10);
/// More than a browser opens. The oldest makes room for a new one.
const MAX_CONNECTIONS: usize = 16;
/// Far above a callback with its headers (cookies of other apps on this computer are sent too).
const MAX_REQUEST: usize = 32 * 1024;

/// `EAFNOSUPPORT`, which has no [`ErrorKind`].
#[cfg(windows)]
const UNSUPPORTED_FAMILY: i32 = 10047;
#[cfg(target_os = "linux")]
const UNSUPPORTED_FAMILY: i32 = 97;
#[cfg(target_os = "macos")]
const UNSUPPORTED_FAMILY: i32 = 47;

/// Why no authorization code came. Each network words these for the user itself.
#[derive(Debug)]
pub enum Error {
    PortBusy(u16),
    Listen(u16, std::io::Error),
    Denied,
    Cancelled,
    TimedOut,
    /// An error code from the network, safe to show.
    Rejected(String),
}

pub fn callback_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

/// [`callback_url`] for a network that wants the name; answered by [`Loopback::bind_localhost`].
pub fn localhost_callback_url(port: u16) -> String {
    format!("http://localhost:{port}{CALLBACK_PATH}")
}

pub struct Loopback {
    /// 127.0.0.1, and `::1` after [`Loopback::bind_localhost`].
    listeners: Vec<TcpListener>,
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
    /// Listens on 127.0.0.1. Port 0 takes any free one.
    pub fn bind(port: u16) -> Result<Self, Error> {
        let failed = |error| bind_error(port, error);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        Ok(Self { listeners: vec![listener], port })
    }

    /// [`Self::bind`] and the same port on `::1`: a browser may resolve `localhost` to either, and whoever else
    /// listens there would get the redirect.
    pub fn bind_localhost(port: u16) -> Result<Self, Error> {
        let mut loopback = Self::bind(port)?;
        match TcpListener::bind((Ipv6Addr::LOCALHOST, loopback.port)) {
            Ok(listener) => {
                listener.set_nonblocking(true).map_err(|error| bind_error(loopback.port, error))?;
                loopback.listeners.push(listener);
            }
            // no IPv6 on this computer, so `localhost` cannot lead there
            Err(error) if no_ipv6(&error) => {}
            Err(error) => return Err(bind_error(loopback.port, error)),
        }
        Ok(loopback)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The [`callback_url`] of this server.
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
            // an accept error concerns one connection; the next poll tries again
            let accepted = self.listeners.iter().flat_map(|listener| std::iter::from_fn(|| listener.accept().ok()));
            for (stream, _) in accepted.take(MAX_CONNECTIONS) {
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

fn bind_error(port: u16, error: std::io::Error) -> Error {
    match error.kind() {
        ErrorKind::AddrInUse => Error::PortBusy(port),
        _ => Error::Listen(port, error),
    }
}

fn no_ipv6(error: &std::io::Error) -> bool {
    error.kind() == ErrorKind::AddrNotAvailable || error.raw_os_error() == Some(UNSUPPORTED_FAMILY)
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
    // anyone on this computer can call the port: only the network knows the state
    if value("state").as_deref() != Some(state) {
        return ("400 Bad Request", "Эта ссылка не относится к текущему входу.", None);
    }
    if let Some(error) = value("error") {
        let error = if error == "access_denied" {
            Error::Denied
        } else {
            Error::Rejected(sanitized(&error).unwrap_or_else(|| "ошибка авторизации".into()))
        };
        return ("200 OK", "Доступ не выдан. Вернитесь в Captio.", Some(Err(error)));
    }
    match value("code").filter(|code| !code.is_empty()) {
        Some(code) => ("200 OK", "Ответ получен. Вернитесь в Captio.", Some(Ok(code))),
        None => ("400 Bad Request", "В ответе нет кода входа.", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_ipv6_is_passed_over() {
        assert!(no_ipv6(&ErrorKind::AddrNotAvailable.into()));
        assert!(no_ipv6(&std::io::Error::from_raw_os_error(UNSUPPORTED_FAMILY)));
        // what Windows says about a reserved port, among others
        assert!(!no_ipv6(&ErrorKind::PermissionDenied.into()));
        assert!(!no_ipv6(&ErrorKind::AddrInUse.into()));
    }
}
