//! Keeps one `riars-server --remote-profile` process per enabled station.
//!
//! Once a second it reads the list of stations and makes the processes match it:
//! starts what is missing, stops what was disabled or removed, restarts what changed
//! (port or language) and what died. Once a new process answers, it starts its stream
//! (`stream.rs`). A station that dies too often is left stopped
//! until `riarscast station enable` asks for it again, so a broken one cannot spin
//! the CPU.
//!
//! Meant for Linux (the Docker image). Elsewhere it works for tests, but a RIARSCast
//! that is killed leaves its stations running, and they are killed, not stopped.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::paths::{DataDir, StationDir};
use crate::station::Station;
use crate::store::Store;

/// Failures within `FAILURE_WINDOW` that leave a station stopped.
pub const MAX_FAILURES: usize = 5;
pub const FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The longest wait before a restart.
pub const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// When to first ask a new riars-server to stream, how often to retry, and when to warn.
const STREAM_FIRST_TRY: Duration = Duration::from_secs(1);
const STREAM_RETRY: Duration = Duration::from_secs(3);
const STREAM_WARN_AFTER: Duration = Duration::from_secs(30);
/// A log longer than this is moved to `.log.1` when the station starts.
const LOG_LIMIT: u64 = 10 * 1024 * 1024;

pub struct Config {
    /// The riars-server binary.
    pub riars_server: PathBuf,
    pub data: DataDir,
    /// Icecast as `host:port`: stations may stream there and nowhere else.
    pub stream_host: String,
    /// How long a station has to stop by itself before it is killed.
    pub stop_grace: Duration,
    /// Where each running station listens, for the proxy: a station is in it only
    /// while its process runs.
    pub running: Running,
    /// `run --station-users`: each station runs as its own system user (docs/riarscast-1f.md).
    pub station_users: Option<crate::users::StationUsers>,
    /// Where stations hear their DJ (docs/riarscast-2c2.md); `None`: no remote DJs.
    pub dj: Option<crate::dj::Hub>,
}

/// slug → address of the stations whose process runs (docs/riarscast-1d.md). The
/// supervisor writes it; the proxy forwards only to a station it lists.
#[derive(Clone, Default)]
pub struct Running(std::sync::Arc<std::sync::RwLock<HashMap<String, std::net::SocketAddr>>>);

impl Running {
    pub fn get(&self, slug: &str) -> Option<std::net::SocketAddr> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).get(slug).copied()
    }

    pub fn set(&self, slug: &str, addr: std::net::SocketAddr) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).insert(slug.to_string(), addr);
    }

    pub fn remove(&self, slug: &str) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).remove(slug);
    }

    fn clear(&self) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Restarts of one station: when the next one may happen, and whether to give up.
#[derive(Debug, Default)]
pub struct Restarts {
    failures: VecDeque<Instant>,
    given_up: bool,
}

impl Restarts {
    /// Count a failure at `now`; returns the wait before the next start, or `None`
    /// when the station has failed `MAX_FAILURES` times within `FAILURE_WINDOW`.
    pub fn failed(&mut self, now: Instant) -> Option<Duration> {
        while self.failures.front().is_some_and(|&t| now.duration_since(t) > FAILURE_WINDOW) {
            self.failures.pop_front();
        }
        self.failures.push_back(now);
        if self.failures.len() >= MAX_FAILURES {
            self.given_up = true;
            return None;
        }
        // 1, 2, 4, 8... seconds.
        let wait = Duration::from_secs(1 << (self.failures.len() - 1).min(6));
        Some(wait.min(MAX_BACKOFF))
    }

    pub fn given_up(&self) -> bool {
        self.given_up
    }
}

struct Slot {
    /// What the process was started with: a change restarts it.
    port: u16,
    lang: String,
    start_request: i64,
    child: Option<Child>,
    next_start: Instant,
    restarts: Restarts,
    /// When the running process started, whether RIARSCast has started its stream,
    /// and when to try that again.
    started_at: Instant,
    /// What was started, in kbps, and its other streams: the body sent.
    streaming: Option<u32>,
    outputs: Option<String>,
    next_stream_try: Instant,
    /// The station knows where to hear its DJ, and when to try that again.
    dj_set: bool,
    next_dj_try: Instant,
    /// The station answered with its new token: it is in `Running`.
    answering: bool,
}

/// Count a failure: wait before the next start, or give up and say so.
fn record_failure(slot: &mut Slot, slug: &str, now: Instant) {
    match slot.restarts.failed(now) {
        Some(wait) => slot.next_start = now + wait,
        None => log::error!(
            "Station {slug}: failed {MAX_FAILURES} times in {} minutes; left stopped until `riarscast station enable` restarts it",
            FAILURE_WINDOW.as_secs() / 60
        ),
    }
}

/// Run until `shutdown` is set, then stop every station.
pub fn run(config: &Config, shutdown: &AtomicBool) -> Result<(), String> {
    let mut store = Store::open(&config.data.database().to_string_lossy())?;
    let mut slots: HashMap<String, Slot> = HashMap::new();
    while !shutdown.load(Ordering::SeqCst) {
        match store.list() {
            // On Linux the stations die with the thread that started them (PR_SET_PDEATHSIG
            // follows the thread, not the process), so a panic here must not end this thread.
            Ok(stations) => {
                let pass = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    reconcile(config, &mut store, &stations, &mut slots)
                }));
                if pass.is_err() {
                    log::error!("The supervisor failed in one pass; it carries on with the next");
                }
            }
            // Keep what runs: a locked or busy database is no reason to stop stations.
            Err(e) => log::warn!("Cannot read the stations: {e}"),
        }
        for _ in 0..10 {
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    config.running.clear();
    // All at once: stopping one by one would take up to the grace time per station.
    let stopping: Vec<_> = slots
        .into_iter()
        .filter_map(|(slug, slot)| slot.child.map(|child| (slug, child)))
        .map(|(slug, child)| {
            let grace = config.stop_grace;
            std::thread::spawn(move || stop(&slug, child, grace))
        })
        .collect();
    log::info!("Stopping {} stations", stopping.len());
    for handle in stopping {
        let _ = handle.join();
    }
    Ok(())
}

fn reconcile(config: &Config, store: &mut Store, stations: &[Station], slots: &mut HashMap<String, Slot>) {
    let now = Instant::now();
    let wanted: HashMap<&str, &Station> =
        stations.iter().filter(|s| s.enabled).map(|s| (s.slug.as_str(), s)).collect();

    // Stop what is no longer wanted as it runs.
    let gone: Vec<String> = slots
        .iter()
        .filter(|(slug, slot)| {
            wanted.get(slug.as_str()).is_none_or(|s| {
                s.port != slot.port || s.lang != slot.lang || s.start_request != slot.start_request
            })
        })
        .map(|(slug, _)| slug.clone())
        .collect();
    for slug in gone {
        config.running.remove(&slug);
        if let Some(mut slot) = slots.remove(&slug) {
            if let Some(child) = slot.child.take() {
                log::info!("Station {slug}: stopping (disabled, removed, changed or restarted)");
                stop(&slug, child, config.stop_grace);
            }
        }
    }

    for station in wanted.values() {
        let slot = slots.entry(station.slug.clone()).or_insert_with(|| Slot {
            port: station.port,
            lang: station.lang.clone(),
            start_request: station.start_request,
            child: None,
            next_start: now,
            restarts: Restarts::default(),
            started_at: now,
            streaming: None,
            outputs: None,
            next_stream_try: now,
            dj_set: false,
            next_dj_try: now,
            answering: false,
        });
        if let Some(child) = slot.child.as_mut() {
            match child.try_wait() {
                Ok(None) => {
                    if !slot.answering {
                        publish_when_answering(config, station, slot, now);
                    }
                    if slot.answering {
                        start_streams(config, store, station, slot, now);
                        set_dj(config, station, slot, now);
                    }
                    continue;
                }
                Ok(Some(status)) => {
                    config.running.remove(&station.slug);
                    log::warn!("Station {}: riars-server ended ({status})", station.slug)
                }
                Err(e) => {
                    // Do not lose track of a process that may still run: stop it first.
                    log::warn!("Station {}: cannot check riars-server ({e}); stopping it", station.slug);
                    config.running.remove(&station.slug);
                    if let Some(child) = slot.child.take() {
                        stop(&station.slug, child, config.stop_grace);
                    }
                }
            }
            slot.child = None;
            record_failure(slot, &station.slug, now);
        }
        if slot.restarts.given_up() || now < slot.next_start {
            continue;
        }
        match start(config, store, station) {
            Ok(child) => {
                log::info!("Station {}: started on 127.0.0.1:{} (pid {})", station.slug, station.port, child.id());
                slot.child = Some(child);
                slot.started_at = now;
                slot.answering = false;
                slot.streaming = None;
                slot.outputs = None;
                slot.next_stream_try = now + STREAM_FIRST_TRY;
                slot.dj_set = false;
            }
            Err(e) => {
                log::error!("Station {}: {e}", station.slug);
                record_failure(slot, &station.slug, now);
            }
        }
    }
}

/// Once the new riars-server answers with its token (and is still our process), list it
/// in `Running` for the proxy. Until then nothing but this probe goes to its port.
fn publish_when_answering(config: &Config, station: &Station, slot: &mut Slot, now: Instant) {
    if now < slot.next_stream_try {
        return;
    }
    let result = config
        .data
        .station(&station.slug)
        .and_then(|dir| dir.read_token().ok_or_else(|| "the station has no token".to_string()))
        .and_then(|token| crate::stream::probe(station.port, &token));
    let ours = slot.child.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
    match result {
        Ok(()) if ours => {
            slot.answering = true;
            config.running.set(&station.slug, std::net::SocketAddr::from(([127, 0, 0, 1], station.port)));
            log::info!("Station {}: answering on 127.0.0.1:{}", station.slug, station.port);
        }
        Ok(()) => {}
        Err(e) => {
            slot.next_stream_try = now + STREAM_RETRY;
            let waited = now.duration_since(slot.started_at);
            if waited >= STREAM_WARN_AFTER && waited < STREAM_WARN_AFTER + STREAM_RETRY {
                log::warn!("Station {}: not answering yet ({e}); still trying", station.slug);
            } else {
                log::debug!("Station {}: not answering yet: {e}", station.slug);
            }
        }
    }
}

/// Once a new riars-server answers, start its streams to the shared Icecast, and again
/// when their bitrates change. Until then, try again every few seconds; say so once if it
/// takes long.
fn start_streams(config: &Config, store: &Store, station: &Station, slot: &mut Slot, now: Instant) {
    if now < slot.next_stream_try {
        return;
    }
    let result = (|| {
        let wanted = store.bitrates(&station.slug)?;
        let dir = config.data.station(&station.slug)?;
        let password = dir.source_password()?;
        let outputs = crate::stream::outputs_body(station, &config.stream_host, &password, &wanted.more, &store.relays(&station.slug)?)?;
        if slot.streaming == Some(wanted.main) && slot.outputs.as_ref() == Some(&outputs) {
            return Ok(());
        }
        let token = dir.read_token().ok_or("the station has no token")?;
        if slot.streaming != Some(wanted.main) {
            let body = crate::stream::start_body(station, &config.stream_host, &password, wanted.main)?;
            crate::stream::post_start(station.port, &token, &body)?;
            slot.streaming = Some(wanted.main);
            log::info!("Station {}: streaming to {}{} at {} kbps", station.slug, config.stream_host, station.mount(), wanted.main);
        }
        if slot.outputs.as_ref() != Some(&outputs) {
            crate::stream::put_outputs(station.port, &token, &outputs)?;
            slot.outputs = Some(outputs);
            if !wanted.more.is_empty() {
                log::info!("Station {}: streaming also at {:?} kbps", station.slug, wanted.more);
            }
        }
        Ok::<_, String>(())
    })();
    match result {
        Ok(()) => {}
        Err(e) => {
            slot.next_stream_try = now + STREAM_RETRY;
            let waited = now.duration_since(slot.started_at);
            if waited >= STREAM_WARN_AFTER && waited < STREAM_WARN_AFTER + STREAM_RETRY {
                log::warn!("Station {}: cannot start its stream yet ({e}); still trying", station.slug);
            } else {
                log::debug!("Station {}: stream not started yet: {e}", station.slug);
            }
        }
    }
}

/// Once a new riars-server answers, tell it where to hear its DJ, or to hear none: it
/// remembers what an earlier run told it.
fn set_dj(config: &Config, station: &Station, slot: &mut Slot, now: Instant) {
    if slot.dj_set || now < slot.next_dj_try {
        return;
    }
    let settings = match &config.dj {
        Some(hub) => hub.station_config(&station.slug),
        None => serde_json::json!({ "enabled": false }),
    };
    let result = config
        .data
        .station(&station.slug)
        .and_then(|dir| dir.read_token().ok_or_else(|| "the station has no token".to_string()))
        .and_then(|token| crate::stream::put_dj(station.port, &token, &settings));
    match result {
        Ok(()) => slot.dj_set = true,
        Err(e) => {
            // Rare once it answers, and never a reason to stop the station.
            log::warn!("Station {}: cannot set its remote DJ ({e}); trying again", station.slug);
            slot.next_dj_try = now + STREAM_WARN_AFTER;
        }
    }
}

/// Start the station's riars-server. Arguments are passed one by one, never through a
/// shell; the token goes in the environment, where other users cannot read it.
fn start(config: &Config, store: &mut Store, station: &Station) -> Result<Child, String> {
    let dir = config.data.station(&station.slug)?;
    let user = match config.station_users {
        Some(users) => {
            let id = users.id(store.station_uid_offset(&station.slug)?)?;
            Some((id, id))
        }
        None => None,
    };
    match user {
        #[cfg(unix)]
        Some((uid, gid)) => dir.hand_over(uid, gid)?,
        _ => dir.create()?,
    }
    // Another program on the station's port would receive the token: refuse to start.
    // (The window between this check and riars-server binding closes in 1f, with
    // Unix sockets owned by the station's user.)
    std::net::TcpListener::bind(("127.0.0.1", station.port))
        .map_err(|e| format!("port {} is in use by another program ({e}); not starting", station.port))?;
    let token = dir.new_token()?;
    // Stations added before phase 1b have none yet; Icecast refuses them until it exists.
    dir.source_password()?;
    let log = open_log(&dir)?;
    let err = log.try_clone().map_err(|e| format!("Cannot open the log: {e}"))?;
    let mut command = Command::new(&config.riars_server);
    // Only what riars-server needs: nothing of RIARSCast's environment reaches a station.
    // (Not on Windows, where a process needs a few variables to start at all.)
    #[cfg(unix)]
    {
        command.env_clear().env("HOME", dir.path());
        if let Some(level) = std::env::var_os("RUST_LOG") {
            command.env("RUST_LOG", level);
        }
    }
    command
        .arg("--remote-profile")
        .args(["--bind", "127.0.0.1"])
        .arg("--port")
        .arg(station.port.to_string())
        .arg("--db-path")
        .arg(dir.library_db())
        .arg("--media-root")
        .arg(dir.media())
        .arg("--stream-host")
        .arg(&config.stream_host)
        .arg("--stream-outputs");
    if let Some(hub) = &config.dj {
        command.arg("--stream-host").arg(hub.feed_addr().to_string());
    }
    // Always restricted: with an empty list the station sends RDS nowhere.
    command.arg("--rds-restrict");
    for host in store.rds_hosts(&station.slug)?.unwrap_or_default() {
        command.arg("--rds-host").arg(host);
    }
    command
        .arg("--lang")
        .arg(&station.lang)
        .env("RIARS_API_TOKEN", token)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err);
    crate::users::confine(&mut command, user, dir.path())?;
    command.spawn().map_err(|e| format!("Cannot start {}: {e}", config.riars_server.display()))
}

fn open_log(dir: &StationDir) -> Result<File, String> {
    let path = dir.log();
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))
}

/// Ask the process to end (SIGTERM on Unix), wait up to `grace`, then kill it.
fn stop(slug: &str, mut child: Child, grace: Duration) {
    #[cfg(unix)]
    {
        if let Ok(pid) = libc::pid_t::try_from(child.id()) {
            // SAFETY: kill only sends a signal; the pid is our own child, not yet reaped.
            // With station users, this needs CAP_KILL (docs/riarscast-1f.md).
            if unsafe { libc::kill(pid, libc::SIGTERM) } == -1 {
                log::warn!("Station {slug}: cannot send SIGTERM ({})", std::io::Error::last_os_error());
            }
        }
    }
    // Windows has no polite stop for a console process: kill it now.
    let grace = if cfg!(unix) { grace } else { Duration::ZERO };
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    if !grace.is_zero() {
        log::warn!("Station {slug}: did not stop in {grace:?}; killing it");
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_station_does_not_start_on_a_port_someone_else_holds() {
        let root = std::env::temp_dir().join(format!("riarscast-squat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::open(&root).unwrap();
        let squatter = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = squatter.local_addr().unwrap().port();
        let mut store = Store::open(":memory:").unwrap();
        let mut station =
            store.add(&crate::station::NewStation { slug: "uno".into(), name: "Uno".into(), lang: "en".into() }, 5).unwrap();
        station.port = port;
        let config = Config {
            riars_server: PathBuf::from("riars-server-that-must-not-run"),
            data,
            stream_host: "127.0.0.1:8000".into(),
            stop_grace: Duration::from_secs(1),
            running: Running::default(),
            station_users: None,
            dj: None,
        };
        let err = start(&config, &mut store, &station).err().unwrap();
        assert!(err.contains("in use by another program"), "{err}");
        assert_eq!(config.data.station("uno").unwrap().read_token(), None, "no token was made for the squatter");
        drop(squatter);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn restarts_wait_longer_and_give_up() {
        let mut restarts = Restarts::default();
        let t0 = Instant::now();
        let waits: Vec<_> = (0..4).map(|i| restarts.failed(t0 + Duration::from_secs(i)).unwrap().as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8]);
        assert!(!restarts.given_up());
        assert_eq!(restarts.failed(t0 + Duration::from_secs(5)), None);
        assert!(restarts.given_up());
    }

    #[test]
    fn old_failures_are_forgotten() {
        let mut restarts = Restarts::default();
        let t0 = Instant::now();
        for i in 0..4 {
            restarts.failed(t0 + Duration::from_secs(i));
        }
        // Eleven minutes later the four old failures no longer count.
        let later = t0 + FAILURE_WINDOW + Duration::from_secs(60);
        assert_eq!(restarts.failed(later), Some(Duration::from_secs(1)));
        assert!(!restarts.given_up());
    }
}
