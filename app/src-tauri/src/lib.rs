pub mod core;
#[cfg(feature = "e2e")]
mod e2e;
mod networks_cmd;
mod pinterest_cmd;
#[cfg(not(feature = "e2e"))]
mod secrets;
mod x_cmd;

use std::sync::Arc;

use tauri::Manager;
// Test builds replace the keychain and the browser; this tells Cargo the two crates are left out on purpose.
#[cfg(feature = "e2e")]
use {keyring as _, open as _};

// The WebDriver server lets any local process drive the app, so a release build must never contain it.
#[cfg(all(feature = "e2e", not(debug_assertions)))]
compile_error!("the `e2e` feature is only for debug test builds");

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // First, so that a second launch ends before it does anything else: two instances would refresh the same
    // token, which loses the login.
    let builder = tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        if let Some(window) = app.get_webview_window("main") {
            // focusing is a courtesy; there is nobody to tell if the system refuses
            let focused = window.unminimize().and_then(|()| window.show()).and_then(|()| window.set_focus());
            drop(focused);
        }
    }));
    #[cfg(feature = "e2e")]
    let builder = builder.plugin(tauri_plugin_wdio_webdriver::init());
    builder
        .setup(|app| {
            // Window tests on a developer's Mac must not take the focus or show a Dock icon.
            #[cfg(all(feature = "e2e", target_os = "macos"))]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            app.manage(Arc::new(x_cmd::account(app.path().app_data_dir()?)));
            app.manage(Arc::new(pinterest_cmd::account(app.path().app_data_dir()?)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            networks_cmd::list_networks,
            pinterest_cmd::pinterest_status,
            pinterest_cmd::pinterest_check,
            pinterest_cmd::pinterest_connect,
            pinterest_cmd::pinterest_cancel_connect,
            pinterest_cmd::pinterest_disconnect,
            pinterest_cmd::pinterest_open_console,
            x_cmd::x_status,
            x_cmd::x_check,
            x_cmd::x_connect,
            x_cmd::x_cancel_connect,
            x_cmd::x_disconnect,
            x_cmd::x_open_console,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Captio");
}
