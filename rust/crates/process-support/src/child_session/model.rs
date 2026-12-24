//! The pure session model and proof result types.

use std::path::PathBuf;

// ===========================================================================
//  Session state machine (REQ-PROOF-002)
// ===========================================================================

/// The state of a ChildSession.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-002
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// Child spawned, running.
    Running,
    /// Cooperative stop requested.
    StopRequested,
    /// Child reaped (exit status stored).
    Reaped,
    /// Parent pipe handles closed.
    PipesClosed,
    /// Reader threads joined.
    Joined,
    /// Session complete: validated and cleaned up.
    Complete,
}

impl SessionState {
    /// Returns `true` if this state is terminal (no further transitions).
    #[must_use]
    pub fn is_terminal(self) -> bool {
        self == Self::Complete
    }

    /// Returns the expected next state, or `None` if terminal.
    #[must_use]
    pub fn next(self) -> Option<SessionState> {
        match self {
            Self::Running => Some(Self::StopRequested),
            Self::StopRequested => Some(Self::Reaped),
            Self::Reaped => Some(Self::PipesClosed),
            Self::PipesClosed => Some(Self::Joined),
            Self::Joined => Some(Self::Complete),
            Self::Complete => None,
        }
    }
}

// ===========================================================================
//  Process identity (REQ-PROOF-003)
// ===========================================================================

/// Process identity for orphan detection and PID-reuse prevention.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-003
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ProcessIdentity {
    /// Process ID.
    pub pid: u32,
    /// Process start time (for PID reuse detection).
    pub start_time: String,
    /// SHA-256 digest of the executable.
    pub executable_digest: String,
}

impl ProcessIdentity {
    /// Check if two identities match (same PID, same start time, same
    /// executable digest). Used to detect PID reuse.
    ///
    /// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
    /// @requirement REQ-PROOF-003
    #[must_use]
    pub fn matches(&self, other: &ProcessIdentity) -> bool {
        self.pid == other.pid
            && self.start_time == other.start_time
            && self.executable_digest == other.executable_digest
    }
}

// ===========================================================================
//  Hang classification (REQ-WATCH-004)
// ===========================================================================

/// Classification of a child that failed to respond.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-WATCH-004
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HangClassification {
    /// Child reached a watchdog limit cooperatively.
    CooperativeTimeout,
    /// Child never reached any callback; parent observed hard hang.
    ParentHardHang,
}

// ===========================================================================
//  Session result (REQ-PROOF-002)
// ===========================================================================

/// The result of a ChildSession finish attempt.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-002
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionResult {
    /// Session completed successfully with an exit status.
    Complete { exit_code: i32 },
    /// Session failed: cooperative timeout.
    CooperativeTimeout,
    /// Session failed: hard hang (no callback).
    HardHang,
    /// Session failed: reader error.
    ReaderError(String),
    /// Session failed: join panic.
    JoinPanic,
    /// Session failed: socket cleanup failure.
    SocketCleanupFailure,
    /// Session failed: spawn partial failure.
    SpawnPartialFailure,
}

// ===========================================================================
//  ChildSession model
// ===========================================================================

/// The pure model for ChildSession supervision.
///
/// This is a pure state-machine: it tracks the session state, identity, and
/// classification without spawning processes, managing pipes, or performing
/// any I/O. For production OS-level supervision see [`ChildSession`](super::ChildSession).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-002
pub struct ChildSessionModel {
    state: SessionState,
    identity: ProcessIdentity,
    socket_path: Option<PathBuf>,
    manifest_path: Option<PathBuf>,
    exit_code: Option<i32>,
    hang_classification: Option<HangClassification>,
}

impl ChildSessionModel {
    /// Create a new session model.
    #[must_use]
    pub fn new(identity: ProcessIdentity) -> Self {
        Self {
            state: SessionState::Running,
            identity,
            socket_path: None,
            manifest_path: None,
            exit_code: None,
            hang_classification: None,
        }
    }

    /// Get the current state.
    #[must_use]
    pub fn state(&self) -> SessionState {
        self.state
    }

    /// Get the process identity.
    #[must_use]
    pub fn identity(&self) -> &ProcessIdentity {
        &self.identity
    }

    /// Record a successful reap (exit status stored exactly once).
    ///
    /// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
    /// @requirement REQ-PROOF-002
    pub fn record_reap(&mut self, exit_code: i32) {
        if self.state == SessionState::Running || self.state == SessionState::StopRequested {
            self.exit_code = Some(exit_code);
            self.state = SessionState::Reaped;
        }
        // If already reaped, this is a no-op (do not call wait again).
    }

    /// Transition to pipes closed.
    pub fn close_pipes(&mut self) {
        if self.state == SessionState::Reaped {
            self.state = SessionState::PipesClosed;
        }
    }

    /// Transition to joined.
    pub fn join(&mut self) {
        if self.state == SessionState::PipesClosed {
            self.state = SessionState::Joined;
        }
    }

    /// Transition to complete.
    pub fn complete(&mut self) -> SessionResult {
        if self.state == SessionState::Joined {
            self.state = SessionState::Complete;
            if let Some(code) = self.exit_code {
                return SessionResult::Complete { exit_code: code };
            }
        }
        SessionResult::Complete { exit_code: -1 }
    }

    /// Request cooperative stop.
    pub fn request_stop(&mut self) {
        if self.state == SessionState::Running {
            self.state = SessionState::StopRequested;
        }
    }

    /// Classify hang.
    pub fn classify_hang(&mut self, classification: HangClassification) {
        self.hang_classification = Some(classification);
    }

    /// Get the hang classification.
    #[must_use]
    pub fn hang_classification(&self) -> Option<HangClassification> {
        self.hang_classification
    }

    /// Set the socket path.
    pub fn set_socket_path(&mut self, path: PathBuf) {
        self.socket_path = Some(path);
    }

    /// Set the manifest path.
    pub fn set_manifest_path(&mut self, path: PathBuf) {
        self.manifest_path = Some(path);
    }

    /// Returns `true` if the session is in a state where kill is appropriate.
    #[must_use]
    pub fn should_kill(&self) -> bool {
        matches!(self.state, SessionState::StopRequested)
    }

    /// Returns `true` if the session has been reaped.
    #[must_use]
    pub fn is_reaped(&self) -> bool {
        matches!(
            self.state,
            SessionState::Reaped
                | SessionState::PipesClosed
                | SessionState::Joined
                | SessionState::Complete
        )
    }
}

// ===========================================================================
//  Proof run types (REQ-PROOF-001..008)
// ===========================================================================

/// The type of proof run.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-001..008
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofType {
    /// Main menu navigation proof (NewGame → LoadGame).
    MainMenu,
    /// Watchdog cooperative timeout proof.
    Watchdog,
    /// Inactive smoke transport proof.
    InactiveSmoke,
    /// Controlled hard hang proof.
    HardHang,
}

/// The result of a proof run.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P08
/// @requirement REQ-PROOF-007
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofResult {
    /// The proof type.
    pub proof_type: ProofType,
    /// Whether the proof passed.
    pub passed: bool,
    /// The exit code of the child.
    pub exit_code: Option<i32>,
    /// Hang classification if applicable.
    pub hang_classification: Option<HangClassification>,
    /// Whether the teardown receipt was created.
    pub teardown_receipt_created: bool,
    /// Whether the proof report was created.
    pub proof_report_created: bool,
    /// Whether orphan check passed.
    pub orphan_check_passed: bool,
}

impl ProofResult {
    /// Create a passing proof result.
    #[must_use]
    pub fn passed(proof_type: ProofType, exit_code: i32) -> Self {
        Self {
            proof_type,
            passed: true,
            exit_code: Some(exit_code),
            hang_classification: None,
            teardown_receipt_created: true,
            proof_report_created: true,
            orphan_check_passed: true,
        }
    }

    /// Create a failing proof result.
    #[must_use]
    pub fn failed(proof_type: ProofType, classification: HangClassification) -> Self {
        Self {
            proof_type,
            passed: false,
            exit_code: None,
            hang_classification: Some(classification),
            teardown_receipt_created: false,
            proof_report_created: false,
            orphan_check_passed: false,
        }
    }
}

#[cfg(test)]
mod tests;
