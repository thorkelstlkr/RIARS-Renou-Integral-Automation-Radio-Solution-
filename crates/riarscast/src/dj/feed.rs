//! Where each station's riars-server hears its DJ (docs/riarscast-2c2.md): it asks for
//! `/<slug>-dj` as for an Icecast mount, with the password `Hub::station_config` gave it.
//! On the loopback interface only.

use std::time::Duration;

use riars_source::head::basic_auth;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::ingress::{read_head, stopped, Connections};
use super::relay::Kind;
use super::{slug_of, Hub};
use crate::auth::same;

/// Bytes of MP3 between two titles.
const METAINT: usize = 16_000;
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// One per station is enough; this is for many stations.
const MAX_CONNECTIONS: usize = 512;

/// Serve the stations until `stop` turns true.
pub async fn serve(listener: TcpListener, hub: Hub, mut stop: watch::Receiver<bool>) {
    let mut connections = Connections::new(MAX_CONNECTIONS);
    while let Some((socket, _)) = connections.accept(&listener, &mut stop).await {
        let (hub, stop) = (hub.clone(), stop.clone());
        connections.spawn(async move { station(socket, &hub, stop).await });
    }
    connections.finish().await;
}

async fn station(mut socket: TcpStream, hub: &Hub, mut stop: watch::Receiver<bool>) {
    let Ok((head, _)) = read_head(&mut socket, Vec::new()).await else { return };
    let slug = match slug_of(&head.path).filter(|_| head.method == "GET") {
        Some(slug) => slug.to_string(),
        None => return answer(&mut socket, "404 Not Found").await,
    };
    let allowed = basic_auth(&head).is_some_and(|(user, pass)| {
        // Both are always compared.
        let (user, pass) = (same(&user, &slug), same(&pass, &hub.feed_password(&slug)));
        user && pass
    });
    if !allowed {
        return answer(&mut socket, "401 Unauthorized").await;
    }
    let live = hub.relay(&slug).and_then(|relay| relay.reader().map(|reader| (relay, reader)));
    let Some((relay, mut reader)) = live else { return answer(&mut socket, "404 Not Found").await };
    let wants_titles = head.one("icy-metadata").ok().flatten() == Some("1");
    let mut titles = (relay.kind == Kind::Mp3 && wants_titles).then(Titles::default);
    let metaint = if titles.is_some() { format!("icy-metaint: {METAINT}\r\n") } else { String::new() };
    let start = format!("HTTP/1.0 200 OK\r\nContent-Type: {}\r\n{metaint}Connection: close\r\n\r\n", relay.kind.content_type());
    if !send(&mut socket, start.as_bytes()).await {
        return;
    }
    let mut out = Vec::new();
    loop {
        let chunk = tokio::select! {
            chunk = reader.next() => chunk,
            _ = stopped(&mut stop) => None,
        };
        let Some(chunk) = chunk else { break };
        let sent = match &mut titles {
            None => send(&mut socket, &chunk).await,
            Some(titles) => {
                out.clear();
                titles.weave(&chunk, &relay.title(), &mut out);
                send(&mut socket, &out).await
            }
        };
        if !sent {
            return;
        }
    }
    let _ = socket.shutdown().await;
}

async fn send(socket: &mut TcpStream, data: &[u8]) -> bool {
    matches!(tokio::time::timeout(WRITE_TIMEOUT, socket.write_all(data)).await, Ok(Ok(())))
}

async fn answer(socket: &mut TcpStream, status: &str) {
    send(socket, format!("HTTP/1.0 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
    let _ = socket.shutdown().await;
}

/// Puts the title in the MP3 every `METAINT` bytes, as Icecast does; an empty block when
/// it has not changed.
#[derive(Default)]
struct Titles {
    since: usize,
    sent: Option<String>,
}

impl Titles {
    fn weave(&mut self, mut audio: &[u8], title: &str, out: &mut Vec<u8>) {
        while !audio.is_empty() {
            let take = audio.len().min(METAINT - self.since);
            out.extend_from_slice(&audio[..take]);
            audio = &audio[take..];
            self.since += take;
            if self.since == METAINT {
                self.since = 0;
                if self.sent.as_deref() == Some(title) {
                    out.push(0);
                } else {
                    // `ingress` keeps titles short: at most 800 bytes of the 4080 a block holds.
                    let text = format!("StreamTitle='{title}';");
                    let blocks = text.len().div_ceil(16).min(255);
                    out.push(blocks as u8);
                    let start = out.len();
                    out.extend(text.bytes().take(blocks * 16));
                    out.resize(start + blocks * 16, 0);
                    self.sent = Some(title.to_string());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_go_between_the_audio() {
        let mut titles = Titles::default();
        let mut out = Vec::new();
        for (n, piece) in vec![5u8; METAINT * 3].chunks(1000).enumerate() {
            titles.weave(piece, if n < 32 { "A" } else { "B" }, &mut out);
        }
        // "StreamTitle='A';" is 16 bytes: one block.
        assert_eq!(&out[METAINT..METAINT + 17], b"\x01StreamTitle='A';");
        assert_eq!(out[METAINT * 2 + 17], 0, "the same title is not sent again");
        assert_eq!(&out[METAINT * 3 + 18..], b"\x01StreamTitle='B';");
    }
}
