use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};

mod console;
use riarscast::audit::Action;
use riarscast::icecast::{self, Secrets};
use serde_json::json;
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
    /// Users without global rights
    #[command(subcommand)]
    User(UserCommand),
    /// Roles of users in stations
    #[command(subcommand)]
    Role(RoleCommand),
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
        /// Where Icecast checks source passwords (its stream_auth URL points here);
        /// in Docker, an address on the internal network only
        #[arg(long, default_value = "127.0.0.1:31090")]
        auth_listen: String,
        /// The panel and its API (plain HTTP: put a TLS proxy such as Caddy in front)
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: std::net::SocketAddr,
        /// The panel's public origin, like https://radio.example.com; by default
        /// http://localhost:<port> when --listen is a loopback address
        #[arg(long)]
        origin: Option<String>,
        /// The only address whose X-Forwarded-For is believed (Caddy); needed with an
        /// --origin that is not localhost
        #[arg(long)]
        trusted_proxy: Option<std::net::IpAddr>,
        /// The built panel (index.html, app.js, app.css); by default riarscast-web/dist
        /// next to riarscast. Without it the API still works
        #[arg(long)]
        panel_dir: Option<PathBuf>,
        /// The built console (web-console/dist), shown at /station/<short-name>; by default
        /// web-console/dist next to riarscast. Without it the panel works as before
        #[arg(long)]
        console_dir: Option<PathBuf>,
        /// The most stations an administrator can create from the panel
        #[arg(long, default_value_t = 20)]
        max_stations: usize,
        /// Run each station as its own system user, from this uid up (Linux only; needs
        /// CAP_SETUID, CAP_SETGID, CAP_CHOWN and CAP_KILL). See docs/riarscast-1f.md
        #[arg(long)]
        station_users: Option<u32>,
        /// The largest file a user may upload, in MB
        #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
        upload_max_mb: u64,
        /// How much music each station may hold in its media folder, in GB
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
        station_quota_gb: u64,
        /// Days the audit log is kept; 0 keeps it all (docs/riarscast-2a.md)
        #[arg(long, default_value_t = 365, value_parser = clap::value_parser!(u32).range(0..=3650))]
        audit_keep_days: u32,
        /// Take remote DJs here, in plain text: put a TLS proxy in front. With
        /// --trusted-proxy only that address may connect, and it must send the PROXY
        /// protocol v1 line. Without this option there are no remote DJs
        #[arg(long)]
        dj_listen: Option<std::net::SocketAddr>,
        /// Where the stations hear their DJ; a loopback address
        #[arg(long, default_value = "127.0.0.1:31091")]
        dj_feed_listen: std::net::SocketAddr,
        /// The port DJs connect to from outside, as the panel shows it
        #[arg(long, default_value_t = 8010, value_parser = clap::value_parser!(u16).range(1..))]
        dj_public_port: u16,
        /// Find each listener's country in this DB-IP or MaxMind country base (.mmdb) and
        /// download nothing. By default DB-IP's free base is downloaded into the data folder
        /// once a month (docs/riarscast-stats-3.md)
        #[arg(long, conflicts_with = "no_country")]
        country_db: Option<PathBuf>,
        /// Do not look up the listeners' country, and download no base
        #[arg(long)]
        no_country: bool,
    },
    /// Receive one upload on standard input and keep it if it is audio (run by `run`,
    /// as the station's user; docs/riarscast-1g.md)
    #[command(hide = true)]
    CheckUpload {
        #[arg(long)]
        media: PathBuf,
        #[arg(long)]
        name: String,
        /// A folder inside media, from the outside in; made if it is missing
        #[arg(long = "folder")]
        folders: Vec<String>,
        #[arg(long)]
        size: u64,
        #[arg(long)]
        quota: u64,
        /// For `station import`: leave a file already there as it is
        #[arg(long)]
        import: bool,
    },
    /// Write, list, read or delete a station's recorded shows (run by `run`, as the
    /// station's user; docs/riarscast-3b.md)
    #[command(hide = true)]
    Recordings {
        /// The station's folder
        dir: PathBuf,
        #[command(subcommand)]
        task: riarscast::recordings::Task,
    },
    /// Keep, read or delete the audio of a station's podcasts (run by `run`, as the
    /// station's user; docs/riarscast-podcasts.md)
    #[command(hide = true)]
    Podcasts {
        /// The station's folder
        dir: PathBuf,
        #[command(subcommand)]
        task: riarscast::podcasts::Task,
    },
    /// Write an encrypted backup of the accounts and the stations, without their music,
    /// while they run (docs/riarscast-2e.md)
    Backup {
        /// The new file, or - for standard output
        file: PathBuf,
        /// Take the passphrase from the first line of this file instead of asking for it
        #[arg(long)]
        passphrase_file: Option<PathBuf>,
    },
    /// Put a backup back; riarscast must be stopped
    Restore {
        /// The backup, or - for standard input
        file: PathBuf,
        /// Replace the users and stations already here; their state is kept in a backup
        /// with the same passphrase
        #[arg(long)]
        replace: bool,
        #[arg(long)]
        passphrase_file: Option<PathBuf>,
    },
    /// One station's part of a backup (run by `backup`, as the station's user)
    #[command(hide = true)]
    PackStation { dir: PathBuf },
    /// One station's part of a restore (run by `restore`, as the station's user)
    #[command(hide = true)]
    UnpackStation { dir: PathBuf },
    /// Clear a user's sign-in delays, from every address and device
    Unlock { username: String },
    /// Create an administrator: password, TOTP and recovery codes, asked on the console
    CreateAdmin { username: String },
    /// Set a new password for a user and close their sessions
    ResetPassword { username: String },
    /// Give a user a new TOTP and recovery codes and close their sessions
    ResetTotp { username: String },
    /// Write icecast.xml for the shared Icecast (owner-only file; edits are lost)
    IcecastConfig {
        /// The file to write
        #[arg(long)]
        out: PathBuf,
        /// Public host name of the server
        #[arg(long, default_value = "localhost")]
        hostname: String,
        /// Address Icecast listens on
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,
        #[arg(long, default_value_t = 8000)]
        port: u16,
        /// How Icecast reaches `riarscast run --auth-listen`
        #[arg(long, default_value = "http://127.0.0.1:31090")]
        auth_base: String,
        #[arg(long, default_value_t = 1000)]
        max_listeners: u32,
        #[arg(long, default_value_t = 500)]
        max_sources: u32,
        /// Icecast's own files (web/ and admin/)
        #[arg(long, default_value = "/usr/share/icecast2")]
        share_dir: String,
        #[arg(long, default_value = "/var/log/icecast2")]
        log_dir: String,
        /// The proxy in front of the listeners, whose X-Forwarded-For Icecast believes
        #[arg(long)]
        trusted_proxy: Option<std::net::IpAddr>,
    },
}

#[derive(Subcommand)]
enum UserCommand {
    /// Create a user without global rights (password, TOTP and recovery codes)
    Add { username: String },
}

#[derive(Subcommand)]
enum RoleCommand {
    /// Give a user a role in a station: manager, viewer, dj or a custom one (closes their sessions)
    Grant { username: String, station: String, role: String },
    /// Take a user's role in a station (closes their sessions)
    Revoke { username: String, station: String },
    /// List the roles, of one station or of all
    List { station: Option<String> },
}

#[derive(Subcommand)]
enum StationCommand {
    /// Add a station (enabled): `riarscast station add radio-1 --name "Radio 1"`
    Add {
        /// Short name for folders and the Icecast mount: a-z, 0-9 and '-'
        slug: String,
        #[arg(long)]
        name: String,
        /// Language of the station's messages: a code such as en, es, pt-BR or zh-CN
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
    /// Show where a station may send RDS, or set it: `riarscast station rds-hosts radio-1
    /// 192.168.1.20:7000`. A running station restarts with the new list.
    RdsHosts {
        slug: String,
        /// Encoders, as host:port; the list given replaces the old one
        #[arg(conflicts_with = "none")]
        hosts: Vec<String>,
        /// Leave the station without any
        #[arg(long)]
        none: bool,
    },
    /// Bring in the music and the playlists of an AzuraCast station from a folder of this
    /// server, while `run` runs the station: its music in media/ and its playlists
    /// exported as M3U or PLS next to it. It can run again: what is there is left alone
    Import {
        slug: String,
        /// The folder; riarscast only reads it
        folder: PathBuf,
        /// Say what would be brought in and change nothing
        #[arg(long)]
        dry_run: bool,
        /// The largest file taken, in MB (as `run --upload-max-mb`)
        #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
        max_mb: u64,
        /// How much music the station may hold, in GB (as `run --station-quota-gb`)
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=1_000_000))]
        quota_gb: u64,
    },
    /// Give the station a new Icecast source password and restart it if it runs
    NewSourcePassword { slug: String },
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();
    // Before the data folder is opened: this runs as the station's user, who cannot.
    if let Command::CheckUpload { media, name, folders, size, quota, import } = &cli.command {
        let job = riarscast::upload::Job {
            media: media.clone(),
            name: name.clone(),
            folders: folders.clone(),
            size: *size,
            quota: *quota,
            import: *import,
        };
        std::process::exit(riarscast::upload::run_check(&job));
    }
    match &cli.command {
        Command::Recordings { dir, task } => std::process::exit(riarscast::recordings::run_helper(dir, task)),
        Command::Podcasts { dir, task } => std::process::exit(riarscast::podcasts::run_helper(dir, task)),
        Command::PackStation { dir } => std::process::exit(riarscast::backup::station::run_helper(dir, false)),
        Command::UnpackStation { dir } => std::process::exit(riarscast::backup::station::run_helper(dir, true)),
        _ => {}
    }
    if let Err(e) = run(cli) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let data = DataDir::open(&cli.data_dir)?;
    match cli.command {
        Command::Station(command) => station(&data, command),
        Command::User(UserCommand::Add { username }) => {
            console::add_user(&data, &username)?;
            console::audit(&data, Action::ConsoleUserAdd, None, json!({ "username": username }));
            Ok(())
        }
        Command::Role(RoleCommand::Grant { username, station, role }) => {
            console::role_grant(&data, &username, &station, &role)?;
            console::audit(&data, Action::ConsoleRoleGrant, Some(&station), json!({ "username": username, "role": role }));
            Ok(())
        }
        Command::Role(RoleCommand::Revoke { username, station }) => {
            console::role_revoke(&data, &username, &station)?;
            console::audit(&data, Action::ConsoleRoleRevoke, Some(&station), json!({ "username": username }));
            Ok(())
        }
        Command::Role(RoleCommand::List { station }) => console::role_list(&data, station.as_deref()),
        Command::CreateAdmin { username } => {
            console::create_admin(&data, &username)?;
            console::audit(&data, Action::ConsoleCreateAdmin, None, json!({ "username": username }));
            Ok(())
        }
        Command::ResetPassword { username } => {
            console::reset_password(&data, &username)?;
            console::audit(&data, Action::ConsoleResetPassword, None, json!({ "username": username }));
            Ok(())
        }
        Command::ResetTotp { username } => {
            console::reset_totp(&data, &username)?;
            console::audit(&data, Action::ConsoleResetTotp, None, json!({ "username": username }));
            Ok(())
        }
        Command::Unlock { username } => {
            console::unlock(&data, &username)?;
            console::audit(&data, Action::ConsoleUnlock, None, json!({ "username": username }));
            Ok(())
        }
        Command::Backup { file, passphrase_file } => console::backup(&data, &file, passphrase_file.as_deref()),
        Command::Restore { file, replace, passphrase_file } => {
            console::restore(&data, &file, passphrase_file.as_deref(), replace)
        }
        Command::CheckUpload { .. }
        | Command::Recordings { .. }
        | Command::Podcasts { .. }
        | Command::PackStation { .. }
        | Command::UnpackStation { .. } => {
            Err("This command runs before the data folder is opened".to_string())
        }
        Command::IcecastConfig {
            out,
            hostname,
            bind,
            port,
            auth_base,
            max_listeners,
            max_sources,
            share_dir,
            log_dir,
            trusted_proxy,
        } => {
            let secrets = Secrets::load_or_create(&data)?;
            let options = icecast::Options {
                hostname,
                bind_address: bind,
                port,
                auth_base,
                max_listeners,
                max_sources,
                share_dir,
                log_dir,
                trusted_proxy,
            };
            icecast::write_config(&out, &icecast::render(&options, &secrets)?)?;
            println!("Wrote {}", out.display());
            Ok(())
        }
        Command::Run {
            riars_server,
            stream_host,
            stop_grace,
            auth_listen,
            listen,
            origin,
            trusted_proxy,
            panel_dir,
            console_dir,
            max_stations,
            station_users,
            upload_max_mb,
            station_quota_gb,
            audit_keep_days,
            dj_listen,
            dj_feed_listen,
            dj_public_port,
            country_db,
            no_country,
        } => {
            let station_users = match station_users {
                Some(first) => Some(prepare_station_users(first, &data)?),
                None => None,
            };
            let mut panel = panel_options(listen, origin, trusted_proxy)?;
            panel.files = load_panel(panel_dir);
            panel.console = load_console(console_dir);
            panel.max_stations = max_stations;
            panel.upload_max = upload_max_mb * 1024 * 1024;
            panel.quota = station_quota_gb * 1024 * 1024 * 1024;
            panel.audit_keep_days = audit_keep_days;
            panel.countries = match (no_country, country_db) {
                (true, _) => None,
                (false, Some(path)) => Some(riarscast::country::Source::File(path)),
                (false, None) => Some(riarscast::country::Source::Download(data.root().to_path_buf())),
            };
            let dj = match dj_listen {
                Some(listen) => Some(DjOptions::new(listen, dj_feed_listen, dj_public_port, trusted_proxy)?),
                None => None,
            };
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
            riarscast::stream::split_host(&stream_host)?;
            let config = supervisor::Config {
                riars_server,
                data,
                stream_host,
                stop_grace: Duration::from_secs(stop_grace),
                running: supervisor::Running::default(),
                station_users,
                dj: dj.as_ref().map(|dj| dj.hub.clone()),
            };
            let secret = Secrets::load_or_create(&config.data)?.auth_secret;
            let result = serve(config, &auth_listen, secret, panel, dj);
            drop(lock);
            result
        }
    }
}

/// Before anything else with `--station-users` (docs/riarscast-1f.md): check the range
/// and the capabilities, make everything RIARSCast creates from now on owner-only, and
/// let the stations cross the data folder to reach their own.
#[cfg(target_os = "linux")]
fn prepare_station_users(first: u32, data: &DataDir) -> Result<riarscast::users::StationUsers, String> {
    let (uid, gid) = riarscast::users::own_ids();
    let users = riarscast::users::StationUsers::new(first, uid, gid)?;
    riarscast::users::check_capabilities()?;
    // SAFETY: umask only sets this process's file mode mask and cannot fail.
    unsafe {
        libc::umask(0o077);
    }
    riarscast::paths::open_to_station_users(data.root())?;
    Ok(users)
}

#[cfg(not(target_os = "linux"))]
fn prepare_station_users(_first: u32, _data: &DataDir) -> Result<riarscast::users::StationUsers, String> {
    Err("--station-users works on Linux only".to_string())
}

fn station(data: &DataDir, command: StationCommand) -> Result<(), String> {
    let mut store = Store::open(&data.database().to_string_lossy())?;
    match command {
        StationCommand::Add { slug, name, lang, max_stations } => {
            let station = store.add(&NewStation { slug, name, lang }, max_stations)?;
            let dir = data.station(&station.slug)?;
            dir.create()?;
            dir.source_password()?;
            println!("Added {} on 127.0.0.1:{}, Icecast mount {}", station.slug, station.port, station.mount());
            console::audit(data, Action::ConsoleStationAdd, Some(&station.slug), json!({}));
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
            console::audit(data, Action::ConsoleStationEnable, Some(&slug), json!({}));
        }
        StationCommand::Disable { slug } => {
            store.set_enabled(&slug, false)?;
            println!("Disabled {slug}");
            console::audit(data, Action::ConsoleStationDisable, Some(&slug), json!({}));
        }
        StationCommand::RdsHosts { slug, hosts, none } => {
            let missing = || format!("No station \"{slug}\"");
            if hosts.is_empty() && !none {
                for host in store.rds_hosts(&slug)?.ok_or_else(missing)? {
                    println!("{host}");
                }
                return Ok(());
            }
            let hosts = riarscast::store::rds::read_hosts(&hosts)?;
            if store.set_rds_hosts(&slug, &hosts)?.ok_or_else(missing)? {
                println!("{slug} may send RDS to {} destinations; a running station restarts with them", hosts.len());
                console::audit(data, Action::ConsoleRdsHosts, Some(&slug), json!({ "hosts": hosts.join(" ") }));
            }
        }
        StationCommand::Import { slug, folder, dry_run, max_mb, quota_gb } => {
            let station = store.get(&slug)?.ok_or_else(|| format!("No station \"{slug}\""))?;
            drop(store);
            let options = riarscast::import::Options {
                helper: own_binary()?,
                max_file: max_mb * 1024 * 1024,
                quota: quota_gb * 1024 * 1024 * 1024,
                dry_run,
            };
            let (done, result) = riarscast::import::run(data, &station, &folder, &options);
            if done.any() && !dry_run {
                let detail = json!({ "files": done.imported, "refused": done.refused, "playlists": done.lists });
                console::audit(data, Action::ConsoleStationImport, Some(&slug), detail);
            }
            result?;
        }
        StationCommand::NewSourcePassword { slug } => {
            if store.get(&slug)?.is_none() {
                return Err(format!("No station \"{slug}\""));
            }
            data.station(&slug)?.new_source_password()?;
            store.request_restart(&slug)?;
            println!("New source password for {slug}; a running station restarts with it");
            console::audit(data, Action::ConsoleSourcePassword, Some(&slug), json!({}));
        }
        StationCommand::Remove { slug } => {
            store.remove(&slug)?;
            println!("Removed {slug}; its folder is kept: {}", data.station(&slug)?.path().display());
            console::audit(data, Action::ConsoleStationRemove, Some(&slug), json!({}));
        }
    }
    Ok(())
}

/// For the commands riarscast runs as a station's user.
fn own_binary() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Cannot find riarscast's own binary: {e}"))
}

fn default_riars_server() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Cannot find riarscast's folder: {e}"))?;
    let name = if cfg!(windows) { "riars-server.exe" } else { "riars-server" };
    Ok(exe.with_file_name(name))
}

/// Where the panel listens and who may call it (docs/riarscast-1e.md, "Dónde escucha").
struct PanelOptions {
    listen: std::net::SocketAddr,
    origin: String,
    trusted_proxy: Option<std::net::IpAddr>,
    files: Option<riarscast::web::panel::Panel>,
    console: Option<riarscast::web::console::Console>,
    max_stations: usize,
    /// `--upload-max-mb` and `--station-quota-gb`, in bytes.
    upload_max: u64,
    quota: u64,
    audit_keep_days: u32,
    countries: Option<riarscast::country::Source>,
}

/// Remote DJs (docs/riarscast-2c2.md).
struct DjOptions {
    listen: std::net::SocketAddr,
    public_port: u16,
    hub: riarscast::dj::Hub,
}

impl DjOptions {
    fn new(
        listen: std::net::SocketAddr,
        feed: std::net::SocketAddr,
        public_port: u16,
        trusted_proxy: Option<std::net::IpAddr>,
    ) -> Result<Self, String> {
        if !listen.ip().is_loopback() && trusted_proxy.is_none() {
            return Err("--dj-listen is not a loopback address: give --trusted-proxy, the address of the TLS proxy, \
                 or the DJs' passwords would cross the network in the clear"
                .to_string());
        }
        if !feed.ip().is_loopback() {
            return Err("--dj-feed-listen must be a loopback address".to_string());
        }
        Ok(Self { listen, public_port, hub: riarscast::dj::Hub::new(feed)? })
    }
}

/// The console's files, or `None` with a warning: the panel works without them.
fn load_console(dir: Option<PathBuf>) -> Option<riarscast::web::console::Console> {
    let dir = match dir {
        Some(dir) => dir,
        None => std::env::current_exe().ok()?.with_file_name("web-console").join("dist"),
    };
    riarscast::web::console::Console::load(&dir)
        .map_err(|e| log::warn!("No console at {} ({e}); the panel works without it (see --console-dir)", dir.display()))
        .ok()
}

/// The panel's files, or `None` with a warning: the API works without them.
fn load_panel(dir: Option<PathBuf>) -> Option<riarscast::web::panel::Panel> {
    let dir = match dir {
        Some(dir) => dir,
        None => match std::env::current_exe() {
            Ok(exe) => exe.with_file_name("riarscast-web").join("dist"),
            Err(e) => {
                log::warn!("No panel: cannot find riarscast's folder: {e}");
                return None;
            }
        },
    };
    match riarscast::web::panel::Panel::load(&dir) {
        Ok(panel) => Some(panel),
        Err(e) => {
            log::warn!("No panel at {} ({e}); the API works without it (see --panel-dir)", dir.display());
            None
        }
    }
}

fn panel_options(
    listen: std::net::SocketAddr,
    origin: Option<String>,
    trusted_proxy: Option<std::net::IpAddr>,
) -> Result<PanelOptions, String> {
    let origin = match origin {
        Some(origin) => origin,
        None if listen.ip().is_loopback() => format!("http://localhost:{}", listen.port()),
        None => return Err("--listen is not a loopback address: give the panel's public --origin".to_string()),
    };
    let (origin, localhost) = riarscast::web::parse_origin(&origin)?;
    if !localhost {
        if !origin.starts_with("https://") {
            return Err(format!("--origin {origin} must use https: browsers drop the session cookie otherwise"));
        }
        if trusted_proxy.is_none() {
            return Err(
                "--origin is not localhost: give --trusted-proxy, the address of the TLS proxy, or every \
                 client would share its limits"
                    .to_string(),
            );
        }
    }
    Ok(PanelOptions { listen, origin, trusted_proxy, files: None, console: None, max_stations: 20, upload_max: 0, quota: 0, audit_keep_days: 365, countries: None })
}

/// The supervisor on its own thread; this one serves the panel and Icecast's auth route
/// and waits for Ctrl+C or SIGTERM.
fn serve(
    config: supervisor::Config,
    auth_listen: &str,
    secret: String,
    panel: PanelOptions,
    dj: Option<DjOptions>,
) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| format!("Cannot start: {e}"))?;
    let store = Arc::new(std::sync::Mutex::new(Store::open(&config.data.database().to_string_lossy())?));
    let login_key = config.data.login_key()?;
    riarscast::accounts::password::warm_up();
    let proxy = riarscast::proxy::ProxyState::new(
        Arc::clone(&store),
        config.data.clone(),
        config.running.clone(),
        riarscast::proxy::Limits::default(),
    );
    let mut web_state = riarscast::web::WebState::new(
        Arc::clone(&store),
        config.running.clone(),
        proxy,
        panel.origin.clone(),
        panel.trusted_proxy,
        login_key,
        riarscast::web::WebOptions {
            max_stations: panel.max_stations,
            audit_keep_days: panel.audit_keep_days,
            ..riarscast::web::WebOptions::default()
        },
        panel.files,
    )
    .with_uploads(riarscast::web::uploads::Uploads::new(
        own_binary()?,
        config.data.clone(),
        config.station_users,
        panel.upload_max,
        panel.quota,
    ))
    .with_backups(riarscast::web::backups::Backups {
        helper: own_binary()?,
        data: config.data.clone(),
    });
    // Icecast's admin password: only to read who listens (docs/riarscast-stats-1.md).
    let admin_password = Secrets::load_or_create(&config.data)?.admin_password;
    web_state = web_state.with_icecast(config.stream_host.clone(), admin_password);
    if let Some(source) = panel.countries {
        web_state = web_state.with_countries(source);
    }
    if let Some(console) = panel.console {
        web_state = web_state.with_console(console);
    }
    let (dj_stop, dj_signal) = tokio::sync::watch::channel(false);
    let mut studio = None;
    if let Some(dj) = &dj {
        let ready = riarscast::dj::studio::Studio {
            hub: dj.hub.clone(),
            store,
            data: config.data.clone(),
            running: config.running.clone(),
            recorder: Some(riarscast::recordings::Tool {
                helper: own_binary()?,
                data: config.data.clone(),
                station_users: config.station_users,
                quota: panel.quota,
            }),
            now: || riarscast::store::now_secs().unwrap_or(0),
            recheck: Duration::from_secs(5),
        };
        studio = Some(ready.clone());
        web_state = web_state.with_dj(riarscast::web::djs::DjPanel {
            host: riarscast::web::origin_host(&panel.origin).to_string(),
            port: dj.public_port,
            tls: panel.origin.starts_with("https://"),
            studio: ready,
            stop: dj_signal.clone(),
        });
    }
    let web_listener = runtime
        .block_on(tokio::net::TcpListener::bind(panel.listen))
        .map_err(|e| format!("Cannot listen on {} for the panel: {e}", panel.listen))?;
    log::info!("Panel on {} for {}", panel.listen, panel.origin);
    let (web_stop, web_signal) = tokio::sync::watch::channel(false);
    let web = runtime.spawn(async move {
        if let Err(e) = riarscast::web::serve(web_listener, web_state, web_signal).await {
            log::error!("{e}");
        }
    });
    let mut dj_tasks = Vec::new();
    if let (Some(dj), Some(studio)) = (dj, studio) {
        let bind = |addr: std::net::SocketAddr| {
            runtime
                .block_on(tokio::net::TcpListener::bind(addr))
                .map_err(|e| format!("Cannot listen on {addr} for the DJs: {e}"))
        };
        let (listener, feed) = (bind(dj.listen)?, bind(dj.hub.feed_addr())?);
        log::info!("Remote DJs on {}, for the stations on {}", dj.listen, dj.hub.feed_addr());
        let ingress = riarscast::dj::ingress::Ingress { studio, trusted_proxy: panel.trusted_proxy };
        dj_tasks.push(runtime.spawn(riarscast::dj::ingress::serve(listener, ingress, dj_signal.clone())));
        dj_tasks.push(runtime.spawn(riarscast::dj::feed::serve(feed, dj.hub, dj_signal)));
    }
    // Bound before any station starts, so a busy port stops RIARSCast at once.
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(auth_listen))
        .map_err(|e| format!("Cannot listen on {auth_listen} for Icecast: {e}"))?;
    log::info!("Icecast source checks on {auth_listen}");
    let auth_stop = Arc::new(tokio::sync::Notify::new());
    let auth_signal = Arc::clone(&auth_stop);
    let auth_data = config.data.clone();
    let auth = runtime.spawn(async move {
        if let Err(e) = riarscast::auth::serve(listener, auth_data, secret, async move { auth_signal.notified().await }).await {
            log::error!("Icecast source checks stopped: {e}");
        }
    });
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&shutdown);
    let worker = std::thread::Builder::new()
        .name("riarscast-supervisor".into())
        .spawn(move || supervisor::run(&config, &flag))
        .map_err(|e| format!("Cannot start the supervisor: {e}"))?;
    runtime.block_on(async {
        let mut done = tokio::task::spawn_blocking(move || worker.join());
        let joined = tokio::select! {
            _ = stop_signal() => {
                log::info!("Stopping");
                // The DJs first, so the log says when each one left: those of the panel too.
                let _ = dj_stop.send(true);
                // The panel, with its open connections (WebSockets too) given 2 s.
                let _ = web_stop.send(true);
                let _ = tokio::time::timeout(Duration::from_secs(2), web).await;
                for task in dj_tasks {
                    let _ = tokio::time::timeout(Duration::from_secs(3), task).await;
                }
                shutdown.store(true, Ordering::SeqCst);
                done.await
            }
            joined = &mut done => joined,
        };
        // After the stations: they keep their Icecast connection until they stop.
        auth_stop.notify_one();
        // An idle keep-alive connection from Icecast must not hold up the exit.
        let _ = tokio::time::timeout(Duration::from_secs(2), auth).await;
        joined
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
