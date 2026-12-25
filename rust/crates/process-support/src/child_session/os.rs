//! Production ChildSession supervisor (`cfg(unix)`).
//!
//! Real OS-level supervisor: spawns an exact `std::process::Child`, drains
//! stdout/stderr concurrently into bounded log files, records PID/start-time
//! identity, owns a single wait/reap path, and supervises the new process group
//! rooted at that child through reader completion and orphan verification.

mod cleanup;
mod command;
mod errors;
mod group;
mod owned_process;
mod process_identity;
mod receipt;
mod run_lock;
mod supervisor;

pub use command::{command_executable_digest, verified_command_digest};
pub use errors::{ChildSessionError, StreamKind};
pub use owned_process::{
    clear_owned_process, ownership_artifacts, record_owned_process, scan_stale_owned_process,
    OwnedProcessRecord, StaleProcessScan,
};
pub use process_identity::{capture_identity, parse_linux_proc_start_micros, process_start_micros};
pub use receipt::{CapturedOutput, ChildSessionFailure, ChildSessionReceipt};
pub use run_lock::{RunLock, RunLockRecovery};
pub use supervisor::{ChildSession, ChildSessionConfig};

#[cfg(test)]
pub(super) use super::output::DrainResult;
#[cfg(test)]
pub(super) use cleanup::{cleanup_partial_spawn, cleanup_partial_spawn_with_inspector};
#[cfg(all(test, target_os = "linux"))]
pub(super) use group::linux_stat_is_live_group_member;
#[cfg(all(test, target_os = "macos"))]
pub(super) use group::macos_group_and_state;
#[cfg(test)]
pub(super) use group::LeaderAnchor;
#[cfg(test)]
pub(super) use run_lock::RUN_LOCK_RECORD_NAME;
#[cfg(test)]
pub(super) use supervisor::poll_timeout;
