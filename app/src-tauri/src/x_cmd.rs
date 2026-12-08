use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::core::x::{Account, Error, Status};

type Shared<'a> = State<'a, Arc<Account>>;

/// The account with the real X, keychain and browser.
#[cfg(not(feature = "e2e"))]
pub fn account(data_dir: PathBuf) -> Account {
    use crate::core::x::Config;

    let browser = |url: &str| open::that_detached(url);
    Account::new(Config::new(data_dir), Box::new(crate::secrets::Keychain::X), Box::new(browser))
}

#[cfg(feature = "e2e")]
pub fn account(data_dir: PathBuf) -> Account {
    crate::e2e::account(data_dir)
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
pub async fn x_status(account: Shared<'_>) -> Result<Status, Error> {
    blocking(account, Account::status).await
}

#[tauri::command]
pub async fn x_check(account: Shared<'_>) -> Result<Status, Error> {
    blocking(account, Account::check).await
}

#[tauri::command]
pub async fn x_connect(account: Shared<'_>, client_id: String) -> Result<Status, Error> {
    // registered before the long wait moves to another thread, so that a cancel finds it
    let attempt = account.begin_connect(&client_id)?;
    blocking(account, move |account| account.finish_connect(attempt)).await
}

#[tauri::command]
pub fn x_cancel_connect(account: Shared<'_>) {
    account.cancel_connect();
}

#[tauri::command]
pub async fn x_disconnect(account: Shared<'_>) -> Result<Status, Error> {
    blocking(account, Account::disconnect).await
}

#[tauri::command]
pub async fn x_open_console() -> Result<(), Error> {
    // a window test must not open a browser on the machine that runs it
    #[cfg(not(feature = "e2e"))]
    open::that_detached(crate::core::x::CONSOLE_URL).map_err(Error::Browser)?;
    Ok(())
}
