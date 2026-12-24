//! A station's MCP for AI agents (docs/riarscast-4c.md): `POST /api/stations/<slug>/mcp`
//! with an API key. RIARSCast reads each message, lets through only the methods and tools
//! it knows and the user may use, and sends the station the message as it understood it
//! (written again, never the agent's own bytes), so both always read the same thing.

use serde_json::{json, Value};

use super::*;
use crate::authz::tools::{self, Does};

/// The versions of the protocol a station speaks (`riars_mcp`).
const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

fn answer(id: &Value, result: Value) -> Response {
    plain(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn failure(id: &Value, code: i32, message: &str) -> Response {
    plain(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
}

fn plain(value: &Value) -> Response {
    let mut response = error(StatusCode::OK, "");
    *response.body_mut() = Body::from(value.to_string());
    response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

pub(super) async fn serve(
    axum::extract::State(state): axum::extract::State<ProxyState>,
    axum::extract::Path(slug): axum::extract::Path<String>,
    req: Request,
) -> Response {
    let (parts, body) = req.into_parts();
    let ip = parts.extensions.get::<ClientIp>().map(|c| c.0);
    let Some(user) = parts.extensions.get::<CurrentUser>().cloned() else {
        let mut response = error(StatusCode::UNAUTHORIZED, "Send an API key: Authorization: Bearer rcst_...");
        response.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    };
    // Agents only: a browser's session has the API for this.
    if user.key().is_none() {
        return error(StatusCode::FORBIDDEN, "This address is for agents with an API key");
    }
    if validate_slug(&slug).is_err() {
        return not_found();
    }
    let (access, token) = match access_to(&state, &user, &slug).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let Some((station, access)) = access else {
        log_denied(&state, &user, ip, &slug, "MCP", "", StatusCode::NOT_FOUND);
        return not_found();
    };
    // No event stream: every answer comes back on its POST.
    if parts.method != Method::POST {
        let mut response = error(StatusCode::METHOD_NOT_ALLOWED, "Only POST");
        response.headers_mut().insert(header::ALLOW, HeaderValue::from_static("POST"));
        return response;
    }
    if !allows(access, Rule::Perm(Permission::View)) {
        log_denied(&state, &user, ip, &slug, "MCP", "", StatusCode::FORBIDDEN);
        return error(StatusCode::FORBIDDEN, "You do not have permission for this");
    }
    let version = parts.headers.get("mcp-protocol-version");
    if version.is_some_and(|v| !v.to_str().is_ok_and(|v| VERSIONS.contains(&v.trim()))) {
        return error(StatusCode::BAD_REQUEST, "Unsupported MCP-Protocol-Version");
    }
    let Some(slot) = state.take_request(&slug, user.id) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "Too many requests, try again");
    };
    let body = match tokio::time::timeout(TIMEOUT, Limited::new(body, MAX_BODY).collect()).await {
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(_)) => return error(StatusCode::PAYLOAD_TOO_LARGE, "Request too large"),
        Err(_) => return error(StatusCode::REQUEST_TIMEOUT, "Request too slow"),
    };
    // One message each time: the protocol dropped the lists in 2025-06-18.
    let message = match serde_json::from_slice::<Value>(&body) {
        Ok(message) if message.is_object() => message,
        _ => {
            let mut response = failure(&Value::Null, -32700, "Expected one JSON-RPC message");
            *response.status_mut() = StatusCode::BAD_REQUEST;
            return response;
        }
    };
    let id = match &message["id"] {
        // A notification: accepted, and nothing here needs the station to know.
        Value::Null => return StatusCode::ACCEPTED.into_response(),
        id @ (Value::String(_) | Value::Number(_)) => id.clone(),
        _ => return failure(&Value::Null, -32600, "Invalid id"),
    };

    let mut long = false;
    let mut change = None;
    let (method, params) = match message["method"].as_str().unwrap_or_default() {
        "ping" => return answer(&id, json!({})),
        "initialize" => ("initialize", json!({ "protocolVersion": message["params"]["protocolVersion"] })),
        "tools/list" => ("tools/list", json!({})),
        "tools/call" => {
            let name = message["params"]["name"].as_str().unwrap_or_default();
            let Some(tool) = tools::find(name) else {
                // The name is the agent's: only so much of it is kept.
                let shown: String = name.chars().filter(|c| c.is_ascii_graphic()).take(64).collect();
                log_denied(&state, &user, ip, &slug, "MCP", &shown, StatusCode::NOT_FOUND);
                return failure(&id, -32602, "Unknown tool");
            };
            if !allows(access, tool.rule) {
                log_denied(&state, &user, ip, &slug, "MCP", name, StatusCode::FORBIDDEN);
                return refused(&id, "You do not have permission for this in the station");
            }
            long = tool.long;
            change = (tool.does == Does::Change).then(|| name.to_string());
            ("tools/call", json!({ "name": name, "arguments": message["params"]["arguments"] }))
        }
        _ => return failure(&id, -32601, "Unknown method"),
    };

    let addr = state.0.running.get(&slug).filter(|_| station.enabled);
    let (Some(addr), Some(token)) = (addr, token) else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "The station is not running");
    };
    let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
    let upstream = axum::http::Request::post(format!("http://{addr}/mcp"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Full::new(Bytes::from(body)));
    let Ok(upstream) = upstream else {
        return error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer");
    };
    let limit = if long { LONG_TIMEOUT } else { TIMEOUT };
    let listing = method == "tools/list";
    // In its own task, as in `http`: if the agent goes away the slot stays taken while the
    // station works, and the audit line is written all the same.
    let work = async move {
        let _slot = slot;
        let found = match send(&state, &slug, upstream, limit).await {
            Ok((head, body)) => read_answer(&slug, head.status, &body, &id),
            Err(response) => Err(response),
        };
        let done = found.as_ref().is_ok_and(|m| m.get("error").is_none() && m["result"]["isError"] != true);
        let response = match found {
            Ok(mut message) => {
                if listing {
                    keep_allowed(&mut message, access);
                }
                plain(&message)
            }
            Err(response) => response,
        };
        if let Some(tool) = change {
            log::info!("MCP: {} {:?} {tool} -> {}", user.username, slug, if done { "done" } else { "failed" });
            log_change(&state, &user, ip, &slug, "MCP", &tool, response.status(), done);
        }
        response
    };
    tokio::spawn(work).await.unwrap_or_else(|e| {
        log::error!("Proxy: an MCP request failed: {e}");
        error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
    })
}

/// A tool's failure, which the agent reads as a result.
fn refused(id: &Value, why: &str) -> Response {
    answer(id, json!({ "content": [{ "type": "text", "text": why }], "isError": true }))
}

/// The station's message, if it is an answer to `id`.
#[allow(clippy::result_large_err)]
fn read_answer(slug: &str, status: StatusCode, body: &[u8], id: &Value) -> Result<Value, Response> {
    let message = serde_json::from_slice::<Value>(body).ok().filter(|m| status == StatusCode::OK && m["id"] == *id);
    message.ok_or_else(|| {
        log::warn!("Proxy: station {slug:?} answered {} to MCP", status.as_u16());
        error(StatusCode::BAD_GATEWAY, "The station gave an invalid answer")
    })
}

/// Leaves in a list of tools those the user may use.
fn keep_allowed(message: &mut Value, access: Access) {
    if let Some(list) = message["result"]["tools"].as_array_mut() {
        list.retain(|tool| tool["name"].as_str().and_then(tools::find).is_some_and(|t| allows(access, t.rule)));
    }
}
