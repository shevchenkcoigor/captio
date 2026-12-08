use crate::core::networks::{self, Network};

#[tauri::command]
pub fn list_networks() -> &'static [Network] {
    networks::ALL
}
