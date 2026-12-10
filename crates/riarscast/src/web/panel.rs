//! The panel's files (docs/riarscast-1e.md, "Panel (1e-b)"): `index.html`, `app.js` and
//! `app.css` from `riarscast-web/dist`, read once at start and served from memory with
//! a strict Content-Security-Policy. Nothing else is served from that folder.

use std::path::Path;

use axum::body::Bytes;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

/// The policy of every panel file: only this origin, no inline code, no frames.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
                       connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// The largest panel file accepted.
const MAX_FILE: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct Panel {
    index: Bytes,
    js: Bytes,
    css: Bytes,
}

impl Panel {
    /// Read the three files of `dir`; an error names what is missing.
    pub fn load(dir: &Path) -> Result<Panel, String> {
        let read = |name: &str| -> Result<Bytes, String> {
            let path = dir.join(name);
            let meta = std::fs::metadata(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            if !meta.is_file() || meta.len() > MAX_FILE {
                return Err(format!("{} is not a file of at most 8 MiB", path.display()));
            }
            std::fs::read(&path).map(Bytes::from).map_err(|e| format!("Cannot read {}: {e}", path.display()))
        };
        Ok(Panel { index: read("index.html")?, js: read("app.js")?, css: read("app.css")? })
    }

    pub(crate) fn router<S: Clone + Send + Sync + 'static>(self) -> Router<S> {
        let (index, js, css) = (self.index, self.js, self.css);
        let index_too = index.clone();
        Router::new()
            .route("/", get(move || file(index, "text/html; charset=utf-8")))
            .route("/index.html", get(move || file(index_too, "text/html; charset=utf-8")))
            .route("/app.js", get(move || file(js, "text/javascript; charset=utf-8")))
            .route("/app.css", get(move || file(css, "text/css; charset=utf-8")))
    }
}

async fn file(body: Bytes, kind: &'static str) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    // Fixed names: the browser must ask again after an update.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}
