pub mod core;
mod networks_cmd;

// The WebDriver server lets any local process drive the app, so a release build must never contain it.
#[cfg(all(feature = "e2e", not(debug_assertions)))]
compile_error!("the `e2e` feature is only for debug test builds");

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(feature = "e2e")]
    let builder = builder.plugin(tauri_plugin_wdio_webdriver::init());
    // Window tests on a developer's Mac must not take the focus or show a Dock icon.
    #[cfg(all(feature = "e2e", target_os = "macos"))]
    let builder = builder.setup(|app| {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
        Ok(())
    });
    builder
        .invoke_handler(tauri::generate_handler![networks_cmd::list_networks])
        .run(tauri::generate_context!())
        .expect("error while running Captio");
}
