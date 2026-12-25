//! The process a run supervised, and what a later run may do about a leftover.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::errors::ChildSessionError;
use super::process_identity::{process_executable_digest, process_exists, process_start_micros};
use super::run_lock::{atomic_publish_json, lock_paths};
use crate::child_session::ProcessIdentity;
use crate::os as sys;

const OWNED_PROCESS_RECORD_NAME: &str = ".uqm-run-child.json";

/// The process a run supervised, recorded so a later run can tell a
/// leftover child of its own from an unrelated process that reused the pid.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OwnedProcessRecord {
    pub schema: String,
    pub identity: ProcessIdentity,
}

pub(crate) const OWNED_PROCESS_SCHEMA: &str = "uqm-run-owned-process-v1";

/// What a stale-process scan found, and what it did about it.
///
/// Recorded rather than collapsed into a boolean so the decision is visible
/// in retained evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaleProcessScan {
    /// No previous run recorded a supervised process for this root.
    NoRecord,
    /// A process was recorded and is provably gone.
    Departed { identity: ProcessIdentity },
    /// A recorded process was still alive, verified to be the same process,
    /// and terminated.
    Reclaimed {
        identity: ProcessIdentity,
        term_sent: bool,
        kill_sent: bool,
    },
}

impl StaleProcessScan {
    /// Whether the scan proved no matching process is alive.
    ///
    /// Ambiguity never reaches here: it is an error, not a verdict.
    #[must_use]
    pub fn proves_absence(&self) -> bool {
        match self {
            Self::NoRecord | Self::Departed { .. } => true,
            Self::Reclaimed { .. } => true,
        }
    }

    /// The identity the scan acted on, if any.
    #[must_use]
    pub fn identity(&self) -> Option<&ProcessIdentity> {
        match self {
            Self::NoRecord => None,
            Self::Departed { identity } | Self::Reclaimed { identity, .. } => Some(identity),
        }
    }
}

/// Every control-plane path a run publishes beside its root.
///
/// Named so a finished run can prove it released each one, rather than
/// each caller rebuilding the paths and drifting from the truth.
#[must_use]
pub fn ownership_artifacts(root: &Path) -> Vec<(&'static str, PathBuf)> {
    let (guard, owner) = lock_paths(root);
    vec![
        ("run lock guard", guard),
        ("run owner record", owner),
        ("owned process record", owned_process_path(root)),
    ]
}

pub(super) fn owned_process_path(root: &Path) -> PathBuf {
    match (root.parent(), root.file_name()) {
        (Some(parent), Some(name)) => parent.join(format!(
            ".{}{OWNED_PROCESS_RECORD_NAME}",
            name.to_string_lossy()
        )),
        _ => root.join(OWNED_PROCESS_RECORD_NAME),
    }
}

/// Record the process a run supervises, beside its run root.
pub fn record_owned_process(
    root: &Path,
    identity: &ProcessIdentity,
) -> Result<(), ChildSessionError> {
    let record = OwnedProcessRecord {
        schema: OWNED_PROCESS_SCHEMA.to_string(),
        identity: identity.clone(),
    };
    atomic_publish_json(&owned_process_path(root), &record, "publish owned process")
}

/// Forget the supervised process once it has been reaped.
pub fn clear_owned_process(root: &Path) -> Result<(), ChildSessionError> {
    let path = owned_process_path(root);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(ChildSessionError::RunLockIo {
            path,
            operation: "clear owned process",
            error,
        }),
    }
}

/// Verify a recorded process is still the one that was recorded.
///
/// Exactness is the point: a pid alone proves nothing once pids are reused,
/// so the start time and the executable image must both agree.
fn recorded_process_state(recorded: &ProcessIdentity) -> Result<Option<bool>, ChildSessionError> {
    if !process_exists(recorded.pid).map_err(|error| ChildSessionError::RunLockIo {
        path: PathBuf::from("<process table>"),
        operation: "test recorded process",
        error,
    })? {
        return Ok(None);
    }
    let Some(start_time) = process_start_micros(recorded.pid) else {
        return Ok(Some(false));
    };
    if start_time.to_string() != recorded.start_time {
        return Ok(Some(false));
    }
    let digest = match process_executable_digest(recorded.pid) {
        Ok(digest) => digest,
        Err(_) => return Ok(Some(false)),
    };
    Ok(Some(digest == recorded.executable_digest))
}

/// Refuse to start while a previous run of this root may still be running.
///
/// A recorded process that is provably the same process is terminated. A
/// live process that does not match exactly is ambiguous: nothing is
/// signalled and the scan fails closed. Nothing is ever matched by name,
/// by pattern or by uid.
pub fn scan_stale_owned_process(
    root: &Path,
    grace: Duration,
) -> Result<StaleProcessScan, ChildSessionError> {
    let path = owned_process_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(StaleProcessScan::NoRecord),
        Err(error) => {
            return Err(ChildSessionError::RunLockIo {
                path,
                operation: "read owned process",
                error,
            })
        }
    };
    let record: OwnedProcessRecord =
        serde_json::from_slice(&bytes).map_err(|error| ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: None,
            detail: format!(
                "cannot parse owned process record {}: {error}",
                path.display()
            ),
        })?;
    if record.schema != OWNED_PROCESS_SCHEMA {
        return Err(ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: None,
            detail: "owned process record schema is invalid".to_string(),
        });
    }
    let identity = record.identity;
    match recorded_process_state(&identity)? {
        None => {
            clear_owned_process(root)?;
            Ok(StaleProcessScan::Departed { identity })
        }
        Some(false) => Err(ChildSessionError::RunLockAmbiguous {
            root: root.to_path_buf(),
            owner: Some(Box::new(identity)),
            detail: "a live process holds the recorded pid but is not the recorded process"
                .to_string(),
        }),
        Some(true) => {
            let outcome = terminate_verified_stale(&identity, grace)?;
            clear_owned_process(root)?;
            Ok(outcome)
        }
    }
}

/// Signal a process that has been verified to be the recorded one.
///
/// The identity is re-verified immediately before each signal, so a pid
/// recycled between the check and the signal is never touched.
fn terminate_verified_stale(
    identity: &ProcessIdentity,
    grace: Duration,
) -> Result<StaleProcessScan, ChildSessionError> {
    let pid = sys::Pid::try_from(identity.pid).map_err(|_| ChildSessionError::RunLockIo {
        path: PathBuf::from("<process table>"),
        operation: "convert recorded pid",
        error: io::Error::new(ErrorKind::InvalidInput, "PID does not fit pid_t"),
    })?;
    let mut term_sent = false;
    let mut kill_sent = false;
    for (signal, sent) in [
        (sys::SIGTERM, &mut term_sent),
        (sys::SIGKILL, &mut kill_sent),
    ] {
        if recorded_process_state(identity)? != Some(true) {
            break;
        }
        // The identity was re-verified immediately above, so this signals the
        // exact recorded process and never a recycled pid.
        if sys::process::send_signal(pid, signal).is_ok() {
            *sent = true;
        }
        let deadline = std::time::Instant::now() + grace;
        while std::time::Instant::now() < deadline {
            if recorded_process_state(identity)? != Some(true) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if recorded_process_state(identity)? != Some(true) {
            break;
        }
    }
    if recorded_process_state(identity)? == Some(true) {
        return Err(ChildSessionError::RunLockAmbiguous {
            root: PathBuf::from("<process table>"),
            owner: Some(Box::new(identity.clone())),
            detail: "the recorded process survived termination".to_string(),
        });
    }
    Ok(StaleProcessScan::Reclaimed {
        identity: identity.clone(),
        term_sent,
        kill_sent,
    })
}
