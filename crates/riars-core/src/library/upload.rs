//! Music uploads: a safe file name, and a file kept in a media folder only once it is
//! known to be audio. The network side (riars-api) writes the body to [`temp_path`] and
//! then calls [`keep`]; see `docs/web-console.md`.

use std::path::{Path, PathBuf};

use super::folders::AUDIO_EXTENSIONS;

/// The upload in progress. Hidden and without an audio extension, so a scan skips it.
pub const TEMP_NAME: &str = ".riars-upload.part";
/// The longest name before the extension, in bytes: with " (99)" and the extension it
/// stays under the 255 that file systems allow.
const MAX_STEM: usize = 200;
/// `name.ext`, `name (2).ext` … `name (99).ext`.
const MAX_COPIES: u32 = 99;
/// How many folders inside one another an upload makes.
const MAX_FOLDERS: usize = 8;

/// Left free on the disk for the database, the logs and the system.
const DISK_RESERVE: u64 = 512 * 1024 * 1024;

/// Whether a file of `size` bytes fits in the disk of `folder` and leaves `DISK_RESERVE`.
/// Yes when the system does not say how much is free.
pub fn has_room(folder: &Path, size: u64) -> bool {
    fs4::available_space(folder).map_or(true, |free| free >= size.saturating_add(DISK_RESERVE))
}

/// A safe file name: no folders, no control or reserved characters, not hidden, and
/// with a supported extension (in lower case).
pub fn clean_name(name: &str) -> Result<String, String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let edge = |c: char| c == '.' || c.is_whitespace();
    let (stem, ext) = cleaned.trim_matches(edge).rsplit_once('.').ok_or("The file has no extension")?;
    let ext = ext.to_lowercase();
    if !AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("Unsupported file type .{ext}"));
    }
    let mut end = stem.len().min(MAX_STEM);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = stem[..end].trim_end_matches(edge);
    if stem.is_empty() {
        return Err("Bad file name".to_string());
    }
    Ok(format!("{}{stem}.{ext}", if is_device(stem) { "_" } else { "" }))
}

/// Windows device names ("con.mp3", "com1.mp3") open the device, not a file.
fn is_device(stem: &str) -> bool {
    let device = stem.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    let numbered = |p: &str| device.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    matches!(device.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// A safe name for one folder: never a path, never hidden, and not `..`.
pub fn clean_folder(name: &str) -> Result<String, String> {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let edge = |c: char| c == '.' || c.is_whitespace();
    let name = cleaned.trim_matches(edge);
    let mut end = name.len().min(MAX_STEM);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name[..end].trim_end_matches(edge);
    if name.is_empty() {
        return Err("Bad folder name".to_string());
    }
    Ok(format!("{}{name}", if is_device(name) { "_" } else { "" }))
}

/// The folders of a relative path such as `Programs/Night show`, each one cleaned.
pub fn clean_folders(path: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = path.split('/').filter(|n| !n.is_empty()).map(clean_folder).collect::<Result<_, _>>()?;
    if names.len() > MAX_FOLDERS {
        return Err(format!("At most {MAX_FOLDERS} folders inside one another"));
    }
    Ok(names)
}

/// The folder `names` inside `base`, made where it is missing. Links are refused: they
/// could lead out of `base`.
pub fn make_folders(base: &Path, names: &[String]) -> Result<PathBuf, String> {
    let mut folder = base.to_path_buf();
    for name in names {
        folder.push(clean_folder(name)?);
        match std::fs::create_dir(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
                    return Err(format!("{name:?} is not a folder"));
                }
            }
            Err(e) => return Err(format!("Cannot make the folder {name:?}: {e}")),
        }
    }
    Ok(folder)
}

/// Where the body of an upload to `folder` is written.
pub fn temp_path(folder: &Path) -> PathBuf {
    folder.join(TEMP_NAME)
}

/// Check that `temp` is audio and give it its name in `folder`, never over another
/// file; returns the final path. The caller removes `temp` when this fails.
pub fn keep(temp: &Path, folder: &Path, name: &str) -> Result<PathBuf, String> {
    let name = clean_name(name)?;
    let (stem, ext) = name.rsplit_once('.').ok_or("Bad file name")?;
    check_audio(temp, ext).map_err(|e| {
        log::info!("Upload {name:?} refused: {e}");
        "Not an audio file RIARS can play".to_string()
    })?;
    for n in 1..=MAX_COPIES {
        let path = folder.join(if n == 1 { name.clone() } else { format!("{stem} ({n}).{ext}") });
        // Creating the file claims the name; the rename then replaces our own empty file.
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {
                return std::fs::rename(temp, &path).map(|()| path.clone()).map_err(|e| {
                    let _ = std::fs::remove_file(&path);
                    format!("Cannot store the file: {e}")
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Cannot store the file: {e}")),
        }
    }
    Err("Too many files with that name".to_string())
}

/// Whether the decoder finds audio in `path`: one decoded packet is enough.
fn check_audio(path: &Path, ext: &str) -> Result<(), String> {
    use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia::core::errors::Error;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .map_err(|e| e.to_string())?
        .format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .ok_or("no audio track")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;
    loop {
        let packet = format.next_packet().map_err(|_| "no audio decoded")?;
        if packet.track_id() != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) if decoded.frames() > 0 => return Ok(()),
            Ok(_) | Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tenth of a second of silence, mono, 8 kHz, 16 bits.
    fn wav() -> Vec<u8> {
        let data = 1600u32;
        let mut out = b"RIFF".to_vec();
        out.extend((36 + data).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        for v in [1u16, 1] {
            out.extend(v.to_le_bytes());
        }
        out.extend(8000u32.to_le_bytes());
        out.extend(16000u32.to_le_bytes());
        for v in [2u16, 16] {
            out.extend(v.to_le_bytes());
        }
        out.extend(b"data");
        out.extend(data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        out
    }

    #[test]
    fn folder_names_never_leave_the_base() {
        assert_eq!(clean_folders("Programs/Night show").unwrap(), ["Programs", "Night show"]);
        assert_eq!(clean_folders("/a//b/").unwrap(), ["a", "b"]);
        assert_eq!(clean_folders("").unwrap(), Vec::<String>::new());
        assert_eq!(clean_folders(".hidden/C:\\x/con").unwrap(), ["hidden", "C__x", "_con"]);
        for bad in ["..", "a/../b", ".", "a/ . /b", "1/2/3/4/5/6/7/8/9"] {
            assert!(clean_folders(bad).is_err(), "{bad:?}");
        }
        assert!(clean_folder(&"\u{e9}".repeat(300)).unwrap().len() <= MAX_STEM);

        let base = std::env::temp_dir().join(format!("riars-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let names = ["a".to_string(), "b".to_string()];
        let made = make_folders(&base, &names).unwrap();
        assert!(made.is_dir() && made == base.join("a").join("b"));
        assert_eq!(make_folders(&base, &names).unwrap(), made);
        assert!(make_folders(&base, &["..".to_string()]).is_err());
        std::fs::write(base.join("file"), "x").unwrap();
        assert!(make_folders(&base, &["file".to_string()]).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", base.join("link")).unwrap();
            assert!(make_folders(&base, &["link".to_string()]).is_err());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn names_are_made_safe() {
        for (given, kept) in [
            ("Song.MP3", "Song.mp3"),
            ("../../etc/passwd.mp3", "passwd.mp3"),
            ("C:\\Windows\\a.wav", "a.wav"),
            ("..hidden.mp3", "hidden.mp3"),
            ("a:b?\u{7}.flac", "a_b_.flac"),
            ("con.mp3", "_con.mp3"),
            ("Com1.x.mp3", "_Com1.x.mp3"),
            ("Cançó d'en Pep.ogg", "Cançó d'en Pep.ogg"),
        ] {
            assert_eq!(clean_name(given).as_deref(), Ok(kept), "{given}");
            assert_eq!(clean_name(kept).as_deref(), Ok(kept), "twice: {given}");
        }
        for bad in ["", "song", "run.exe", "song.mp3.sh", ".mp3", "...", "a/"] {
            assert!(clean_name(bad).is_err(), "{bad:?}");
        }
        let long = clean_name(&format!("{}.mp3", "ñ".repeat(400))).unwrap();
        assert!(long.len() <= MAX_STEM + 4);
    }

    #[test]
    fn only_audio_is_kept_and_nothing_is_overwritten() {
        let dir = std::env::temp_dir().join(format!("riars-upload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let temp = temp_path(&dir);
        std::fs::write(&temp, b"#!/bin/sh\necho no").unwrap();
        assert!(keep(&temp, &dir, "a.mp3").is_err());
        assert!(!dir.join("a.mp3").exists());
        std::fs::write(dir.join("a.wav"), b"mine").unwrap();
        std::fs::write(&temp, wav()).unwrap();
        assert_eq!(keep(&temp, &dir, "a.wav").unwrap(), dir.join("a (2).wav"));
        assert_eq!(std::fs::read(dir.join("a.wav")).unwrap(), b"mine");
        assert_eq!(std::fs::read(dir.join("a (2).wav")).unwrap(), wav());
        assert!(!temp.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
