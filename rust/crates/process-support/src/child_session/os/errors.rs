//! What can go wrong while supervising a child, and how it is reported.

use std::io;
use std::path::{Path, PathBuf};

use crate::child_session::ProcessIdentity;

/// Which output stream a value relates to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// Errors produced by [`ChildSession`](super::ChildSession).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-002
#[derive(Debug)]
pub enum ChildSessionError {
    /// `spawn` failed before any child existed.
    Spawn(io::Error),
    /// Setup failed after launch, followed by a cleanup failure.
    PartialSpawn {
        primary: Box<ChildSessionError>,
        cleanup: Box<ChildSessionError>,
    },
    /// Creating or writing a log file failed.
    LogOpen {
        stream: StreamKind,
        error: io::Error,
    },
    /// A requested child pipe was unexpectedly unavailable.
    PipeUnavailable { stream: StreamKind },
    /// Starting a named reader thread failed.
    ReaderStart {
        stream: StreamKind,
        error: io::Error,
    },
    /// A reader thread encountered an I/O error.
    Reader {
        stream: StreamKind,
        error: io::Error,
    },
    /// A reader thread panicked and could not be joined cleanly.
    JoinPanic { stream: StreamKind },
    /// A reader did not complete within the bounded teardown interval.
    ReaderCompletionTimeout { stream: StreamKind },
    /// The child produced more output than the byte budget allows.
    BudgetExceeded { stream: StreamKind },
    /// The child was still live after the timeout and grace period.
    Timeout {
        /// Whether SIGTERM was sent.
        term_sent: bool,
        /// Whether SIGKILL was sent.
        kill_sent: bool,
    },
    /// Exact process start identity could not be captured.
    IdentityUnavailable { pid: u32 },
    /// The executable named by the command could not be resolved or hashed.
    ExecutableIdentity { path: PathBuf, error: io::Error },
    /// The command executable does not match its declared provenance digest.
    ExecutableDigestMismatch {
        path: PathBuf,
        declared: String,
        actual: String,
    },
    /// Another live process already owns the run output root.
    RunLockConflict {
        root: PathBuf,
        owner: Box<ProcessIdentity>,
    },
    /// A run-lock record names a live process but cannot be matched exactly.
    RunLockAmbiguous {
        root: PathBuf,
        owner: Option<Box<ProcessIdentity>>,
        detail: String,
    },
    /// Run-lock storage or locking failed.
    RunLockIo {
        path: PathBuf,
        operation: &'static str,
        error: io::Error,
    },
    /// Signaling the owned process group failed for a reason other than it exiting.
    Signal {
        pid: u32,
        signal: i32,
        error: io::Error,
    },
    /// Parent-side observation of the exact child failed.
    Observer(io::Error),
    /// Registering or unregistering the nested process group failed.
    Registration(io::Error),
    /// Checking the owned process group failed.
    ProcessGroup(io::Error),
    /// Waiting for the exact child failed.
    Wait(io::Error),
    /// The exact child did not become waitable before the reap deadline.
    ReapTimeout { pid: u32 },
    /// The process anchor entered an impossible cleanup transition.
    CleanupState { detail: &'static str },
    /// The owned process group still had members after teardown.
    Orphan { pid: u32 },
}

impl std::fmt::Display for ChildSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(e) => write!(f, "spawn failed: {e}"),
            Self::PartialSpawn { primary, cleanup } => {
                write!(f, "{primary}; cleanup: {cleanup}")
            }
            Self::LogOpen { stream, error } => {
                write!(f, "log open failed for {stream:?}: {error}")
            }
            Self::PipeUnavailable { stream } => {
                write!(f, "piped {stream:?} was unavailable after spawn")
            }
            Self::ReaderStart { stream, error } => {
                write!(f, "reader thread start failed for {stream:?}: {error}")
            }
            Self::Reader { stream, error } => {
                write!(f, "reader error on {stream:?}: {error}")
            }
            Self::JoinPanic { stream } => write!(f, "reader thread panic on {stream:?}"),
            Self::ReaderCompletionTimeout { stream } => {
                write!(f, "reader completion timed out on {stream:?}")
            }
            Self::BudgetExceeded { stream } => {
                write!(f, "byte budget exceeded on {stream:?}")
            }
            Self::Timeout {
                term_sent,
                kill_sent,
            } => {
                write!(f, "child timed out (term={term_sent}, kill={kill_sent})")
            }
            Self::IdentityUnavailable { pid } => {
                write!(f, "process start identity unavailable for pid {pid}")
            }
            Self::ExecutableIdentity { path, error } => write!(
                f,
                "cannot establish executable identity for {}: {error}",
                path.display()
            ),
            Self::ExecutableDigestMismatch {
                path,
                declared,
                actual,
            } => write_digest_mismatch(f, path, declared, actual),
            Self::RunLockConflict { root, owner } => write_lock_conflict(f, root, owner),
            Self::RunLockAmbiguous {
                root,
                owner,
                detail,
            } => write_lock_ambiguous(f, root, owner.as_deref(), detail),
            Self::RunLockIo {
                path,
                operation,
                error,
            } => write!(
                f,
                "run-lock {operation} failed for {}: {error}",
                path.display()
            ),
            Self::Signal { pid, signal, error } => {
                write!(f, "signal {signal} failed for process group {pid}: {error}")
            }
            Self::Observer(error) => write!(f, "child observation failed: {error}"),
            Self::Registration(error) => {
                write!(f, "nested process-group registration failed: {error}")
            }
            Self::ProcessGroup(error) => {
                write!(f, "process group observation failed: {error}")
            }
            Self::Wait(error) => write!(f, "wait failed: {error}"),
            Self::ReapTimeout { pid } => write!(f, "child reap deadline expired for pid {pid}"),
            Self::CleanupState { detail } => {
                write!(f, "invalid child cleanup state: {detail}")
            }
            Self::Orphan { pid } => write!(f, "process group still has members: pgid {pid}"),
        }
    }
}

fn write_digest_mismatch(
    f: &mut std::fmt::Formatter<'_>,
    path: &Path,
    declared: &str,
    actual: &str,
) -> std::fmt::Result {
    write!(
        f,
        "executable digest mismatch for {}: declared {declared}, actual {actual}",
        path.display()
    )
}

fn write_lock_conflict(
    f: &mut std::fmt::Formatter<'_>,
    root: &Path,
    owner: &ProcessIdentity,
) -> std::fmt::Result {
    write!(
        f,
        "run output {} is owned by live pid {} started at {} with executable {}",
        root.display(),
        owner.pid,
        owner.start_time,
        owner.executable_digest
    )
}

fn write_lock_ambiguous(
    f: &mut std::fmt::Formatter<'_>,
    root: &Path,
    owner: Option<&ProcessIdentity>,
    detail: &str,
) -> std::fmt::Result {
    write!(
        f,
        "run output {} has ambiguous ownership{}: {detail}",
        root.display(),
        owner
            .map(|identity| format!(" by pid {}", identity.pid))
            .unwrap_or_default()
    )
}

impl std::error::Error for ChildSessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::PartialSpawn { primary, .. } => Some(primary.as_ref()),
            Self::Spawn(e)
            | Self::ExecutableIdentity { error: e, .. }
            | Self::RunLockIo { error: e, .. }
            | Self::LogOpen { error: e, .. }
            | Self::ReaderStart { error: e, .. }
            | Self::Reader { error: e, .. }
            | Self::Signal { error: e, .. }
            | Self::Observer(e)
            | Self::Registration(e)
            | Self::ProcessGroup(e)
            | Self::Wait(e) => Some(e),
            _ => None,
        }
    }
}
