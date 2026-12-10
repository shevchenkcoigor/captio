//! The requests to X and the values they are built from.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

use super::{Endpoints, Error};
pub(super) use crate::core::auth::{Failure, Grant, agent};
use crate::core::auth::{OPTIONAL_TIMEOUT, read_grant, sanitized};

/// `offline.access` gives the refresh token. The write scopes are asked now so that posting needs no new login.
pub(super) const SCOPES: &str = "tweet.read tweet.write users.read media.write offline.access";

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
    crate::core::auth::random().ok_or(Error::Internal)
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
    read_grant(http.post(&endpoints.token).send_form(form.iter().copied()), error_code)
}

fn error_code(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    sanitized(value.get("error")?.as_str()?)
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
