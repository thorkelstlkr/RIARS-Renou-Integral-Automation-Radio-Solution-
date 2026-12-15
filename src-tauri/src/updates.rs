//! New versions: asked of GitHub at start (and from Help), installed only on the
//! operator's word. The network and the checks live in `riars_meta::updates`.

use riars_meta::updates::{self, UpdateInfo};
use tauri::{AppHandle, Emitter};

fn current_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

async fn latest(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let current = current_version(app);
    tauri::async_runtime::spawn_blocking(move || updates::check(&current))
        .await
        .map_err(|e| e.to_string())?
}

/// The newer release, or `None` when this is the latest.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    latest(&app).await
}

#[derive(Clone, serde::Serialize)]
struct Progress {
    done: u64,
    total: u64,
}

/// Install `version`. Windows: fetch the installer, check it against GitHub's checksum,
/// start it and quit so it can replace this program. Elsewhere: open the release page.
/// The release is asked for again here: nothing the page sends is trusted.
#[tauri::command]
pub async fn update_install(app: AppHandle, version: String) -> Result<(), String> {
    let info = latest(&app)
        .await?
        .filter(|info| info.version == version)
        .ok_or("That version is no longer the latest")?;
    let Some(installer) = info.installer else {
        return open_release_page(&info.page_url);
    };
    let dir = std::env::temp_dir().join("riars-update");
    let events = app.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        updates::download_installer(&installer, &dir, &mut |done, total| {
            let _ = events.emit("update-progress", Progress { done, total });
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    log::info!("Starting the installer {}", path.display());
    // The installer keeps the version (full or DJ) chosen before instead of asking again.
    std::process::Command::new(&path).arg("/KEEPMODE").spawn().map_err(|e| format!("Cannot start the installer: {e}"))?;
    // The session is saved by the control loop every tick; the lock goes with the process.
    app.exit(0);
    Ok(())
}

/// Open the download page of a release in the browser.
#[tauri::command]
pub fn update_open_page(url: String) -> Result<(), String> {
    open_release_page(&url)
}

fn open_release_page(url: &str) -> Result<(), String> {
    // Only this project's releases: the URL is handed to the system to open.
    let prefix = format!("https://github.com/{}/releases/", updates::REPO);
    if !url.starts_with(&prefix) || url.contains(['"', ' ', '\n']) {
        return Err("Not a RIARS release page".to_string());
    }
    open_in_browser(url)
}

/// The author's website.
pub const AUTHOR_URL: &str = "https://www.kikesilva.es";
/// Where donations go.
pub const DONATE_URL: &str = "https://www.paypal.me/kikesilva";

/// Help ▸ About: open the author's website (`"author"`) or the donation page (`"donate"`).
/// The page sends only the name of the link, never an address.
#[tauri::command]
pub fn open_about_link(link: String) -> Result<(), String> {
    match link.as_str() {
        "author" => open_in_browser(AUTHOR_URL),
        "donate" => open_in_browser(DONATE_URL),
        _ => Err("Unknown link".to_string()),
    }
}

/// Hand a fixed https address to the system browser.
fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(url).spawn().map(|_| ()).map_err(|e| format!("Cannot open the browser: {e}"))
}
