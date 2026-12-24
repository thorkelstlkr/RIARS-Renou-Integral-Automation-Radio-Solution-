//! `POST /api/stations/{slug}/upload` (docs/riarscast-1g.md, "La ruta"). RIARSCast
//! checks the request and cleans the name; `riarscast check-upload`, run as the
//! station's user under resource limits, receives the body, checks it and writes it.
//! Then the station adds it to its library.

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use axum::http::{header, StatusCode};
use futures_util::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::api::{audit_entry, BoxResponse, Ctx};
use crate::audit::{Action, Outcome};
use super::{internal, json, json_error};
use crate::paths::DataDir;
use crate::users::StationUsers;

/// The longest wait for the next piece of the body.
const IDLE: Duration = Duration::from_secs(60);
/// The slowest upload taken, in bytes per second on average: it holds one of the places.
const SLOWEST: u64 = 32 * 1024;
/// How long the check may take once the body is in; also its CPU limit.
const CHECK: Duration = Duration::from_secs(120);
/// Uploads in progress, all stations together.
const MAX_AT_ONCE: usize = 4;
/// The check's memory limit.
#[cfg(target_os = "linux")]
const MEMORY: u64 = 1 << 30;
/// The most the check may print.
const MAX_OUTPUT: u64 = 4096;
const MB: u64 = 1024 * 1024;

/// What `run` sets for uploads; without it the route answers 503.
pub struct Uploads {
    /// The riarscast binary, which has the `check-upload` command.
    pub helper: PathBuf,
    pub data: DataDir,
    pub station_users: Option<StationUsers>,
    /// `--upload-max-mb`, in bytes.
    pub max_file: u64,
    /// `--station-quota-gb`, in bytes.
    pub quota: u64,
    busy: Mutex<HashSet<String>>,
    permits: tokio::sync::Semaphore,
}

impl Uploads {
    pub fn new(helper: PathBuf, data: DataDir, station_users: Option<StationUsers>, max_file: u64, quota: u64) -> Self {
        Self { helper, data, station_users, max_file, quota, busy: Mutex::new(HashSet::new()), permits: tokio::sync::Semaphore::new(MAX_AT_ONCE) }
    }
}

/// The one upload of a station in progress; freed when dropped.
struct Busy<'a> {
    set: &'a Mutex<HashSet<String>>,
    slug: String,
}

impl<'a> Busy<'a> {
    fn take(set: &'a Mutex<HashSet<String>>, slug: &str) -> Option<Self> {
        set.lock().unwrap_or_else(|e| e.into_inner()).insert(slug.to_string()).then(|| Self { set, slug: slug.to_string() })
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.set.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.slug);
    }
}

pub(crate) fn upload(ctx: Ctx) -> BoxResponse {
    // In a task of its own: when the browser goes away this still ends in order, and the
    // check removes what it had written before the station takes another upload.
    Box::pin(async move {
        match tokio::spawn(take(ctx)).await {
            Ok(response) => response,
            Err(e) => internal(format!("The upload failed: {e}")),
        }
    })
}

fn take(mut ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let state = ctx.state.clone();
        let Some(uploads) = state.0.uploads.as_ref() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Uploads are off");
        };
        let size = ctx.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        let Some(size) = size else {
            return json_error(StatusCode::LENGTH_REQUIRED, "Content-Length is required");
        };
        if size > uploads.max_file {
            return json_error(StatusCode::PAYLOAD_TOO_LARGE, &format!("The file is larger than {} MB", uploads.max_file / MB));
        }
        if size == 0 {
            return json_error(StatusCode::BAD_REQUEST, "The file is empty");
        }
        let header = ctx.headers.get("x-file-name").and_then(|v| v.to_str().ok()).unwrap_or("");
        let name = match crate::upload::clean_name(header) {
            Ok(name) => name,
            Err(e) => return json_error(StatusCode::BAD_REQUEST, &e),
        };
        let header = ctx.headers.get("x-folder").and_then(|v| v.to_str().ok()).unwrap_or("");
        let folders = match crate::upload::clean_folders(header) {
            Ok(folders) => folders,
            Err(e) => return json_error(StatusCode::BAD_REQUEST, &e),
        };
        let folder = folders.join("/");
        let slug = ctx.params.get("slug").cloned().unwrap_or_default();
        let Some(addr) = state.0.running.get(&slug) else {
            return json_error(StatusCode::CONFLICT, "The station is not running");
        };
        let Some(_busy) = Busy::take(&uploads.busy, &slug) else {
            return json_error(StatusCode::CONFLICT, "Another upload to this station is in progress");
        };
        let Ok(_permit) = uploads.permits.try_acquire() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Too many uploads at once");
        };
        let user = match uploads.station_users {
            Some(users) => {
                let slug = slug.clone();
                match state.with_store(move |store| store.station_uid_offset(&slug)).await.and_then(|o| users.id(o)) {
                    Ok(id) => Some((id, id)),
                    Err(e) => return internal(e),
                }
            }
            None => None,
        };
        let dir = match uploads.data.station(&slug) {
            Ok(dir) => dir,
            Err(e) => return internal(e),
        };
        let Some(caller) = ctx.user.clone() else {
            return json_error(StatusCode::UNAUTHORIZED, "Not signed in");
        };
        let username = &caller.username;

        let mut command = std::process::Command::new(&uploads.helper);
        command
            .arg("check-upload")
            .arg("--media")
            .arg(dir.media())
            // With "=", so a name that starts with "-" is not read as an option.
            .arg(format!("--name={name}"))
            .args(folders.iter().map(|f| format!("--folder={f}")))
            .arg("--size")
            .arg(size.to_string())
            .arg("--quota")
            .arg(uploads.quota.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        command.env_clear();
        #[cfg(target_os = "linux")]
        crate::users::limit(&mut command, MEMORY, CHECK.as_secs(), size + MB, 64);
        if let Err(e) = crate::users::confine(&mut command, user, dir.path()) {
            return internal(e);
        }
        let mut command = tokio::process::Command::from(command);
        command.kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return internal(format!("Cannot start the upload check: {e}")),
        };
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return internal("The upload check has no pipes".to_string());
        };

        // The body goes to the check as it arrives. If the check stops reading (it
        // refused), the rest is read and dropped, so the browser gets the answer.
        let raw = ctx.stream.get_mut().unwrap_or_else(|e| e.into_inner()).take();
        let mut body = raw.unwrap_or_default().into_data_stream();
        let mut open = true;
        let last = tokio::time::Instant::now() + IDLE + Duration::from_secs(size / SLOWEST);
        let mut cut = None;
        loop {
            let until = last.min(tokio::time::Instant::now() + IDLE);
            let chunk = match tokio::time::timeout_at(until, body.next()).await {
                Ok(None) => break,
                Ok(Some(Ok(chunk))) => chunk,
                Ok(Some(Err(_))) => {
                    cut = Some(json_error(StatusCode::BAD_REQUEST, "The upload was interrupted"));
                    break;
                }
                Err(_) => {
                    cut = Some(json_error(StatusCode::REQUEST_TIMEOUT, "The upload stalled"));
                    break;
                }
            };
            if open && !matches!(tokio::time::timeout(IDLE, stdin.write_all(&chunk)).await, Ok(Ok(()))) {
                open = false;
            }
        }
        drop(stdin);

        let mut out = Vec::new();
        let finished = tokio::time::timeout(CHECK, async {
            stdout.take(MAX_OUTPUT).read_to_end(&mut out).await?;
            child.wait().await
        })
        .await;
        if let Some(response) = cut {
            return response;
        }
        let status = match finished {
            Ok(Ok(status)) => status,
            Ok(Err(e)) => return internal(format!("The upload check failed: {e}")),
            Err(_) => {
                log::warn!("Upload: {username} -> {slug}: {name}: the check took too long");
                return json_error(StatusCode::UNPROCESSABLE_ENTITY, "Not an audio file the station can play");
            }
        };
        let answer: serde_json::Value = String::from_utf8_lossy(&out)
            .lines()
            .next()
            .and_then(|line| serde_json::from_str(line).ok())
            .unwrap_or_default();
        // The check runs as the station's user: what it says is checked like any input.
        let kept = answer
            .get("name")
            .and_then(|n| n.as_str())
            .filter(|n| status.success() && crate::upload::sanitize(n).as_deref() == Ok(*n))
            .map(str::to_string);
        let Some(kept) = kept else {
            let error = answer.get("error").and_then(|e| e.as_str()).unwrap_or("");
            log::info!("Upload: {username} -> {slug}: {name:?} ({size} bytes) refused: {error:?} ({status})");
            let outcome = if error == "io" { Outcome::Failed } else { Outcome::Denied };
            let shown = if error.is_empty() { "not_audio" } else { error };
            let detail = serde_json::json!({ "name": name, "folder": folder, "size": size, "error": shown, "key": caller.key() });
            ctx.state.audit(audit_entry(&ctx, Action::Upload, outcome).station(&slug).detail(detail)).await;
            return match error {
                "quota" => json_error(StatusCode::INSUFFICIENT_STORAGE, "The station's music space is full"),
                "disk" => json_error(StatusCode::INSUFFICIENT_STORAGE, "The server's disk is full"),
                "short" => json_error(StatusCode::BAD_REQUEST, "The file was not as long as announced"),
                "exists" => json_error(StatusCode::CONFLICT, "Too many files with that name"),
                "io" => internal(format!("The upload check failed: {:?}", answer.get("detail").and_then(|d| d.as_str()).unwrap_or(""))),
                // "not_audio", or the check died on the file (a limit, a crash).
                _ => json_error(StatusCode::UNPROCESSABLE_ENTITY, "Not an audio file the station can play"),
            };
        };
        log::info!("Upload: {username} -> {slug}: {folder:?} {kept:?} ({size} bytes)");
        let detail = serde_json::json!({ "name": kept, "folder": folder, "size": size, "key": caller.key() });
        ctx.state.audit(audit_entry(&ctx, Action::Upload, Outcome::Ok).station(&slug).detail(detail)).await;

        let added = match dir.read_token() {
            Some(token) => {
                let media = dir.media();
                match tokio::task::spawn_blocking(move || crate::stream::scan_media(addr.port(), &token, &media)).await {
                    Ok(Ok(())) => true,
                    Ok(Err(e)) => {
                        log::warn!("Upload: station {slug:?} did not add {kept:?} to its library: {e}");
                        false
                    }
                    Err(e) => {
                        log::warn!("Upload: the library scan of {slug:?} failed: {e}");
                        false
                    }
                }
            }
            None => false,
        };
        json(StatusCode::CREATED, &serde_json::json!({ "name": kept, "added_to_library": added }))
    })
}
