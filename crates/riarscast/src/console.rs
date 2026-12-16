//! Account commands on the console: `create-admin`, `reset-password`, `reset-totp`
//! (docs/riarscast-1c.md). Questions go to stderr; stdout carries only what the user
//! must keep (`secret:`, `uri:` and the recovery codes). On a terminal, passwords are
//! read without echo and each question allows 3 tries; with redirected input, one line
//! per question and no second try.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

use riarscast::accounts::users::{validate_username, NewUser};
use riarscast::audit::{Action, Actor, Entry, Outcome};
use riarscast::accounts::{password, recovery, totp};
use riarscast::backup;
use riarscast::paths::DataDir;
use riarscast::store::Store;

const TRIES: usize = 3;

struct Console {
    tty: bool,
}

impl Console {
    fn new() -> Self {
        Self { tty: std::io::stdin().is_terminal() }
    }

    fn tries(&self) -> usize {
        if self.tty {
            TRIES
        } else {
            1
        }
    }

    /// On a terminal, say why before asking again; otherwise the final error says it.
    fn retry_note(&self, why: &str) {
        if self.tty {
            eprintln!("{why}");
        }
    }

    fn line(&self, prompt: &str) -> Result<String, String> {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let read = std::io::stdin().lock().read_line(&mut line).map_err(|e| format!("Cannot read the input: {e}"))?;
        if read == 0 {
            return Err("Unexpected end of input".to_string());
        }
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    }

    fn secret(&self, prompt: &str) -> Result<String, String> {
        if self.tty {
            rpassword::prompt_password(prompt).map_err(|e| format!("Cannot read the password: {e}"))
        } else {
            self.line(prompt)
        }
    }

    /// A new password that meets the policy, typed twice; NFC-normalized.
    fn new_password(&self, username: &str) -> Result<String, String> {
        let mut last = String::new();
        for _ in 0..self.tries() {
            let first = password::normalize(&self.secret("New password: ")?);
            if let Err(e) = password::check_policy(username, &first) {
                self.retry_note(&e);
                last = e;
                continue;
            }
            let again = password::normalize(&self.secret("Repeat the password: ")?);
            if again != first {
                last = "The passwords do not match".to_string();
                self.retry_note(&last);
                continue;
            }
            return Ok(first);
        }
        Err(last)
    }

    /// Show a new TOTP secret and read a code from the user's app; returns the secret
    /// and the step the code confirmed.
    fn new_totp(&self, username: &str) -> Result<(String, i64), String> {
        let secret = totp::new_secret()?;
        eprintln!("Add this account to your authenticator app (the URI works as a QR code):");
        println!("secret: {secret}");
        println!("uri: {}", totp::uri(username, &secret));
        std::io::stdout().flush().map_err(|e| format!("Cannot write: {e}"))?;
        for _ in 0..self.tries() {
            let code = self.line("Code from the app: ")?;
            let now = riarscast::store::now_secs()?;
            match totp::check(&secret, code.trim(), now as u64, 0) {
                Some(step) => return Ok((secret, step as i64)),
                None => self.retry_note("That code is not right"),
            }
        }
        Err("No valid code; nothing was changed".to_string())
    }
}

/// New recovery codes: shown on stdout, returned as hashes to store.
fn show_recovery_codes() -> Result<Vec<String>, String> {
    let codes = recovery::new_codes()?;
    eprintln!("Recovery codes: each works once if the app is lost. Keep them somewhere safe:");
    for code in &codes {
        println!("{code}");
    }
    let _ = std::io::stdout().flush();
    codes
        .iter()
        .map(|c| recovery::normalize(c).map(|n| recovery::hash_code(&n)).ok_or_else(|| "Bad recovery code".to_string()))
        .collect()
}

fn open(data: &DataDir) -> Result<Store, String> {
    Store::open(&data.database().to_string_lossy())
}

/// An audit line for a console command that changed something (docs/riarscast-2a.md).
/// The command is already done: a failure here is only reported.
pub fn audit(data: &DataDir, action: Action, station: Option<&str>, detail: serde_json::Value) {
    match open(data) {
        Ok(store) => {
            let mut entry = Entry::new(Actor::Console, action, Outcome::Ok).detail(detail);
            entry.station = station.map(str::to_string);
            riarscast::audit::record(&store, &entry, riarscast::store::now_secs().unwrap_or(0));
        }
        Err(e) => log::error!("Audit: {} not written: {e}", action.as_str()),
    }
}

pub fn create_admin(data: &DataDir, username: &str) -> Result<(), String> {
    new_user(data, username, true)?;
    eprintln!("Administrator {username} created");
    Ok(())
}

/// A user without global rights; roles per station come with `role grant`.
pub fn add_user(data: &DataDir, username: &str) -> Result<(), String> {
    new_user(data, username, false)?;
    eprintln!("User {username} created");
    Ok(())
}

/// Password, TOTP and recovery codes asked on the console; every user has TOTP.
fn new_user(data: &DataDir, username: &str, is_admin: bool) -> Result<(), String> {
    validate_username(username)?;
    let mut store = open(data)?;
    if store.get_user(username)?.is_some() {
        return Err(format!("User \"{username}\" already exists"));
    }
    let console = Console::new();
    let password = console.new_password(username)?;
    let password_hash = password::hash(&password)?;
    let (secret, step) = console.new_totp(username)?;
    let recovery_hashes = show_recovery_codes()?;
    let new = NewUser {
        username: username.to_string(),
        password_hash,
        is_admin,
        totp_secret: Some(secret),
        totp_step: step,
        recovery_hashes,
    };
    store
        .create_user(&new, riarscast::store::now_secs()?)
        .map_err(|e| format!("{e}; the codes shown above are not valid"))?;
    Ok(())
}

pub fn role_grant(data: &DataDir, username: &str, slug: &str, role: &str) -> Result<(), String> {
    open(data)?.set_station_role(username, slug, role)?;
    eprintln!("{username} is now {role} of {slug}; their sessions were closed");
    Ok(())
}

pub fn role_revoke(data: &DataDir, username: &str, slug: &str) -> Result<(), String> {
    if !open(data)?.remove_station_role(username, slug)? {
        return Err(format!("\"{username}\" has no role in \"{slug}\""));
    }
    eprintln!("Role of {username} in {slug} removed; their sessions were closed");
    Ok(())
}

pub fn role_list(data: &DataDir, slug: Option<&str>) -> Result<(), String> {
    let roles = open(data)?.station_roles(slug)?;
    if roles.is_empty() {
        eprintln!("No roles");
    }
    for (user, station, role) in roles {
        println!("{user}\t{station}\t{role}");
    }
    Ok(())
}

pub fn unlock(data: &DataDir, username: &str) -> Result<(), String> {
    let store = open(data)?;
    store.unlock(&data.login_key()?, username)?;
    eprintln!("Sign-in delays of {} cleared", username.escape_debug());
    Ok(())
}

pub fn reset_password(data: &DataDir, username: &str) -> Result<(), String> {
    let mut store = open(data)?;
    if store.get_user(username)?.is_none() {
        return Err(format!("No user \"{username}\""));
    }
    let password = Console::new().new_password(username)?;
    store.set_password(username, &password::hash(&password)?)?;
    store.unlock(&data.login_key()?, username)?;
    eprintln!("Password of {username} changed; their sessions were closed");
    Ok(())
}

pub fn reset_totp(data: &DataDir, username: &str) -> Result<(), String> {
    let mut store = open(data)?;
    if store.get_user(username)?.is_none() {
        return Err(format!("No user \"{username}\""));
    }
    let (secret, step) = Console::new().new_totp(username)?;
    let recovery_hashes = show_recovery_codes()?;
    store
        .set_totp(username, &secret, step, &recovery_hashes)
        .map_err(|e| format!("{e}; the codes shown above are not valid"))?;
    store.unlock(&data.login_key()?, username)?;
    eprintln!("TOTP of {username} replaced; their sessions were closed");
    Ok(())
}

/// The passphrase of a backup: the first line of `file`, or asked on the terminal, or
/// one line of the standard input when that is neither a terminal nor the backup.
fn passphrase(file: Option<&Path>, stdin_is_backup: bool, new: bool) -> Result<String, String> {
    let console = Console::new();
    if let Some(path) = file {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        return Ok(text.lines().next().unwrap_or("").to_string());
    }
    if !console.tty && !stdin_is_backup {
        return console.line("Passphrase of the backup: ");
    }
    // Asked on the terminal itself, even when the standard input is the backup.
    let ask = |prompt: &str| {
        rpassword::prompt_password(prompt).map_err(|e| format!("Cannot ask for the passphrase ({e}): give --passphrase-file"))
    };
    let first = ask("Passphrase of the backup: ")?;
    if new {
        backup::check_passphrase(&first)?;
        if ask("Repeat the passphrase: ")? != first {
            return Err("The passphrases do not match".to_string());
        }
    }
    Ok(first)
}

fn is_standard(file: &Path) -> bool {
    file.as_os_str() == "-"
}

pub fn backup(data: &DataDir, file: &Path, passphrase_file: Option<&Path>) -> Result<(), String> {
    if !data.database().exists() {
        return Err(format!("There is nothing to back up in {}", data.root().display()));
    }
    let to_stdout = is_standard(file);
    if to_stdout && std::io::stdout().is_terminal() {
        return Err("The backup is not text: send it to a file".to_string());
    }
    let passphrase = backup::check_passphrase(&passphrase(passphrase_file, false, true)?)?;
    let helper = crate::own_binary()?;
    let summary = if to_stdout {
        backup::create(data, &helper, &passphrase, std::io::stdout().lock())?.1
    } else {
        let out = backup::create_private(file)?;
        let made = backup::create(data, &helper, &passphrase, out)
            .and_then(|(out, summary)| out.sync_all().map(|()| summary).map_err(|e| format!("Cannot write {}: {e}", file.display())));
        if made.is_err() {
            let _ = std::fs::remove_file(file);
        }
        made?
    };
    audit(data, Action::ConsoleBackup, None, serde_json::json!({ "stations": summary.stations }));
    eprintln!("Backup of {} stations done. The music is not in it; without the passphrase it cannot be opened", summary.stations);
    Ok(())
}

pub fn restore(data: &DataDir, file: &Path, passphrase_file: Option<&Path>, replace: bool) -> Result<(), String> {
    let from_stdin = is_standard(file);
    let helper = crate::own_binary()?;
    let input: Box<dyn std::io::Read> = if from_stdin {
        Box::new(std::io::stdin().lock())
    } else {
        Box::new(std::fs::File::open(file).map_err(|e| format!("Cannot open {}: {e}", file.display()))?)
    };
    let passphrase = passphrase(passphrase_file, from_stdin, false)?;
    let summary = backup::restore(data, &helper, &passphrase, input, replace)?;
    audit(data, Action::ConsoleRestore, None, serde_json::json!({ "stations": summary.stations }));
    eprintln!("Restored {} stations. Everybody has to sign in again", summary.stations);
    if let Some(previous) = summary.previous {
        eprintln!("The state before it is in {}, with the same passphrase", previous.display());
    }
    Ok(())
}
