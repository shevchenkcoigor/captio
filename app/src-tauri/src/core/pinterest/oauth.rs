//! The requests to Pinterest.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use url::Url;

use super::{Credentials, Endpoints, Error};
use crate::core::auth::{Failure, Grant, OPTIONAL_TIMEOUT, read_grant, sanitized};

/// Pinterest separates them with commas. The pin scopes are asked now so that posting needs no new login.
const SCOPES: &str = "user_accounts:read,boards:read,pins:read,pins:write";

pub(super) fn authorize_url(
    endpoints: &Endpoints,
    app_id: &str,
    redirect_uri: &str,
    state: &str,
) -> Result<String, Error> {
    let mut url = Url::parse(&endpoints.authorize).map_err(|_| Error::Internal)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", app_id),
        ("redirect_uri", redirect_uri),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("state", state),
    ]);
    Ok(url.into())
}

pub(super) fn exchange(
    http: &ureq::Agent,
    endpoints: &Endpoints,
    app: &Credentials,
    code: &str,
    redirect_uri: &str,
) -> Result<Grant, Failure> {
    token(
        http,
        endpoints,
        app,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            // for apps created before 2025-09-25; newer ones get such a refresh token anyway
            ("continuous_refresh", "true"),
        ],
    )
}

pub(super) fn refresh(
    http: &ureq::Agent,
    endpoints: &Endpoints,
    app: &Credentials,
    refresh_token: &str,
) -> Result<Grant, Failure> {
    token(http, endpoints, app, &[("grant_type", "refresh_token"), ("refresh_token", refresh_token)])
}

fn token(
    http: &ureq::Agent,
    endpoints: &Endpoints,
    app: &Credentials,
    form: &[(&str, &str)],
) -> Result<Grant, Failure> {
    let basic = STANDARD.encode(format!("{}:{}", app.app_id, app.app_secret));
    let sent =
        http.post(&endpoints.token).header("Authorization", format!("Basic {basic}")).send_form(form.iter().copied());
    read_grant(sent, error_code)
}

/// The number of a Pinterest error, or an OAuth error word. The message is not repeated: it is free text.
fn error_code(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    if let Some(word) = value.get("error").and_then(|error| error.as_str()) {
        return sanitized(word);
    }
    value.get("code")?.as_u64().map(|code| format!("код {code}"))
}

pub(super) fn username(http: &ureq::Agent, endpoints: &Endpoints, access_token: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct UserAccount {
        username: String,
    }
    let mut response = http
        .get(&endpoints.user_account)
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
    Some(serde_json::from_str::<UserAccount>(&body).ok()?.username)
}
