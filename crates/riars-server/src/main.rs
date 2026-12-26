use std::sync::{Arc, Mutex};

use clap::Parser;
use riars_api::AppState;
use riars_core::{set_language, t, AudioEngine, MediaLibrary, Scheduler, SUPPORTED_LANGUAGES};

#[derive(Parser)]
#[command(name = "riars-server")]
#[command(about = "RIARS — Renou Integral Automation Radio Solution (headless server)")]
struct Cli {
    /// Port for the REST API and WebSocket server
    #[arg(long, default_value_t = 3100)]
    port: u16,

    /// Address the API listens on. The default only accepts this machine; use
    /// 0.0.0.0 for the whole network, ideally behind a TLS proxy (the API is plain HTTP).
    #[arg(long, default_value = "127.0.0.1")]
    bind: std::net::IpAddr,

    /// Folder API and MCP clients may play, add, scan and tag files from (repeatable).
    /// Library folders and --scan always count; paths elsewhere are refused.
    #[arg(long = "media-root", value_name = "FOLDER")]
    media_roots: Vec<String>,

    /// Icecast server streaming (and receiving a remote DJ) may connect to, as host or host:port (repeatable).
    /// Without it, any server is allowed.
    #[arg(long = "stream-host", value_name = "HOST[:PORT]")]
    stream_hosts: Vec<String>,

    /// Accept more streams at once over the API (`/api/v1/stream/outputs`), for the program
    /// that started this server (RIARSCast). Outside --stream-host they never reach
    /// this server, nor its network through a name.
    #[arg(long, hide = true)]
    stream_outputs: bool,

    /// Send RDS over TCP or UDP only to the --rds-host given; to nowhere without any.
    #[arg(long)]
    rds_restrict: bool,

    /// Encoder RDS may be sent to with --rds-restrict, as host or host:port (repeatable).
    /// Give a private address itself, not a name that points to it.
    #[arg(long = "rds-host", value_name = "HOST[:PORT]", requires = "rds_restrict")]
    rds_hosts: Vec<riars_source::hosts::AllowedHost>,

    /// Browser origin allowed to call the API from another site (repeatable), e.g.
    /// https://panel.example.com. The built-in panel needs none.
    #[arg(long = "cors-origin", value_name = "ORIGIN")]
    cors_origins: Vec<String>,

    /// Address the direct entrance for a remote DJ listens on, once it is switched on in
    /// the settings. Defaults to --bind. It is always encrypted, unlike the API.
    #[arg(long, value_name = "ADDRESS", conflicts_with_all = ["remote_profile", "mcp_stdio"])]
    dj_bind: Option<std::net::IpAddr>,

    /// Run as MCP server over stdio (for AI agent integration)
    #[arg(long)]
    mcp_stdio: bool,

    /// Path to the media library database
    #[arg(long, default_value = "riars_library.db")]
    db_path: String,

    /// Token required by the REST API and WebSocket (`Authorization: Bearer <token>`).
    /// Defaults to the RIARS_API_TOKEN environment variable; if neither is set, a
    /// random token is generated once and kept in riars_api_token next to the database.
    #[arg(long)]
    api_token: Option<String>,

    /// Do not use a sound card: play on an internal clock (for servers that only
    /// stream to Icecast). Without a working sound card this happens anyway.
    #[arg(long)]
    no_sound_card: bool,

    /// For a remote streaming server with no hardware of its own (RIARSCast): implies
    /// --no-sound-card, opens no microphone or FM stereo encoder, sends RDS over TCP or
    /// UDP only, and answers 404 to the API routes of those devices.
    #[arg(long, conflicts_with_all = ["device", "mcp_stdio", "list_devices"])]
    remote_profile: bool,

    /// On-air sound card by name (ignored with --no-sound-card)
    #[arg(long)]
    device: Option<String>,

    /// List the sound cards and exit
    #[arg(long)]
    list_devices: bool,

    /// Start fresh instead of resuming the last session (playlist, position,
    /// volume, crossfade, streaming).
    #[arg(long)]
    no_resume: bool,

    /// Folder to auto-scan on startup
    #[arg(long)]
    scan: Option<String>,

    /// Language for user-facing messages: a code such as en, es, pt-BR or zh-CN
    #[arg(long, default_value = "en", value_parser = parse_lang)]
    lang: String,
}

fn parse_lang(s: &str) -> Result<String, String> {
    if SUPPORTED_LANGUAGES.contains(&s) {
        Ok(s.to_string())
    } else {
        Err(format!(
            "Unsupported language '{}'. Available: {}",
            s,
            SUPPORTED_LANGUAGES.join(", ")
        ))
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let cli = Cli::parse();
    set_language(&cli.lang);

    if cli.list_devices {
        let default = riars_core::audio::default_output_device();
        let devices = riars_core::audio::output_devices();
        if devices.is_empty() {
            println!("No output devices");
        } else {
            for device in devices {
                if default.as_deref() == Some(device.as_str()) {
                    println!("{device} (default)");
                } else {
                    println!("{device}");
                }
            }
        }
        return Ok(());
    }

    log::info!("{} v{}", t("server_starting"), env!("CARGO_PKG_VERSION"));

    // Before the sound card and the database: a second process on the same database
    // would write the same session, schedule and RDS files. Held until the process ends.
    let _instance = riars_core::instance::InstanceLock::acquire(std::path::Path::new(&cli.db_path))?;

    let mut engine = if cli.no_sound_card || cli.remote_profile {
        AudioEngine::new_headless()
    } else if let Some(device) = cli.device.as_deref() {
        AudioEngine::with_device(device)
    } else {
        AudioEngine::new()
    }
    .unwrap_or_else(|_| panic!("{}", t("engine_init_failed")));
    log::info!("Audio output: {}", engine.output_device().unwrap_or("none"));
    // What goes on air is recorded from a copy of the stream's tap. A remote server records
    // nothing of its own: RIARSCast keeps each station's files within a quota.
    let (tap, recorder) = match engine.take_stream_tap() {
        Some(tap) if !cli.remote_profile => {
            let (tap, copy) = riars_stream::tee::tee(tap);
            let db = std::path::Path::new(&cli.db_path);
            let recorder = riars_stream::record::Recorder::new(
                copy,
                db.with_file_name(riars_core::recording::SETTINGS_FILE),
                db.with_file_name(riars_core::recording::DEFAULT_FOLDER),
            );
            (Some(tap), Some(Arc::new(recorder)))
        }
        tap => (tap, None),
    };
    let (tap, outputs) = match tap {
        Some(tap) if cli.stream_outputs => {
            let (tap, outputs) = riars_stream::outputs::Outputs::split(tap, &cli.stream_hosts);
            (Some(tap), Some(outputs))
        }
        tap => (tap, None),
    };
    let stream = tap.map(riars_stream::StreamService::new);
    // Kept to finish the hour being recorded when the server stops.
    let recorder_at_exit = recorder.clone();
    let mut library = MediaLibrary::open(&cli.db_path).unwrap_or_else(|_| panic!("{}", t("library_init_failed")));
    // The schedule lives next to the library database.
    let schedule_path = std::path::Path::new(&cli.db_path).with_file_name("riars_schedule.json");
    let mut scheduler = Scheduler::load(&schedule_path).unwrap_or_else(|e| {
        log::warn!("{e}; starting with an empty schedule");
        Scheduler::new()
    });
    if cli.remote_profile {
        let off = scheduler.disable_stream_events();
        if off > 0 {
            log::warn!("Schedule: {off} events that start or stop the stream switched off (the server manages it)");
            if let Err(e) = scheduler.save(&schedule_path) {
                log::warn!("{e}");
            }
        }
    }
    log::info!("Schedule: {} ({} events)", schedule_path.display(), scheduler.events().len());
    let session_path = std::path::Path::new(&cli.db_path).with_file_name("riars_session.json");
    let rds_path = std::path::Path::new(&cli.db_path).with_file_name("riars_rds.json");
    let rds = if cli.remote_profile {
        log::info!("Remote profile: no sound card, microphone or FM stereo encoder; RDS over TCP or UDP only");
        if cli.rds_restrict {
            riars_rds::RdsService::with_hosts(Some(rds_path), true, cli.rds_hosts.clone())
        } else {
            riars_rds::RdsService::new_remote(Some(rds_path))
        }
    } else {
        let rds = if cli.rds_restrict {
            riars_rds::RdsService::with_hosts(Some(rds_path), false, cli.rds_hosts.clone())
        } else {
            riars_rds::RdsService::new(Some(rds_path))
        };
        if let Some(tap) = engine.take_mpx_tap() {
            rds.set_mpx_tap(tap);
        }
        rds
    };
    let session = Mutex::new(riars_core::session::SessionSaver::new(session_path.clone()));

    // --scan adds a library folder; every library folder is rescanned in the
    // background once the server is up, without holding the library lock.
    if let Some(ref folder) = cli.scan {
        if let Err(e) = library.add_folder(folder) {
            log::warn!("{} {folder}: {e}", t("scan_failed"));
        }
    }
    // Remote clients stay inside the media roots and the library folders.
    match library.set_media_roots(&cli.media_roots) {
        Ok(roots) if roots.is_empty() => log::info!("Media roots: the library folders only (see --media-root)"),
        Ok(roots) => log::info!("Media roots: {} and the library folders", roots.join(", ")),
        Err(e) => return Err(format!("--media-root: {e}").into()),
    }
    if let Some(stream) = &stream {
        stream.set_allowed_hosts(cli.stream_hosts.clone());
    }
    let dj = riars_stream::receive::DjInputService::new(
        engine.dj_link(),
        Some(std::path::Path::new(&cli.db_path).with_file_name(riars_stream::receive::DJ_INPUT_FILE)),
        stream.as_ref(),
        &cli.stream_hosts,
        (!cli.remote_profile && !cli.mcp_stdio).then(|| cli.dj_bind.unwrap_or(cli.bind)),
    );

    if cli.mcp_stdio {
        log::info!("{}", t("mcp_started"));
        let mcp_state = riars_mcp::McpState {
            engine: Arc::new(Mutex::new(engine)),
            library: Arc::new(Mutex::new(library)),
            scheduler: Arc::new(Mutex::new(scheduler)),
            stream: stream.map(Arc::new),
            recorder,
            rds: Arc::new(rds),
            schedule_path,
            session: Arc::new(session),
            automation: Arc::new(Mutex::new(riars_core::automation::Automation::new())),
            analysis: Arc::new(riars_core::analysis::BatchAnalyzer::new()),
            on_change: None,
        };
        {
            let lookup_library = Arc::clone(&mcp_state.library);
            mcp_state.engine.lock().map_err(|e| e.to_string())?.set_loudness_lookup(Arc::new(
                move |path| {
                    lookup_library
                        .lock()
                        .ok()?
                        .loudness_by_path(path)
                        .ok()
                        .flatten()
                },
            ));
        }
        if let Some(recorder) = &mcp_state.recorder {
            recorder.set_folder_check(riars_stream::record::library_check(Arc::downgrade(&mcp_state.library)));
        }
        let scan_library = Arc::clone(&mcp_state.library);
        tokio::task::spawn_blocking(move || rescan_library(&scan_library));
        if !cli.no_resume {
            let engine = Arc::clone(&mcp_state.engine);
            let path = session_path.clone();
            let resumed =
                tokio::task::spawn_blocking(move || riars_core::session::resume_from_file(&engine, &path)).await?;
            if let (Some(config), Some(stream)) = (resumed, &mcp_state.stream) {
                if let Err(e) = stream.start(config) {
                    log::warn!("Cannot resume streaming: {e}");
                }
            }
        }
        // It receives until the end: the engine puts the DJ on air by itself.
        let _dj = dj;
        let result = riars_mcp::run_stdio(mcp_state).await;
        if let Some(recorder) = &recorder_at_exit {
            recorder.close();
        }
        result?;
    } else {
        let addr = std::net::SocketAddr::new(cli.bind, cli.port);
        log::info!("{} {addr}", t("api_listening"));
        if !cli.bind.is_loopback() {
            log::warn!("The API is open to the network over plain HTTP: put a TLS proxy in front of it");
        }
        let api_token = match cli.api_token.clone().or_else(|| std::env::var("RIARS_API_TOKEN").ok()) {
            Some(token) if !token.trim().is_empty() => token,
            _ => stored_token(&std::path::Path::new(&cli.db_path).with_file_name("riars_api_token"))?,
        };
        let state = Arc::new(AppState {
            outputs,
            recorder,
            api_token,
            stream: stream.map(Arc::new),
            dj: Some(dj),
            rds: Arc::new(rds),
            schedule_path,
            session: Arc::new(session),
            engine: Arc::new(Mutex::new(engine)),
            library: Arc::new(Mutex::new(library)),
            scheduler: Arc::new(Mutex::new(scheduler)),
            automation: Arc::new(Mutex::new(riars_core::automation::Automation::new())),
            automation_events: tokio::sync::broadcast::channel(64).0,
            analysis: Arc::new(riars_core::analysis::BatchAnalyzer::new()),
        });
        {
            let lookup_state = Arc::downgrade(&state);
            state.engine.lock().map_err(|e| e.to_string())?.set_loudness_lookup(Arc::new(
                move |path| {
                    let state = lookup_state.upgrade()?;
                    let library = state.library.lock().ok()?;
                    
                    library.loudness_by_path(path).ok().flatten()
                },
            ));
        }
        if let Some(recorder) = &state.recorder {
            recorder.set_folder_check(riars_stream::record::library_check(Arc::downgrade(&state.library)));
        }
        let scan_state = Arc::clone(&state);
        tokio::task::spawn_blocking(move || rescan_library(&scan_state.library));
        if !cli.no_resume {
            let resume_state = Arc::clone(&state);
            let path = session_path.clone();
            let resumed = tokio::task::spawn_blocking(move || {
                riars_core::session::resume_from_file(&resume_state.engine, &path)
            })
            .await?;
            if let (Some(config), Some(stream)) = (resumed, &state.stream) {
                if let Err(e) = stream.start(config) {
                    log::warn!("Cannot resume streaming: {e}");
                }
            }
        }
        // A remote server also answers MCP, at /mcp behind the same token: the tools act on
        // the API's own engine, library and services, and the API runs the loops.
        let mcp = cli.remote_profile.then(|| {
            riars_mcp::http::remote_router(Arc::new(riars_mcp::McpState {
                engine: Arc::clone(&state.engine),
                library: Arc::clone(&state.library),
                scheduler: Arc::clone(&state.scheduler),
                stream: state.stream.clone(),
                recorder: state.recorder.clone(),
                rds: Arc::clone(&state.rds),
                schedule_path: state.schedule_path.clone(),
                session: Arc::clone(&state.session),
                automation: Arc::clone(&state.automation),
                analysis: Arc::clone(&state.analysis),
                on_change: None,
            }))
        });
        let result = riars_api::serve(state, addr, &cli.cors_origins, cli.remote_profile, mcp).await;
        if let Some(recorder) = &recorder_at_exit {
            recorder.close();
        }
        result?;
        // The session is saved. Exit now rather than wait for blocking work still running
        // (a library scan, a metadata lookup): that would stretch the stop past its grace.
        std::process::exit(0);
    }

    Ok(())
}

/// The token kept in `path`, generated there (readable by its owner only) the first
/// time. Its path is logged, never the token itself.
fn stored_token(path: &std::path::Path) -> Result<String, Box<dyn std::error::Error>> {
    if let Ok(token) = std::fs::read_to_string(path) {
        let token = token.trim().to_string();
        if !token.is_empty() {
            log::info!("API token: read from {}", path.display());
            return Ok(token);
        }
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    riars_core::session::write_private(path, token.as_bytes())
        .map_err(|e| format!("Cannot save the API token in {}: {e}", path.display()))?;
    log::warn!("No --api-token given; generated one and saved it in {}", path.display());
    Ok(token)
}

/// Pick up files added to the library folders since the last run.
fn rescan_library(library: &Mutex<MediaLibrary>) {
    match riars_core::library::folders::rescan_all(library) {
        Ok(count) => log::info!("{}: {count} {}", t("auto_scanned"), t("tracks_added")),
        Err(e) => log::warn!("{}: {e}", t("scan_failed")),
    }
}
