use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use riars_core::library::folders::{list_dir, rescan_all, track_for_file};
use riars_core::library::manage::{count_media, delete_media, Moved};
use riars_core::library::{folders::scan_into, upload};
use riars_core::{DirEntry, DirListing, LibraryFolder, Track};
use serde::{Deserialize, Serialize};

use crate::routes::ApiError;
use crate::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/library/folders",
            get(list_folders).post(add_folder).delete(remove_folder),
        )
        .route("/library/rescan", post(rescan))
        .route("/library/tracks/remove", post(remove_tracks))
        .route("/library/upload", post(upload_file))
        .route("/fs/roots", get(fs_roots))
        .route("/fs/list", get(fs_list))
        .route("/fs/folder", post(fs_new_folder))
        .route("/fs/rename", post(fs_rename))
        .route("/fs/move", post(fs_move))
        .route("/fs/count", post(fs_count))
        .route("/fs/delete", post(fs_delete))
}

/// How many files and folders one request moves or deletes.
const MANAGE_MAX: usize = 1000;
/// The largest file an upload takes.
const UPLOAD_MAX: u64 = 1024 * 1024 * 1024;
/// The longest wait for the next piece of an upload.
const UPLOAD_IDLE: std::time::Duration = std::time::Duration::from_secs(60);
/// The slowest upload taken, in bytes per second on average: only one runs at a time.
const UPLOAD_SLOWEST: u64 = 32 * 1024;
/// One upload at a time: they share the name of the temporary file.
static UPLOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Serialize, Deserialize)]
struct PathQuery {
    path: String,
}

#[derive(Deserialize)]
struct NewFolderRequest {
    /// The folder it goes in; for `/fs/rename`, what gets the name.
    path: String,
    name: String,
}

#[derive(Deserialize)]
struct MoveRequest {
    paths: Vec<String>,
    /// The folder they go in.
    folder: String,
}

#[derive(Deserialize)]
struct PathsRequest {
    paths: Vec<String>,
}

/// What a request over several paths did: one that fails does not stop the rest.
#[derive(Debug, Serialize, PartialEq)]
struct Managed {
    /// Paths moved or deleted; for `/fs/count`, the files that a deletion would take.
    done: usize,
    errors: Vec<String>,
}

#[derive(Deserialize)]
struct UploadQuery {
    folder: String,
}

#[derive(Deserialize)]
struct TrackIdsRequest {
    ids: Vec<i64>,
}

/// Where the folder tree starts: the library folders and the media roots, never the
/// rest of the disk.
async fn fs_roots(State(state): State<Arc<AppState>>) -> Result<Json<Vec<DirEntry>>, ApiError> {
    let library = state.library.lock().map_err(ApiError::internal)?;
    let mut roots = library.media_guard()?.roots().unwrap_or_default();
    // Spelled as `/fs/list` spells what is inside.
    for root in &mut roots {
        root.path = library.stored_path(&root.path)?;
    }
    Ok(Json(roots))
}

/// The subfolders and audio files of an allowed folder.
async fn fs_list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PathQuery>,
) -> Result<Json<DirListing>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let (guard, path) = {
            let library = state.library.lock().map_err(ApiError::internal)?;
            let guard = library.media_guard()?;
            guard.check(&query.path)?;
            (guard, library.stored_path(&query.path)?)
        };
        let mut listing = list_dir(&path)?;
        // No way up from a root.
        listing.parent = listing.parent.filter(|p| guard.check(p).is_ok());
        state.library.lock().map_err(ApiError::internal)?.fill_tracks(&mut listing)?;
        Ok(Json(listing))
    })
    .await
    .map_err(ApiError::internal)?
}

/// Make a folder inside an allowed one; one that is already there is fine.
async fn fs_new_folder(
    State(state): State<Arc<AppState>>,
    Json(req): Json<NewFolderRequest>,
) -> Result<(StatusCode, Json<DirEntry>), ApiError> {
    let name = upload::clean_folder(&req.name)?;
    state.library.lock().map_err(ApiError::internal)?.check_media_path(&req.path)?;
    let made = tokio::task::spawn_blocking({
        let name = name.clone();
        move || upload::make_folders(std::path::Path::new(&req.path), &[name])
    })
    .await
    .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(DirEntry { name, path: made.to_string_lossy().into_owned() })))
}

/// Run `each` over the paths of a request, outside the async threads.
async fn manage(
    state: Arc<AppState>,
    paths: Vec<String>,
    each: impl Fn(&AppState, &str) -> Result<usize, String> + Send + 'static,
) -> Result<Json<Managed>, ApiError> {
    if paths.is_empty() || paths.len() > MANAGE_MAX {
        return Err(format!("Between 1 and {MANAGE_MAX} paths at once").into());
    }
    tokio::task::spawn_blocking(move || {
        let mut managed = Managed { done: 0, errors: Vec::new() };
        for path in &paths {
            match each(&state, path) {
                Ok(n) => managed.done += n,
                Err(e) => managed.errors.push(e),
            }
        }
        Json(managed)
    })
    .await
    .map_err(ApiError::internal)
}

/// The list on air and the schedule follow what moved; the library already did.
fn follow(state: &AppState, moved: &Moved) -> Result<(), String> {
    state.engine.lock().map_err(|e| e.to_string())?.follow(moved);
    let mut scheduler = state.scheduler.lock().map_err(|e| e.to_string())?;
    if scheduler.follow(moved)? {
        scheduler.save(&state.schedule_path)?;
    }
    log::info!("{} is now {}", moved.from, moved.to);
    Ok(())
}

/// Give a file or folder another name; a file keeps its extension.
async fn fs_rename(
    State(state): State<Arc<AppState>>,
    Json(req): Json<NewFolderRequest>,
) -> Result<Json<PathQuery>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let moved = state.library.lock().map_err(ApiError::internal)?.rename_media(&req.path, &req.name)?;
        follow(&state, &moved)?;
        Ok(Json(PathQuery { path: moved.to }))
    })
    .await
    .map_err(ApiError::internal)?
}

/// Move files and folders into another folder, never over something there.
async fn fs_move(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MoveRequest>,
) -> Result<Json<Managed>, ApiError> {
    manage(state, req.paths, move |state, path| {
        let moved = state.library.lock().map_err(|e| e.to_string())?.move_media(path, &req.folder)?;
        follow(state, &moved).map(|()| 1)
    })
    .await
}

/// How many files `/fs/delete` would take, to ask before.
async fn fs_count(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PathsRequest>,
) -> Result<Json<Managed>, ApiError> {
    manage(state, req.paths, |state, path| count_media(&state.library, path)).await
}

/// Delete files, and folders with everything inside, from the disk. For good.
async fn fs_delete(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PathsRequest>,
) -> Result<Json<Managed>, ApiError> {
    manage(state, req.paths, |state, path| {
        delete_media(&state.library, path)?;
        log::info!("{path} deleted");
        Ok(1)
    })
    .await
}

/// Take tracks out of the library; their files stay on the disk.
async fn remove_tracks(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TrackIdsRequest>,
) -> Result<Json<RemovedResponse>, ApiError> {
    if req.ids.len() > 10_000 {
        return Err("At most 10000 tracks at once".to_string().into());
    }
    let mut library = state.library.lock().map_err(ApiError::internal)?;
    let mut removed = 0;
    for id in req.ids {
        if library.delete_track(id)? {
            removed += 1;
        }
    }
    Ok(Json(RemovedResponse { removed }))
}

/// Deletes the temporary file of an upload that did not finish, also when the client
/// goes away and the handler is dropped.
struct TempFile(std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Store the body as an audio file in `folder` (a library folder, a media root or a
/// folder inside one) and add it to the library. The name comes in `X-File-Name`,
/// percent-encoded (`encodeURIComponent`). `X-Folder`, encoded the same way, is a path
/// inside `folder`, made if it is missing.
async fn upload_file(
    State(state): State<Arc<AppState>>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Track>), ApiError> {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let size = text(header::CONTENT_LENGTH.as_str())
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| ApiError(StatusCode::LENGTH_REQUIRED, "Content-Length is required".into()))?;
    if size == 0 {
        return Err("The file is empty".to_string().into());
    }
    if size > UPLOAD_MAX {
        let message = format!("The file is larger than {} MB", UPLOAD_MAX / (1024 * 1024));
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, message));
    }
    let name = upload::clean_name(&percent_decode(text("x-file-name").unwrap_or(""))?)?;
    let inside = upload::clean_folders(&percent_decode(text("x-folder").unwrap_or(""))?)?;
    state.library.lock().map_err(ApiError::internal)?.check_media_path(&query.folder)?;
    let folder = std::path::PathBuf::from(state.library.lock().map_err(ApiError::internal)?.stored_path(&query.folder)?);
    if !folder.is_dir() {
        return Err("The destination is not a folder".to_string().into());
    }
    if !upload::has_room(&folder, size) {
        return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, "The disk is full".into()));
    }
    let Ok(one) = UPLOADING.try_lock() else {
        return Err(ApiError(StatusCode::CONFLICT, "Another upload is in progress".into()));
    };

    let temp = TempFile(upload::temp_path(&folder));
    // Left by a server that was killed during an upload.
    let _ = tokio::fs::remove_file(&temp.0).await;
    let cannot_write = |e: std::io::Error| ApiError::internal(format!("Cannot write to {}: {e}", folder.display()));
    let mut file =
        tokio::fs::OpenOptions::new().write(true).create_new(true).open(&temp.0).await.map_err(cannot_write)?;
    let mut stream = body.into_data_stream();
    let mut received = 0u64;
    let last = tokio::time::Instant::now() + UPLOAD_IDLE + std::time::Duration::from_secs(size / UPLOAD_SLOWEST);
    loop {
        let until = last.min(tokio::time::Instant::now() + UPLOAD_IDLE);
        let chunk = match tokio::time::timeout_at(until, stream.next()).await {
            Err(_) => return Err(ApiError(StatusCode::REQUEST_TIMEOUT, "The upload stalled".into())),
            Ok(None) => break,
            Ok(Some(Err(_))) => return Err("The upload was interrupted".to_string().into()),
            Ok(Some(Ok(chunk))) => chunk,
        };
        received += chunk.len() as u64;
        if received > size {
            break;
        }
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await.map_err(cannot_write)?;
    }
    if received != size {
        return Err("The file was not as long as announced".to_string().into());
    }
    file.sync_all().await.map_err(cannot_write)?;
    drop(file.into_std().await);

    let worker = Arc::clone(&state);
    let track = tokio::task::spawn_blocking(move || {
        // Held to the end here: this goes on when the client leaves and the handler is
        // dropped, and the next upload would use the same temporary file. Taken before
        // `temp` moves in, so the file is gone when the next one starts.
        let _one = one;
        let temp = temp;
        let path = upload::keep(&temp.0, &upload::make_folders(&folder, &inside)?, &name)?;
        log::info!("Uploaded {} ({size} bytes)", path.display());
        track_for_file(&worker.library, &path.to_string_lossy())
    })
    .await
    .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(track)))
}

fn percent_decode(text: &str) -> Result<String, String> {
    let bad = || "Bad file name".to_string();
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).ok_or_else(bad)?;
            out.push(u8::from_str_radix(std::str::from_utf8(hex).map_err(|_| bad())?, 16).map_err(|_| bad())?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| bad())
}

#[derive(Deserialize)]
struct FolderRequest {
    path: String,
}

#[derive(Deserialize)]
struct RemoveFolderRequest {
    path: String,
    #[serde(default)]
    remove_tracks: bool,
}

#[derive(Serialize)]
struct AddFolderResponse {
    path: String,
    added: usize,
}

#[derive(Serialize)]
struct AddedResponse {
    added: usize,
}

#[derive(Serialize)]
struct RemovedResponse {
    removed: usize,
}

fn not_found(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, message.into())
}

async fn list_folders(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<LibraryFolder>>, ApiError> {
    let folders = state
        .library
        .lock()
        .map_err(ApiError::internal)?
        .folders()?;
    Ok(Json(folders))
}

async fn add_folder(
    State(state): State<Arc<AppState>>,
    Json(req): Json<FolderRequest>,
) -> Result<Json<AddFolderResponse>, ApiError> {
    let stored = {
        let mut library = state.library.lock().map_err(ApiError::internal)?;
        library.check_media_path(&req.path)?;
        library.add_folder(&req.path)?
    };
    let worker = Arc::clone(&state);
    let folder = stored.clone();
    let added = tokio::task::spawn_blocking(move || scan_into(&worker.library, &folder))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(AddFolderResponse {
        path: stored,
        added,
    }))
}

async fn remove_folder(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RemoveFolderRequest>,
) -> Result<Json<RemovedResponse>, ApiError> {
    let result = state
        .library
        .lock()
        .map_err(ApiError::internal)?
        .remove_folder(&req.path, req.remove_tracks);
    match result {
        Ok(removed) => Ok(Json(RemovedResponse { removed })),
        Err(error) if error.starts_with("Not a library folder") => Err(not_found(error)),
        Err(error) => Err(ApiError::from(error)),
    }
}

async fn rescan(
    State(state): State<Arc<AppState>>,
) -> Result<Json<AddedResponse>, ApiError> {
    let worker = Arc::clone(&state);
    let added = tokio::task::spawn_blocking(move || rescan_all(&worker.library))
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(AddedResponse { added }))
}

#[cfg(test)]
mod tests {
    use std::path::{Path as FsPath, PathBuf};
    use std::sync::Mutex;

    use riars_core::automation::Automation;
    use riars_core::session::SessionSaver;
    use riars_core::{AudioEngine, MediaLibrary, Scheduler};

    use super::*;

    fn temp_path(name: &str, suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "riars-api-folders-{}-{name}{suffix}",
            std::process::id()
        ))
    }

    fn remove_db_files(path: &FsPath) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }

    fn test_state(name: &str) -> (Arc<AppState>, PathBuf) {
        let path = temp_path(name, ".db");
        remove_db_files(&path);
        let library = MediaLibrary::open(&path.to_string_lossy()).unwrap();
        let engine = AudioEngine::new_headless().unwrap();
        let state = Arc::new(AppState {
            engine: Arc::new(Mutex::new(engine)),
            library: Arc::new(Mutex::new(library)),
            scheduler: Arc::new(Mutex::new(Scheduler::new())),
            schedule_path: temp_path(name, ".schedule.json"),
            api_token: "t".into(),
            stream: None,
            outputs: None,
            recorder: None,
            dj: None,
            rds: Arc::new(riars_rds::RdsService::new(None)),
            session: Arc::new(Mutex::new(SessionSaver::new(temp_path(name, ".session.json")))),
            automation: Arc::new(Mutex::new(Automation::new())),
            automation_events: tokio::sync::broadcast::channel(4).0,
        });
        (state, path)
    }

    fn cleanup(state: Arc<AppState>, path: &FsPath) {
        drop(state);
        remove_db_files(path);
    }

    fn touch(path: &FsPath) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"not really audio").unwrap();
    }

    fn music_dir(name: &str) -> PathBuf {
        let dir = temp_path(name, "-audio");
        let _ = std::fs::remove_dir_all(&dir);
        touch(&dir.join("music").join("one.mp3"));
        touch(&dir.join("music").join("sub").join("two.mp3"));
        dir
    }

    fn must<T>(result: Result<T, ApiError>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{}", error.1),
        }
    }

    fn must_err<T>(result: Result<T, ApiError>) -> ApiError {
        match result {
            Ok(_) => panic!("expected an error"),
            Err(error) => error,
        }
    }

    #[tokio::test]
    async fn the_list_on_air_and_the_schedule_follow_a_move() {
        use riars_core::playlist::scheduler::{EventAction, EventTrigger, ScheduledEvent};
        let (state, path) = test_state("manage");
        let dir = music_dir("manage");
        let text = |p: PathBuf| p.to_string_lossy().into_owned();
        let (music, two) = (text(dir.join("music")), text(dir.join("music").join("sub").join("two.mp3")));
        state.library.lock().unwrap().set_media_roots(&[text(dir.clone())]).unwrap();
        state.engine.lock().unwrap().playlist_mut().add_item(two.clone(), "t".into(), String::new(), 1);
        let event = EventAction::PlayTrack { track_path: two.clone() };
        state.scheduler.lock().unwrap().add_event(ScheduledEvent::new("e".into(), EventTrigger::Interval { minutes: 10 }, event));

        let Json(new) = must(
            fs_rename(State(Arc::clone(&state)), Json(NewFolderRequest { path: music.clone(), name: "Shows".into() })).await,
        );
        assert_eq!(new.path, text(dir.join("Shows")));
        let after = text(dir.join("Shows").join("sub").join("two.mp3"));
        assert_eq!(state.engine.lock().unwrap().playlist().items[0].track_path, after);
        assert_eq!(state.scheduler.lock().unwrap().events()[0].action.media_paths(), [after.as_str()]);
        assert!(std::fs::read_to_string(&state.schedule_path).unwrap().contains("Shows"));

        let folder = text(dir.clone());
        let request = MoveRequest { paths: vec![after, two], folder };
        let Json(moved) = must(fs_move(State(Arc::clone(&state)), Json(request)).await);
        assert_eq!((moved.done, moved.errors.len()), (1, 1));
        let shows = || Json(PathsRequest { paths: vec![new.path.clone()] });
        assert_eq!(must(fs_count(State(Arc::clone(&state)), shows()).await).0.done, 1);
        assert_eq!(must(fs_delete(State(Arc::clone(&state)), shows()).await).0, Managed { done: 1, errors: vec![] });
        assert!(!FsPath::new(&new.path).exists() && dir.join("two.mp3").is_file());
        must_err(fs_delete(State(Arc::clone(&state)), Json(PathsRequest { paths: vec![] })).await);
        let _ = std::fs::remove_file(&state.schedule_path);
        cleanup(state, &path);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn folders_are_added_listed_and_rescanned_once() {
        let (state, path) = test_state("folders");
        let dir = music_dir("folders");
        let music = dir.join("music").to_string_lossy().into_owned();

        let Json(added) = must(
            add_folder(
                State(Arc::clone(&state)),
                Json(FolderRequest {
                    path: music.clone(),
                }),
            )
            .await,
        );
        assert_eq!(added.added, 2);
        assert_eq!(added.path, music);

        let Json(folders) = must(list_folders(State(Arc::clone(&state))).await);
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].track_count, 2);

        let Json(added) = must(
            add_folder(
                State(Arc::clone(&state)),
                Json(FolderRequest {
                    path: music.clone(),
                }),
            )
            .await,
        );
        assert_eq!(added.added, 0);
        let Json(folders) = must(list_folders(State(Arc::clone(&state))).await);
        assert_eq!(folders.len(), 1);

        let Json(added) = must(rescan(State(Arc::clone(&state))).await);
        assert_eq!(added.added, 0);

        let Json(removed) = must(
            remove_folder(
                State(Arc::clone(&state)),
                Json(RemoveFolderRequest {
                    path: music.clone(),
                    remove_tracks: true,
                }),
            )
            .await,
        );
        assert_eq!(removed.removed, 2);

        let err = must_err(
            remove_folder(
                State(Arc::clone(&state)),
                Json(RemoveFolderRequest {
                    path: music,
                    remove_tracks: false,
                }),
            )
            .await,
        );
        assert_eq!(err.0, StatusCode::NOT_FOUND);

        cleanup(state, &path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `(status, body)` of a request to the whole router.
    async fn call(state: &Arc<AppState>, remote: bool, req: axum::http::request::Builder, body: Vec<u8>) -> (u16, serde_json::Value) {
        use tower::ServiceExt;
        let req = req.header("authorization", "Bearer t").body(Body::from(body)).unwrap();
        let res = crate::create_router_with(Arc::clone(state), remote).oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// A tenth of a second of silence, mono, 8 kHz, 16 bits.
    fn wav() -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend(1636u32.to_le_bytes());
        out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        out.extend(8000u32.to_le_bytes());
        out.extend(16000u32.to_le_bytes());
        out.extend(b"\x02\0\x10\0data");
        out.extend(1600u32.to_le_bytes());
        out.resize(out.len() + 1600, 0);
        out
    }

    #[tokio::test]
    async fn the_folder_tree_and_uploads_stay_inside_the_allowed_folders() {
        use axum::http::Request;
        let (state, path) = test_state("upload");
        let dir = music_dir("upload");
        let music = dir.join("music");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        state.library.lock().unwrap().set_media_roots(&[music.to_string_lossy().into_owned()]).unwrap();
        // "/" and "\\" are the only characters of these paths that a query cannot hold as they are.
        let enc = |p: &FsPath| p.to_string_lossy().replace('\\', "%5C").replace(' ', "%20");
        let list = |p: &FsPath| Request::get(format!("/api/v1/fs/list?path={}", enc(p)));
        let upload = |folder: &FsPath, name: &str, size: usize| {
            Request::post(format!("/api/v1/library/upload?folder={}", enc(folder)))
                .header("x-file-name", name)
                .header("content-length", size)
        };

        let (status, roots) = call(&state, false, Request::get("/api/v1/fs/roots"), vec![]).await;
        assert_eq!((status, roots.as_array().unwrap().len()), (200, 1));
        let (status, listing) = call(&state, false, list(&music), vec![]).await;
        assert_eq!((status, &listing["parent"]), (200, &serde_json::Value::Null));
        assert_eq!(listing["dirs"][0]["name"], "sub");
        assert_eq!(call(&state, false, list(&outside), vec![]).await.0, 400);
        assert_eq!(call(&state, false, list(&music.join("..")), vec![]).await.0, 400);

        let song = wav();
        let (status, track) = call(&state, false, upload(&music, "Can%C3%A7%C3%B3.wav", song.len()), song.clone()).await;
        assert_eq!(status, 201, "{track}");
        assert!(music.join("Cançó.wav").is_file() && track["id"].is_i64());
        // Never outside, never over another file, only audio, and no leftovers.
        assert_eq!(call(&state, false, upload(&outside, "a.wav", song.len()), song.clone()).await.0, 400);
        assert_eq!(call(&state, false, upload(&music, "..%2F..%2Foutside%2Fa.wav", song.len()), song.clone()).await.0, 201);
        assert!(music.join("a.wav").is_file() && std::fs::read_dir(&outside).unwrap().next().is_none());
        assert_eq!(call(&state, false, upload(&music, "a.wav", song.len()), song.clone()).await.0, 201);
        assert!(music.join("a (2).wav").is_file());
        assert_eq!(call(&state, false, upload(&music, "x.exe", 4), vec![0; 4]).await.0, 400);
        assert_eq!(call(&state, false, upload(&music, "x.mp3", 4), vec![0; 4]).await.0, 400);
        assert_eq!(call(&state, false, upload(&music, "x.wav", song.len() + 1), song.clone()).await.0, 400);
        assert!(!music.join("x.mp3").exists() && !music.join("x.wav").exists());
        assert!(!upload::temp_path(&music).exists());
        // Into a folder that does not exist yet, and never out of the destination.
        let inside = |sub: &str| upload(&music, "c.wav", song.len()).header("x-folder", sub);
        assert_eq!(call(&state, false, inside("Jingles%2FNoche"), song.clone()).await.0, 201);
        assert!(music.join("Jingles").join("Noche").join("c.wav").is_file());
        assert_eq!(call(&state, false, inside("..%2Foutside"), song.clone()).await.0, 400);
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        let new_folder = |path: &FsPath, name: &str| {
            let body = serde_json::json!({ "path": path.to_string_lossy(), "name": name }).to_string();
            (Request::post("/api/v1/fs/folder").header("content-type", "application/json"), body.into_bytes())
        };
        let (request, body) = new_folder(&music, "Programas");
        let (status, made) = call(&state, false, request, body).await;
        assert_eq!((status, &made["name"]), (201, &serde_json::json!("Programas")));
        assert!(music.join("Programas").is_dir());
        for (path, name) in [(&outside, "x"), (&music, ".."), (&music, "")] {
            let (request, body) = new_folder(path, name);
            assert_eq!(call(&state, false, request, body).await.0, 400, "{name:?}");
        }
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        // RIARSCast has uploads of its own.
        assert_eq!(call(&state, true, upload(&music, "b.wav", song.len()), song).await.0, 404);

        cleanup(state, &path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn adding_a_missing_folder_is_a_client_error() {
        let (state, path) = test_state("missing");
        let err = must_err(
            add_folder(
                State(Arc::clone(&state)),
                Json(FolderRequest {
                    path: temp_path("does-not-exist", "-audio")
                        .to_string_lossy()
                        .into_owned(),
                }),
            )
            .await,
        );
        assert!(err.0.is_client_error());

        cleanup(state, &path);
    }
}
