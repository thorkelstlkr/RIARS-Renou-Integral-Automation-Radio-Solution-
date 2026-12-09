use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};
use riarscast::paths::DataDir;
use riarscast::station::NewStation;
use riarscast::store::Store;
use riarscast::supervisor;

/// RIARSCast: many RIARS stations on one streaming server.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Folder with the list of stations and one folder per station
    #[arg(long, default_value = "riarscast-data", global = true)]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add, list, enable, disable or remove stations
    #[command(subcommand)]
    Station(StationCommand),
    /// Run every enabled station until stopped (Ctrl+C or SIGTERM)
    Run {
        /// The riars-server binary; by default the one next to riarscast
        #[arg(long)]
        riars_server: Option<PathBuf>,
        /// Icecast as host:port: the only server stations may stream to
        #[arg(long, default_value = "127.0.0.1:8000")]
        stream_host: String,
        /// Seconds a station has to stop by itself before it is killed
        #[arg(long, default_value_t = 10)]
        stop_grace: u64,
    },
}

#[derive(Subcommand)]
enum StationCommand {
    /// Add a station (enabled): `riarscast station add radio-1 --name "Radio 1"`
    Add {
        /// Short name for folders and the Icecast mount: a-z, 0-9 and '-'
        slug: String,
        #[arg(long)]
        name: String,
        /// Language of the station's messages: en, es, fr, de, pt or ca
        #[arg(long, default_value = "en")]
        lang: String,
        /// Refuse to add more than this many stations
        #[arg(long, default_value_t = 20)]
        max_stations: usize,
    },
    /// List the stations
    List,
    /// Start a station (also after it was left stopped for failing)
    Enable { slug: String },
    /// Stop a station and keep it stopped
    Disable { slug: String },
    /// Remove a station from the list; its folder and music are kept
    Remove { slug: String },
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    if let Err(e) = run(Cli::parse()) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let data = DataDir::open(&cli.data_dir)?;
    match cli.command {
        Command::Station(command) => station(&data, command),
        Command::Run { riars_server, stream_host, stop_grace } => {
            if !cfg!(target_os = "linux") {
                log::warn!(
                    "RIARSCast is supported on Linux only (docs/riarscast.md). Here it is for development: \
                     if riarscast is killed, its stations keep running, and they are killed rather than stopped. \
                     For a real server, use Linux or the Docker image."
                );
            }
            let riars_server = match riars_server {
                Some(path) => path,
                None => default_riars_server()?,
            };
            // One supervisor per data folder: a second one would start every station twice.
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(data.lock_file())
                .map_err(|e| format!("Cannot open {}: {e}", data.lock_file().display()))?;
            if lock.try_lock().is_err() {
                return Err(format!("Another riarscast run is using {}", data.root().display()));
            }
            if !riars_server.is_file() {
                return Err(format!("riars-server not found at {} (see --riars-server)", riars_server.display()));
            }
            let config = supervisor::Config {
                riars_server,
                data,
                stream_host,
                stop_grace: Duration::from_secs(stop_grace),
            };
            let result = serve(config);
            drop(lock);
            result
        }
    }
}

fn station(data: &DataDir, command: StationCommand) -> Result<(), String> {
    let mut store = Store::open(&data.database().to_string_lossy())?;
    match command {
        StationCommand::Add { slug, name, lang, max_stations } => {
            let station = store.add(&NewStation { slug, name, lang }, max_stations)?;
            data.station(&station.slug)?.create()?;
            println!("Added {} on 127.0.0.1:{}, Icecast mount {}", station.slug, station.port, station.mount());
        }
        StationCommand::List => {
            let stations = store.list()?;
            if stations.is_empty() {
                println!("No stations");
            }
            for s in stations {
                let state = if s.enabled { "enabled" } else { "disabled" };
                println!("{:<32} {:<8} {:>5} {:<3} {:<24} {}", s.slug, state, s.port, s.lang, s.mount(), s.name);
            }
        }
        StationCommand::Enable { slug } => {
            // Off and on again: a supervisor that gave the station up starts it afresh.
            store.set_enabled(&slug, true)?;
            println!("Enabled {slug}");
        }
        StationCommand::Disable { slug } => {
            store.set_enabled(&slug, false)?;
            println!("Disabled {slug}");
        }
        StationCommand::Remove { slug } => {
            store.remove(&slug)?;
            println!("Removed {slug}; its folder is kept: {}", data.station(&slug)?.path().display());
        }
    }
    Ok(())
}

fn default_riars_server() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot find riarscast's folder: {e}"))?;
    let name = if cfg!(windows) { "riars-server.exe" } else { "riars-server" };
    Ok(exe.with_file_name(name))
}

/// The supervisor on its own thread; this one waits for Ctrl+C or SIGTERM.
fn serve(config: supervisor::Config) -> Result<(), String> {
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&shutdown);
    let worker = std::thread::Builder::new()
        .name("riarscast-supervisor".into())
        .spawn(move || supervisor::run(&config, &flag))
        .map_err(|e| format!("Cannot start the supervisor: {e}"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Cannot start: {e}"))?;
    runtime.block_on(async {
        let mut done = tokio::task::spawn_blocking(move || worker.join());
        tokio::select! {
            _ = stop_signal() => {
                log::info!("Stopping");
                shutdown.store(true, Ordering::SeqCst);
                done.await
            }
            joined = &mut done => joined,
        }
    })
    .map_err(|e| format!("The supervisor failed: {e}"))?
    .map_err(|_| "The supervisor panicked".to_string())?
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
