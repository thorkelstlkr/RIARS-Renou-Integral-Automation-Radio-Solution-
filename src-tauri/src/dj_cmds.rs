//! The two ways to use the app, and the connection of the remote DJ.
//!
//! "Full" is a whole station. "Remote DJ" goes on air in a station somewhere else. The DJ
//! mode keeps its library and settings in a folder of its own (`dj` in the data folder),
//! so the schedule, the automation and the RDS of a full station never run in it.

use std::path::{Path, PathBuf};

use riars_stream::dj::{DjConnection, DjServer, DJ_FILE};
use riars_stream::receive::{DjInputConfig, DjInputInfo};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::{stream_info, AppState, StreamInfo};

/// `full` or `dj`, plain text: the Windows installer writes it too (`installer-hooks.nsh`).
const MODE_FILE: &str = "riars_mode.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    Full,
    Dj,
}

/// The mode this process runs in and where its files are.
pub struct ModeState {
    pub mode: AppMode,
    /// First start without an installer that asked: the window asks.
    ask: std::sync::atomic::AtomicBool,
    root: PathBuf,
}

impl ModeState {
    pub fn load(root: &Path) -> Self {
        let chosen = std::fs::read_to_string(root.join(MODE_FILE)).ok().and_then(|text| parse_mode(&text));
        // Someone who already used the app has a full station: do not ask.
        let ask = chosen.is_none() && !root.join("riars_library.db").exists();
        Self { mode: chosen.unwrap_or(AppMode::Full), ask: ask.into(), root: root.to_path_buf() }
    }

    /// The folder of the library and the settings of this mode.
    pub fn data_dir(&self) -> PathBuf {
        match self.mode {
            AppMode::Full => self.root.clone(),
            AppMode::Dj => self.root.join("dj"),
        }
    }

    fn connection_path(&self) -> PathBuf {
        self.data_dir().join(DJ_FILE)
    }
}

fn parse_mode(text: &str) -> Option<AppMode> {
    match text.trim() {
        "full" => Some(AppMode::Full),
        "dj" => Some(AppMode::Dj),
        _ => None,
    }
}

#[derive(Serialize)]
pub struct ModeInfo {
    mode: AppMode,
    ask: bool,
}

#[tauri::command]
pub fn app_mode_get(state: State<ModeState>) -> ModeInfo {
    ModeInfo { mode: state.mode, ask: state.ask.load(std::sync::atomic::Ordering::Relaxed) }
}

/// Remember the mode; a different one restarts the app in it.
#[tauri::command]
pub fn app_mode_set(mode: AppMode, app: AppHandle, state: State<ModeState>) -> Result<(), String> {
    let text = match mode {
        AppMode::Full => "full",
        AppMode::Dj => "dj",
    };
    let path = state.root.join(MODE_FILE);
    std::fs::write(&path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    state.ask.store(false, std::sync::atomic::Ordering::Relaxed);
    if mode != state.mode {
        app.restart();
    }
    Ok(())
}

/// The saved connection, password blanked. A saved one always has its password.
#[tauri::command]
pub fn dj_connection_get(state: State<ModeState>) -> Result<Option<DjConnection>, String> {
    Ok(DjConnection::load(&state.connection_path())?.map(DjConnection::without_password))
}

#[derive(Deserialize)]
pub struct DjForm {
    server: DjServer,
    host: String,
    port: u16,
    tls: bool,
    mount: String,
    username: String,
    /// Empty keeps the saved one (same server and account only).
    password: String,
    bitrate: u32,
    /// The connection code of a RIARS Server; empty keeps the saved one.
    #[serde(default)]
    code: String,
}

#[tauri::command]
pub fn dj_connection_save(form: DjForm, state: State<ModeState>) -> Result<DjConnection, String> {
    let path = state.connection_path();
    // An unreadable file must not stop the DJ from typing the details again.
    let saved = DjConnection::load(&path).unwrap_or_else(|e| {
        log::warn!("{e}");
        None
    });
    let typed = DjConnection {
        server: form.server,
        code: form.code,
        config: riars_core::IcecastConfig {
            host: form.host,
            port: form.port,
            tls: form.tls,
            mount: form.mount,
            // Servers that show a name get the DJ's.
            station_name: form.username.trim().to_string(),
            username: form.username,
            password: form.password,
            bitrate: form.bitrate,
            ..Default::default()
        },
    };
    let connection = typed.checked(saved.as_ref())?;
    connection.save(&path)?;
    Ok(connection.without_password())
}

/// Go on air in the DJ's station with the saved connection.
#[tauri::command]
pub fn dj_connect(mode: State<ModeState>, state: State<AppState>) -> Result<StreamInfo, String> {
    let stream = state.stream.as_ref().ok_or("Streaming needs an audio output device")?;
    let connection = DjConnection::load(&mode.connection_path())?.ok_or("No DJ connection saved yet")?;
    stream.start(connection.config)?;
    // Send the current title again on the new connection.
    if let Ok(mut title) = state.stream_title.lock() {
        title.clear();
    }
    Ok(stream_info(&state))
}

/// Full station: the remote DJ it receives from an Icecast mount.
fn input_info(state: &AppState) -> Result<DjInputInfo, String> {
    let dj = state.engine.lock().map_err(|e| e.to_string())?.dj_status();
    Ok(state.dj_input.info(dj))
}

#[tauri::command]
pub fn dj_input_get(state: State<AppState>) -> Result<DjInputInfo, String> {
    input_info(&state)
}

/// Async, so a slow name lookup does not freeze the window.
#[tauri::command]
pub async fn dj_input_set(config: DjInputConfig, state: State<'_, AppState>) -> Result<DjInputInfo, String> {
    state.dj_input.set_config(config)?;
    input_info(&state)
}

/// Give the air back to the station, or let the DJ on again.
#[tauri::command]
pub fn dj_hold(held_back: bool, state: State<AppState>) -> Result<(), String> {
    state.engine.lock().map_err(|e| e.to_string())?.hold_dj(held_back)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_file_decides_and_only_new_installs_are_asked() {
        let root = std::env::temp_dir().join(format!("riars-mode-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let load = || {
            let state = ModeState::load(&root);
            (state.mode, state.ask.load(std::sync::atomic::Ordering::Relaxed), state.data_dir())
        };
        assert_eq!(load(), (AppMode::Full, true, root.clone()));
        std::fs::write(root.join("riars_library.db"), "").unwrap();
        assert_eq!(load(), (AppMode::Full, false, root.clone()));
        std::fs::write(root.join(MODE_FILE), "dj\r\n").unwrap();
        assert_eq!(load(), (AppMode::Dj, false, root.join("dj")));
        std::fs::write(root.join(MODE_FILE), "rubbish").unwrap();
        assert_eq!(load(), (AppMode::Full, false, root.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
