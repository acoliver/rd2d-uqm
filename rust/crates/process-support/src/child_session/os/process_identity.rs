//! Exact process identity: start time and executable image.

use std::io::{self, ErrorKind};
use std::path::PathBuf;

use super::errors::ChildSessionError;
use crate::child_session::ProcessIdentity;
use crate::identity::{digest_hex, sha256_file};
use crate::os as sys;

/// Capture the process start time (wall-clock microseconds since epoch)
/// for a PID on macOS from the `KERN_PROC_PID` process record.
///
/// `proc_pidinfo` answers `ESRCH` the moment a child exits, even while its
/// parent still holds it unreaped, so it cannot identify a short-lived
/// child. The kernel process record still reports the exact start time of
/// an exited but unreaped process, and it begins with that `timeval`.
///
/// Returns `None` if the information is unavailable (e.g. insufficient
/// privileges or the process has been reaped).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-003
#[cfg(target_os = "macos")]
#[must_use]
pub fn process_start_micros(pid: u32) -> Option<u64> {
    // The record begins with the start timeval: an i64 of seconds, an i32
    // of microseconds, and four bytes of padding.
    const START_TIMEVAL_LEN: usize = 16;

    let record =
        sys::process::kernel_process_record(sys::Pid::try_from(pid).ok()?, START_TIMEVAL_LEN)?;
    let seconds = i64::from_ne_bytes(record[0..8].try_into().ok()?);
    let microseconds = i32::from_ne_bytes(record[8..12].try_into().ok()?);
    u64::try_from(seconds)
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(u64::try_from(microseconds).ok()?)
}

/// Capture the process start time on Linux via `/proc/<pid>/stat`.
///
/// Returns `None` if the information is unavailable.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-003
#[cfg(target_os = "linux")]
#[must_use]
pub fn process_start_micros(pid: u32) -> Option<u64> {
    let contents = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_linux_proc_start_micros(&contents, sys::process::clock_ticks_per_second()?)
}

/// Parse Linux `/proc/<pid>/stat` and convert field 22 (`starttime`) from
/// ticks to microseconds. The process name may contain spaces and `)`.
#[must_use]
pub fn parse_linux_proc_start_micros(stat: &str, hz: u64) -> Option<u64> {
    if hz == 0 {
        return None;
    }
    let after_comm = stat.rfind(')')?;
    let fields: Vec<&str> = stat
        .get(after_comm.checked_add(1)?..)?
        .split_whitespace()
        .collect();
    let ticks = fields.get(19)?.parse::<u64>().ok()?;
    ticks.checked_mul(1_000_000)?.checked_div(hz)
}

pub(super) fn process_exists(pid: u32) -> io::Result<bool> {
    let pid = sys::Pid::try_from(pid)
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "PID does not fit pid_t"))?;
    sys::process::exists(pid)
}

#[cfg(target_os = "macos")]
fn process_executable_path(pid: u32) -> io::Result<PathBuf> {
    sys::process::executable_path(pid)
}

#[cfg(not(target_os = "macos"))]
fn process_executable_path(pid: u32) -> io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
}

pub(super) fn process_executable_digest(pid: u32) -> io::Result<String> {
    let path = process_executable_path(pid)?;
    sha256_file(&path).map(|digest| digest_hex(&digest))
}

/// Digest of this process's own executable image.
///
/// The image backing a running process cannot change underneath it, so the
/// digest is computed once and reused. Hashing it per acquisition made
/// every lock cost a full read of the supervising binary.
fn current_executable_digest() -> Result<&'static str, ChildSessionError> {
    static DIGEST: std::sync::OnceLock<Result<String, (PathBuf, String)>> =
        std::sync::OnceLock::new();
    match DIGEST.get_or_init(|| {
        let path = std::env::current_exe()
            .map_err(|error| (PathBuf::from("<current executable>"), error.to_string()))?;
        sha256_file(&path)
            .map(|digest| digest_hex(&digest))
            .map_err(|error| (path, error.to_string()))
    }) {
        Ok(digest) => Ok(digest.as_str()),
        Err((path, detail)) => Err(ChildSessionError::ExecutableIdentity {
            path: path.clone(),
            error: io::Error::other(detail.clone()),
        }),
    }
}

pub(super) fn current_process_identity() -> Result<ProcessIdentity, ChildSessionError> {
    let pid = std::process::id();
    let digest = current_executable_digest()?;
    capture_identity(pid, digest)
}

/// Build a [`ProcessIdentity`] for a PID, capturing start time and the
/// provided executable digest.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-003
pub fn capture_identity(
    pid: u32,
    executable_digest: &str,
) -> Result<ProcessIdentity, ChildSessionError> {
    let start_time = process_start_micros(pid)
        .ok_or(ChildSessionError::IdentityUnavailable { pid })?
        .to_string();
    Ok(ProcessIdentity {
        pid,
        start_time,
        executable_digest: executable_digest.to_string(),
    })
}
