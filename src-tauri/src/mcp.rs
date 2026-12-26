//! The MCP server of the desktop app, for AI agents on this computer.
//!
//! Off until the operator turns it on. It serves the tools of `riars-mcp` over HTTP on
//! 127.0.0.1 with a token, acting on the app's own engine, library and services, so
//! what an agent does shows in the window at once. Agents that only launch a program
//! (stdio) run `riars-desktop --mcp`, a bridge that relays to this server (`bridge`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::AppState;

/// Saved next to the library database.
pub const SETTINGS_FILE: &str = "riars_mcp.json";
pub const DEFAULT_PORT: u16 = 3101;

fn default_port() -> u16 {
    DEFAULT_PORT
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct McpSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Bearer token agents must send. Made on first use.
    #[serde(default)]
    pub token: String,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            token: String::new(),
        }
    }
}

impl McpSettings {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                log::warn!("{}: {e}; MCP settings back to defaults", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Written to a temporary file and renamed, so a crash never leaves half a file.
    fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let temp = path.with_extension("json.tmp");
        let written = private_file(&temp).and_then(|mut f| {
            use std::io::Write;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        });
        written
            .and_then(|()| std::fs::rename(&temp, path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// The token is a password: on Unix the file is created readable by its owner only.
/// (On Windows the per-user AppData folder is already private.)
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// 244 random bits from the system generator, as hex.
fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub struct McpRuntime {
    path: PathBuf,
    settings: McpSettings,
    /// Stops the running server.
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    /// Why the server could not start (port in use…).
    error: Option<String>,
}

impl McpRuntime {
    pub fn new(path: PathBuf) -> Self {
        let settings = McpSettings::load(&path);
        Self {
            path,
            settings,
            stop: None,
            error: None,
        }
    }
}

/// What the dialog shows.
#[derive(Serialize)]
pub struct McpView {
    enabled: bool,
    running: bool,
    port: u16,
    url: String,
    token: String,
    error: Option<String>,
    /// This program, for agents that launch the stdio bridge.
    command: String,
}

fn view(runtime: &McpRuntime) -> McpView {
    McpView {
        enabled: runtime.settings.enabled,
        running: runtime.stop.is_some(),
        port: runtime.settings.port,
        url: format!(
            "http://127.0.0.1:{}{}",
            runtime.settings.port,
            riars_mcp::http::PATH
        ),
        token: runtime.settings.token.clone(),
        error: runtime.error.clone(),
        command: std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    }
}

/// The tools' view of the app: the same engine, library and services.
fn tool_state(app: &AppHandle) -> riars_mcp::McpState {
    let state = app.state::<AppState>();
    let notify_app = app.clone();
    riars_mcp::McpState {
        engine: Arc::clone(&state.engine),
        library: Arc::clone(&state.library),
        scheduler: Arc::clone(&state.scheduler),
        stream: state.stream.clone(),
        recorder: state.recorder.clone(),
        rds: Arc::clone(&state.rds),
        schedule_path: state.schedule_path.clone(),
        session: Arc::clone(&state.session),
        automation: Arc::clone(&state.automation),
        analysis: Arc::clone(&state.analysis),
        // The window reloads what an agent changed. Reading tools change nothing.
        on_change: Some(Arc::new(move |tool: &str| {
            if !is_read_only(tool) {
                let _ = notify_app.emit("mcp-changed", tool);
            }
        })),
    }
}

fn is_read_only(tool: &str) -> bool {
    ["get_", "list_", "search_", "find_", "preview_"]
        .iter()
        .any(|p| tool.starts_with(p))
        || tool.ends_with("_status")
}

/// Start the server with the saved settings. Errors stay in the runtime for the dialog.
fn start(app: &AppHandle, runtime: &mut McpRuntime) {
    stop(runtime);
    // A hand-edited file may hold a blank token or a port the server cannot use.
    let token_ok = runtime.settings.token.trim().len() >= 32;
    let port_ok = runtime.settings.port >= 1024;
    if !token_ok || !port_ok {
        if !token_ok {
            runtime.settings.token = new_token();
        }
        if !port_ok {
            runtime.settings.port = DEFAULT_PORT;
        }
        if let Err(e) = runtime.settings.save(&runtime.path) {
            runtime.error = Some(e);
            return;
        }
    }
    // Bind here, not in the task, so "port in use" reaches the dialog. The server just
    // stopped may hold the port for a moment: try again for up to a second.
    let mut tries = 0;
    let listener = loop {
        let bound = std::net::TcpListener::bind(("127.0.0.1", runtime.settings.port))
            .and_then(|l| l.set_nonblocking(true).map(|()| l));
        match bound {
            Ok(l) => break l,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => {
                runtime.error = Some(format!("127.0.0.1:{}: {e}", runtime.settings.port));
                return;
            }
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let state = Arc::new(tool_state(app));
    let token = runtime.settings.token.clone();
    tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => return log::error!("MCP server: {e}"),
        };
        let shutdown = async {
            let _ = rx.await;
        };
        if let Err(e) = riars_mcp::http::serve(state, listener, token, shutdown).await {
            log::error!("MCP server: {e}");
        }
    });
    runtime.stop = Some(tx);
    runtime.error = None;
}

fn stop(runtime: &mut McpRuntime) {
    if let Some(stop) = runtime.stop.take() {
        let _ = stop.send(());
    }
}

/// At start-up: serve if the operator left it on.
pub fn start_if_enabled(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(mut runtime) = state.mcp.lock() else {
        return;
    };
    if runtime.settings.enabled {
        start(app, &mut runtime);
        if let Some(e) = &runtime.error {
            log::warn!("MCP server not started: {e}");
        }
    }
}

#[tauri::command]
pub fn mcp_get(state: State<AppState>) -> Result<McpView, String> {
    Ok(view(&*state.mcp.lock().map_err(|e| e.to_string())?))
}

#[tauri::command]
pub fn mcp_set_enabled(
    enabled: bool,
    app: AppHandle,
    state: State<AppState>,
) -> Result<McpView, String> {
    let mut runtime = state.mcp.lock().map_err(|e| e.to_string())?;
    runtime.settings.enabled = enabled;
    runtime.settings.save(&runtime.path)?;
    if enabled {
        start(&app, &mut runtime);
    } else {
        stop(&mut runtime);
        runtime.error = None;
    }
    Ok(view(&runtime))
}

#[tauri::command]
pub fn mcp_set_port(port: u16, app: AppHandle, state: State<AppState>) -> Result<McpView, String> {
    if port < 1024 {
        return Err("Choose a port from 1024 to 65535".into());
    }
    let mut runtime = state.mcp.lock().map_err(|e| e.to_string())?;
    runtime.settings.port = port;
    runtime.settings.save(&runtime.path)?;
    if runtime.settings.enabled {
        start(&app, &mut runtime);
    }
    Ok(view(&runtime))
}

/// A new token: agents set up with the old one stop working.
#[tauri::command]
pub fn mcp_new_token(app: AppHandle, state: State<AppState>) -> Result<McpView, String> {
    let mut runtime = state.mcp.lock().map_err(|e| e.to_string())?;
    runtime.settings.token = new_token();
    runtime.settings.save(&runtime.path)?;
    if runtime.settings.enabled {
        start(&app, &mut runtime);
    }
    Ok(view(&runtime))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_defaults() {
        let path =
            std::env::temp_dir().join(format!("riars-mcp-settings-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(McpSettings::load(&path), McpSettings::default());
        let settings = McpSettings {
            enabled: true,
            port: 4000,
            token: new_token(),
        };
        settings.save(&path).unwrap();
        assert_eq!(McpSettings::load(&path), settings);
        std::fs::write(&path, "{}").unwrap();
        assert_eq!(McpSettings::load(&path).port, DEFAULT_PORT);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn tokens_are_long_and_differ() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[test]
    fn reading_tools_do_not_refresh_the_window() {
        assert!(is_read_only("get_status"));
        assert!(is_read_only("list_playlist_tabs"));
        assert!(is_read_only("analysis_status"));
        assert!(!is_read_only("set_volume"));
        assert!(!is_read_only("add_scheduled_event"));
    }
}
