//! The DJs' recorded shows in the panel (docs/riarscast-3b.md). `riarscast recordings`,
//! run as the station's user, is what touches the files.

use std::process::Command;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use super::api::{audit_entry, no_content, parse, BoxResponse, Ctx};
use super::{internal, json, json_error, WebState};
use crate::audit::{Action, Outcome};
use crate::recordings::{valid_name, Recording, Task, Tool, MAX_KEEP_DAYS};

/// For the short answers of the process.
const ANSWER: Duration = Duration::from_secs(20);
const MAX_ANSWER: u64 = 512 * 1024;
/// A download whose browser takes nothing for this long is dropped.
const STALLED: Duration = Duration::from_secs(60);
/// Downloads at once, all stations together.
pub(crate) const MAX_DOWNLOADS: usize = 8;

/// What a process says.
pub(super) type Output = BufReader<tokio::process::ChildStdout>;

fn slug(ctx: &Ctx) -> String {
    ctx.params.get("slug").cloned().unwrap_or_default()
}

/// The process that `make` prepares to work with the files of a station, given the offset
/// of the station's user.
pub(super) async fn process(state: &WebState, slug: &str, make: impl FnOnce(&Tool, u32) -> Result<Command, String>) -> Result<Command, Response> {
    let Some(uploads) = state.0.uploads.as_ref() else {
        return Err(json_error(StatusCode::SERVICE_UNAVAILABLE, "The stations' files are off"));
    };
    let tool = Tool { helper: uploads.helper.clone(), data: uploads.data.clone(), station_users: uploads.station_users, quota: uploads.quota };
    let name = slug.to_string();
    let offset = state.with_store(move |store| store.station_uid_offset(&name)).await.map_err(internal)?;
    make(&tool, offset).map_err(internal)
}

fn start(command: Command) -> Result<(tokio::process::Child, Output), Response> {
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| internal(format!("Cannot start the recordings' process: {e}")))?;
    match child.stdout.take() {
        Some(out) => Ok((child, BufReader::new(out))),
        None => Err(internal("The recordings' process has no pipes".to_string())),
    }
}

/// What the process answers, within `limit`.
pub(super) async fn one_line(command: Command, limit: Duration) -> Result<Vec<u8>, Response> {
    let (mut child, out) = start(command)?;
    let mut text = Vec::new();
    let answer = async {
        out.take(MAX_ANSWER).read_to_end(&mut text).await?;
        // Waited for, or it stays as a zombie until another process ends.
        child.wait().await
    };
    match tokio::time::timeout(limit, answer).await {
        Ok(Ok(_)) => Ok(text),
        Ok(Err(e)) => Err(internal(format!("The recordings' process failed: {e}"))),
        Err(_) => Err(internal("The recordings' process took too long".to_string())),
    }
}

async fn task_process(ctx: &Ctx, task: &Task) -> Result<Command, Response> {
    let slug = slug(ctx);
    process(&ctx.state, &slug, |tool, offset| tool.command(&slug, offset, task)).await
}

/// The one line `task` answers.
async fn ask(ctx: &Ctx, task: &Task) -> Result<serde_json::Value, Response> {
    read(&one_line(task_process(ctx, task).await?, ANSWER).await?)
}

fn read(line: &[u8]) -> Result<serde_json::Value, Response> {
    let answer: serde_json::Value =
        serde_json::from_slice(line).map_err(|_| internal("The recordings' process gave no answer".to_string()))?;
    match answer["error"].as_str() {
        None => Ok(answer),
        Some("missing") => Err(json_error(StatusCode::NOT_FOUND, "Not found")),
        Some(_) => Err(internal(format!("The recordings' process failed: {:?}", answer["detail"].as_str().unwrap_or("")))),
    }
}

/// `GET /api/stations/{slug}/dj/recordings`: whether the station records its DJs, for how
/// long, and what there is.
pub(crate) fn list(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = slug(&ctx);
        let keep_days = match ctx.state.with_store(move |store| store.dj_recording(&name)).await {
            Ok(keep_days) => keep_days,
            Err(e) => return internal(e),
        };
        // With the recording off, nothing is deleted for being old.
        let answer = match ask(&ctx, &Task::List { keep_days: keep_days.unwrap_or(0) }).await {
            Ok(answer) => answer,
            Err(response) => return response,
        };
        let mut files: Vec<Recording> = serde_json::from_value(answer["files"].clone()).unwrap_or_default();
        files.retain(|file| valid_name(&file.name));
        json(StatusCode::OK, &serde_json::json!({ "on": keep_days.is_some(), "keep_days": keep_days, "files": files }))
    })
}

#[derive(Deserialize)]
struct Settings {
    on: bool,
    #[serde(default)]
    keep_days: u16,
}

/// `PUT /api/stations/{slug}/dj/recordings`: from the next show on.
pub(crate) fn set(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let body: Settings = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        if body.keep_days > MAX_KEEP_DAYS {
            return json_error(StatusCode::BAD_REQUEST, &format!("At most {MAX_KEEP_DAYS} days"));
        }
        let (slug, keep_days) = (slug(&ctx), body.on.then_some(body.keep_days));
        let name = slug.clone();
        match ctx.state.with_store(move |store| store.set_dj_recording(&name, keep_days)).await {
            Ok(true) => {
                let detail = serde_json::json!({ "on": body.on, "keep_days": keep_days });
                ctx.state.audit(audit_entry(&ctx, Action::DjRecordingSet, Outcome::Ok).station(&slug).detail(detail)).await;
                no_content()
            }
            Ok(false) => json_error(StatusCode::NOT_FOUND, "Not found"),
            Err(e) => internal(e),
        }
    })
}

/// The file of the request, or the 400 to answer.
fn wanted(ctx: &Ctx) -> Result<String, Response> {
    let name = ctx.params.get("name").cloned().unwrap_or_default();
    if valid_name(&name) {
        Ok(name)
    } else {
        Err(json_error(StatusCode::BAD_REQUEST, "Not the name of a recording"))
    }
}

/// `DELETE /api/stations/{slug}/dj/recordings/{name}`.
pub(crate) fn remove(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = match wanted(&ctx) {
            Ok(name) => name,
            Err(response) => return response,
        };
        if let Err(response) = ask(&ctx, &Task::Remove { name: name.clone() }).await {
            return response;
        }
        let entry = audit_entry(&ctx, Action::DjRecordingDelete, Outcome::Ok).station(&slug(&ctx));
        ctx.state.audit(entry.detail(serde_json::json!({ "name": name }))).await;
        no_content()
    })
}

/// Start a process that says the size of a file in a line and then sends it.
pub(super) async fn open(command: Command) -> Result<(tokio::process::Child, Output, u64), Response> {
    let (child, mut out) = start(command)?;
    let mut line = Vec::new();
    let first = tokio::time::timeout(ANSWER, (&mut out).take(4096).read_until(b'\n', &mut line)).await;
    if !matches!(first, Ok(Ok(_))) {
        return Err(internal("The recordings' process gave no answer".to_string()));
    }
    let size = read(&line)?["size"].as_u64().unwrap_or(0);
    Ok((child, out, size))
}

/// The next `size` bytes of `out` as the body of an answer, holding `held` meanwhile; `sent`
/// hears of each piece taken. In a task of its own, so that a browser that stops taking it
/// does not hold the process, nor its place, for ever.
pub(super) fn pour(
    mut child: tokio::process::Child,
    out: Output,
    size: u64,
    held: impl Send + 'static,
    mut sent: impl FnMut(u64) + Send + 'static,
) -> Body {
    let (chunks, mut taken) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(2);
    tokio::spawn(async move {
        let _held = held;
        let mut out = out.take(size);
        loop {
            let mut chunk = vec![0u8; 64 * 1024];
            let (piece, length) = match out.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => {
                    chunk.truncate(n);
                    (Ok(Bytes::from(chunk)), n as u64)
                }
                Err(e) => (Err(e), 0),
            };
            if !matches!(tokio::time::timeout(STALLED, chunks.send(piece)).await, Ok(Ok(()))) {
                break;
            }
            sent(length);
        }
        // Whether it has ended or not; and it is waited for.
        let _ = child.kill().await;
    });
    Body::from_stream(futures_util::stream::poll_fn(move |cx| taken.poll_recv(cx)))
}

/// `GET /api/stations/{slug}/dj/recordings/{name}`: the file, to download.
pub(crate) fn download(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let name = match wanted(&ctx) {
            Ok(name) => name,
            Err(response) => return response,
        };
        let Ok(permit) = std::sync::Arc::clone(&ctx.state.0.downloads).try_acquire_owned() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Too many downloads at once");
        };
        let opened = match task_process(&ctx, &Task::Read { name: name.clone() }).await {
            Ok(command) => open(command).await,
            Err(response) => return response,
        };
        let (child, out, size) = match opened {
            Ok(opened) => opened,
            Err(response) => return response,
        };
        let mut response = Response::new(pour(child, out, size, permit, |_| {}));
        let headers = response.headers_mut();
        let kind = if name.ends_with(".ogg") { "audio/ogg" } else { "audio/mpeg" };
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
        // `valid_name` leaves nothing in it that would need escaping.
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
            headers.insert(header::CONTENT_DISPOSITION, value);
        }
        response
    })
}
