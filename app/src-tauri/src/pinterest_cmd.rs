use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

#[cfg(not(feature = "e2e"))]
use crate::core::auth::login::LoginError;
use crate::core::pinterest::{Account, Error, Status};

type Shared<'a> = State<'a, Arc<Account>>;

/// The account with the real Pinterest, keychain and browser.
#[cfg(not(feature = "e2e"))]
pub fn account(data_dir: PathBuf) -> Account {
    use crate::core::pinterest::{Config, Stores};
    use crate::secrets::Keychain;

    let stores = Stores {
        app: Box::new(Keychain::PINTEREST_APP),
        tokens: Box::new(Keychain::PINTEREST_TOKENS),
        access: Box::new(Keychain::PINTEREST_ACCESS),
    };
    let browser = |url: &str| open::that_detached(url);
    Account::new(Config::new(data_dir), stores, Box::new(browser))
}

#[cfg(feature = "e2e")]
pub fn account(data_dir: PathBuf) -> Account {
    crate::e2e::pinterest_account(data_dir)
}

/// Keychain and network calls block, so they run off the UI thread.
async fn blocking<T: Send + 'static>(
    account: Shared<'_>,
    work: impl FnOnce(&Account) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let account = Arc::clone(&account);
    tauri::async_runtime::spawn_blocking(move || work(&account)).await.map_err(|_| Error::Internal)?
}

#[tauri::command]
pub async fn pinterest_status(account: Shared<'_>) -> Result<Status, Error> {
    blocking(account, Account::status).await
}

#[tauri::command]
pub async fn pinterest_check(account: Shared<'_>) -> Result<Status, Error> {
    blocking(account, Account::check).await
}

#[tauri::command]
pub async fn pinterest_connect(account: Shared<'_>, app_id: String, app_secret: String) -> Result<Status, Error> {
    // registered before the long wait moves to another thread, so that a cancel finds it
    let attempt = account.begin_connect(&app_id, &app_secret)?;
    blocking(account, move |account| account.finish_connect(attempt)).await
}

#[tauri::command]
pub fn pinterest_cancel_connect(account: Shared<'_>) {
    account.cancel_connect();
}

#[tauri::command]
pub async fn pinterest_disconnect(account: Shared<'_>) -> Result<Status, Error> {
    blocking(account, Account::disconnect).await
}

#[tauri::command]
pub async fn pinterest_open_console() -> Result<(), Error> {
    // a window test must not open a browser on the machine that runs it
    #[cfg(not(feature = "e2e"))]
    open::that_detached(crate::core::pinterest::CONSOLE_URL).map_err(LoginError::Browser)?;
    Ok(())
}
