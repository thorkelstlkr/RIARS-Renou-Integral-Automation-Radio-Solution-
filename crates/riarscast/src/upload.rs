//! Music uploads (docs/riarscast-1g.md). `clean_name` runs in RIARSCast; `receive` runs
//! in the separate process `riarscast check-upload`, as the station's user and under
//! resource limits, so a file that breaks the decoder gets no more than the station
//! that will play it already has.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

/// The extensions a station's library takes (riars-core `library::folders::AUDIO_EXTENSIONS`;
/// a test keeps both equal).
pub const AUDIO_EXTENSIONS: [&str; 6] = ["mp3", "flac", "wav", "ogg", "aac", "m4a"];
/// The temporary file of the upload in progress; one per station, as only one upload
/// per station runs at a time.
pub const TEMP_NAME: &str = ".riarscast-upload.part";
/// The same for `station import`, which may run during an upload.
const IMPORT_TEMP_NAME: &str = ".riarscast-import.part";
/// How long one check may take once it has the file; also its CPU limit.
pub const CHECK: std::time::Duration = std::time::Duration::from_secs(120);
/// The memory one check may use.
#[cfg(target_os = "linux")]
const MEMORY: u64 = 1 << 30;
/// The longest name before the extension, in characters and in bytes: file systems allow
/// 255 bytes with the extension.
const MAX_STEM: usize = 150;
const MAX_STEM_BYTES: usize = 200;
/// The longest folder name, in bytes: file systems allow 255.
const MAX_FOLDER_BYTES: usize = 200;
/// How many folders inside one another; well under `MAX_DEPTH`, so all of it is counted.
pub const MAX_FOLDERS: usize = 8;
/// How far down `media` is walked to add up its size.
const MAX_DEPTH: usize = 16;
/// Left free on the disk for the databases, the logs and the system.
pub(crate) const DISK_RESERVE: u64 = 512 * 1024 * 1024;
/// How much audio the check decodes.
const CHECK_SECONDS: u64 = 60;
/// How many free names are tried: `name.ext`, `name (2).ext` … `name (99).ext`.
const MAX_COPIES: u32 = 99;

/// Why the process refused a file. The names are what it prints, and what RIARSCast reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The station's quota would be passed.
    Quota,
    /// The disk would be left almost full.
    Disk,
    /// The body was not as long as announced.
    Short,
    /// The decoder cannot open it, or finds no audio.
    NotAudio,
    /// Every free name is taken.
    Exists,
    /// Anything else: a bad argument, `media` is not a plain folder, a disk error.
    Io(String),
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::Quota => "quota",
            Refusal::Disk => "disk",
            Refusal::Short => "short",
            Refusal::NotAudio => "not_audio",
            Refusal::Exists => "exists",
            Refusal::Io(_) => "io",
        }
    }
}

/// The file name from the `X-File-Name` header (`encodeURIComponent`), cleaned.
pub fn clean_name(header: &str) -> Result<String, String> {
    sanitize(&percent_decode(header)?)
}

fn percent_decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).ok_or("Bad file name")?;
            let hex = std::str::from_utf8(hex).map_err(|_| "Bad file name")?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| "Bad file name")?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "Bad file name".to_string())
}

/// A safe name in `media`: no folders, no control or reserved characters, not hidden,
/// a supported extension in lower case. `sanitize(sanitize(x)) == sanitize(x)`.
pub fn sanitize(name: &str) -> Result<String, String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .nfc()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let edge = |c: char| c == '.' || c.is_whitespace();
    let trimmed = cleaned.trim_matches(edge);
    let (stem, ext) = trimmed.rsplit_once('.').ok_or("The file has no extension")?;
    let ext = ext.to_lowercase();
    if !AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("Unsupported file type .{ext}"));
    }
    let stem = cut_stem(stem, 0);
    if stem.is_empty() {
        return Err("Bad file name".to_string());
    }
    Ok(format!("{stem}.{ext}"))
}

/// `stem` cut so that `reserved` more ASCII characters still fit in its limits.
fn cut_stem(stem: &str, reserved: usize) -> &str {
    let edge = |c: char| c == '.' || c.is_whitespace();
    let stem = stem.trim_end_matches(edge);
    let fits = |(n, (at, c)): &(usize, (usize, char))| *n < MAX_STEM - reserved && at + c.len_utf8() <= MAX_STEM_BYTES - reserved;
    let end = stem.char_indices().enumerate().take_while(fits).last().map_or(0, |(_, (at, c))| at + c.len_utf8());
    stem[..end].trim_end_matches(edge)
}

/// The folders of the `X-Folder` header (`encodeURIComponent` of `Programs/Night show`),
/// cleaned. Empty: `media` itself.
pub fn clean_folders(header: &str) -> Result<Vec<String>, String> {
    let path = percent_decode(header)?;
    let names: Vec<String> = path.split('/').filter(|n| !n.is_empty()).map(sanitize_folder).collect::<Result<_, _>>()?;
    if names.len() > MAX_FOLDERS {
        return Err(format!("At most {MAX_FOLDERS} folders inside one another"));
    }
    Ok(names)
}

/// A safe name for one folder: never a path, never hidden, not `..`.
/// `sanitize_folder(sanitize_folder(x)) == sanitize_folder(x)`.
pub fn sanitize_folder(name: &str) -> Result<String, String> {
    let cleaned: String = name
        .nfc()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let edge = |c: char| c == '.' || c.is_whitespace();
    let name = cleaned.trim_matches(edge);
    let mut end = name.len().min(MAX_FOLDER_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name[..end].trim_end_matches(edge);
    if name.is_empty() {
        return Err("Bad folder name".to_string());
    }
    Ok(name.to_string())
}

/// What `check-upload` gets on its command line.
#[derive(Debug, Clone)]
pub struct Job {
    pub media: PathBuf,
    pub name: String,
    /// The folder inside `media`, one name each; made if it is missing.
    pub folders: Vec<String>,
    pub size: u64,
    pub quota: u64,
    /// For `station import` (docs/riarscast-2f.md): a file already there with this name
    /// and size is left as it is, so an import can run again.
    pub import: bool,
}

/// `riarscast check-upload` for `job`, under its limits; it still needs its standard
/// input and `users::confine`.
pub fn check_command(helper: &Path, job: &Job) -> std::process::Command {
    use std::process::Stdio;
    let mut command = std::process::Command::new(helper);
    command
        .arg("check-upload")
        .arg("--media")
        .arg(&job.media)
        // With "=", so a name that starts with "-" is not read as an option.
        .arg(format!("--name={}", job.name))
        .args(job.folders.iter().map(|f| format!("--folder={f}")))
        .arg("--size")
        .arg(job.size.to_string())
        .arg("--quota")
        .arg(job.quota.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if job.import {
        command.arg("--import");
    }
    #[cfg(unix)]
    command.env_clear();
    #[cfg(target_os = "linux")]
    crate::users::limit(&mut command, MEMORY, CHECK.as_secs(), job.size + 1024 * 1024, 64);
    command
}

/// The names were cleaned before; this process checks them again.
fn check_names(job: &Job) -> Result<(), Refusal> {
    if sanitize(&job.name).as_deref() != Ok(job.name.as_str()) {
        return Err(Refusal::Io("bad name".to_string()));
    }
    if job.folders.len() > MAX_FOLDERS || job.folders.iter().any(|f| sanitize_folder(f).as_ref() != Ok(f)) {
        return Err(Refusal::Io("bad folder".to_string()));
    }
    Ok(())
}

/// The name under which an earlier import left this file, if it did: one of the names
/// `keep` gives, with the same size.
fn existing(job: &Job) -> Result<Option<String>, Refusal> {
    check_names(job)?;
    let mut folder = plain_folder(&job.media)?;
    for name in &job.folders {
        folder.push(name);
        if !std::fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir()) {
            return Ok(None);
        }
    }
    for n in 1..=MAX_COPIES {
        let candidate = copy_name(&job.name, n);
        match std::fs::symlink_metadata(folder.join(&candidate)) {
            Ok(meta) if meta.is_file() && meta.len() == job.size => return Ok(Some(candidate)),
            Ok(_) => {}
            Err(_) => return Ok(None),
        }
    }
    Ok(None)
}

/// Receive `job.size` bytes from `input` into `job.media` and keep them only if they are
/// audio; returns the final name. Leaves no temporary file behind when it refuses.
pub fn receive(input: &mut impl Read, job: &Job) -> Result<String, Refusal> {
    check_names(job)?;
    let media = plain_folder(&job.media)?;
    let temp = media.join(if job.import { IMPORT_TEMP_NAME } else { TEMP_NAME });
    match std::fs::symlink_metadata(&temp) {
        Ok(meta) if meta.is_dir() => return Err(Refusal::Io("the temporary file is a folder".to_string())),
        Ok(_) => std::fs::remove_file(&temp).map_err(io)?,
        Err(_) => {}
    }
    let used = station_usage(&media)?;
    if used.checked_add(job.size).is_none_or(|total| total > job.quota) {
        return Err(Refusal::Quota);
    }
    // When the system does not say how much is free, writing will.
    if fs4::available_space(&media).is_ok_and(|free| free < job.size.saturating_add(DISK_RESERVE)) {
        return Err(Refusal::Disk);
    }
    let result = write_and_check(input, job, &temp)
        // Others may have written at the same time, each with room when it started.
        .and_then(|()| match fs4::available_space(&media) {
            Ok(free) if free < DISK_RESERVE => Err(Refusal::Disk),
            _ => Ok(()),
        })
        .and_then(|()| make_folders(&media, &job.folders))
        .and_then(|folder| keep(&folder, &temp, &job.name));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// `media` itself as a real folder, not a link (RIARSCast made the folders above it).
pub(crate) fn plain_folder(media: &Path) -> Result<PathBuf, Refusal> {
    let meta = std::fs::symlink_metadata(media).map_err(io)?;
    if !meta.is_dir() {
        return Err(Refusal::Io("media is not a plain folder".to_string()));
    }
    Ok(media.to_path_buf())
}

/// The folder `names` inside `media`, made where it is missing. Links are refused: they
/// could lead out of `media`.
fn make_folders(media: &Path, names: &[String]) -> Result<PathBuf, Refusal> {
    let mut folder = media.to_path_buf();
    for name in names {
        folder.push(name);
        match std::fs::create_dir(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                plain_folder(&folder)?;
            }
            Err(e) => return Err(io(e)),
        }
    }
    Ok(folder)
}

/// Bytes the station has in `folder` and in the others that share its space: music,
/// recorded shows and podcasts.
pub(crate) fn station_usage(folder: &Path) -> Result<u64, Refusal> {
    let mut used = usage(folder, 0)?;
    for name in ["media", crate::recordings::FOLDER, crate::podcasts::FOLDER] {
        let other = folder.with_file_name(name);
        if other != folder {
            if let Ok(other) = plain_folder(&other) {
                used = used.saturating_add(usage(&other, 0)?);
            }
        }
    }
    Ok(used)
}

/// Bytes in the regular files under `dir`, links not followed.
pub(crate) fn usage(dir: &Path, depth: usize) -> Result<u64, Refusal> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let meta = entry.path().symlink_metadata().map_err(io)?;
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() && depth < MAX_DEPTH {
            total = total.saturating_add(usage(&entry.path(), depth + 1)?);
        }
    }
    Ok(total)
}

fn write_and_check(input: &mut impl Read, job: &Job, temp: &Path) -> Result<(), Refusal> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(temp).map_err(io)?;
    let copied = std::io::copy(&mut input.take(job.size), &mut file).map_err(io)?;
    let mut extra = [0u8; 1];
    if copied != job.size || input.read(&mut extra).map_err(io)? != 0 {
        return Err(Refusal::Short);
    }
    file.flush().map_err(io)?;
    file.sync_all().map_err(io)?;
    drop(file);
    let ext = job.name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    check_audio(temp, ext).map_err(|e| {
        log::debug!("Not audio: {e}");
        Refusal::NotAudio
    })
}

/// Open the file as riars-core would and decode up to `CHECK_SECONDS` of it.
pub fn check_audio(path: &Path, ext: &str) -> Result<(), String> {
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = File::open(path).map_err(|e| e.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    let rate = u64::from(track.codec_params.sample_rate.ok_or("no sample rate")?);
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let limit = rate.saturating_mul(CHECK_SECONDS);
    let mut frames = 0u64;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                frames = frames.saturating_add(decoded.frames() as u64);
                if frames >= limit {
                    break;
                }
            }
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    if frames == 0 {
        return Err("no audio decoded".to_string());
    }
    Ok(())
}

/// How long the file plays, from the packets it has and not from what it says.
pub fn duration_ms(path: &Path, ext: &str) -> Result<u64, String> {
    use symphonia::core::codecs::CODEC_TYPE_NULL;
    use symphonia::core::errors::Error;
    use symphonia::core::io::MediaSourceStream;

    let file = File::open(path).map_err(|e| e.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = symphonia::core::probe::Hint::new();
    hint.with_extension(ext);
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("no audio track")?;
    let id = track.id;
    let base = match (track.codec_params.time_base, track.codec_params.sample_rate) {
        (Some(base), _) => base,
        (None, Some(rate)) => symphonia::core::units::TimeBase::new(1, rate),
        (None, None) => return Err("no sample rate".to_string()),
    };
    let mut ticks = 0u64;
    loop {
        match format.next_packet() {
            Ok(packet) if packet.track_id() == id => ticks = ticks.saturating_add(packet.dur),
            Ok(_) => {}
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        }
    }
    let time = base.calc_time(ticks);
    Ok(time.seconds.saturating_mul(1000).saturating_add((time.frac * 1000.0) as u64))
}

/// Give the checked file its name, never over another file: `hard_link` fails on an
/// existing name, link or not.
fn keep(folder: &Path, temp: &Path, name: &str) -> Result<String, Refusal> {
    for n in 1..=MAX_COPIES {
        let candidate = copy_name(name, n);
        match std::fs::hard_link(temp, folder.join(&candidate)) {
            Ok(()) => {
                std::fs::remove_file(temp).map_err(io)?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(e)),
        }
    }
    Err(Refusal::Exists)
}

/// `name.ext`, `name (2).ext`… Still a name `sanitize` leaves as it is: the server checks it.
fn copy_name(name: &str, n: u32) -> String {
    if n == 1 {
        return name.to_string();
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let suffix = format!(" ({n})");
    format!("{}{suffix}.{ext}", cut_stem(stem, suffix.len()))
}

fn io(e: std::io::Error) -> Refusal {
    Refusal::Io(e.to_string())
}

/// `riarscast check-upload`: one JSON line on standard output, and exit code 0 only when
/// the file was kept. Its standard error goes nowhere: RIARSCast logs the `detail`.
pub fn run_check(job: &Job) -> i32 {
    if job.import {
        if let Ok(Some(name)) = existing(job) {
            println!("{}", serde_json::json!({ "name": name, "existing": true }));
            return 0;
        }
    }
    let mut stdin = std::io::stdin().lock();
    let (line, code) = match receive(&mut stdin, job) {
        Ok(name) => (serde_json::json!({ "name": name }), 0),
        Err(Refusal::Io(detail)) => (serde_json::json!({ "error": "io", "detail": detail }), 1),
        Err(refusal) => (serde_json::json!({ "error": refusal.code() }), 1),
    };
    println!("{line}");
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_match_the_library() {
        assert_eq!(AUDIO_EXTENSIONS, riars_core::library::folders::AUDIO_EXTENSIONS);
    }

    #[test]
    fn folders_stay_inside_media() {
        assert_eq!(clean_folders("Programas%2FNoche%20larga").unwrap(), ["Programas", "Noche larga"]);
        assert_eq!(clean_folders("").unwrap(), Vec::<String>::new());
        assert_eq!(clean_folders("%2Fcafe%CC%81%2F.x%2F-y%5Cz").unwrap(), ["caf\u{e9}", "x", "-y_z"]);
        for bad in ["..", "a%2F..%2Fb", ".", "%zz", "1/2/3/4/5/6/7/8/9"] {
            assert!(clean_folders(bad).is_err(), "{bad:?}");
        }
        let long = sanitize_folder(&"\u{e9}".repeat(300)).unwrap();
        assert!(long.len() <= MAX_FOLDER_BYTES && sanitize_folder(&long).as_ref() == Ok(&long));

        let dir = media("folders");
        let body = wav();
        let mut job = job(&dir.0, "tone.wav", body.len());
        job.folders = vec!["Jingles".into(), "Noche".into()];
        assert_eq!(receive(&mut body.as_slice(), &job), Ok("tone.wav".into()));
        assert_eq!(receive(&mut body.as_slice(), &job), Ok("tone (2).wav".into()));
        assert!(dir.0.join("Jingles").join("Noche").join("tone.wav").is_file());
        assert_eq!(files(&dir.0), ["Jingles"]);
        // Not audio: no folder is left behind either.
        job.folders = vec!["Otra".into()];
        job.size = 4;
        assert_eq!(receive(&mut &[0u8; 4][..], &job), Err(Refusal::NotAudio));
        assert_eq!(files(&dir.0), ["Jingles"]);
        job.size = body.len() as u64;
        for bad in ["..", "a/b", ""] {
            job.folders = vec![bad.into()];
            assert!(matches!(receive(&mut body.as_slice(), &job), Err(Refusal::Io(_))), "{bad:?}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", dir.0.join("link")).unwrap();
            job.folders = vec!["link".into()];
            assert!(matches!(receive(&mut body.as_slice(), &job), Err(Refusal::Io(_))));
        }
    }

    #[test]
    fn names_are_cleaned() {
        let ok = |raw: &str, want: &str| assert_eq!(clean_name(raw).as_deref(), Ok(want), "{raw}");
        ok("song.mp3", "song.mp3");
        ok("Song%20One.MP3", "Song One.mp3");
        ok("..%2F..%2Fetc%2Fpasswd.mp3", "passwd.mp3");
        ok("C%3A%5Cmusic%5Ctrack.flac", "track.flac");
        ok("...hidden.ogg", "hidden.ogg");
        ok("  a\u{0007}b?c.wav  ", "ab_c.wav");
        ok("cafe%CC%81.m4a", "caf\u{e9}.m4a");
        ok("a.b.c.aac", "a.b.c.aac");
        let long = format!("{}.mp3", "x".repeat(400));
        assert_eq!(clean_name(&long).unwrap(), format!("{}.mp3", "x".repeat(MAX_STEM)));
        let wide = sanitize(&format!("{}.flac", "\u{97f3}".repeat(120))).unwrap();
        assert!(wide.len() <= MAX_STEM_BYTES + 5 && wide.starts_with('\u{97f3}'), "{wide}");
        // A copy of a name at the limit is still a clean name.
        for stem in ["x".repeat(MAX_STEM), "\u{97f3}".repeat(120)] {
            let copy = format!("{} (99).mp3", cut_stem(&stem, 5));
            assert_eq!(sanitize(&copy).unwrap(), copy);
        }
        for bad in ["", ".mp3", "...mp3", "song", "song.exe", "song.mp3.sh", "%zz.mp3", "%E9.mp3", "a/", "%2E%2E", "%2E%2E.mp3"] {
            assert!(clean_name(bad).is_err(), "{bad:?}");
        }
        for raw in ["Song One.MP3", "...hidden.ogg", "  a?b.wav", &long] {
            let once = sanitize(raw).unwrap();
            assert_eq!(sanitize(&once).unwrap(), once);
        }
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn media(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("riarscast-upload-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    /// One second of 8 kHz mono 16-bit silence as a WAV file.
    fn wav() -> Vec<u8> {
        let samples = 8000u32;
        let data = samples * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&8000u32.to_le_bytes());
        out.extend_from_slice(&16000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        out
    }

    fn job(dir: &Path, name: &str, size: usize) -> Job {
        Job { media: dir.to_path_buf(), name: name.into(), folders: Vec::new(), size: size as u64, quota: 1 << 20, import: false }
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn audio_is_kept_under_a_free_name() {
        let dir = media("keep");
        let body = wav();
        assert_eq!(receive(&mut body.as_slice(), &job(&dir.0, "tone.wav", body.len())), Ok("tone.wav".into()));
        assert_eq!(receive(&mut body.as_slice(), &job(&dir.0, "tone.wav", body.len())), Ok("tone (2).wav".into()));
        assert_eq!(files(&dir.0), ["tone (2).wav", "tone.wav"]);
        assert_eq!(std::fs::read(dir.0.join("tone.wav")).unwrap(), body);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.0.join("tone.wav")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn an_import_knows_what_it_already_brought() {
        let dir = media("again");
        let body = wav();
        let mut job = job(&dir.0, "tone.wav", body.len());
        job.import = true;
        job.folders = vec!["Pop".into()];
        assert_eq!(existing(&job), Ok(None));
        std::fs::create_dir(dir.0.join("Pop")).unwrap();
        std::fs::write(dir.0.join("Pop").join("tone.wav"), "another file").unwrap();
        assert_eq!(existing(&job), Ok(None));
        assert_eq!(receive(&mut body.as_slice(), &job), Ok("tone (2).wav".into()));
        assert_eq!(existing(&job), Ok(Some("tone (2).wav".into())));
        job.name = "../tone.wav".into();
        assert!(existing(&job).is_err());
    }

    #[test]
    fn what_is_not_audio_leaves_nothing() {
        let dir = media("refuse");
        let text = b"this is not an mp3 at all, only some words".repeat(100);
        assert_eq!(receive(&mut text.as_slice(), &job(&dir.0, "fake.mp3", text.len())), Err(Refusal::NotAudio));
        let body = wav();
        assert_eq!(receive(&mut body.as_slice(), &job(&dir.0, "short.wav", body.len() + 10)), Err(Refusal::Short));
        assert_eq!(receive(&mut body.as_slice(), &job(&dir.0, "long.wav", body.len() - 10)), Err(Refusal::Short));
        let mut tight = job(&dir.0, "big.wav", body.len());
        tight.quota = body.len() as u64 - 1;
        assert_eq!(receive(&mut body.as_slice(), &tight), Err(Refusal::Quota));
        let bad = job(&dir.0, "../escape.wav", body.len());
        assert!(matches!(receive(&mut body.as_slice(), &bad), Err(Refusal::Io(_))));
        assert!(files(&dir.0).is_empty(), "{:?}", files(&dir.0));
    }

    #[test]
    fn the_quota_counts_what_is_there_and_an_old_temporary_goes() {
        let dir = media("quota");
        let body = wav();
        std::fs::create_dir(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("sub").join("old.mp3"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.0.join(TEMP_NAME), vec![0u8; 5000]).unwrap();
        let mut j = job(&dir.0, "tone.wav", body.len());
        j.quota = body.len() as u64 + 1000;
        assert_eq!(receive(&mut body.as_slice(), &j), Ok("tone.wav".into()));
        let mut j = job(&dir.0, "tone.wav", body.len());
        j.quota = 2 * body.len() as u64 + 999;
        assert_eq!(receive(&mut body.as_slice(), &j), Err(Refusal::Quota));
        assert!(!dir.0.join(TEMP_NAME).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_media_folder_is_refused() {
        let dir = media("link");
        let real = dir.0.join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.0.join("media");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let body = wav();
        assert!(matches!(receive(&mut body.as_slice(), &job(&link, "tone.wav", body.len())), Err(Refusal::Io(_))));
        assert!(files(&real).is_empty());
    }
}
