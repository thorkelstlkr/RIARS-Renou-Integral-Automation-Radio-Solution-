//! The stations' console (docs/riarscast-console.md): RIARS's own interface built for the
//! browser (`web-console/dist`, the same files as in `riars-server`), at
//! `/station/<short-name>`. Like the panel, its files are read once at start and served
//! from memory with the panel's strict policy; a request never reaches the disk. They hold
//! no data: everything they show comes through the proxy, with the session's permissions.

use std::path::Path;

use axum::body::Bytes;
use axum::extract::Path as UrlPath;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use super::panel::csp;
use crate::station::validate_slug;

/// Limits for a wrong folder: the build has some 45 files, the largest under 1 MiB.
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_FILES: usize = 200;

#[derive(Clone)]
pub struct Console {
    index: Bytes,
    /// Path on the server (`/assets/…`, `/logo-….png`), type and contents.
    files: Vec<(String, &'static str, Bytes)>,
}

fn content_type(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        _ => return None,
    })
}

/// A name that is the same in a file, a route and a URL.
fn plain(name: &str) -> bool {
    !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn read(path: &Path) -> Result<Bytes, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(format!("{} is not a file of at most 8 MiB", path.display()));
    }
    std::fs::read(path).map(Bytes::from).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

impl Console {
    /// Read `index.html`, the files next to it and those in `assets/`. Files of other
    /// types or with odd names are left out; the panel's own names stay the panel's.
    pub fn load(dir: &Path) -> Result<Console, String> {
        let index = read(&dir.join("index.html"))?;
        let mut files = Vec::new();
        for (folder, prefix) in [(dir.to_path_buf(), "/"), (dir.join("assets"), "/assets/")] {
            let entries = std::fs::read_dir(&folder).map_err(|e| format!("Cannot read {}: {e}", folder.display()))?;
            for entry in entries {
                let path = entry.map_err(|e| format!("Cannot read {}: {e}", folder.display()))?.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
                let Some(kind) = content_type(name).filter(|_| plain(name)) else { continue };
                if prefix == "/" && matches!(name, "app.js" | "app.css") {
                    continue;
                }
                if files.len() == MAX_FILES {
                    return Err(format!("{} has more than {MAX_FILES} files", dir.display()));
                }
                files.push((format!("{prefix}{name}"), kind, read(&path)?));
            }
        }
        Ok(Console { index, files })
    }

    pub(crate) fn router<S: Clone + Send + Sync + 'static>(self, origin: &str) -> Router<S> {
        // `parse_origin` let only plain host characters through.
        let csp = HeaderValue::from_str(&csp(origin)).expect("a checked origin is a valid header");
        let (index, policy) = (self.index, csp.clone());
        // Any short name gets the page: whether it exists, and for whom, is the API's to say.
        let page = move |UrlPath(slug): UrlPath<String>| async move {
            if validate_slug(&slug).is_err() {
                return super::json_error(StatusCode::NOT_FOUND, "Not found");
            }
            file(index, "text/html; charset=utf-8", false, policy)
        };
        let mut router = Router::new().route("/station/{slug}", get(page));
        for (path, kind, body) in self.files {
            // Vite puts a hash of the contents in the names under assets/.
            let forever = path.starts_with("/assets/");
            let csp = csp.clone();
            router = router.route(&path, get(move || async move { file(body, kind, forever, csp) }));
        }
        router
    }
}

fn file(body: Bytes, kind: &'static str, forever: bool, csp: HeaderValue) -> Response {
    let cache = if forever { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}
