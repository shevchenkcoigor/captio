//! The requests to X and the values they are built from.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig};
use url::Url;

use super::{Endpoints, Error};

/// `offline.access` gives the refresh token. The write scopes are asked now so that posting needs no new login.
pub(super) const SCOPES: &str = "tweet.read tweet.write users.read media.write offline.access";
/// For a token request. Long, because giving up on a refresh that X has already performed loses the login.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);
/// For the requests the app can do without (name, revoke): the user is waiting.
const OPTIONAL_TIMEOUT: Duration = Duration::from_secs(10);
/// 32 bytes are 43 base64url characters, the shortest PKCE verifier allowed (RFC 7636).
const RANDOM_BYTES: usize = 32;

pub(super) struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn new() -> Result<Self, Error> {
        let verifier = random()?;
        let challenge = challenge(&verifier);
        Ok(Self { verifier, challenge })
    }
}

/// The S256 method of RFC 7636.
pub(super) fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub(super) fn random() -> Result<String, Error> {
    let mut bytes = [0u8; RANDOM_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| Error::Internal)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) fn authorize_url(
    endpoints: &Endpoints,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> Result<String, Error> {
    let mut url = Url::parse(&endpoints.authorize).map_err(|_| Error::Internal)?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("scope", SCOPES),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ]);
    // X documents %20 between scopes; a literal plus is already %2B, so every remaining one is a space
    let query = url.query().unwrap_or_default().replace('+', "%20");
    url.set_query(Some(&query));
    Ok(url.into())
}

pub(super) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TOKEN_TIMEOUT))
        .http_status_as_error(false)
        // a redirect must not carry a token anywhere else
        .max_redirects(0)
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

/// A successful token answer. Not `Debug`, so that it cannot be printed.
#[derive(Deserialize)]
pub(super) struct Grant {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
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
    /// Whether X says the refresh token is no good, as opposed to being unable to answer now.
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

pub(super) fn exchange(
    http: &ureq::Agent,
    endpoints: &Endpoints,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<Grant, Failure> {
    token(
        http,
        endpoints,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ],
    )
}

pub(super) fn refresh(
    http: &ureq::Agent,
    endpoints: &Endpoints,
    client_id: &str,
    refresh_token: &str,
) -> Result<Grant, Failure> {
    token(
        http,
        endpoints,
        &[("grant_type", "refresh_token"), ("client_id", client_id), ("refresh_token", refresh_token)],
    )
}

fn token(http: &ureq::Agent, endpoints: &Endpoints, form: &[(&str, &str)]) -> Result<Grant, Failure> {
    let mut response = http.post(&endpoints.token).send_form(form.iter().copied()).map_err(|_| Failure::Network)?;
    let status = response.status();
    let body = response.body_mut().read_to_string().map_err(|_| Failure::Network)?;
    if !status.is_success() {
        return Err(Failure::Status { status: status.as_u16(), code: error_code(&body) });
    }
    serde_json::from_str::<Grant>(&body).ok().filter(|grant| !grant.access_token.is_empty()).ok_or(Failure::Malformed)
}

fn error_code(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    sanitized(value.get("error")?.as_str()?)
}

/// OAuth error codes are short lowercase words; anything else is not repeated to the user.
pub(super) fn sanitized(code: &str) -> Option<String> {
    let word = !code.is_empty() && code.len() <= 40 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    word.then(|| code.to_owned())
}

pub(super) fn username(http: &ureq::Agent, endpoints: &Endpoints, access_token: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Me {
        data: User,
    }
    #[derive(Deserialize)]
    struct User {
        username: String,
    }
    let mut response = http
        .get(&endpoints.me)
        .header("Authorization", format!("Bearer {access_token}"))
        .config()
        .timeout_global(Some(OPTIONAL_TIMEOUT))
        .build()
        .call()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.body_mut().read_to_string().ok()?;
    Some(serde_json::from_str::<Me>(&body).ok()?.data.username)
}

/// Best effort: the local copy is removed whatever X answers.
pub(super) fn revoke(http: &ureq::Agent, endpoints: &Endpoints, client_id: &str, token: &str) {
    let sent = http
        .post(&endpoints.revoke)
        .config()
        .timeout_global(Some(OPTIONAL_TIMEOUT))
        .build()
        .send_form([("client_id", client_id), ("token", token)]);
    drop(sent);
}
