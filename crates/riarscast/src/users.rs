//! One system user per station (docs/riarscast-1f.md, "1f-a"). With
//! `run --station-users <first-uid>`, each riars-server runs as `<first-uid> + offset`
//! (user and group), with no capabilities and no way to gain any, and owns its folder.

use std::process::Command;

/// How many users the range holds: offsets 0..=65535.
pub const RANGE: u32 = 65536;
/// The lowest first uid accepted: below it are the system's and the people's users.
pub const MIN_FIRST_UID: u32 = 10_000;

/// The capabilities RIARSCast needs: to hand each station its folder (CHOWN), to start
/// it as its user (SETGID, SETUID) and to stop it, since a process may only signal its
/// own user's processes otherwise (KILL).
const NEEDED: [(u32, &str); 4] = [(0, "CAP_CHOWN"), (5, "CAP_KILL"), (6, "CAP_SETGID"), (7, "CAP_SETUID")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StationUsers {
    first: u32,
}

impl StationUsers {
    /// Check the range against RIARSCast's own uid and gid: a station must never run as
    /// RIARSCast, nor share its group.
    pub fn new(first: u32, own_uid: u32, own_gid: u32) -> Result<Self, String> {
        if first < MIN_FIRST_UID {
            return Err(format!("--station-users must be at least {MIN_FIRST_UID}"));
        }
        let last = first
            .checked_add(RANGE - 1)
            .filter(|last| *last < u32::MAX)
            .ok_or("--station-users is too high: the range of 65536 users does not fit")?;
        for (what, id) in [("uid", own_uid), ("gid", own_gid)] {
            if (first..=last).contains(&id) {
                return Err(format!("--station-users {first}..{last} includes riarscast's own {what} {id}"));
            }
        }
        Ok(Self { first })
    }

    /// The uid (and gid) of the station with this offset.
    pub fn id(&self, offset: u32) -> Result<u32, String> {
        if offset >= RANGE {
            return Err(format!("User offset {offset} is out of range"));
        }
        Ok(self.first + offset)
    }
}

/// The effective capabilities in `/proc/self/status` (`CapEff:` line, hexadecimal).
pub fn parse_cap_eff(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|line| line.strip_prefix("CapEff:"))?;
    u64::from_str_radix(line.trim(), 16).ok()
}

/// The names of the needed capabilities missing from `cap_eff`.
pub fn missing_capabilities(cap_eff: u64) -> Vec<&'static str> {
    NEEDED.iter().filter(|(bit, _)| cap_eff & (1 << bit) == 0).map(|(_, name)| *name).collect()
}

/// Refuse to run with `--station-users` unless this process holds the needed capabilities.
#[cfg(target_os = "linux")]
pub fn check_capabilities() -> Result<(), String> {
    let status = std::fs::read_to_string("/proc/self/status").map_err(|e| format!("Cannot read /proc/self/status: {e}"))?;
    let cap_eff = parse_cap_eff(&status).ok_or("Cannot read the capabilities in /proc/self/status")?;
    let missing = missing_capabilities(cap_eff);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "--station-users needs the capabilities CAP_SETUID, CAP_SETGID, CAP_CHOWN and CAP_KILL; missing: {}",
            missing.join(", ")
        ))
    }
}

/// What RIARSCast and its own uid and gid are.
#[cfg(unix)]
pub fn own_ids() -> (u32, u32) {
    // SAFETY: geteuid and getegid have no preconditions and cannot fail.
    unsafe { (libc::geteuid(), libc::getegid()) }
}

/// Close this process to the others of its user: they can neither trace it nor open its
/// pipes through `/proc`. For the backup's helpers, which run as a station's user.
#[cfg(target_os = "linux")]
pub fn seal() -> Result<(), String> {
    let zero: libc::c_ulong = 0;
    // SAFETY: takes integers only and changes a flag of this process.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, zero, zero, zero, zero) } == -1 {
        return Err(format!("Cannot close the process to others: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn seal() -> Result<(), String> {
    Ok(())
}

/// Set up the station's process between fork and exec (Linux): its own user and group if
/// `user` is given, no ambient capabilities, no new privileges, death with RIARSCast,
/// then its folder as working directory. Fails the spawn on any error.
///
/// The order matters (docs/riarscast-1f.md): the kernel clears the parent-death signal
/// when the credentials change, so it is set last; and the working directory is entered
/// after the change, because only the station may enter its folder.
#[cfg(target_os = "linux")]
pub fn confine(command: &mut Command, user: Option<(u32, u32)>, dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    // Made here: nothing may allocate in the child.
    let cwd = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| format!("Bad folder name {}", dir.display()))?;
    let parent = libc::pid_t::try_from(std::process::id()).map_err(|_| "Bad process id".to_string())?;
    let fail = std::io::Error::last_os_error;
    // SAFETY: runs in the child between fork and exec. It calls only async-signal-safe
    // system calls, reads only values moved into the closure and allocates nothing
    // (`last_os_error` and `from_raw_os_error` build an error from an integer).
    unsafe {
        command.pre_exec(move || {
            if let Some((uid, gid)) = user {                if libc::setgroups(0, std::ptr::null()) == -1
                    || libc::setresgid(gid, gid, gid) == -1
                    || libc::setresuid(uid, uid, uid) == -1
                {
                    return Err(fail());
                }
                if libc::getuid() != uid || libc::geteuid() != uid || libc::getgid() != gid {
                    return Err(std::io::Error::from_raw_os_error(libc::EPERM));
                }
            }
            let zero: libc::c_ulong = 0;
            if libc::prctl(
                libc::PR_CAP_AMBIENT,
                libc::PR_CAP_AMBIENT_CLEAR_ALL as libc::c_ulong,
                zero,
                zero,
                zero,
            ) == -1
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, zero, zero, zero) == -1
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong, zero, zero, zero) == -1
            {
                return Err(fail());
            }
            // RIARSCast died before the signal was set: nobody would stop this station.
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            if libc::chdir(cwd.as_ptr()) == -1 {
                return Err(fail());
            }
            Ok(())
        });
    }
    Ok(())
}

/// Hard limits for the processes that check an upload (docs/riarscast-1g.md) and pack or
/// unpack a station (docs/riarscast-2e.md): memory,
/// CPU time, the largest file it may write and open files. Linux only; lowering a limit
/// needs no privilege. Call before `confine`, so the limits are set first.
#[cfg(target_os = "linux")]
pub fn limit(command: &mut Command, memory: u64, cpu_seconds: u64, file_size: u64, files: u64) {
    use std::os::unix::process::CommandExt;
    let fail = std::io::Error::last_os_error;
    // SAFETY: runs in the child between fork and exec; setrlimit is async-signal-safe and
    // the closure reads only integers moved into it.
    unsafe {
        command.pre_exec(move || {
            let set = |resource, value: u64| {
                let limit = libc::rlimit { rlim_cur: value as libc::rlim_t, rlim_max: value as libc::rlim_t };
                libc::setrlimit(resource, &limit)
            };
            if set(libc::RLIMIT_AS, memory) == -1
                || set(libc::RLIMIT_CPU, cpu_seconds) == -1
                || set(libc::RLIMIT_FSIZE, file_size) == -1
                || set(libc::RLIMIT_NOFILE, files) == -1
            {
                return Err(fail());
            }
            Ok(())
        });
    }
}

/// Elsewhere (development only): no user change; the working directory is set normally.
#[cfg(not(target_os = "linux"))]
pub fn confine(command: &mut Command, user: Option<(u32, u32)>, dir: &std::path::Path) -> Result<(), String> {
    if user.is_some() {
        return Err("--station-users works on Linux only".to_string());
    }
    command.current_dir(dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_range_is_checked() {
        assert!(StationUsers::new(9_999, 1000, 1000).is_err());
        assert!(StationUsers::new(u32::MAX - 10, 1000, 1000).is_err());
        let err = StationUsers::new(100_000, 120_000, 1000).unwrap_err();
        assert!(err.contains("own uid 120000"), "{err}");
        let err = StationUsers::new(100_000, 1000, 165_535).unwrap_err();
        assert!(err.contains("own gid 165535"), "{err}");
        let users = StationUsers::new(100_000, 1000, 1000).unwrap();
        assert_eq!(users.id(0).unwrap(), 100_000);
        assert_eq!(users.id(65_535).unwrap(), 165_535);
        assert!(users.id(65_536).is_err());
        // Just outside the range on both sides is fine.
        assert!(StationUsers::new(100_000, 99_999, 165_536).is_ok());
    }

    #[test]
    fn capabilities_are_read_from_proc_status() {
        let status = "Name:\triarscast\nCapInh:\t00000000000000e1\nCapEff:\t00000000000000e1\nCapBnd:\t000001ffffffffff\n";
        assert_eq!(parse_cap_eff(status), Some(0xe1));
        assert!(missing_capabilities(0xe1).is_empty());
        assert_eq!(missing_capabilities(0x80), vec!["CAP_CHOWN", "CAP_KILL", "CAP_SETGID"]);
        assert_eq!(missing_capabilities(0), vec!["CAP_CHOWN", "CAP_KILL", "CAP_SETGID", "CAP_SETUID"]);
        assert_eq!(parse_cap_eff("Name:\tx\n"), None);
    }
}
