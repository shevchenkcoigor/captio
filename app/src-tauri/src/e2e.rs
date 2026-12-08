//! What the window tests use instead of the outside world: a fake X, a browser that is one HTTP request and
//! tokens in memory. Only in builds with the `e2e` feature.

use std::path::PathBuf;

use crate::core::x::{Account, Config, Endpoints, MemoryStore};

const X_URL_ENV: &str = "CAPTIO_E2E_X_URL";
/// The discard port, where nothing listens: a test build without a fake must not reach the real X.
const NO_X: &str = "http://127.0.0.1:9";

pub fn account(data_dir: PathBuf) -> Account {
    let base = std::env::var(X_URL_ENV).unwrap_or_else(|_| NO_X.into());
    let endpoints = Endpoints::at(&base);
    let authorize = endpoints.authorize.clone();
    let config = Config { endpoints, ..Config::new(data_dir) };
    // only the fake's login page is visited: a link to a post leads to the real X
    let browser = move |url: &str| if url.starts_with(&authorize) { browse(url) } else { Ok(()) };
    Account::new(config, Box::new(MemoryStore::default()), Box::new(browser))
}

/// Follows the redirect of the fake's authorize page to the app's callback, on its own thread because the
/// callback is served only after this returns.
fn browse(url: &str) -> std::io::Result<()> {
    let url = url.to_owned();
    std::thread::Builder::new().spawn(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        if agent.get(&url).call().is_err() {
            eprintln!("e2e browser: the authorize request failed");
        }
    })?;
    Ok(())
}
