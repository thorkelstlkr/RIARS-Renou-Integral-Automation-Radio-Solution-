//! More streams of the same sound (docs/riarscast-5a.md): the tap of the engine is split
//! into one for the station's own stream and one for each output, and each output is a
//! `StreamService` of its own. One that is stuck or refused never holds the others up.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use riars_core::audio::StreamTap;
use riars_core::streaming::icecast::IcecastConfig;
use serde::Serialize;

use crate::{host_allowed, StreamService, StreamStatus};

/// The most outputs at once: each one encodes MP3 on its own.
pub const MAX_OUTPUTS: usize = 16;

struct Output {
    config: IcecastConfig,
    sound: rtrb::Producer<f32>,
    service: StreamService,
}

/// One output, for whoever set them. Never the password.
#[derive(Debug, Serialize)]
pub struct OutputStatus {
    pub host: String,
    pub port: u16,
    pub mount: String,
    pub bitrate: u32,
    pub status: StreamStatus,
}

struct Inner {
    list: Mutex<List>,
    sample_rate: u32,
    channels: u16,
    capacity: usize,
    /// The servers this program may reach whatever their address is, as `--stream-host`.
    own: Vec<String>,
}

#[derive(Default)]
struct List {
    outputs: Vec<Output>,
    title: Option<String>,
    closed: bool,
}

pub struct Outputs {
    inner: Arc<Inner>,
}

impl Drop for Outputs {
    fn drop(&mut self) {
        self.inner.list.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
    }
}

impl Outputs {
    /// Split `tap`: what comes back first is for the station's own stream. The servers
    /// that are not in `ours` (`host` or `host:port`) were chosen by a user: never this
    /// server, nor its network through a name.
    pub fn split(mut tap: StreamTap, ours: &[String]) -> (StreamTap, Outputs) {
        let capacity = tap.consumer.buffer().capacity();
        let (mut main, consumer) = rtrb::RingBuffer::new(capacity);
        let own = StreamTap { consumer, sample_rate: tap.sample_rate, channels: tap.channels };
        let inner = Arc::new(Inner {
            list: Mutex::new(List::default()),
            sample_rate: tap.sample_rate,
            channels: tap.channels,
            capacity,
            own: ours.iter().map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()).collect(),
        });
        let shared = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("riars-outputs".into())
            .spawn(move || loop {
                {
                    let mut list = shared.list.lock().unwrap_or_else(|e| e.into_inner());
                    if list.closed {
                        return;
                    }
                    pass(&mut tap, &mut main, &mut list.outputs);
                }
                std::thread::sleep(Duration::from_millis(10));
            })
            .expect("cannot start the outputs thread");
        (own, Outputs { inner })
    }

    /// Stream to exactly these. One that was there with the same settings goes on without a
    /// cut; with a bad one, nothing changes.
    pub fn set(&self, configs: Vec<IcecastConfig>) -> Result<(), String> {
        if configs.len() > MAX_OUTPUTS {
            return Err(format!("At most {MAX_OUTPUTS} outputs"));
        }
        let mut list = self.inner.list.lock().map_err(|e| e.to_string())?;
        let mut fresh = Vec::new();
        for config in configs.iter().filter(|c| !list.outputs.iter().any(|o| o.config == **c)) {
            let (sound, consumer) = rtrb::RingBuffer::new(self.inner.capacity);
            let tap = StreamTap { consumer, sample_rate: self.inner.sample_rate, channels: self.inner.channels };
            let ours = !self.inner.own.is_empty() && host_allowed(&self.inner.own, &config.host, config.port);
            let service = StreamService::reaching(tap, !ours);
            if let Some(title) = &list.title {
                service.set_title(title);
            }
            // Checks the settings; what was made so far is dropped with the error.
            service.start(config.clone())?;
            fresh.push(Output { config: config.clone(), sound, service });
        }
        list.outputs.retain(|o| configs.contains(&o.config));
        list.outputs.extend(fresh);
        Ok(())
    }

    pub fn set_title(&self, title: &str) {
        let mut list = self.inner.list.lock().unwrap_or_else(|e| e.into_inner());
        for output in &list.outputs {
            output.service.set_title(title);
        }
        list.title = Some(title.to_string());
    }

    pub fn status(&self) -> Vec<OutputStatus> {
        let list = self.inner.list.lock().unwrap_or_else(|e| e.into_inner());
        let of = |o: &Output| OutputStatus {
            host: o.config.host.clone(),
            port: o.config.port,
            mount: o.config.mount.clone(),
            bitrate: o.config.bitrate,
            status: o.service.status(),
        };
        list.outputs.iter().map(of).collect()
    }
}

/// Hand what the engine made to the own stream and to every output. Whole pieces only, so
/// the channels never swap; one with no room misses it, as with the engine's own tap.
fn pass(tap: &mut StreamTap, main: &mut rtrb::Producer<f32>, outputs: &mut [Output]) {
    let channels = tap.channels.max(1) as usize;
    let samples = tap.consumer.slots() / channels * channels;
    let Ok(chunk) = tap.consumer.read_chunk(samples) else { return };
    let (first, second) = chunk.as_slices();
    for to in std::iter::once(main).chain(outputs.iter_mut().map(|o| &mut o.sound)) {
        if let Ok(room) = to.write_chunk_uninit(samples) {
            room.fill_from_iter(first.iter().chain(second).copied());
        }
    }
    chunk.commit_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    fn config(port: u16, mount: &str, bitrate: u32) -> IcecastConfig {
        IcecastConfig { host: "127.0.0.1".into(), port, mount: mount.into(), password: "secret".into(), bitrate, ..IcecastConfig::default() }
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn every_output_and_the_own_stream_get_all_the_sound() {
        let (mut engine, consumer) = rtrb::RingBuffer::new(1000);
        let mut tap = StreamTap { consumer, sample_rate: 48_000, channels: 2 };
        let (mut main, mut own) = rtrb::RingBuffer::new(1000);
        let (sound, mut other) = rtrb::RingBuffer::new(4);
        let (_, idle) = rtrb::RingBuffer::new(4);
        let service = StreamService::new(StreamTap { consumer: idle, sample_rate: 48_000, channels: 2 });
        let mut outputs = [Output { config: IcecastConfig::default(), sound, service }];
        for sample in 0..5 {
            engine.push(sample as f32).unwrap();
        }
        // The fifth waits for its pair.
        pass(&mut tap, &mut main, &mut outputs);
        assert_eq!((own.slots(), other.slots()), (4, 4));
        engine.push(5.0).unwrap();
        // The full one misses it and the own stream does not.
        pass(&mut tap, &mut main, &mut outputs);
        let read = |c: &mut rtrb::Consumer<f32>| std::iter::from_fn(|| c.pop().ok()).collect::<Vec<_>>();
        assert_eq!(read(&mut own), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(read(&mut other), [0.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn outputs_come_and_go_without_touching_the_others() {
        let icecast = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = icecast.local_addr().unwrap().port();
        // Each connection's request line, and its end.
        let (heard, events) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for socket in icecast.incoming() {
                let (mut socket, heard) = (socket.unwrap(), heard.clone());
                std::thread::spawn(move || {
                    let mut buffer = [0u8; 4096];
                    let n = socket.read(&mut buffer).unwrap_or(0);
                    let line = String::from_utf8_lossy(&buffer[..n]).lines().next().unwrap_or("").to_string();
                    let _ = socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                    let _ = heard.send(line.clone());
                    while matches!(socket.read(&mut buffer), Ok(n) if n > 0) {}
                    let _ = heard.send(format!("end {line}"));
                });
            }
        });
        let next = || events.recv_timeout(Duration::from_secs(10)).unwrap();
        let (_engine, consumer) = rtrb::RingBuffer::new(48_000);
        let (_own, outputs) = Outputs::split(StreamTap { consumer, sample_rate: 48_000, channels: 2 }, &[format!("127.0.0.1:{port}")]);
        outputs.set(vec![config(port, "/a", 64)]).unwrap();
        assert_eq!(next(), "PUT /a HTTP/1.1");
        // A bad one changes nothing.
        assert!(outputs.set(vec![config(port, "/b", 63)]).is_err());
        assert!(outputs.set(vec![config(port, "/b", 64); MAX_OUTPUTS + 1]).is_err());
        assert_eq!(outputs.status().len(), 1);
        outputs.set(vec![config(port, "/a", 64), config(port, "/b", 192)]).unwrap();
        assert_eq!(next(), "PUT /b HTTP/1.1", "/a goes on");
        until("both connected", || outputs.status().iter().all(|o| o.status.state == crate::StreamState::Connected));
        assert!(!serde_json::to_string(&outputs.status()).unwrap().contains("secret"));
        outputs.set(vec![config(port, "/b", 192)]).unwrap();
        assert_eq!(next(), "end PUT /a HTTP/1.1");
        drop(outputs);
        assert_eq!(next(), "end PUT /b HTTP/1.1");
    }

    #[test]
    fn a_server_that_is_not_ours_is_never_this_one() {
        let icecast = TcpListener::bind("127.0.0.1:0").unwrap();
        icecast.set_nonblocking(true).unwrap();
        let port = icecast.local_addr().unwrap().port();
        let (_engine, consumer) = rtrb::RingBuffer::new(48_000);
        let (_own, outputs) = Outputs::split(StreamTap { consumer, sample_rate: 48_000, channels: 2 }, &["icecast:8000".into()]);
        let named = IcecastConfig { host: "localhost".into(), ..config(port, "/b", 64) };
        outputs.set(vec![config(port, "/a", 64), named]).unwrap();
        until("both refused", || outputs.status().iter().all(|o| o.status.last_error.as_ref().is_some_and(|e| e.contains("may not use"))));
        assert!(icecast.accept().is_err(), "nothing connected");
    }
}
