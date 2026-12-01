//! `riars-desktop --mcp`: a stdio bridge for agents that only launch a program (Claude
//! Desktop and the like). Each JSON-RPC line read on stdin is posted to the MCP server
//! of the running app, and the answer is written to stdout. Nothing else starts: no
//! window, no audio, no database.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::mcp::{McpSettings, SETTINGS_FILE};

/// Where the app keeps its data: `RIARS_DATA_DIR`, or Tauri's app data folder for
/// the identifier `com.riars.app`.
fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("RIARS_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }
    const IDENTIFIER: &str = "com.riars.app";
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.map(|b| b.join(IDENTIFIER))
}

const NOT_RUNNING: &str =
    "RIARS is not open, or its MCP server is off. Open RIARS and turn it on in Automation ▸ AI agents (MCP).";

/// Relay stdin to the app until stdin closes.
pub fn run() {
    let settings_path = data_dir().map(|d| d.join(SETTINGS_FILE));
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut line = Vec::new();
    let mut input = stdin.lock();
    loop {
        line.clear();
        match input
            .by_ref()
            .take(riars_mcp::MAX_LINE)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.last() != Some(&b'\n') && line.len() as u64 == riars_mcp::MAX_LINE {
            // Skip the rest of the oversized line, then answer once.
            let mut rest = Vec::new();
            loop {
                rest.clear();
                match input
                    .by_ref()
                    .take(riars_mcp::MAX_LINE)
                    .read_until(b'\n', &mut rest)
                {
                    Ok(0) | Err(_) => break,
                    Ok(_) if rest.last() == Some(&b'\n') => break,
                    Ok(_) => {}
                }
            }
            if writeln!(stdout, "{}", riars_mcp::too_large())
                .and_then(|()| stdout.flush())
                .is_err()
            {
                break;
            }
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        // Read every time: the operator may change the token or the port meanwhile.
        let settings = settings_path
            .as_deref()
            .map(McpSettings::load)
            .unwrap_or_default();
        let answer = match post(&settings, &line) {
            Ok(Some(body)) => Some(body),
            Ok(None) => None,
            Err(reason) => error_for(&line, &reason),
        };
        if let Some(answer) = answer {
            let answer = answer.trim();
            if stdout
                .write_all(answer.as_bytes())
                .and_then(|()| stdout.write_all(b"\n"))
                .and_then(|()| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    }
}

/// A JSON-RPC error for a request that could not be relayed; notifications get none.
fn error_for(message: &[u8], reason: &str) -> Option<String> {
    let error = |id: serde_json::Value| serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": reason } });
    match serde_json::from_slice::<serde_json::Value>(message) {
        // Not JSON: the client still gets an answer, with no id.
        Err(_) => Some(error(serde_json::Value::Null).to_string()),
        Ok(serde_json::Value::Array(items)) => {
            let answers: Vec<_> = items
                .iter()
                .filter_map(|m| m.get("id").filter(|id| !id.is_null()).cloned())
                .map(error)
                .collect();
            (!answers.is_empty()).then(|| serde_json::Value::Array(answers).to_string())
        }
        Ok(value) => value
            .get("id")
            .filter(|id| !id.is_null())
            .map(|id| error(id.clone()).to_string()),
    }
}

/// POST one message to the app. `Ok(None)` when it had nothing to answer (202).
fn post(settings: &McpSettings, body: &[u8]) -> Result<Option<String>, String> {
    if !settings.enabled || settings.token.is_empty() {
        return Err(NOT_RUNNING.into());
    }
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], settings.port));
    let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(3))
        .map_err(|_| NOT_RUNNING.to_string())?;
    // Tools may take a while (library scans, analysis start).
    socket.set_read_timeout(Some(Duration::from_secs(300))).ok();
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        riars_mcp::http::PATH,
        settings.port,
        settings.token,
        body.len()
    );
    socket
        .write_all(head.as_bytes())
        .and_then(|()| socket.write_all(body))
        .map_err(|e| e.to_string())?;
    let mut response = Vec::new();
    socket
        .take(riars_mcp::MAX_LINE * 2)
        .read_to_end(&mut response)
        .map_err(|e| e.to_string())?;
    parse_response(&response)
}

/// Status and body of an HTTP/1.1 answer (axum sends a Content-Length, or chunks).
fn parse_response(response: &[u8]) -> Result<Option<String>, String> {
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("Bad answer from RIARS")?;
    let head = String::from_utf8_lossy(&response[..split]);
    let raw_body = &response[split + 4..];
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("Bad answer from RIARS")?;
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked {
        dechunk(raw_body)
    } else {
        raw_body.to_vec()
    };
    let body = String::from_utf8_lossy(&body).into_owned();
    match status {
        200 => Ok(Some(body)),
        202 => Ok(None),
        // The server's own JSON-RPC error (a parse error): pass it on as it is.
        400 if body.trim_start().starts_with('{') && body.contains("\"jsonrpc\"") => Ok(Some(body)),
        401 => Err("RIARS refused the token: copy the bridge settings again from Automation ▸ AI agents (MCP).".into()),
        _ => Err(format!("RIARS answered {status}: {}", body.trim())),
    }
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = data.windows(2).position(|w| w == b"\r\n") {
        let size =
            usize::from_str_radix(String::from_utf8_lossy(&data[..eol]).trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = eol + 2;
        let end = (start + size).min(data.len());
        out.extend_from_slice(&data[start..end]);
        data = &data[(end + 2).min(data.len())..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let ok =
            b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}";
        assert_eq!(parse_response(ok).unwrap().as_deref(), Some("{}"));
        let accepted = b"HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n";
        assert_eq!(parse_response(accepted).unwrap(), None);
        let chunked = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\n{\"a\r\n4\r\n\":1}\r\n0\r\n\r\n";
        assert_eq!(
            parse_response(chunked).unwrap().as_deref(),
            Some("{\"a\":1}")
        );
        assert!(parse_response(b"HTTP/1.1 401 Unauthorized\r\n\r\nno").is_err());
    }

    #[test]
    fn requests_get_an_error_notifications_do_not() {
        let answer =
            error_for(br#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#, "off").unwrap();
        assert!(answer.contains("\"id\":7") && answer.contains("off"));
        assert!(error_for(
            br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "off"
        )
        .is_none());
        assert!(error_for(b"not json", "off")
            .unwrap()
            .contains("\"id\":null"));
        let batch = error_for(
            br#"[{"jsonrpc":"2.0","id":1,"method":"a"},{"jsonrpc":"2.0","method":"b"}]"#,
            "off",
        )
        .unwrap();
        assert!(batch.starts_with('[') && batch.contains("\"id\":1"));
    }

    #[test]
    fn off_means_not_running() {
        assert_eq!(
            post(&McpSettings::default(), b"{}").unwrap_err(),
            NOT_RUNNING
        );
    }
}
