//! Publishing a post with text and at most one image.
//!
//! A post is public and paid, so `POST /2/tweets` is never repeated unless X has said that it refused it.

use std::io::Read;
use std::sync::{TryLockError, TryLockResult};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::{Value, json};
use ureq::SendBody;

use super::{Account, Error, now};

/// The limit of X for an image.
const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
/// Enough for the largest image (7 MB as base64) at about 200 kbit/s.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long X may take to process an image before the publish is given up.
const PROCESSING_LIMIT: Duration = Duration::from_secs(2 * 60);
/// A connection that takes longer will not carry a request either.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// The digits of the largest 64 bit number, which is what X uses as an id.
const MAX_ID_DIGITS: usize = 20;
/// Characters of an explanation from X that are shown.
const MAX_DETAIL: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Post {
    pub id: String,
    pub url: String,
}

/// What came of one request.
enum Outcome {
    Answered {
        status: u16,
        /// Seconds until the rate limit ends.
        wait: Option<u64>,
        /// `None` when it could not be read.
        body: Option<String>,
    },
    /// The request certainly did not reach X.
    NotSent,
    /// X may have received the request, but no answer came.
    Lost,
}

/// Remembers whether the sending of a body has begun: without its body X cannot act on a request.
struct Tracked<'a> {
    body: &'a [u8],
    started: bool,
}

impl Read for Tracked<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.started = true;
        self.body.read(buffer)
    }
}

impl Account {
    /// Publishes `text`, an image (standard base64 of the file) or both to the account of the login
    /// `connection_id` ([`super::Status::connection_id`]), and to no other. Blocks while the image is uploaded.
    ///
    /// # Errors
    /// The input is unsuitable, another publish is running, there is no access, or X or the network failed.
    /// Only [`Error::PostUnconfirmed`] leaves open whether the post exists; after any other error it does not.
    pub fn publish(&self, connection_id: &str, text: &str, image: Option<&str>) -> Result<Post, Error> {
        let text = text.trim();
        let image = match image {
            Some(image) => Some((image, check_image(image)?)),
            None if text.is_empty() => return Err(Error::EmptyPost),
            None => None,
        };
        let _publishing = free(self.publishing.try_lock())?;
        // one refresh for the whole publish: a second refusal is not about the age of the token
        let mut renewed = false;

        let mut post = serde_json::Map::new();
        if !text.is_empty() {
            post.insert("text".into(), text.into());
        }
        if let Some((image, category)) = image {
            let media = self.upload(connection_id, image, category, &mut renewed)?;
            post.insert("media".into(), json!({ "media_ids": [media] }));
        }
        let body = Value::Object(post).to_string();

        let endpoint = &self.config.endpoints.tweets;
        let (outcome, username) = self.authorized(connection_id, &mut renewed, |token| {
            send(&self.http, endpoint, token, body.as_bytes(), self.config.post_timeout)
        })?;
        let id = match outcome {
            Outcome::NotSent => return Err(Error::Network),
            Outcome::Answered { status: status @ 400..=499, wait, body } => {
                return Err(refusal(status, wait, body.as_deref()));
            }
            Outcome::Answered { status: 200..=299, body: Some(body), .. } => {
                let answer = serde_json::from_str(&body).ok();
                answer.as_ref().and_then(data_id).filter(|id| is_post_id(id)).ok_or(Error::PostUnconfirmed)?
            }
            Outcome::Answered { .. } | Outcome::Lost => return Err(Error::PostUnconfirmed),
        };
        let url = post_url(&id, username.as_deref());
        Ok(Post { id, url })
    }

    /// Opens a published post in the browser.
    ///
    /// # Errors
    /// `id` is not a number, or the browser cannot be opened.
    pub fn open_post(&self, id: &str) -> Result<(), Error> {
        if !is_post_id(id) {
            return Err(Error::InvalidPostId);
        }
        // the name only makes the link nicer, so an unreadable store is no failure
        let username = self.load().ok().flatten().and_then(|tokens| tokens.username);
        (self.open_url)(&post_url(id, username.as_deref())).map_err(Error::Browser)
    }

    /// Returns the id of the uploaded image, once X can use it. Nothing is published by this, whatever happens.
    fn upload(&self, connection_id: &str, image: &str, category: &str, renewed: &mut bool) -> Result<String, Error> {
        let body = json!({ "media": image, "media_category": category }).to_string();
        let endpoint = &self.config.endpoints.media_upload;
        let (outcome, _) = self.authorized(connection_id, renewed, |token| {
            send(&self.http, endpoint, token, body.as_bytes(), UPLOAD_TIMEOUT)
        })?;
        let mut answer = media_answer(outcome)?;
        let id = data_id(&answer).ok_or(Error::BadResponse)?;

        // X processes some uploads (animated GIFs) after answering, and says when to ask again
        let deadline = Instant::now() + PROCESSING_LIMIT;
        let mut processing = answer.pointer("/data/processing_info");
        while let Some(info) = processing {
            match info["state"].as_str() {
                Some("succeeded") => break,
                Some("failed") => return Err(Error::MediaFailed),
                _ => {}
            }
            let wait = Duration::from_secs(info["check_after_secs"].as_u64().unwrap_or(1).max(1));
            if wait > deadline.saturating_duration_since(Instant::now()) {
                return Err(Error::MediaNotReady);
            }
            std::thread::sleep(wait);
            let (outcome, _) =
                self.authorized(connection_id, renewed, |token| status(&self.http, endpoint, token, &id))?;
            answer = media_answer(outcome)?;
            // an answer without the state does not say that the image is ready
            processing = Some(answer.pointer("/data/processing_info").ok_or(Error::BadResponse)?);
        }
        Ok(id)
    }

    /// Sends with the token of the login `connection_id`, and once more with a new one after a 401. Also gives
    /// the account name that belongs to the token used.
    fn authorized(
        &self,
        connection_id: &str,
        renewed: &mut bool,
        send: impl Fn(&str) -> Outcome,
    ) -> Result<(Outcome, Option<String>), Error> {
        loop {
            let tokens = self.current(Some(connection_id))?;
            let outcome = send(&tokens.access);
            if !matches!(outcome, Outcome::Answered { status: 401, .. }) {
                return Ok((outcome, tokens.username));
            }
            if std::mem::replace(renewed, true) {
                return Err(Error::AccessRejected);
            }
            self.expire(&tokens.access)?;
        }
    }
}

fn post_url(id: &str, username: Option<&str>) -> String {
    let username = username
        .filter(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'));
    match username {
        Some(username) => format!("https://x.com/{username}/status/{id}"),
        None => format!("https://x.com/i/web/status/{id}"),
    }
}

/// The answer to a request about media: none of its failures leaves a post behind.
fn media_answer(outcome: Outcome) -> Result<Value, Error> {
    match outcome {
        Outcome::NotSent | Outcome::Lost => Err(Error::Network),
        Outcome::Answered { status: status @ 400..=499, wait, body } => Err(refusal(status, wait, body.as_deref())),
        Outcome::Answered { status: 200..=299, body, .. } => {
            body.and_then(|body| serde_json::from_str(&body).ok()).ok_or(Error::BadResponse)
        }
        Outcome::Answered { status, .. } => Err(Error::Unavailable(status)),
    }
}

fn free<T>(attempt: TryLockResult<T>) -> Result<T, Error> {
    match attempt {
        Ok(guard) => Ok(guard),
        Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => Err(Error::PublishInProgress),
    }
}

/// One POST of JSON. The agent follows no redirect and repeats nothing.
fn send(http: &ureq::Agent, url: &str, token: &str, body: &[u8], timeout: Duration) -> Outcome {
    let mut tracked = Tracked { body, started: false };
    let sent = http
        .post(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header("Content-Length", body.len().to_string())
        .config()
        .timeout_global(Some(timeout))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .build()
        .send(SendBody::from_reader(&mut tracked));
    match sent {
        Ok(response) => answered(response, token),
        Err(_) if tracked.started => Outcome::Lost,
        Err(_) => Outcome::NotSent,
    }
}

/// Asks how far X has processed an uploaded file.
fn status(http: &ureq::Agent, url: &str, token: &str, media_id: &str) -> Outcome {
    let sent = http
        .get(url)
        .query("media_id", media_id)
        .query("command", "STATUS")
        .header("Authorization", format!("Bearer {token}"))
        .call();
    // a question changes nothing, so a lost one is no different from one never sent
    sent.map_or(Outcome::NotSent, |response| answered(response, token))
}

fn answered(mut response: ureq::http::Response<ureq::Body>, token: &str) -> Outcome {
    let header = |name: &str| response.headers().get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
    let reset = header("x-rate-limit-reset").and_then(|at| at.checked_sub(now())).filter(|&wait| wait > 0);
    let wait = reset.or_else(|| header("retry-after"));
    let status = response.status().as_u16();
    // X has no reason to repeat the token, and an explanation from it is shown to the user
    let body = response.body_mut().read_to_string().ok().map(|body| body.replace(token, "***"));
    Outcome::Answered { status, wait, body }
}

/// A 4xx other than 401: X did not do what was asked.
fn refusal(status: u16, wait: Option<u64>, body: Option<&str>) -> Error {
    match status {
        402 => Error::NoCredits,
        429 => Error::RateLimited(wait),
        _ => Error::Refused(body.and_then(detail).unwrap_or_else(|| format!("HTTP {status}"))),
    }
}

/// The explanation in an error answer of X.
fn detail(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let text = ["/detail", "/errors/0/message", "/title"].iter().find_map(|path| value.pointer(path)?.as_str())?;
    let shown: String = text.chars().take(MAX_DETAIL).map(|c| if c.is_control() { ' ' } else { c }).collect();
    Some(shown).filter(|shown| !shown.trim().is_empty())
}

pub(super) fn retry_hint(wait: Option<u64>) -> String {
    let Some(seconds) = wait else { return "Повторите позже.".into() };
    let minutes = seconds.div_ceil(60);
    match (seconds, minutes) {
        (..60, _) => format!("Повторите через {seconds} с."),
        (_, ..60) => format!("Повторите через {minutes} мин."),
        _ => format!("Повторите через {} ч {} мин.", minutes / 60, minutes % 60),
    }
}

fn data_id(value: &Value) -> Option<String> {
    let id = value.pointer("/data/id")?.as_str()?;
    (!id.is_empty()).then(|| id.to_owned())
}

fn is_post_id(id: &str) -> bool {
    (1..=MAX_ID_DIGITS).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
}

/// Checks the size and, by its first bytes, the type; returns the `media_category` for the upload.
///
/// Every GIF is a `tweet_gif`: X asks for that for an animated one and takes it for any.
fn check_image(image: &str) -> Result<&'static str, Error> {
    let bytes = STANDARD.decode(image).map_err(|_| Error::UnreadableImage)?;
    let gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let supported = gif
        || bytes.starts_with(b"\xFF\xD8\xFF")
        || bytes.starts_with(b"\x89PNG\r\n\x1A\n")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"));
    if !supported {
        return Err(Error::UnsupportedImage);
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(Error::ImageTooLarge);
    }
    Ok(if gif { "tweet_gif" } else { "tweet_image" })
}

/// Whether X may treat something in `text` as a link, which makes the post dearer.
///
/// Errs towards `true`, so that the price is never understated: any dot between a word and two letters counts
/// as a domain, which also catches a file name or a missing space after a full stop.
pub fn has_link(text: &str) -> bool {
    let lower = text.to_lowercase();
    if lower.contains("http://") || lower.contains("https://") {
        return true;
    }
    let chars: Vec<char> = lower.chars().collect();
    chars.windows(4).any(|window| {
        let &[before, dot, first, second] = window else { return false };
        dot == '.'
            && !before.is_whitespace()
            && !before.is_ascii_punctuation()
            && first.is_alphabetic()
            && second.is_alphabetic()
    })
}
