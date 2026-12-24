//! The panel's files (docs/riarscast-1e.md, "Panel (1e-b)"): `index.html`, `app.js`,
//! `app.css` and the DJ's two scripts from `riarscast-web/dist`, read once at start and served from memory with
//! a strict Content-Security-Policy. Nothing else is served from that folder.

use std::path::Path;

use axum::body::Bytes;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

/// The policy of every panel file for the panel at `origin`: only that origin (and its
/// WebSocket, which `'self'` does not cover in every browser), no inline code, no
/// frames.
pub fn csp(origin: &str) -> String {
    let socket = origin.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' {socket}; \
         frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
    )
}

/// The policy of the panel's page: with the songs a DJ plays from their own computer.
fn page_csp(origin: &str) -> String {
    format!("{}; media-src 'self' blob:", csp(origin))
}

/// The policy of the DJ's worker (docs/riarscast-4d.md), which has its own: it alone may run
/// WebAssembly, and besides that it only connects to the panel.
fn worker_csp(origin: &str) -> String {
    let socket = origin.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    format!("default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self' {socket}")
}

/// The largest panel file accepted.
const MAX_FILE: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct Panel {
    index: Bytes,
    js: Bytes,
    css: Bytes,
    /// For going live from the browser.
    dj_worker: Bytes,
    dj_worklet: Bytes,
    /// The listeners' page, built with the panel.
    pub(crate) player: super::listen::Player,
}

pub(crate) fn read(path: &Path) -> Result<Bytes, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(format!("{} is not a file of at most 8 MiB", path.display()));
    }
    std::fs::read(path).map(Bytes::from).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

impl Panel {
    /// Read the files of `dir`; an error names what is missing.
    pub fn load(dir: &Path) -> Result<Panel, String> {
        let read = |name: &str| read(&dir.join(name));
        Ok(Panel {
            index: read("index.html")?,
            js: read("app.js")?,
            css: read("app.css")?,
            dj_worker: read("dj-worker.js")?,
            dj_worklet: read("dj-worklet.js")?,
            player: super::listen::Player::load(dir)?,
        })
    }

    pub(crate) fn router<S: Clone + Send + Sync + 'static>(self, origin: &str) -> Router<S> {
        // `parse_origin` let only plain host characters through.
        let policy = |text: String| HeaderValue::from_str(&text).expect("a checked origin is a valid header");
        let (page, worker) = (policy(page_csp(origin)), policy(worker_csp(origin)));
        let serve_with = |body: Bytes, kind: &'static str, csp: HeaderValue| move || file(body.clone(), kind, csp.clone());
        let serve = |body: Bytes, kind: &'static str| serve_with(body, kind, page.clone());
        const JS: &str = "text/javascript; charset=utf-8";
        let (index, js, css) = (self.index, self.js, self.css);
        Router::new()
            .route("/", get(serve(index.clone(), "text/html; charset=utf-8")))
            .route("/index.html", get(serve(index, "text/html; charset=utf-8")))
            .route("/app.js", get(serve(js, JS)))
            .route("/dj-worklet.js", get(serve(self.dj_worklet, JS)))
            .route("/dj-worker.js", get(serve_with(self.dj_worker, JS, worker)))
            .route("/app.css", get(serve(css, "text/css; charset=utf-8")))
    }
}

async fn file(body: Bytes, kind: &'static str, csp: HeaderValue) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    // Fixed names: the browser must ask again after an update.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}
