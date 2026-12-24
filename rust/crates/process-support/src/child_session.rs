//! ChildSession supervision: pure model and production supervisor.
//!
//! ## Pure model
//!
//! [`ChildSessionModel`] is a pure state-machine for session lifecycle. It
//! tracks state transitions, identity, and hang classification without any
//! I/O or process management.
//!
//! ## Production supervisor (`cfg(unix)`)
//!
//! [`ChildSession`] is a real OS-level supervisor: spawns an exact
//! `std::process::Child`, drains piped stdout/stderr concurrently into
//! bounded log files, records PID/start-time identity, and owns a single
//! wait/reap path. The exact child owns a new session when standalone or a new
//! process group when nested under a containment monitor. That group receives
//! cooperative SIGTERM then SIGKILL during teardown. The supervisor verifies
//! that the group is empty, bounds reader completion,
//! and provides a non-panicking Drop backstop.
//!
//! @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
//! @requirement REQ-PROOF-002

#![forbid(unsafe_code)]

#[cfg(unix)]
use std::io;

mod model;
#[cfg(unix)]
mod nested_group;
#[cfg(unix)]
mod os;
#[cfg(unix)]
#[path = "child_session/output.rs"]
mod output;

pub use model::{
    ChildSessionModel, HangClassification, ProcessIdentity, ProofResult, ProofType, SessionResult,
    SessionState,
};
#[cfg(unix)]
pub use nested_group::{
    monitor_handshake_timeout, read_nested_group_request, write_nested_group_response,
    NestedGroupOperation, NestedGroupProtocol, NestedGroupRequest, MONITOR_HANDSHAKE_FLOOR,
    NESTED_GROUP_REGISTRATION_FD_ENV, NESTED_GROUP_TOKEN_READ_FD_ENV,
    NESTED_GROUP_TOKEN_WRITE_FD_ENV,
};
#[cfg(unix)]
pub use os::parse_linux_proc_start_micros;
#[cfg(unix)]
pub use os::process_start_micros;
#[cfg(unix)]
pub use os::{
    capture_identity, clear_owned_process, command_executable_digest, ownership_artifacts,
    record_owned_process, scan_stale_owned_process, verified_command_digest, CapturedOutput,
    ChildSession, ChildSessionConfig, ChildSessionError, ChildSessionFailure, ChildSessionReceipt,
    OwnedProcessRecord, RunLock, RunLockRecovery, StaleProcessScan, StreamKind,
};

/// Blocks a polling loop for up to `timeout`, returning early when the peer
/// it is waiting on is known to have changed something.
///
/// A return, whether early or at the timeout, only says the caller should
/// poll again. Callers keep their own deadlines and always pass a bounded
/// timeout, so a lost wake-up degrades to plain polling.
pub trait ChangeWait {
    /// Maximum interval for lifecycle checks when no peer notification arrives.
    fn poll_interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(1)
    }

    fn wait(&self, timeout: std::time::Duration) -> std::io::Result<()>;
}

/// [`ChangeWait`] that always sleeps for the full timeout.
#[derive(Debug, Clone, Copy, Default)]
pub struct SleepWait;

impl ChangeWait for SleepWait {
    fn wait(&self, timeout: std::time::Duration) -> std::io::Result<()> {
        std::thread::sleep(timeout);
        Ok(())
    }
}

#[cfg(unix)]
pub use crate::os::descriptor::{guard_descriptor_inheritance, DescriptorInheritanceGuard};

/// Spawn `command` while no other thread is between creating a descriptor and
/// marking it close-on-exec.
#[cfg(unix)]
pub fn spawn_guarded(command: &mut std::process::Command) -> io::Result<std::process::Child> {
    let _guard = guard_descriptor_inheritance();
    command.spawn()
}

/// Non-Unix outer tooling retains its leader-only exit observation. It makes
/// no process-group or pipe-drain claim; those capabilities belong to the Unix supervisor.
#[cfg(any(not(unix), test))]
pub fn finish_outer_child(
    mut child: std::process::Child,
    budget: std::time::Duration,
) -> Result<(std::process::ExitStatus, bool), String> {
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok((status, false)),
            Ok(None) => (),
            Err(error) => {
                let cleanup = terminate_outer_child(&mut child);
                return Err(match cleanup {
                    Ok(_) => format!("poll replay process: {error}"),
                    Err(cleanup) => format!("poll replay process: {error}; cleanup: {cleanup}"),
                });
            }
        }
        if started.elapsed() >= budget {
            return terminate_outer_child(&mut child).map(|status| (status, true));
        }
        std::thread::sleep(
            std::time::Duration::from_millis(5).min(budget.saturating_sub(started.elapsed())),
        );
    }
}

#[cfg(any(not(unix), test))]
fn terminate_outer_child(
    child: &mut std::process::Child,
) -> Result<std::process::ExitStatus, String> {
    let signal_error = child.kill().err();
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() < std::time::Duration::from_secs(2) => (),
            result => return Err(format!("process {} failed to reap after kill (kill_error={signal_error:?}, wait={result:?})", child.id())),
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

// clippy treats only a bare `cfg(test)` as test code.
#[cfg(test)]
#[cfg(unix)]
mod os_tests;
