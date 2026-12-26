//! Recording what goes on air (the logger): On air ▸ Record. Everything is in
//! `riars_stream::record` and `riars_core::recording`; only the desktop app chooses the folder.

use std::sync::Arc;

use riars_stream::record::{Recorder, RecordingInfo};
use tauri::State;

use crate::AppState;

fn recorder(state: &AppState) -> Result<&Arc<Recorder>, String> {
    state.recorder.as_ref().ok_or_else(|| "Recording is not available: there is no audio output".to_string())
}

#[tauri::command]
pub fn recording_get(state: State<AppState>) -> Result<RecordingInfo, String> {
    Ok(recorder(&state)?.info())
}

/// Missing values stay as they are.
#[tauri::command]
pub fn recording_set(enabled: Option<bool>, bitrate: Option<u32>, keep_days: Option<u32>, state: State<AppState>) -> Result<RecordingInfo, String> {
    let library = state.library.lock().map_err(|e| e.to_string())?;
    recorder(&state)?.update(&library, |config| {
        if let Some(enabled) = enabled {
            config.enabled = enabled;
        }
        if let Some(bitrate) = bitrate {
            config.bitrate = bitrate;
        }
        if let Some(keep_days) = keep_days {
            config.keep_days = keep_days;
        }
    })
}

/// The folder chosen with the system dialog; `None` goes back to the one next to the
/// library database.
#[tauri::command]
pub fn recording_set_folder(folder: Option<String>, state: State<AppState>) -> Result<RecordingInfo, String> {
    let library = state.library.lock().map_err(|e| e.to_string())?;
    let recorder = recorder(&state)?;
    let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    if let Some(folder) = &folder {
        // Checked even while not recording, so a folder in the library is refused at once.
        riars_core::recording::check_folder(std::path::Path::new(folder), &library)?;
    }
    recorder.update(&library, |config| config.folder = folder)
}

/// Open the recordings folder in the system file manager.
#[tauri::command]
pub fn recording_open_folder(state: State<AppState>) -> Result<(), String> {
    let folder = std::path::PathBuf::from(recorder(&state)?.info().folder);
    std::fs::create_dir_all(&folder).map_err(|e| format!("Cannot make {}: {e}", folder.display()))?;
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("explorer").arg(&folder).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(&folder).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(&folder).spawn();
    result.map(|_| ()).map_err(|e| e.to_string())
}
