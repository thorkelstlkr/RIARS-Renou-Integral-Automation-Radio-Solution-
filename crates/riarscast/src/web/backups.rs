//! `POST /api/backup` (docs/riarscast-2e.md): an encrypted backup to download. A session
//! is not enough: it holds every password hash and TOTP secret, so the administrator
//! gives their password and a fresh code again.

use std::io::{Seek, SeekFrom};
use std::path::PathBuf;

use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use tokio::io::AsyncReadExt;

use super::api::{audit_entry, me, parse, BoxResponse, Ctx};
use super::login::with_current_password;
use super::{internal, json_error};
use crate::accounts::sessions::CLIENT_CAP;
use crate::accounts::totp;
use crate::audit::{Action, Outcome};
use crate::backup;
use crate::paths::DataDir;

/// What `run` sets for backups; without it the route answers 503.
pub struct Backups {
    /// The riarscast binary, which has the `pack-station` command.
    pub helper: PathBuf,
    pub data: DataDir,
}

#[derive(Deserialize)]
struct BackupBody {
    current: String,
    code: String,
    passphrase: String,
}

pub(crate) fn download(ctx: Ctx) -> BoxResponse {
    Box::pin(async move {
        let Some(backups) = ctx.state.0.backups.as_ref() else {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "Backups are off");
        };
        let body: BackupBody = match parse(&ctx) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let passphrase = match backup::check_passphrase(&body.passphrase) {
            Ok(passphrase) => passphrase,
            Err(why) => return json_error(StatusCode::BAD_REQUEST, &why),
        };
        let session = me(&ctx).clone();
        let (name, bucket, now) = (session.username.clone(), session.bucket.clone(), ctx.state.now());
        let code = body.code.trim().to_string();
        let allowed = with_current_password(&ctx, &session, body.current, Action::BackupDownload, move |store| {
            let store = store.lock().unwrap_or_else(|e| e.into_inner());
            let user = store.get_user(&name)?.ok_or("The user is gone")?;
            let last = u64::try_from(user.totp_last_step).unwrap_or(0);
            let step = totp::check(user.totp_secret.as_deref().unwrap_or(""), &code, u64::try_from(now).unwrap_or(0), last);
            let fresh = match step {
                Some(step) => store.record_totp_step(user.id, i64::try_from(step).unwrap_or(i64::MAX))?,
                None => false,
            };
            if !fresh {
                store.login_failed(&bucket, CLIENT_CAP, now)?;
            }
            Ok(fresh)
        })
        .await;
        match allowed {
            Err(response) => return response,
            Ok(None) => return json_error(StatusCode::UNAUTHORIZED, "Incorrect password"),
            Ok(Some(false)) => {
                let detail = serde_json::json!({ "error": "code" });
                ctx.state.audit(audit_entry(&ctx, Action::BackupDownload, Outcome::Denied).detail(detail)).await;
                return json_error(StatusCode::BAD_REQUEST, "Wrong code");
            }
            Ok(Some(true)) => {}
        }

        let (helper, data) = (backups.helper.clone(), backups.data.clone());
        let made = tokio::task::spawn_blocking(move || {
            // Encrypted as it is written, and without a name from the start: nothing is
            // left behind, whatever happens to the download.
            let path = data.root().join(format!(".backup-{}.age", uuid::Uuid::new_v4().simple()));
            let file = backup::create_private(&path)?;
            std::fs::remove_file(&path).map_err(|e| format!("Cannot remove {}: {e}", path.display()))?;
            let (mut file, summary) = backup::create(&data, &helper, &passphrase, file)?;
            let size = file.seek(SeekFrom::End(0)).and_then(|size| file.rewind().map(|()| size));
            size.map(|size| (file, size, summary.stations)).map_err(|e| format!("Cannot read the backup: {e}"))
        })
        .await
        .map_err(|e| format!("A backup task failed: {e}"))
        .and_then(|r| r);
        let (file, size, stations) = match made {
            Ok(made) => made,
            Err(e) if e == backup::BUSY => return json_error(StatusCode::CONFLICT, backup::BUSY),
            Err(e) => {
                ctx.state.audit(audit_entry(&ctx, Action::BackupDownload, Outcome::Failed)).await;
                return internal(format!("Backup: {e}"));
            }
        };
        log::info!("{} made a backup of {stations} stations ({size} bytes) from {}", session.username, ctx.ip);
        let detail = serde_json::json!({ "stations": stations, "size": size });
        ctx.state.audit(audit_entry(&ctx, Action::BackupDownload, Outcome::Ok).detail(detail)).await;

        let mut response = Response::new(stream(file));
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
        headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"riarscast.age\""));
        response
    })
}

fn stream(file: std::fs::File) -> Body {
    let chunks = futures_util::stream::unfold(Some(tokio::fs::File::from_std(file)), |file| async {
        let mut file = file?;
        let mut chunk = vec![0u8; 64 * 1024];
        match file.read(&mut chunk).await {
            Ok(0) => None,
            Ok(read) => {
                chunk.truncate(read);
                Some((Ok(chunk), Some(file)))
            }
            Err(e) => Some((Err(e), None)),
        }
    });
    Body::from_stream(chunks)
}
