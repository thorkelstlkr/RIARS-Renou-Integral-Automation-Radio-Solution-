//! The two listeners over real sockets: what a DJ's program sends, and what a station hears.

use super::super::accounts::tests::{id, store};
use super::super::feed;
use super::super::Hub;
use super::*;
use crate::paths::DataDir;
use crate::store::Store;
use crate::supervisor::Running;

struct World {
    hub: Hub,
    store: Arc<Mutex<Store>>,
    dj: SocketAddr,
    /// `dj-ana`'s password.
    ana: String,
    root: std::path::PathBuf,
    _stop: watch::Sender<bool>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn world(name: &str, trusted_proxy: Option<&str>) -> World {
    let root = std::env::temp_dir().join(format!("riarscast-dj-{name}-{}", std::process::id()));
    let store = store();
    let ana = store.new_dj_password(id(&store, "ana"), 0).unwrap();
    let store = Arc::new(Mutex::new(store));
    let feed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub = Hub::new(feed.local_addr().unwrap()).unwrap();
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(feed::serve(feed, hub.clone(), stopped.clone()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dj = listener.local_addr().unwrap();
    let studio = Studio {
        hub: hub.clone(),
        store: Arc::clone(&store),
        data: DataDir::open(&root).unwrap(),
        running: Running::default(),
        recorder: None,
        now: || 1_000,
        recheck: Duration::from_millis(50),
    };
    let ingress = Ingress { studio, trusted_proxy: trusted_proxy.map(|ip| ip.parse().unwrap()) };
    tokio::spawn(serve(listener, ingress, stopped));
    World { hub, store, dj, ana, root, _stop: stop }
}

fn auth(user: &str, pass: &str) -> String {
    format!("Authorization: Basic {}\r\n", data_encoding::BASE64.encode(format!("{user}:{pass}").as_bytes()))
}

/// Send `request` and read what comes within a moment.
async fn call(addr: SocketAddr, request: &str) -> (TcpStream, String) {
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket.write_all(request.as_bytes()).await.unwrap();
    let answer = hear(&mut socket, 300).await;
    (socket, String::from_utf8_lossy(&answer).into_owned())
}

/// What arrives until nothing has for `quiet` ms, or the end.
async fn hear(socket: &mut TcpStream, quiet: u64) -> Vec<u8> {
    let mut out = Vec::new();
    let mut piece = [0u8; 4096];
    while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(quiet), socket.read(&mut piece)).await {
        if n == 0 {
            break;
        }
        out.extend_from_slice(&piece[..n]);
    }
    out
}

impl World {
    /// A connection of `ana` to `uno` with MP3, and the answer.
    async fn live(&self) -> (TcpStream, String) {
        call(self.dj, &format!("PUT /uno-dj HTTP/1.1\r\n{}Content-Type: audio/mpeg\r\nExpect: 100-continue\r\n\r\n", auth("dj-ana", &self.ana))).await
    }

    async fn listen(&self, path: &str, user: &str, pass: &str) -> (TcpStream, String) {
        call(self.hub.feed_addr(), &format!("GET {path} HTTP/1.0\r\nIcy-MetaData: 1\r\n{}\r\n", auth(user, pass))).await
    }

    async fn station(&self, slug: &str) -> (TcpStream, String) {
        self.listen(&format!("/{slug}-dj"), slug, &self.hub.feed_password(slug)).await
    }

    fn audited(&self) -> Vec<(String, String, String)> {
        let lines = self.store.lock().unwrap().audit_page(&Default::default(), None, 50).unwrap();
        lines.into_iter().map(|l| (l.action, l.outcome, l.detail.to_string())).collect()
    }

    async fn gone(&self) {
        for _ in 0..40 {
            if self.hub.info("uno").is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the DJ is still there");
    }
}

#[tokio::test]
async fn the_station_hears_the_dj_and_their_titles() {
    let w = world("hears", None).await;
    let (_, answer) = w.station("uno").await;
    assert!(answer.starts_with("HTTP/1.0 404"), "nobody is live yet: {answer}");

    let (mut dj, answer) = w.live().await;
    assert_eq!(answer, "HTTP/1.1 100 Continue\r\n\r\n");
    assert_eq!(w.hub.info("uno").unwrap().username, "ana");
    let title = format!("GET /admin/metadata?mode=updinfo&mount=%2Funo-dj&song=Can%E7%F3+%26+m%E9s HTTP/1.0\r\n{}\r\n", auth("dj-ana", &w.ana));
    let (_, answer) = call(w.dj, &title).await;
    assert!(answer.starts_with("HTTP/1.0 200"), "{answer}");

    let (mut station, head) = w.station("uno").await;
    assert!(head.starts_with("HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\nicy-metaint: 16000\r\n"), "{head}");
    dj.write_all(&[b'a'; 16_000]).await.unwrap();
    dj.write_all(b"after").await.unwrap();
    let heard = hear(&mut station, 300).await;
    assert_eq!(heard[..16_000], [b'a'; 16_000]);
    let text = String::from_utf8_lossy(&heard[16_001..]);
    assert!(text.starts_with("StreamTitle='Cançó & més';"), "{text}");
    assert!(text.ends_with("after"));

    drop(dj);
    w.gone().await;
    assert_eq!(hear(&mut station, 2_000).await, b"", "the station is told the DJ left");
    let lines = w.audited();
    assert_eq!((lines[0].0.as_str(), lines[0].1.as_str()), ("dj.disconnect", "ok"));
    assert_eq!((lines[1].0.as_str(), lines[1].1.as_str()), ("dj.connect", "ok"));
    assert!(lines.iter().all(|l| !l.2.contains(&w.ana)));
}

#[tokio::test]
async fn a_chunked_body_is_unwrapped_and_its_end_is_the_end() {
    let w = world("chunked", None).await;
    let request = format!("SOURCE /uno-dj ICE/1.0\r\n{}Content-Type: audio/mpeg\r\nTransfer-Encoding: chunked\r\n\r\n", auth("dj-ana", &w.ana));
    let (mut dj, answer) = call(w.dj, &request).await;
    assert_eq!(answer, "HTTP/1.0 200 OK\r\n\r\n");
    let (mut station, _) = w.station("uno").await;
    // What follows the last chunk would be another request: nobody reads it.
    dj.write_all(b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\nGET /admin/stats HTTP/1.0\r\n\r\n").await.unwrap();
    assert_eq!(hear(&mut station, 1_000).await, b"abcde");
    w.gone().await;
}

#[tokio::test]
async fn only_a_dj_of_the_station_gets_in() {
    let w = world("refused", None).await;
    let bob = { let s = w.store.lock().unwrap(); s.new_dj_password(id(&s, "bob"), 0).unwrap() };
    let put = |path: &str, auth: String, more: &str| format!("PUT {path} HTTP/1.1\r\n{auth}Content-Type: audio/mpeg\r\n{more}\r\n");
    let ana = || auth("dj-ana", &w.ana);
    for (request, status) in [
        (put("/uno-dj", String::new(), ""), "401"),
        (put("/uno-dj", auth("dj-ana", "wrong"), ""), "401"),
        (put("/uno-dj", auth("ana", &w.ana), ""), "401"),
        (put("/uno-dj", ana() + &ana(), ""), "401"),
        (put("/uno-dj", auth("dj-bob", &bob), ""), "403"),
        (put("/dos-dj", ana(), ""), "403"),
        (put("/nada-dj", ana(), ""), "403"),
        (put("/uno.mp3", ana(), ""), "403"),
        (put("/admin/stats", ana(), ""), "403"),
        (put("/uno-dj", ana(), "Content-Length: 5\r\n"), "400"),
        (put("/uno-dj", ana(), "Transfer-Encoding: gzip, chunked\r\n"), "400"),
        (put("/uno-dj", ana(), "Content-Type: audio/mpeg\r\n"), "400"),
        (format!("PUT /uno-dj HTTP/1.1\r\n{}Content-Type: audio/aac\r\n\r\n", ana()), "415"),
        (format!("GET /uno-dj HTTP/1.0\r\n{}\r\n", ana()), "405"),
        (format!("GET /admin/stats HTTP/1.0\r\n{}\r\n", ana()), "405"),
        (format!("GET /admin/metadata?mode=updinfo&mount=/uno-dj&song=x HTTP/1.0\r\n{}\r\n", ana()), "403"),
        (format!("GET /admin/metadata?mode=updinfo&mount=/uno-dj&mount=/dos-dj&song=x HTTP/1.0\r\n{}\r\n", ana()), "400"),
        ("rubbish\r\n\r\n".to_string(), "400"),
        (format!("PUT /uno-dj HTTP/1.1\r\nX: {}", "a".repeat(9_000)), "400"),
    ] {
        let (_, answer) = call(w.dj, &request).await;
        assert!(answer.starts_with(&format!("HTTP/1.0 {status} ")), "{} gave {answer}", request.chars().take(200).collect::<String>());
        assert!(w.hub.info("uno").is_none());
    }
}

#[tokio::test]
async fn one_dj_at_a_time_and_only_they_set_titles() {
    let w = world("one", None).await;
    w.store.lock().unwrap().set_station_role("bob", "uno", "dj").unwrap();
    let bob = { let s = w.store.lock().unwrap(); s.new_dj_password(id(&s, "bob"), 0).unwrap() };
    let (_dj, _) = w.live().await;
    let (_, answer) = call(w.dj, &format!("PUT /uno-dj HTTP/1.1\r\n{}Content-Type: audio/mpeg\r\n\r\n", auth("dj-bob", &bob))).await;
    assert!(answer.starts_with("HTTP/1.0 403") && answer.ends_with("another DJ is live"), "{answer}");
    let title = format!("GET /admin/metadata?mode=updinfo&mount=/uno-dj&song=x HTTP/1.0\r\n{}\r\n", auth("dj-bob", &bob));
    assert!(call(w.dj, &title).await.1.starts_with("HTTP/1.0 403"));
}

#[tokio::test]
async fn the_same_dj_takes_over_a_connection_that_went_quiet() {
    let w = world("over", None).await;
    w.store.lock().unwrap().set_station_role("bob", "uno", "dj").unwrap();
    let bob = { let s = w.store.lock().unwrap(); s.new_dj_password(id(&s, "bob"), 0).unwrap() };
    let (mut old, _) = w.live().await;
    let (mut station, _) = w.station("uno").await;
    // Still sending: the same DJ waits like anyone else.
    let (_, answer) = w.live().await;
    assert!(answer.starts_with("HTTP/1.0 403"), "{answer}");
    old.write_all(b"before").await.unwrap();
    assert_eq!(hear(&mut station, 300).await, b"before");

    // The phone changed network: the old connection says nothing more.
    tokio::time::sleep(Duration::from_millis(3_100)).await;
    let bob_in = format!("PUT /uno-dj HTTP/1.1\r\n{}Content-Type: audio/mpeg\r\n\r\n", auth("dj-bob", &bob));
    assert!(call(w.dj, &bob_in).await.1.starts_with("HTTP/1.0 403"), "nobody else takes it");
    let (mut new, answer) = w.live().await;
    assert_eq!(answer, "HTTP/1.1 100 Continue\r\n\r\n");
    assert_eq!(hear(&mut old, 1_000).await, b"", "the old connection is closed");
    assert_eq!(w.hub.info("uno").unwrap().username, "ana");
    let (mut station, _) = w.station("uno").await;
    new.write_all(b"after").await.unwrap();
    assert_eq!(hear(&mut station, 300).await, b"after");
    assert!(w.audited().iter().any(|l| l.2.contains("replaced by a new connection")));
    drop(new);
    w.gone().await;
}

#[tokio::test]
async fn a_dj_who_may_no_longer_be_live_is_cut() {
    let w = world("cut", None).await;
    let (mut dj, _) = w.live().await;
    w.store.lock().unwrap().set_station_role("ana", "uno", "viewer").unwrap();
    w.gone().await;
    assert_eq!(hear(&mut dj, 1_000).await, b"");
    assert!(w.audited()[0].2.contains("no longer allowed"));

    w.store.lock().unwrap().set_station_role("ana", "uno", "dj").unwrap();
    let (_dj, answer) = w.live().await;
    assert!(answer.contains("100"), "and in again with the permission back");
    { let s = w.store.lock().unwrap(); s.new_dj_password(id(&s, "ana"), 0).unwrap(); }
    w.gone().await;
}

#[tokio::test]
async fn wrong_passwords_run_out_but_a_live_dj_is_not_cut() {
    let w = world("limit", None).await;
    let (_dj, _) = w.live().await;
    let wrong = format!("PUT /uno-dj HTTP/1.1\r\n{}\r\n", auth("dj-ana", "wrong"));
    for _ in 0..10 {
        assert!(call(w.dj, &wrong).await.1.starts_with("HTTP/1.0 401"));
    }
    assert!(call(w.dj, &wrong).await.1.starts_with("HTTP/1.0 429"));
    assert!(w.live().await.1.starts_with("HTTP/1.0 429"), "the right one waits too");
    assert!(w.hub.info("uno").is_some());
}

#[tokio::test]
async fn a_station_hears_only_its_own_dj() {
    let w = world("feed", None).await;
    let (_dj, _) = w.live().await;
    let (uno, dos) = (w.hub.feed_password("uno"), w.hub.feed_password("dos"));
    for (path, user, pass, status) in [
        ("/uno-dj", "dos", dos.as_str(), "401"),
        ("/uno-dj", "uno", &dos, "401"),
        ("/uno-dj", "dj-ana", &w.ana, "401"),
        ("/uno-dj", "", "", "401"),
        ("/dos-dj", "dos", &dos, "404"),
        ("/uno", "uno", &uno, "404"),
    ] {
        let (_, answer) = w.listen(path, user, pass).await;
        assert!(answer.starts_with(&format!("HTTP/1.0 {status} ")), "{path} {user}: {answer}");
    }
}

#[tokio::test]
async fn the_proxy_says_who_connects_and_nobody_else_does() {
    let w = world("proxy", Some("127.0.0.1")).await;
    let put = |line: &str| format!("{line}PUT /uno-dj HTTP/1.1\r\n{}Content-Type: audio/mpeg\r\n\r\n", auth("dj-ana", "wrong"));
    for bad in ["", "PROXY UNKNOWN\r\n", "PROXY TCP4 nonsense 1.1.1.1 1 2\r\n", "PROXY TCP6 1.2.3.4 1.1.1.1 1 2\r\n"] {
        assert_eq!(call(w.dj, &put(bad)).await.1, "", "{bad:?} gets no answer");
    }
    // The limit counts the client, not the proxy.
    for _ in 0..10 {
        assert!(call(w.dj, &put("PROXY TCP4 203.0.113.7 172.30.53.10 5000 8010\r\n")).await.1.starts_with("HTTP/1.0 401"));
    }
    assert!(call(w.dj, &put("PROXY TCP4 203.0.113.7 172.30.53.10 5000 8010\r\n")).await.1.starts_with("HTTP/1.0 429"));
    assert!(call(w.dj, &put("PROXY TCP4 203.0.113.8 172.30.53.10 5000 8010\r\n")).await.1.starts_with("HTTP/1.0 401"));
    let ip = w.store.lock().unwrap().audit_page(&Default::default(), None, 1).unwrap()[0].ip.clone();
    assert_eq!(ip.as_deref(), Some("203.0.113.8"));

    let other = world("proxy-other", Some("192.0.2.1")).await;
    assert_eq!(call(other.dj, &put("PROXY TCP4 203.0.113.7 1.1.1.1 1 2\r\n")).await.1, "");
}

#[tokio::test]
async fn one_client_cannot_take_every_connection() {
    let w = world("slots", None).await;
    let mut idle = Vec::new();
    for _ in 0..MAX_PER_CLIENT {
        let mut socket = TcpStream::connect(w.dj).await.unwrap();
        socket.write_all(b"PUT /uno").await.unwrap();
        idle.push(socket);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(w.live().await.1, "", "closed at once");
    idle.clear();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(w.live().await.1.contains("100"), "free again");
}

#[tokio::test]
async fn a_dj_is_live_only_at_their_times() {
    use super::super::times::{read_zone, Slot};
    let w = world("times", None).await;
    // The clock of these tests stands on Thursday, 1 January 1970, 00:16:40.
    let set = |start: u16, end: u16, day: u8| {
        let times = std::collections::BTreeMap::from([("ana".to_string(), vec![Slot { day, start, end }])]);
        w.store.lock().unwrap().set_dj_schedule("uno", read_zone("UTC").unwrap(), &times).unwrap();
    };
    set(17, 60, 3);
    let (_, answer) = w.live().await;
    assert!(answer.starts_with("HTTP/1.0 403") && answer.ends_with("outside the times of this DJ"), "{answer}");
    set(10, 60, 3);
    let (mut dj, answer) = w.live().await;
    assert_eq!(answer, "HTTP/1.1 100 Continue\r\n\r\n");
    // Their time ended two minutes ago: they may say goodbye, but not come in.
    set(23 * 60, 14, 2);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(w.hub.info("uno").is_some());
    set(23 * 60, 10, 2);
    w.gone().await;
    assert_eq!(hear(&mut dj, 1_000).await, b"");
    assert!(w.audited()[0].2.contains("their time is over"));
    set(23 * 60, 14, 2);
    assert!(w.live().await.1.starts_with("HTTP/1.0 403"));
}
