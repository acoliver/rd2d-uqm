//! What a finished supervision reports.

use std::process::ExitStatus;

use super::errors::ChildSessionError;
use crate::child_session::output::DrainResult;
use crate::child_session::ProcessIdentity;

/// Bounded prefixes and total observed bytes for an outer controller.
#[derive(Debug, Default)]
pub struct CapturedOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_bytes_seen: u64,
    pub stderr_bytes_seen: u64,
}

/// Detailed receipt from a completed [`ChildSession`](super::ChildSession) run, including
/// failure paths where the exact child was still reaped and its output
/// pipes were drained.
#[derive(Debug)]
pub struct ChildSessionReceipt {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub reaped_status: Option<ExitStatus>,
    pub term_sent: bool,
    pub kill_sent: bool,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub output_drained: bool,
    pub orphan_check_passed: bool,
    /// Cleanup failures and exhausted group checks, even when another error
    /// (such as the run timeout) remains the primary failure.
    pub cleanup_diagnostics: Vec<String>,
    pub identity: ProcessIdentity,
    pub captured: CapturedOutput,
    /// Live descendants were observed after the exact child exited.
    pub descendants_observed: bool,
}

impl ChildSessionReceipt {
    /// No exit, drain or group observation has been obtained for this identity.
    pub fn unobserved(identity: ProcessIdentity) -> Self {
        Self {
            exit_code: None,
            signal: None,
            reaped_status: None,
            term_sent: false,
            kill_sent: false,
            stdout_bytes: 0,
            stderr_bytes: 0,
            output_drained: false,
            orphan_check_passed: false,
            cleanup_diagnostics: Vec::new(),
            identity,
            captured: CapturedOutput::default(),
            descendants_observed: false,
        }
    }
}

/// A post-spawn failure coupled to the trustworthy cleanup receipt.
#[derive(Debug)]
pub struct ChildSessionFailure {
    pub error: ChildSessionError,
    pub receipt: Box<ChildSessionReceipt>,
}

impl std::fmt::Display for ChildSessionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)?;
        for detail in &self.receipt.cleanup_diagnostics {
            write!(f, "; cleanup: {detail}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ChildSessionFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

#[derive(Debug)]
pub(super) struct WaitOutcome {
    pub(super) status: Option<ExitStatus>,
    pub(super) descendants_observed: bool,
    pub(super) term_sent: bool,
    pub(super) kill_sent: bool,
    pub(super) group_empty: bool,
    pub(super) failure: Option<ChildSessionError>,
    pub(super) cleanup_diagnostics: Vec<String>,
}

pub(super) fn receipt_from(
    identity: &ProcessIdentity,
    outcome: &WaitOutcome,
    stdout: &mut Result<DrainResult, ChildSessionError>,
    stderr: &mut Result<DrainResult, ChildSessionError>,
    orphan_ok: bool,
) -> ChildSessionReceipt {
    use std::os::unix::process::ExitStatusExt;
    ChildSessionReceipt {
        reaped_status: outcome.status,
        exit_code: outcome.status.and_then(|status| status.code()),
        signal: outcome.status.and_then(|status| status.signal()),
        term_sent: outcome.term_sent,
        kill_sent: outcome.kill_sent,
        stdout_bytes: stdout.as_ref().map_or(0, |result| result.bytes_written),
        stderr_bytes: stderr.as_ref().map_or(0, |result| result.bytes_written),
        output_drained: stdout.as_ref().is_ok_and(|result| result.reached_eof)
            && stderr.as_ref().is_ok_and(|result| result.reached_eof),
        orphan_check_passed: orphan_ok,
        cleanup_diagnostics: outcome.cleanup_diagnostics.clone(),
        identity: identity.clone(),
        captured: CapturedOutput {
            stdout_bytes_seen: stdout.as_ref().map_or(0, |result| result.bytes_written),
            stderr_bytes_seen: stderr.as_ref().map_or(0, |result| result.bytes_written),
            stdout: stdout.as_mut().map_or_else(
                |_| Vec::new(),
                |result| std::mem::take(&mut result.captured),
            ),
            stderr: stderr.as_mut().map_or_else(
                |_| Vec::new(),
                |result| std::mem::take(&mut result.captured),
            ),
        },
        descendants_observed: outcome.descendants_observed,
    }
}
