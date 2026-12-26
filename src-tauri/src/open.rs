//! Opening a folder or a web address with the program the system chooses.
//!
//! Inside an AppImage the runtime points `LD_LIBRARY_PATH`, `XDG_DATA_DIRS`, the GTK and
//! GIO paths and others at the image's own files. A program started from RIARS inherits
//! them: `xdg-open` then finds the image's list of applications instead of the system's,
//! and the program it picks loads the image's libraries and fails (seen on Linux Mint:
//! the disk usage analyzer crashed, then Firefox opened a folder). So, inside an
//! AppImage, the child gets the environment back without the image's paths.

use std::ffi::OsStr;
use std::process::Command;

/// The system's opener for `target`: Explorer, `open` or `xdg-open`.
pub fn system_open(target: impl AsRef<OsStr>) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut command = Command::new("explorer");
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command.arg(target);
    outside_appimage(&mut command);
    command.spawn().map(|_| ())
}

/// A command of the system, run with the environment it would have outside an AppImage.
pub fn outside_appimage(command: &mut Command) {
    let Some(appdir) = std::env::var_os("APPDIR").filter(|_| std::env::var_os("APPIMAGE").is_some()) else {
        return;
    };
    let appdir = appdir.to_string_lossy().into_owned();
    for (key, change) in cleaned(&appdir, std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))) {
        match change {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
}

/// What to change in the environment `vars` so nothing points inside `appdir`: a list of
/// paths loses the entries in it (and goes away if none is left), any other value in it
/// goes away. `XDG_DATA_DIRS` falls back to the default the XDG specification gives.
fn cleaned(appdir: &str, vars: impl Iterator<Item = (String, String)>) -> Vec<(String, Option<String>)> {
    let appdir = appdir.trim_end_matches('/');
    if appdir.is_empty() {
        return Vec::new();
    }
    let inside = |path: &str| path == appdir || path.starts_with(&format!("{appdir}/"));
    let mut changes = Vec::new();
    for (key, value) in vars {
        if !value.contains(appdir) || key == "APPDIR" || key == "APPIMAGE" {
            continue;
        }
        let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !inside(p)).collect();
        let change = if value.contains(':') || inside(&value) {
            match (kept.is_empty(), key.as_str()) {
                (true, "XDG_DATA_DIRS") => Some("/usr/local/share:/usr/share".to_string()),
                (true, _) => None,
                (false, _) => Some(kept.join(":")),
            }
        } else {
            None
        };
        changes.push((key, change));
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::cleaned;

    fn run(vars: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        let mut out = cleaned("/tmp/.mount_RIARS1", vars.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        out.sort();
        out
    }

    #[test]
    fn the_paths_of_the_image_go_and_the_system_ones_stay() {
        let out = run(&[
            ("LD_LIBRARY_PATH", "/tmp/.mount_RIARS1/usr/lib:/tmp/.mount_RIARS1/usr/lib/x86_64-linux-gnu"),
            ("XDG_DATA_DIRS", "/tmp/.mount_RIARS1/usr/share:/usr/share/cinnamon:/usr/local/share:/usr/share"),
            ("GTK_PATH", "/tmp/.mount_RIARS1/usr/lib/gtk-3.0"),
            ("GDK_PIXBUF_MODULE_FILE", "/tmp/.mount_RIARS1/usr/lib/loaders.cache"),
            ("PATH", "/tmp/.mount_RIARS1/usr/bin:/usr/bin:/bin"),
            ("HOME", "/home/kike"),
            ("APPDIR", "/tmp/.mount_RIARS1"),
        ]);
        assert_eq!(
            out,
            vec![
                ("GDK_PIXBUF_MODULE_FILE".to_string(), None),
                ("GTK_PATH".to_string(), None),
                ("LD_LIBRARY_PATH".to_string(), None),
                ("PATH".to_string(), Some("/usr/bin:/bin".to_string())),
                ("XDG_DATA_DIRS".to_string(), Some("/usr/share/cinnamon:/usr/local/share:/usr/share".to_string())),
            ]
        );
    }

    #[test]
    fn xdg_data_dirs_left_empty_gets_the_default() {
        assert_eq!(
            run(&[("XDG_DATA_DIRS", "/tmp/.mount_RIARS1/usr/share")]),
            vec![("XDG_DATA_DIRS".to_string(), Some("/usr/local/share:/usr/share".to_string()))]
        );
    }

    #[test]
    fn a_folder_that_only_starts_like_the_image_is_kept() {
        assert_eq!(
            run(&[("SOME_PATH", "/tmp/.mount_RIARS10/x:/usr/lib")]),
            vec![("SOME_PATH".to_string(), Some("/tmp/.mount_RIARS10/x:/usr/lib".to_string()))]
        );
        assert!(cleaned("", std::iter::once(("A".to_string(), "/x".to_string()))).is_empty());
    }
}
