//! Records the DJ who is live (docs/riarscast-3b.md): a second reader of their audio, which
//! never holds them up nor the station.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::relay::Reader;
use crate::audit::{self, Action, Actor, Entry, Outcome};
use crate::recordings::{file_name, Task, Tool};
use crate::store::Store;

/// The disk may be this slow before the recording is given up.
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
/// To finish writing once the DJ has left.
const END_TIMEOUT: Duration = Duration::from_secs(30);

/// Who is recorded, and where.
pub(super) struct Show {
    pub slug: String,
    pub user_id: i64,
    pub username: String,
    pub since: i64,
}

/// Record `reader` to its end if the station keeps its shows.
pub(super) async fn record(tool: Tool, store: Arc<Mutex<Store>>, now: fn() -> i64, show: Show, mut reader: Reader) {
    let (db, slug) = (Arc::clone(&store), show.slug.clone());
    let settings = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let mut store = db.lock().unwrap_or_else(|e| e.into_inner());
        let Some(keep_days) = store.dj_recording(&slug)? else { return Ok(None) };
        let zone = store.dj_schedule(&slug)?.and_then(|s| s.zone);
        Ok(Some((keep_days, zone, store.station_uid_offset(&slug)?)))
    })
    .await
    .unwrap_or_else(|e| Err(format!("A database task failed: {e}")));
    let (keep_days, zone, offset) = match settings {
        Ok(Some(settings)) => settings,
        Ok(None) => return,
        Err(e) => return log::warn!("Station {}: cannot record the DJ: {e}", show.slug),
    };
    let name = file_name(show.since, zone.as_deref(), &show.username, reader.kind());
    let task = Task::Record { name: name.clone(), quota: tool.quota, keep_days };
    let result = write(&tool, &show.slug, offset, &task, &mut reader).await;
    let (outcome, detail) = match result {
        Ok((size, stopped)) => {
            log::info!("Station {}: recorded {name} ({size} bytes)", show.slug);
            let outcome = if stopped.is_some() { Outcome::Failed } else { Outcome::Ok };
            (outcome, serde_json::json!({ "name": name, "size": size, "stopped": stopped }))
        }
        Err(e) => {
            log::warn!("Station {}: the recording of {name} failed: {e}", show.slug);
            (Outcome::Failed, serde_json::json!({ "name": name }))
        }
    };
    let entry = Entry::new(Actor::User { id: show.user_id, name: show.username }, Action::DjRecording, outcome)
        .station(&show.slug)
        .detail(detail);
    let _ = tokio::task::spawn_blocking(move || audit::record(&store.lock().unwrap_or_else(|e| e.into_inner()), &entry, now())).await;
}

/// The size, and why it stopped before the DJ did.
async fn write(tool: &Tool, slug: &str, offset: u32, task: &Task, reader: &mut Reader) -> Result<(u64, Option<String>), String> {
    let mut command = tool.command(slug, offset, task)?;
    command.stdin(std::process::Stdio::piped());
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| format!("cannot start: {e}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("no pipes".to_string());
    };
    let mut behind = false;
    while let Some(chunk) = reader.next().await {
        // It stops reading when there is no room: its answer says so.
        match tokio::time::timeout(WRITE_TIMEOUT, stdin.write_all(&chunk)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => break,
            Err(_) => {
                behind = true;
                break;
            }
        }
    }
    drop(stdin);
    let mut out = Vec::new();
    tokio::time::timeout(END_TIMEOUT, async {
        stdout.take(4096).read_to_end(&mut out).await?;
        child.wait().await
    })
    .await
    .map_err(|_| "it took too long to end".to_string())?
    .map_err(|e| e.to_string())?;
    let answer: serde_json::Value = serde_json::from_slice(&out).map_err(|_| "it gave no answer".to_string())?;
    let size = answer["size"].as_u64().ok_or_else(|| format!("{:?}", answer["detail"].as_str().unwrap_or("")))?;
    // It runs as the station's user: only the words it knows.
    let stopped = match answer["stopped"].as_str() {
        Some("quota") => Some("quota"),
        Some("disk") => Some("disk"),
        _ if behind || reader.behind() => Some("disk"),
        _ => None,
    };
    Ok((size, stopped.map(str::to_string)))
}
