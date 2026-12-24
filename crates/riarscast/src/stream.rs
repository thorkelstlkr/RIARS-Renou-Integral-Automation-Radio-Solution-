//! Starting each station's stream (docs/riarscast.md §3): RIARSCast, not the user,
//! decides where a station streams. Once its riars-server answers, RIARSCast calls
//! `POST /api/v1/stream/start` with the shared Icecast, the mount `/<slug>.mp3`, the
//! user `<slug>` and the station's source password.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::station::{validate_slug, Station};
use crate::store::relays::{split, Relay};
use crate::store::streams::{mount, read_mount};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const SCAN_TIMEOUT: Duration = Duration::from_secs(300);
/// The most read of an answer in JSON.
const MAX_STATUS: u64 = 512 * 1024;
/// The most kept of Icecast's list of a stream's listeners; a longer one is dropped whole.
const MAX_LISTCLIENTS: usize = 32 * 1024 * 1024;
/// The most kept of one text of that list: a listener chooses their user agent.
const MAX_LIST_TEXT: usize = 512;

/// Split `host:port` (as given to `--stream-host`).
pub fn split_host(stream_host: &str) -> Result<(String, u16), String> {
    let (host, port) = stream_host
        .rsplit_once(':')
        .ok_or_else(|| format!("--stream-host must be host:port, not \"{stream_host}\""))?;
    let port: u16 = port.parse().map_err(|_| format!("Bad port in --stream-host \"{stream_host}\""))?;
    if host.is_empty() || port == 0 {
        return Err(format!("--stream-host must be host:port, not \"{stream_host}\""));
    }
    Ok((host.to_string(), port))
}

/// The JSON body of `stream/start` (riars-core `IcecastConfig`), at `bitrate`.
pub fn start_body(station: &Station, stream_host: &str, password: &str, bitrate: u32) -> Result<String, String> {
    Ok(icecast_config(station, stream_host, password, station.mount(), bitrate)?.to_string())
}

/// The JSON body of `stream/outputs`: the station's other streams, to the shared Icecast
/// and to the servers of others.
pub fn outputs_body(station: &Station, stream_host: &str, password: &str, more: &[u32], relays: &[Relay]) -> Result<String, String> {
    let mut configs = Vec::new();
    for &kbps in more {
        configs.push(icecast_config(station, stream_host, password, mount(&station.slug, Some(kbps)), kbps)?);
    }
    for relay in relays.iter().filter(|r| r.enabled) {
        let mut config = icecast_config(station, &relay.host, &relay.password, relay.mount.clone(), relay.bitrate)?;
        let (host, _) = split(&relay.host).ok_or("a relay without a port")?;
        config["host"] = host.into();
        config["username"] = relay.username.as_str().into();
        config["tls"] = relay.tls.into();
        configs.push(config);
    }
    Ok(serde_json::Value::Array(configs).to_string())
}

fn icecast_config(station: &Station, stream_host: &str, password: &str, mount: String, bitrate: u32) -> Result<serde_json::Value, String> {
    let (host, port) = split_host(stream_host)?;
    Ok(serde_json::json!({
        "host": host,
        "port": port,
        "mount": mount,
        "username": station.slug,
        "password": password,
        "bitrate": bitrate,
        "format": "Mp3",
        "station_name": station.name,
        "station_description": "",
        "station_genre": "",
        "station_url": "",
        "encoder_quality": "Fast",
    }))
}

/// Call `stream/start` on the station's riars-server at 127.0.0.1:`port`. Errors carry
/// only the status line, never the response body (it echoes the password).
pub fn post_start(port: u16, token: &str, body: &str) -> Result<(), String> {
    request(port, token, "POST", "/api/v1/stream/start", body, IO_TIMEOUT)
}

/// `PUT /api/v1/stream/outputs`: the station's other streams, all of them.
pub fn put_outputs(port: u16, token: &str, body: &str) -> Result<(), String> {
    request(port, token, "PUT", "/api/v1/stream/outputs", body, IO_TIMEOUT)
}

/// `PUT /api/v1/dj`: where the station hears its DJ (`dj::Hub::station_config`).
pub fn put_dj(port: u16, token: &str, config: &serde_json::Value) -> Result<(), String> {
    request(port, token, "PUT", "/api/v1/dj", &config.to_string(), IO_TIMEOUT)
}

/// `GET /api/v1/status` with the token: the station is up and is the one that holds
/// this token.
pub fn probe(port: u16, token: &str) -> Result<(), String> {
    request(port, token, "GET", "/api/v1/status", "", IO_TIMEOUT)
}

/// The answer of `GET /api/v1/status`, for the listeners' page: what is on air.
pub fn status(port: u16, token: &str) -> Result<serde_json::Value, String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut socket = send(port, token, "GET", "/api/v1/status", "", Duration::from_secs(2))?;
    read_json(&mut socket, deadline)
}

/// Icecast's own list of its streams, for the panel's front page. It asks for no password
/// and is not among the paths the proxy lets in from outside.
pub fn icecast_status(host: &str) -> Result<serde_json::Value, String> {
    let addr = host.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let mut socket = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| e.to_string())?;
    socket.set_read_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    let request = format!("GET /status-json.xsl HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let deadline = Instant::now() + IO_TIMEOUT;
    socket.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    read_json(&mut socket, deadline)
}

/// Icecast's list of the listeners of `mount`, one of a station's (docs/riarscast-stats-1.md), as XML.
/// It needs Icecast's admin password, which goes in no error.
pub fn icecast_listclients(host: &str, admin_password: &str, mount: &str) -> Result<String, String> {
    if !read_mount(mount).is_some_and(|(slug, _)| validate_slug(slug).is_ok()) {
        return Err("not a station's stream".to_string());
    }
    let addr = host.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let mut socket = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| e.to_string())?;
    socket.set_read_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    let credentials = data_encoding::BASE64.encode(format!("admin:{admin_password}").as_bytes());
    let request = format!(
        "GET /admin/listclients?mount={mount} HTTP/1.0\r\nHost: {host}\r\nAuthorization: Basic {credentials}\r\nConnection: close\r\n\r\n"
    );
    socket.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + IO_TIMEOUT;
    let mut answer = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let mut texts = ShortTexts::default();
    loop {
        let n = read_by(&mut socket, &mut chunk, deadline)?;
        if n == 0 {
            break;
        }
        texts.push(&chunk[..n], &mut answer);
        if answer.len() > MAX_LISTCLIENTS {
            return Err("the list of listeners is too long".to_string());
        }
    }
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer")?;
    if answer.get(..7) != Some(b"HTTP/1.") || answer.get(8..13) != Some(b" 200 ") {
        return Err("it refused".to_string());
    }
    Ok(String::from_utf8_lossy(&answer[split + 4..]).into_owned())
}

/// Copies XML shortening each text to `MAX_LIST_TEXT` bytes, never in the middle of an
/// entity. The headers before the first tag are copied whole up to that same length per line.
#[derive(Default)]
struct ShortTexts {
    /// Bytes copied since the last `<`, `>` or end of line.
    run: usize,
    /// The entity being read: copied whole or not at all.
    entity: Vec<u8>,
}

impl ShortTexts {
    fn push(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        for &b in bytes {
            if matches!(b, b'<' | b'>' | b'\n') {
                self.run = 0;
                self.entity.clear();
                out.push(b);
            } else if b == b'&' || !self.entity.is_empty() {
                if b == b'&' {
                    self.entity.clear();
                }
                self.entity.push(b);
                if b == b';' || self.entity.len() > 12 {
                    if self.run + self.entity.len() <= MAX_LIST_TEXT {
                        self.run += self.entity.len();
                        out.append(&mut self.entity);
                    } else {
                        self.run = MAX_LIST_TEXT;
                        self.entity.clear();
                    }
                }
            } else if self.run < MAX_LIST_TEXT {
                self.run += 1;
                out.push(b);
            }
        }
    }
}

/// One read that ends by `deadline`. Each read alone with its own time would let an answer
/// sent byte by byte last for ever.
fn read_by(socket: &mut TcpStream, buffer: &mut [u8], deadline: Instant) -> Result<usize, String> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err("the answer came too slowly".to_string());
    }
    socket.set_read_timeout(Some(left)).map_err(|e| e.to_string())?;
    socket.read(buffer).map_err(|e| e.to_string())
}

/// The JSON of a 200 answer sent whole on a connection that then closes.
fn read_json(socket: &mut TcpStream, deadline: Instant) -> Result<serde_json::Value, String> {
    let mut answer = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let n = read_by(socket, &mut chunk, deadline)?;
        if n == 0 {
            break;
        }
        answer.extend_from_slice(&chunk[..n]);
        if answer.len() as u64 > MAX_STATUS {
            return Err("the answer is too long".to_string());
        }
    }
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer")?;
    if answer.get(..7) != Some(b"HTTP/1.") || answer.get(8..13) != Some(b" 200 ") {
        return Err("it refused".to_string());
    }
    serde_json::from_slice(&answer[split + 4..]).map_err(|e| e.to_string())
}

/// `POST /api/v1/library/scan` on `media` after an upload (docs/riarscast-1g.md): makes
/// it a library folder if it is not one yet, and adds what is new. May take minutes.
pub fn scan_media(port: u16, token: &str, media: &std::path::Path) -> Result<(), String> {
    let body = serde_json::json!({ "path": media.to_string_lossy() }).to_string();
    request(port, token, "POST", "/api/v1/library/scan", &body, SCAN_TIMEOUT)
}

/// One request to the station on 127.0.0.1, with the JSON it answers.
pub fn ask(port: u16, token: &str, method: &str, path: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    ask_within(port, token, method, path, body, SCAN_TIMEOUT)
}

/// `ask`, waiting at most `timeout`.
pub fn ask_within(port: u16, token: &str, method: &str, path: &str, body: &serde_json::Value, timeout: Duration) -> Result<serde_json::Value, String> {
    let deadline = Instant::now() + timeout;
    let mut socket = send(port, token, method, path, &body.to_string(), timeout)?;
    read_json(&mut socket, deadline)
}

fn send(port: u16, token: &str, method: &str, path: &str, body: &str, timeout: Duration) -> Result<TcpStream, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut socket = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| e.to_string())?;
    socket.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    Ok(socket)
}

/// One request to the station on 127.0.0.1; `Ok` on a 2xx answer.
fn request(port: u16, token: &str, method: &str, path: &str, body: &str, timeout: Duration) -> Result<(), String> {
    let mut socket = send(port, token, method, path, body, timeout)?;
    let status = read_status_line(&mut socket, Instant::now() + timeout)?;
    let code = status.split(' ').nth(1).unwrap_or("");
    if code.len() == 3 && code.starts_with('2') {
        Ok(())
    } else {
        Err(format!("riars-server answered \"{status}\""))
    }
}

/// The first line of the response, at most 256 bytes.
fn read_status_line(socket: &mut TcpStream, deadline: Instant) -> Result<String, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < 256 {
        match read_by(socket, &mut byte, deadline)? {
            0 => break,
            _ if byte[0] == b'\n' => break,
            _ => line.push(byte[0]),
        }
    }
    let line = String::from_utf8_lossy(&line).trim().to_string();
    if line.is_empty() {
        return Err("riars-server closed the connection".to_string());
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn station() -> Station {
        Station {
            id: 1,
            slug: "radio-a".into(),
            name: "Ràdio \"A\"".into(),
            lang: "ca".into(),
            port: 31100,
            enabled: true,
            created_at: 0,
            start_request: 0,
        }
    }

    #[test]
    fn hosts_are_split_and_checked() {
        assert_eq!(split_host("icecast:8000").unwrap(), ("icecast".to_string(), 8000));
        assert_eq!(split_host("127.0.0.1:8000").unwrap(), ("127.0.0.1".to_string(), 8000));
        for bad in ["icecast", ":8000", "icecast:0", "icecast:x", "icecast:70000"] {
            assert!(split_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_body_is_what_riars_server_expects() {
        let body = start_body(&station(), "icecast:8000", "p", 192).unwrap();
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["host"], "icecast");
        assert_eq!(value["port"], 8000);
        assert_eq!(value["mount"], "/radio-a.mp3");
        assert_eq!(value["username"], "radio-a");
        assert_eq!(value["password"], "p");
        assert_eq!(value["station_name"], "Ràdio \"A\"");
        assert_eq!(value["format"], "Mp3");
    }

    fn serve_once(answer: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = socket.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..n]);
                if request.ends_with(b"}") {
                    break;
                }
            }
            socket.write_all(answer.as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });
        (port, handle)
    }

    #[test]
    fn a_2xx_answer_is_success_and_the_request_carries_the_token() {
        let (port, server) = serve_once("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        post_start(port, "tok", "{\"a\":1}").unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /api/v1/stream/start HTTP/1.1\r\n"));
        assert!(request.contains("Authorization: Bearer tok\r\n"));
        assert!(request.contains("Content-Length: 7\r\n"));
        assert!(request.ends_with("{\"a\":1}"));
    }

    #[test]
    fn long_texts_of_the_list_are_cut_between_entities() {
        let list = |ua: &str| format!("<a><useragent>{ua}</useragent><ip>10.0.0.1</ip></a>");
        for ua in ["&amp;".repeat(5000), "x".repeat(9000), format!("{}&quot;", "y".repeat(MAX_LIST_TEXT - 2))] {
            // However the reads fall.
            for size in [1, 7, 4096] {
                let (mut texts, mut out) = (ShortTexts::default(), Vec::new());
                for part in list(&ua).as_bytes().chunks(size) {
                    texts.push(part, &mut out);
                }
                let out = String::from_utf8(out).unwrap();
                let kept = out.strip_prefix("<a><useragent>").unwrap().strip_suffix("</useragent><ip>10.0.0.1</ip></a>").unwrap();
                assert!(kept.len() <= MAX_LIST_TEXT && ua.starts_with(kept), "{kept}");
                assert_eq!(kept.matches('&').count(), kept.matches(';').count());
            }
        }
        let (mut texts, mut out) = (ShortTexts::default(), Vec::new());
        texts.push(list("VLC &amp; more").as_bytes(), &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), list("VLC &amp; more"));
    }

    #[test]
    fn an_answer_sent_byte_by_byte_ends_at_the_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let slow = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            while socket.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let mut socket = TcpStream::connect(addr).unwrap();
        let begun = Instant::now();
        assert!(read_json(&mut socket, begun + Duration::from_millis(300)).is_err());
        assert!(begun.elapsed() < Duration::from_secs(3));
        drop(socket);
        slow.join().unwrap();
    }

    #[test]
    fn an_error_answer_keeps_only_the_status_line() {
        let (port, server) = serve_once("HTTP/1.1 400 Bad Request\r\n\r\n{\"password\":\"secret\"}");
        let err = post_start(port, "tok", "{}").unwrap_err();
        server.join().unwrap();
        assert!(err.contains("400"));
        assert!(!err.contains("secret"));
    }

    #[test]
    fn the_listeners_are_asked_with_the_admin_password() {
        let (port, server) = serve_once("HTTP/1.0 200 OK\r\nContent-Type: text/xml\r\n\r\n<icestats/>");
        let xml = icecast_listclients(&format!("127.0.0.1:{port}"), "s3cret", "/uno-2.mp3").unwrap();
        assert_eq!(xml, "<icestats/>");
        let request = server.join().unwrap();
        assert!(request.starts_with("GET /admin/listclients?mount=/uno-2.mp3 HTTP/1.0\r\n"));
        let basic = data_encoding::BASE64.encode(b"admin:s3cret");
        assert!(request.contains(&format!("\r\nAuthorization: Basic {basic}\r\n")));
    }

    #[test]
    fn a_refused_list_hides_the_password_and_odd_names_are_not_asked() {
        let (port, server) = serve_once("HTTP/1.0 401 Authentication Required\r\n\r\nno");
        let e = icecast_listclients(&format!("127.0.0.1:{port}"), "s3cret", "/uno.64.mp3").unwrap_err();
        assert!(!e.contains("s3cret"));
        server.join().unwrap();
        for slug in ["", "Uno", "uno&x", "uno/../a", "uno mp3"] {
            assert!(icecast_listclients("127.0.0.1:9", "s3cret", slug).is_err(), "{slug}");
        }
    }

    #[test]
    fn nobody_listening_is_an_error() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(post_start(port, "tok", "{}").is_err());
    }
}
