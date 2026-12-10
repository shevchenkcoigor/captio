//! What the window tests use instead of the outside world: fakes of the networks, a browser that is one HTTP
//! request and tokens in memory. Only in builds with the `e2e` feature.

use std::path::PathBuf;

use crate::core::pinterest;
use crate::core::x::{Account, Config, Endpoints, MemoryStore};

const X_URL_ENV: &str = "CAPTIO_E2E_X_URL";
/// The discard port, where nothing listens: a test build without a fake must not reach the real X.
const NO_X: &str = "http://127.0.0.1:9";

pub fn account(data_dir: PathBuf) -> Account {
    let base = std::env::var(X_URL_ENV).unwrap_or_else(|_| NO_X.into());
    let config = Config { endpoints: Endpoints::at(&base), ..Config::new(data_dir) };
    Account::new(config, Box::new(MemoryStore::default()), Box::new(browse))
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

const PINTEREST_URL_ENV: &str = "CAPTIO_E2E_PINTEREST_URL";

pub fn pinterest_account(data_dir: PathBuf) -> pinterest::Account {
    // the same discard port as for X: never the real Pinterest
    let base = std::env::var(PINTEREST_URL_ENV).unwrap_or_else(|_| NO_X.into());
    let config = pinterest::Config { endpoints: pinterest::Endpoints::at(&base), ..pinterest::Config::new(data_dir) };
    let stores = pinterest::Stores {
        app: Box::new(MemoryStore::default()),
        tokens: Box::new(MemoryStore::default()),
        access: Box::new(MemoryStore::default()),
    };
    pinterest::Account::new(config, stores, Box::new(browse))
}
