//! The direct entrance over real sockets, with the app's own client (`Socket`).

use riars_core::audio::dj::DjRules;
use riars_core::AudioEngine;
use riars_core::streaming::icecast::IcecastConfig;

use crate::StreamState;

use super::*;
use crate::receive::tests::mp3;
use crate::receive::{DjInputService, DjSource};
use crate::socket::Socket;

const LOCAL: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

struct World {
    engine: AudioEngine,
    service: DjInputService,
    code: Code,
}

/// Free in TCP and in UDP: the entrance takes both.
fn free_port() -> u16 {
    loop {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        if UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

fn config(port: u16) -> DjInputConfig {
    DjInputConfig {
        enabled: true,
        source: DjSource::Direct,
        direct_port: port,
        rules: DjRules { name: "Ana".into(), return_secs: 1, silence_secs: 30 },
        ..Default::default()
    }
}

fn eventually(what: &str, mut is: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

impl World {
    fn new() -> Self {
        let engine = AudioEngine::new_headless().unwrap();
        let service = DjInputService::new(engine.dj_link(), None, None, &[], Some(LOCAL));
        let port = free_port();
        // The code first: it makes a running entrance close its port for a moment.
        let code = Code::parse(&service.new_code(&format!("127.0.0.1:{port}")).unwrap()).unwrap();
        service.set_config(config(port)).unwrap();
        let world = Self { engine, service, code };
        world.wait_for(ReceiveState::Waiting);
        world
    }

    fn state(&self) -> ReceiveStatus {
        self.service.info(self.engine.dj_status()).receiver
    }

    fn wait_for(&self, state: ReceiveState) {
        eventually(&format!("{state:?}"), || self.state().state == state);
    }

    fn open(&self) -> Socket {
        let socket = Socket::open("127.0.0.1", self.code.port, false, Some(&self.code.fingerprint)).unwrap();
        socket.set_timeouts(Duration::from_secs(12), Duration::from_secs(5)).unwrap();
        socket
    }

    /// Send a request and read the head of the answer, or whatever there is at the end.
    fn ask(&self, request: &str) -> (Socket, String) {
        let mut socket = self.open();
        socket.write_all(request.as_bytes()).unwrap();
        let (mut answer, mut byte) = (Vec::new(), [0]);
        while !answer.ends_with(b"\r\n\r\n") && matches!(socket.read(&mut byte), Ok(1)) {
            answer.push(byte[0]);
        }
        (socket, String::from_utf8(answer).unwrap())
    }

    fn put(&self, password: &str, more: &str) -> (Socket, String) {
        self.ask(&format!("PUT /dj HTTP/1.1\r\n{}Content-Type: audio/mpeg\r\n{more}\r\n", auth(password)))
    }

    /// A DJ on air.
    fn dj(&self) -> Socket {
        let (mut socket, answer) = self.put(&self.code.password, "Expect: 100-continue\r\n");
        assert_eq!(answer, "HTTP/1.1 100 Continue\r\n\r\n");
        socket.write_all(&mp3(2)).unwrap();
        self.wait_for(ReceiveState::Receiving);
        socket
    }
}

fn auth(password: &str) -> String {
    format!("Authorization: Basic {}\r\n", BASE64.encode(format!("dj:{password}").as_bytes()))
}

/// Whether the other end closed it.
fn ends(socket: &mut Socket) -> bool {
    !matches!(socket.read(&mut [0]), Ok(n) if n > 0)
}

#[test]
fn a_dj_goes_on_air_with_titles_and_leaves() {
    let mut w = World::new();
    let mut socket = w.dj();
    let title = format!("GET /admin/metadata?mount=%2Fdj&mode=updinfo&song=Ana%20-%20Uno HTTP/1.0\r\n{}\r\n", auth(&w.code.password));
    assert!(w.ask(&title).1.starts_with("HTTP/1.0 200"));
    eventually("on air", || {
        w.engine.poll();
        w.engine.dj_status().live
    });
    assert_eq!(w.engine.now_playing_title().as_deref(), Some("Ana - Uno"));
    socket.write_all(&mp3(1)).unwrap();
    socket.close();
    w.wait_for(ReceiveState::Waiting);
    assert_eq!(w.state().last_error, None, "leaving is not an error");
    eventually("the station is back", || {
        w.engine.poll();
        !w.engine.dj_status().live
    });
    assert!(w.ask(&title).1.starts_with("HTTP/1.0 403"), "no titles without a DJ");
}

#[test]
fn wrong_passwords_are_limited_and_never_lock_the_dj_out() {
    let w = World::new();
    let other = "x".repeat(w.code.password.len());
    for _ in 0..10 {
        assert!(w.put(&other, "").1.starts_with("HTTP/1.0 401"));
    }
    assert!(w.put(&other, "").1.starts_with("HTTP/1.0 429"));
    assert!(w.ask("PUT /dj HTTP/1.1\r\n\r\n").1.starts_with("HTTP/1.0 429"), "no password counts too");
    w.dj();
}

#[test]
fn only_the_apps_requests_are_understood() {
    let w = World::new();
    let pass = auth(&w.code.password);
    for (request, code) in [
        (format!("PUT /dj HTTP/1.1\r\n{pass}Content-Type: audio/mpeg\r\nTransfer-Encoding: chunked\r\n\r\n"), "400"),
        (format!("PUT /dj HTTP/1.1\r\n{pass}Content-Type: audio/mpeg\r\nContent-Length: 5\r\n\r\n"), "400"),
        (format!("PUT /dj HTTP/1.1\r\n{pass}{pass}Content-Type: audio/mpeg\r\n\r\n"), "401"),
        (format!("PUT /dj HTTP/1.1\r\n{pass}Content-Type: text/plain\r\n\r\n"), "415"),
        (format!("PUT /other HTTP/1.1\r\n{pass}Content-Type: audio/mpeg\r\n\r\n"), "405"),
        (format!("GET / HTTP/1.1\r\n{pass}\r\n"), "405"),
        ("rubbish\r\n\r\n".to_string(), "400"),
        (format!("PUT /dj HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD)), "400"),
    ] {
        let answer = w.ask(&request).1;
        assert!(answer.starts_with(&format!("HTTP/1.0 {code}")), "{request:.60}: {answer}");
    }
    // Without TLS there is no answer at all.
    let mut plain = TcpStream::connect((LOCAL, w.code.port)).unwrap();
    plain.write_all(format!("PUT /dj HTTP/1.1\r\n{pass}\r\n").as_bytes()).unwrap();
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer);
    assert!(!String::from_utf8_lossy(&answer).contains("HTTP"));
}

#[test]
fn a_second_dj_waits_until_the_first_one_is_silent() {
    let w = World::new();
    let mut first = w.dj();
    assert!(w.put(&w.code.password, "").1.starts_with("HTTP/1.0 403"));
    std::thread::sleep(REPLACE_AFTER + Duration::from_millis(300));
    let second = w.dj();
    assert!(ends(&mut first), "the old connection is over");
    assert!(w.put(&w.code.password, "").1.starts_with("HTTP/1.0 403"), "the place is the second one's");
    drop(second);
    w.wait_for(ReceiveState::Waiting);
    w.dj();
}

#[test]
fn a_new_code_cuts_the_dj_and_the_old_code() {
    let mut w = World::new();
    let mut socket = w.dj();
    let old = w.code.clone();
    w.code = Code::parse(&w.service.new_code("radio.example.com:4000").unwrap()).unwrap();
    assert_eq!((w.code.host.as_str(), w.code.port), ("radio.example.com", 4000), "the port of the router");
    assert_eq!(w.code.fingerprint, old.fingerprint, "the certificate stays");
    w.code.port = old.port;
    assert!(ends(&mut socket));
    eventually("the port is open again", || Socket::open("127.0.0.1", old.port, true, Some(&old.fingerprint)).is_ok());
    assert!(w.put(&old.password, "").1.starts_with("HTTP/1.0 401"));
    w.dj();
    // Switched off, nobody listens.
    w.service.set_config(DjInputConfig { enabled: false, ..config(old.port) }).unwrap();
    w.wait_for(ReceiveState::Off);
    assert!(TcpStream::connect((LOCAL, old.port)).is_err());
}

#[test]
fn another_certificate_gets_nothing() {
    let w = World::new();
    let error = Socket::open("127.0.0.1", w.code.port, true, Some(&"ab".repeat(32))).err().unwrap();
    assert!(error.contains("nothing was sent"), "{error}");
    // Nor does it pass for one that a public authority vouches for.
    assert!(Socket::open("127.0.0.1", w.code.port, true, None).is_err());
    assert!(Socket::open("127.0.0.1", w.code.port, true, Some("ab")).is_err());
}

#[test]
fn slow_clients_are_closed_in_time_and_cannot_take_every_place() {
    let w = World::new();
    let connect = || TcpStream::connect((LOCAL, w.code.port)).unwrap();
    let start = Instant::now();
    let mut slow: Vec<_> = (0..MAX_PER_CLIENT).map(|_| connect()).collect();
    std::thread::sleep(Duration::from_millis(300));
    let mut extra = connect();
    extra.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert!(!matches!(extra.read(&mut [0]), Ok(1..)) && start.elapsed() < Duration::from_secs(4), "closed at once");
    // The start of a TLS record of 16 KiB, and then a byte now and then.
    slow[0].write_all(&[22, 3, 1, 0x40, 0]).unwrap();
    slow[0].set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    loop {
        let sent = slow[0].write_all(&[0]);
        match slow[0].read(&mut [0; 64]) {
            Ok(1..) => {}
            Err(e) if sent.is_ok() && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            _ => break,
        }
        assert!(start.elapsed() < HEAD_TIMEOUT + Duration::from_secs(5), "still open");
    }
    drop(slow);
    std::thread::sleep(Duration::from_millis(500));
    w.dj();
}

#[test]
fn a_port_in_use_is_said_and_tried_again() {
    let w = World::new();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    w.service.set_config(config(port)).unwrap();
    w.wait_for(ReceiveState::Error);
    assert!(w.state().last_error.unwrap().contains("Cannot listen"));
    drop(taken);
    w.wait_for(ReceiveState::Waiting);
}

#[test]
fn it_is_only_where_the_host_offers_it_and_the_secret_is_kept() {
    let dir = std::env::temp_dir().join(format!("riars-direct-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(crate::receive::DJ_INPUT_FILE);
    let engine = AudioEngine::new_headless().unwrap();
    let start = |bind| DjInputService::new(engine.dj_link(), Some(path.clone()), None, &[], bind);

    let without = start(None);
    assert!(without.new_code("127.0.0.1").is_err());
    assert!(without.set_config(config(free_port())).is_err());
    assert!(without.info(Default::default()).direct.is_none());

    let with = start(Some(LOCAL));
    with.set_config(config(free_port())).unwrap();
    assert!(!with.info(Default::default()).direct.unwrap().has_code);
    eventually("asks for a code", || with.info(Default::default()).receiver.last_error.is_some());
    assert!(with.new_code("").is_err());
    let code = Code::parse(&with.new_code("[::1]").unwrap()).unwrap();
    assert_eq!(code.host, "::1");
    let file = std::fs::read_to_string(dir.join(DJ_TLS_FILE)).unwrap();
    assert!(!file.contains(&code.password));
    let shown = serde_json::to_string(&with.info(Default::default())).unwrap();
    assert!(!shown.contains("sha256") && !shown.contains(&code.password), "{shown}");

    // The next start finds it; a damaged file only needs a new code.
    let again = Direct::new(LOCAL, Some(dir.join(DJ_TLS_FILE)));
    assert!(again.info().has_code);
    std::fs::write(dir.join(DJ_TLS_FILE), "{\"cert\":\"x\",\"key\":\"\",\"password_sha256\":\"\"}").unwrap();
    let damaged = Direct::new(LOCAL, Some(dir.join(DJ_TLS_FILE)));
    let new = Code::parse(&damaged.new_code("a".into(), 3102).unwrap()).unwrap();
    assert_ne!(new.fingerprint, code.fingerprint);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app's end of the low-latency link, for the tests.
struct LinkDj {
    udp: std::net::UdpSocket,
    sealer: crate::link::packet::Sealer,
    encoder: riars_opus::Encoder,
    index: u64,
}

impl LinkDj {
    /// One 20 ms frame of a tone.
    fn frame(&mut self) {
        let pcm: Vec<f32> = (0..riars_opus::FRAME)
            .map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * (self.index as usize * riars_opus::FRAME + i) as f32 / 48_000.0).sin())
            .collect();
        let mut opus = [0u8; riars_opus::MAX_PACKET];
        let len = self.encoder.encode(&pcm, &mut opus).unwrap();
        let mut payload = self.index.to_be_bytes().to_vec();
        payload.extend_from_slice(&opus[..len]);
        self.index += 1;
        self.send(crate::link::packet::Kind::Audio, &payload);
    }

    fn send(&mut self, kind: crate::link::packet::Kind, payload: &[u8]) {
        let mut packet = Vec::new();
        self.sealer.seal(kind, payload, &mut packet).unwrap();
        self.udp.send(&packet).unwrap();
    }
}

impl World {
    fn link_request(password: &str) -> String {
        format!("POST /dj/link HTTP/1.1\r\n{}Content-Length: 0\r\n\r\n", auth(password))
    }

    /// Ask for a session with the right code.
    fn link(&self) -> (crate::link::SessionInfo, LinkDj) {
        let (mut socket, head) = self.ask(&Self::link_request(&self.code.password));
        assert!(head.starts_with("HTTP/1.0 200") && head.contains("application/json"), "{head}");
        let mut body = Vec::new();
        let _ = socket.read_to_end(&mut body);
        let info: crate::link::SessionInfo = serde_json::from_slice(&body).unwrap();
        let key = |text: &str| <[u8; 32]>::try_from(BASE64.decode(text.as_bytes()).unwrap()).unwrap();
        let session = <[u8; 8]>::try_from(HEXLOWER.decode(info.session.as_bytes()).unwrap()).unwrap();
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.connect(("127.0.0.1", info.port)).unwrap();
        let sealer = crate::link::packet::Sealer::new(&key(&info.up), session);
        let encoder = riars_opus::Encoder::new(riars_opus::Channels::Mono, riars_opus::Purpose::Voice, 32_000).unwrap();
        (info, LinkDj { udp, sealer, encoder, index: 0 })
    }
}

/// Sends a frame every 20 ms until dropped.
struct Talking {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<LinkDj>>,
}

impl Talking {
    fn new(mut dj: LinkDj) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let quiet = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            while !quiet.load(Ordering::Relaxed) {
                dj.frame();
                std::thread::sleep(Duration::from_millis(20));
            }
            dj
        });
        Self { stop, thread: Some(thread) }
    }

    fn quiet(mut self) -> LinkDj {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap()
    }
}

#[test]
fn a_dj_on_the_low_latency_link_is_on_air_with_a_short_reserve_and_leaves() {
    let mut w = World::new();
    assert!(w.ask(&World::link_request("not-the-code")).1.starts_with("HTTP/1.0 401"));
    let (info, dj) = w.link();
    assert_eq!((info.port, info.rate, info.frame_ms), (w.code.port, 48_000, 20));
    let talking = Talking::new(dj);
    w.wait_for(ReceiveState::Receiving);
    assert!(w.state().format.unwrap().contains("Opus"));
    eventually("on air", || {
        w.engine.poll();
        w.engine.dj_status().live
    });
    // The reserve is the link's: well under the 1.5 s of MP3.
    std::thread::sleep(Duration::from_millis(500));
    w.engine.poll();
    let status = w.engine.dj_status();
    assert!(status.buffered_ms < 400, "{}", status.buffered_ms);
    // One DJ at a time, whatever the way in.
    assert!(w.put(&w.code.password, "").1.starts_with("HTTP/1.0 403"));
    assert!(w.ask(&World::link_request(&w.code.password)).1.starts_with("HTTP/1.0 403"));

    // Packets of another session, sealed with another key, too big or garbage change nothing.
    let mut dj = talking.quiet();
    let mut stranger = dj_clone(&dj);
    stranger.send(crate::link::packet::Kind::End, b"");
    for size in [0, 1, 17, 1_201, 4_000, 65_000] {
        stranger.udp.send(&vec![0x01; size]).unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(w.state().state, ReceiveState::Receiving, "a forged goodbye is ignored");
    dj.send(crate::link::packet::Kind::End, b"");
    w.wait_for(ReceiveState::Waiting);
    assert_eq!(w.state().last_error, None, "leaving is not an error");
}

#[test]
fn a_link_dj_that_went_quiet_gives_way_to_a_new_session() {
    let w = World::new();
    let (_, dj) = w.link();
    let talking = Talking::new(dj);
    w.wait_for(ReceiveState::Receiving);
    let mut old = talking.quiet();
    // The phone changed network: a new session, once the old one has been quiet 3 s.
    std::thread::sleep(REPLACE_AFTER + Duration::from_millis(300));
    let (_, dj) = w.link();
    let talking = Talking::new(dj);
    eventually("the new session is heard", || w.state().state == ReceiveState::Receiving && w.state().last_error.is_none());
    // The old session's own keys are worth nothing now.
    old.send(crate::link::packet::Kind::End, b"");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(w.state().state, ReceiveState::Receiving);
    let _ = talking.quiet();
}

/// Another socket to the same port, with a key and session of its own: its packets must
/// be refused.
fn dj_clone(dj: &LinkDj) -> LinkDj {
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.connect(dj.udp.peer_addr().unwrap()).unwrap();
    LinkDj {
        udp,
        sealer: crate::link::packet::Sealer::new(&[0; 32], [0; 8]),
        encoder: riars_opus::Encoder::new(riars_opus::Channels::Mono, riars_opus::Purpose::Voice, 32_000).unwrap(),
        index: 0,
    }
}

#[test]
fn the_apps_link_client_goes_on_air_survives_a_network_change_and_says_goodbye() {
    let w = World::new();
    let (mut mic, consumer) = rtrb::RingBuffer::new(48_000);
    let client = crate::link::LinkService::new(riars_core::audio::StreamTap { consumer, sample_rate: 48_000, channels: 1 });
    let config = IcecastConfig {
        host: "127.0.0.1".into(),
        port: w.code.port,
        tls: true,
        fingerprint: Some(w.code.fingerprint.clone()),
        mount: MOUNT.into(),
        username: USER.into(),
        password: w.code.password.clone(),
        bitrate: 48,
        ..IcecastConfig::default()
    };
    // The microphone, in real time.
    let talking = Arc::new(AtomicBool::new(true));
    let speaker = Arc::clone(&talking);
    let feeder = std::thread::spawn(move || {
        let mut n = 0usize;
        while speaker.load(Ordering::Relaxed) {
            for _ in 0..480 {
                let _ = mic.push(0.4 * (std::f32::consts::TAU * 330.0 * n as f32 / 48_000.0).sin());
                n += 1;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    client.start(config.clone()).unwrap();
    w.wait_for(ReceiveState::Receiving);
    eventually("the station answers the app", || client.status().state == StreamState::Connected);
    client.network_changed();
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(client.status().state, StreamState::Connected, "{:?}", client.status().last_error);
    assert_eq!(w.state().state, ReceiveState::Receiving);
    client.stop();
    w.wait_for(ReceiveState::Waiting);
    assert_eq!(w.state().last_error, None, "a goodbye, not a lost connection");

    // A wrong code is said, and nothing goes on air.
    client.start(IcecastConfig { password: "wrong".into(), ..config }).unwrap();
    eventually("refused", || client.status().last_error.is_some_and(|e| e.contains("refused the connection code")));
    client.stop();
    talking.store(false, Ordering::Relaxed);
    feeder.join().unwrap();
}

/// Power of `samples` at `hz` (Goertzel), at 48 kHz.
fn power_at(samples: &[f32], hz: f32) -> f32 {
    let w = std::f32::consts::TAU * hz / 48_000.0;
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for &x in samples {
        let s = x + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2) / (samples.len().max(1) as f32).powi(2)
}

#[test]
fn the_link_dj_hears_the_station_but_never_themselves() {
    let mut w = World::new();
    // The station plays 440 Hz; the DJ talks at 330 Hz.
    let music: Vec<f32> = (0..44_100 * 30).flat_map(|i| {
        let x = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / 44_100.0).sin();
        [x, x]
    }).collect();
    w.engine.load_decoded(riars_core::audio::player::TrackPlayer::from_samples("tone.wav".into(), music, 2, 44_100));
    w.engine.play();
    let (mut mic, consumer) = rtrb::RingBuffer::new(48_000);
    let client = crate::link::LinkService::new(riars_core::audio::StreamTap { consumer, sample_rate: 48_000, channels: 1 });
    let talking = Arc::new(AtomicBool::new(true));
    let speaker = Arc::clone(&talking);
    let feeder = std::thread::spawn(move || {
        let mut n = 0usize;
        while speaker.load(Ordering::Relaxed) {
            for _ in 0..480 {
                let _ = mic.push(0.4 * (std::f32::consts::TAU * 330.0 * n as f32 / 48_000.0).sin());
                n += 1;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    client
        .start(IcecastConfig {
            host: "127.0.0.1".into(),
            port: w.code.port,
            tls: true,
            fingerprint: Some(w.code.fingerprint.clone()),
            mount: MOUNT.into(),
            username: USER.into(),
            password: w.code.password.clone(),
            bitrate: 48,
            ..IcecastConfig::default()
        })
        .unwrap();

    // Listen to the return while the DJ goes on air and the music fades out under them.
    let (mut heard, mut piece) = (Vec::new(), [0f32; 960]);
    let until = Instant::now() + Duration::from_secs(6);
    while Instant::now() < until {
        w.engine.poll();
        let n = client.pull(&mut piece);
        heard.extend_from_slice(&piece[..n]);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(w.engine.dj_status().live, "the DJ went on air");
    assert!(heard.len() > 48_000 * 3, "the return flows: {} samples", heard.len());
    // Half-second pieces: the music, then its fade; the DJ's own voice (0.4, a power of
    // 0.04 here) stays 30 dB under in every one, Opus noise included.
    let pieces: Vec<_> = heard.chunks(24_000).map(|p| (power_at(p, 440.0), power_at(p, 330.0))).collect();
    assert!(pieces[0].0 > 0.01, "the station is heard: {pieces:?}");
    assert!(pieces.iter().all(|&(_, dj)| dj < 0.04 / 1000.0), "never themselves: {pieces:?}");
    // Alone on air, the music stands still: the DJ hears silence, still on time.
    let tail = &heard[heard.len() - 24_000..];
    assert!(tail.iter().all(|x| x.abs() < 0.02), "{:?}", tail.iter().fold(0.0f32, |m, x| m.max(x.abs())));

    client.stop();
    talking.store(false, Ordering::Relaxed);
    feeder.join().unwrap();
}
