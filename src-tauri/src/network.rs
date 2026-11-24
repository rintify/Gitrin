use crate::settings_file::save_json;
use gitrin_core::git::{network_enabled, set_network_enabled, Result};
use std::fs;
use tauri::{AppHandle, Emitter, Manager};

pub const MENU_ID: &str = "network-settings";
pub const TOGGLE_ID: &str = "network-enabled";

pub fn load(app: &AppHandle) {
    let Ok(dir) = app.path().app_config_dir() else {
        set_network_enabled(false);
        return;
    };
    match fs::read(dir.join("network.json")) {
        Ok(data) => set_network_enabled(serde_json::from_slice::<bool>(&data).unwrap_or(false)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => set_network_enabled(false),
    }
}

pub fn toggle(app: &AppHandle) {
    let enabled = !network_enabled();
    set_network_enabled(enabled);
    let result = app
        .path()
        .app_config_dir()
        .map_err(|error| error.to_string())
        .and_then(|dir| {
            save_json(&dir.join("network.json"), &enabled).map_err(|error| error.to_string())
        });
    let _ = app.emit("network-changed", enabled);
    if let Err(error) = result {
        let _ = app.emit(
            "network-error",
            format!("通信設定を保存できませんでした\n{error}"),
        );
    }
}

#[tauri::command]
pub fn communication_enabled() -> bool {
    network_enabled()
}

pub fn require_enabled() -> Result<()> {
    gitrin_core::git::network_ticket().map(|_| ())
}
