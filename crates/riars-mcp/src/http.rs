//! MCP over HTTP ("Streamable HTTP" of the MCP spec, answering with plain JSON, no
//! event stream) for a host that serves it on this computer: the desktop app.
//!
//! Every request must carry `Authorization: Bearer <token>`. The `Host` header must
//! name this computer and the port, and a browser `Origin` must be this computer too,
//! so a web page cannot reach the server through DNS rebinding or a cross-site request.
//! Bind it to 127.0.0.1 only.

use std::future::Future;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;

use crate::{handle_message, McpState, MAX_LINE, PROTOCOL_VERSIONS};

/// The path agents connect to: `http://127.0.0.1:<port>/mcp`.
pub const PATH: &str = "/mcp";

struct Server {
    state: Arc<McpState>,
    token: String,
    port: u16,
}

/// The routes, for `axum::serve`. `port` is the one the listener is bound to (the
/// `Host` header must name it).
pub fn router(state: Arc<McpState>, token: String, port: u16) -> Router {
    let server = Arc::new(Server { state, token, port });
    Router::new()
        .route(PATH, post(mcp_post).get(not_allowed).delete(not_allowed))
        .layer(DefaultBodyLimit::max(MAX_LINE as usize))
        .with_state(server)
}

/// Serve until `shutdown` completes. Refuses an empty token.
pub async fn serve(
    state: Arc<McpState>,
    listener: tokio::net::TcpListener,
    token: String,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    if token.trim().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the MCP server needs a token",
        ));
    }
    let port = listener.local_addr()?.port();
    log::info!(
        "RIARS MCP server listening on http://{}{PATH}",
        listener.local_addr()?
    );
    axum::serve(listener, router(state, token, port))
        .with_graceful_shutdown(shutdown)
        .await
}

async fn not_allowed() -> Response {
    // No server-to-client event stream: answers come back on the POST.
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response()
}

async fn mcp_post(State(server): State<Arc<Server>>, headers: HeaderMap, body: Bytes) -> Response {
    if !host_is_local(&headers, server.port) || !origin_is_local(&headers) {
        return (
            StatusCode::FORBIDDEN,
            "Only this computer may use the RIARS MCP server",
        )
            .into_response();
    }
    if !authorized(&headers, &server.token) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"))],
            "Missing or wrong token",
        )
            .into_response();
    }
    // After `initialize` the client names the version in a header; one we do not speak
    // is refused, as the spec says.
    if let Some(version) = headers.get("mcp-protocol-version") {
        if !version
            .to_str()
            .is_ok_and(|v| PROTOCOL_VERSIONS.contains(&v.trim()))
        {
            return (StatusCode::BAD_REQUEST, "Unsupported MCP-Protocol-Version").into_response();
        }
    }
    // Input that is not JSON-RPC at all is an HTTP error, with the JSON-RPC error as body.
    match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(serde_json::Value::Object(_)) => {}
        Ok(serde_json::Value::Array(items)) if !items.is_empty() => {}
        _ => {
            let error = r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error: expected a JSON-RPC message"}}"#;
            return (
                StatusCode::BAD_REQUEST,
                [(header::CONTENT_TYPE, "application/json")],
                error,
            )
                .into_response();
        }
    }
    // Tools take locks and decode audio: off the async workers.
    let state = Arc::clone(&server.state);
    let answer = tokio::task::spawn_blocking(move || answer(&state, &body)).await;
    match answer {
        Ok(Some(json)) => ([(header::CONTENT_TYPE, "application/json")], json).into_response(),
        // Only notifications: accepted, nothing to say.
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "The tool stopped unexpectedly",
        )
            .into_response(),
    }
}

/// One message, or a batch (a JSON array) answered as an array.
fn answer(state: &McpState, body: &[u8]) -> Option<String> {
    let batch = match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(serde_json::Value::Array(items)) => items,
        _ => return handle_message(state, body),
    };
    let answers: Vec<String> = batch
        .iter()
        .filter_map(|item| handle_message(state, item.to_string().as_bytes()))
        .collect();
    (!answers.is_empty()).then(|| format!("[{}]", answers.join(",")))
}

/// `Host` must be this computer on our port: a page that rebinds its own name to
/// 127.0.0.1 still sends its own name here.
fn host_is_local(headers: &HeaderMap, port: u16) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let host = host.trim().to_ascii_lowercase();
    ["127.0.0.1", "localhost", "[::1]"]
        .iter()
        .any(|name| host == format!("{name}:{port}"))
}

/// Agents send no `Origin`; a browser always does. Only this computer's pages pass.
fn origin_is_local(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let origin = origin.trim().to_ascii_lowercase();
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else { return false };
    let name = rest.rsplit_once(':').map_or(rest, |(name, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            name
        } else {
            rest
        }
    });
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    // The scheme is case-insensitive ("Bearer", "bearer").
    let Some((scheme, given)) = value.trim().split_once(' ') else {
        return false;
    };
    scheme.eq_ignore_ascii_case("bearer")
        && constant_time_eq(given.trim().as_bytes(), token.as_bytes())
}

/// Compares without stopping at the first difference, so timing does not reveal the token.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use riars_core::session::SessionSaver;
    use riars_core::{AudioEngine, MediaLibrary, Scheduler};
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const TOKEN: &str = "s3cret-token";

    fn test_state() -> Arc<McpState> {
        let base = std::env::temp_dir().join(format!("riars-mcp-http-{}", std::process::id()));
        Arc::new(McpState {
            engine: Arc::new(Mutex::new(AudioEngine::new_headless().unwrap())),
            library: Arc::new(Mutex::new(MediaLibrary::open(":memory:").unwrap())),
            scheduler: Arc::new(Mutex::new(Scheduler::new())),
            stream: None,
            rds: Arc::new(riars_rds::RdsService::new(None)),
            schedule_path: base.with_extension("schedule.json"),
            session: Arc::new(Mutex::new(SessionSaver::new(
                base.with_extension("session.json"),
            ))),
            automation: Arc::new(Mutex::new(riars_core::automation::Automation::new())),
            on_change: None,
        })
    }

    /// Start a server on a free port; returns the port.
    async fn start(state: Arc<McpState>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(
            state,
            listener,
            TOKEN.to_string(),
            std::future::pending(),
        ));
        port
    }

    /// A raw HTTP/1.1 request; returns (status, body).
    async fn send(
        port: u16,
        method: &str,
        headers: &[(&str, String)],
        body: &str,
    ) -> (u16, String) {
        let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut request = format!(
            "{method} {PATH} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(body);
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).await.unwrap();
        let status = response[9..12].parse().unwrap();
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
    }

    fn good(port: u16) -> Vec<(&'static str, String)> {
        vec![
            ("Host", format!("127.0.0.1:{port}")),
            ("Authorization", format!("Bearer {TOKEN}")),
            ("Content-Type", "application/json".into()),
        ]
    }

    const LIST: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_with_the_token_lists_and_calls_tools() {
        let state = test_state();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_by_hook = Arc::clone(&seen);
        let state = Arc::new(McpState {
            on_change: Some(Arc::new(move |tool: &str| {
                seen_by_hook.lock().unwrap().push(tool.to_string())
            })),
            ..Arc::try_unwrap(state).ok().unwrap()
        });
        let port = start(state).await;

        let (status, body) = send(
            port,
            "POST",
            &good(port),
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#,
        )
        .await;
        assert_eq!(status, 200);
        assert!(body.contains("riars-mcp"), "{body}");

        let (status, body) = send(port, "POST", &good(port), LIST).await;
        assert_eq!(status, 200);
        assert!(body.contains("get_status"), "{body}");

        let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"set_volume","arguments":{"level":0.5}}}"#;
        let (status, body) = send(port, "POST", &good(port), call).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(seen.lock().unwrap().as_slice(), ["set_volume"]);

        // A notification has no answer.
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(send(port, "POST", &good(port), note).await.0, 202);

        // A batch is answered as an array, without the notification.
        let batch = format!("[{LIST},{note}]");
        let (status, body) = send(port, "POST", &good(port), &batch).await;
        assert_eq!(status, 200);
        assert!(body.starts_with('[') && body.ends_with(']'), "{body}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn strangers_are_refused() {
        let port = start(test_state()).await;
        let without = |name: &str| {
            good(port)
                .into_iter()
                .filter(|(n, _)| *n != name)
                .collect::<Vec<_>>()
        };
        let with = |name: &'static str, value: String| {
            let mut h = without(name);
            h.push((name, value));
            h
        };

        assert_eq!(
            send(port, "POST", &without("Authorization"), LIST).await.0,
            401
        );
        assert_eq!(
            send(
                port,
                "POST",
                &with("Authorization", "Bearer wrong-token!".into()),
                LIST
            )
            .await
            .0,
            401
        );
        assert_eq!(
            send(port, "POST", &with("Authorization", TOKEN.into()), LIST)
                .await
                .0,
            401
        );
        // DNS rebinding: a page's own name pointing at 127.0.0.1.
        assert_eq!(
            send(
                port,
                "POST",
                &with("Host", format!("evil.example.com:{port}")),
                LIST
            )
            .await
            .0,
            403
        );
        assert_eq!(
            send(port, "POST", &with("Host", "127.0.0.1:1".into()), LIST)
                .await
                .0,
            403
        );
        // A web page on another site.
        let mut cross = good(port);
        cross.push(("Origin", "https://evil.example.com".into()));
        assert_eq!(send(port, "POST", &cross, LIST).await.0, 403);
        let mut tricky = good(port);
        tricky.push(("Origin", "http://localhost.evil.example.com".into()));
        assert_eq!(send(port, "POST", &tricky, LIST).await.0, 403);
        // This computer's own pages pass.
        let mut local = good(port);
        local.push(("Origin", "http://localhost:1420".into()));
        assert_eq!(send(port, "POST", &local, LIST).await.0, 200);
        // No event stream.
        assert_eq!(send(port, "GET", &good(port), "").await.0, 405);
        // Not JSON-RPC, an empty batch, an unknown protocol version.
        assert_eq!(send(port, "POST", &good(port), "hello").await.0, 400);
        assert_eq!(send(port, "POST", &good(port), "[]").await.0, 400);
        assert_eq!(
            send(
                port,
                "POST",
                &with("Mcp-Protocol-Version", "1999-01-01".into()),
                LIST
            )
            .await
            .0,
            400
        );
        assert_eq!(
            send(
                port,
                "POST",
                &with("Mcp-Protocol-Version", "2025-06-18".into()),
                LIST
            )
            .await
            .0,
            200
        );
        // The scheme in any case.
        assert_eq!(
            send(
                port,
                "POST",
                &with("Authorization", format!("bearer {TOKEN}")),
                LIST
            )
            .await
            .0,
            200
        );
    }

    #[test]
    fn origins() {
        let origin = |o: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ORIGIN, HeaderValue::from_str(o).unwrap());
            origin_is_local(&h)
        };
        assert!(origin("http://127.0.0.1:3101"));
        assert!(origin("http://localhost"));
        assert!(origin("http://[::1]:80"));
        assert!(!origin("null"));
        assert!(!origin("https://127.0.0.1.evil.com"));
        assert!(!origin("file://"));
        assert!(origin_is_local(&HeaderMap::new()));
    }

    #[tokio::test]
    async fn an_empty_token_is_refused() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        assert!(
            serve(test_state(), listener, " ".into(), std::future::pending())
                .await
                .is_err()
        );
    }
}
