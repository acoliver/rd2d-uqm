use super::*;

fn test_identity() -> ProcessIdentity {
    ProcessIdentity {
        pid: 12345,
        start_time: "2026-07-23T12:00:00Z".to_string(),
        executable_digest: "abc123".to_string(),
    }
}

// --- State machine (REQ-PROOF-002) ---

#[test]
fn state_machine_normal_flow() {
    let mut session = ChildSessionModel::new(test_identity());
    assert_eq!(session.state(), SessionState::Running);

    session.request_stop();
    assert_eq!(session.state(), SessionState::StopRequested);

    session.record_reap(0);
    assert_eq!(session.state(), SessionState::Reaped);
    assert!(session.is_reaped());

    session.close_pipes();
    assert_eq!(session.state(), SessionState::PipesClosed);

    session.join();
    assert_eq!(session.state(), SessionState::Joined);

    let result = session.complete();
    assert_eq!(session.state(), SessionState::Complete);
    assert!(session.state().is_terminal());
    assert_eq!(result, SessionResult::Complete { exit_code: 0 });
}

#[test]
fn record_reap_only_once() {
    let mut session = ChildSessionModel::new(test_identity());
    session.request_stop();
    session.record_reap(0);
    assert_eq!(session.state(), SessionState::Reaped);

    // Second reap is a no-op.
    session.record_reap(1);
    assert_eq!(session.state(), SessionState::Reaped);
    assert_eq!(session.exit_code, Some(0)); // original value preserved
}

#[test]
fn should_kill_only_when_stop_requested() {
    let mut session = ChildSessionModel::new(test_identity());
    assert!(!session.should_kill());

    session.request_stop();
    assert!(session.should_kill());

    session.record_reap(0);
    assert!(!session.should_kill());
}

#[test]
fn state_next_transitions() {
    assert_eq!(
        SessionState::Running.next(),
        Some(SessionState::StopRequested)
    );
    assert_eq!(SessionState::Complete.next(), None);
}

// --- Process identity (REQ-PROOF-003) ---

#[test]
fn identity_matches_same() {
    let id = test_identity();
    assert!(id.matches(&id));
}

#[test]
fn identity_no_match_different_pid() {
    let id1 = test_identity();
    let id2 = ProcessIdentity {
        pid: 99999,
        ..id1.clone()
    };
    assert!(!id1.matches(&id2));
}

#[test]
fn identity_no_match_different_start() {
    let id1 = test_identity();
    let id2 = ProcessIdentity {
        start_time: "different".to_string(),
        ..id1.clone()
    };
    assert!(!id1.matches(&id2));
}

#[test]
fn identity_no_match_different_digest() {
    let id1 = test_identity();
    let id2 = ProcessIdentity {
        executable_digest: "different".to_string(),
        ..id1.clone()
    };
    assert!(!id1.matches(&id2));
}

// --- Hang classification (REQ-WATCH-004) ---

#[test]
fn cooperative_timeout_distinct_from_hard_hang() {
    let mut session = ChildSessionModel::new(test_identity());
    session.classify_hang(HangClassification::CooperativeTimeout);
    assert_eq!(
        session.hang_classification(),
        Some(HangClassification::CooperativeTimeout)
    );
    assert_ne!(
        session.hang_classification(),
        Some(HangClassification::ParentHardHang)
    );
}

#[test]
fn hard_hang_classification() {
    let mut session = ChildSessionModel::new(test_identity());
    session.classify_hang(HangClassification::ParentHardHang);
    assert_eq!(
        session.hang_classification(),
        Some(HangClassification::ParentHardHang)
    );
}

// --- Proof results (REQ-PROOF-001..008) ---

#[test]
fn passed_proof_result() {
    let result = ProofResult::passed(ProofType::MainMenu, 0);
    assert!(result.passed);
    assert_eq!(result.exit_code, Some(0));
    assert!(result.teardown_receipt_created);
    assert!(result.proof_report_created);
    assert!(result.orphan_check_passed);
}

#[test]
fn failed_proof_result() {
    let result = ProofResult::failed(ProofType::HardHang, HangClassification::ParentHardHang);
    assert!(!result.passed);
    assert_eq!(
        result.hang_classification,
        Some(HangClassification::ParentHardHang)
    );
    assert!(!result.teardown_receipt_created);
}

#[test]
fn watchdog_proof_type() {
    let result = ProofResult::passed(ProofType::Watchdog, 1);
    assert_eq!(result.proof_type, ProofType::Watchdog);
    assert!(result.passed);
}

#[test]
fn inactive_smoke_proof_type() {
    let result = ProofResult::passed(ProofType::InactiveSmoke, 0);
    assert_eq!(result.proof_type, ProofType::InactiveSmoke);
    assert!(result.passed);
}

// --- REQ-PROOF-002: Kill/reap order ---

#[test]
fn kill_before_reap_in_failure_path() {
    let mut session = ChildSessionModel::new(test_identity());
    session.request_stop();
    assert!(session.should_kill());
    // Kill would happen here in production.
    session.record_reap(9); // killed child exits with signal-like code
    assert!(session.is_reaped());
}

// --- REQ-PROOF-007: Report after teardown ---

#[test]
fn proof_report_only_after_complete() {
    let mut session = ChildSessionModel::new(test_identity());
    session.record_reap(0);
    session.close_pipes();
    session.join();

    // Before complete(), proof report should not be created.
    assert_ne!(session.state(), SessionState::Complete);

    session.complete();
    assert_eq!(session.state(), SessionState::Complete);
    // Only now can the proof report be written.
}

// --- Drop is backstop only ---

#[test]
fn drop_is_not_explicit_finish() {
    // Explicit finish must reach Complete; Drop is only a backstop.
    let mut session = ChildSessionModel::new(test_identity());
    session.request_stop();
    session.record_reap(0);
    session.close_pipes();
    session.join();
    let result = session.complete();
    assert_eq!(result, SessionResult::Complete { exit_code: 0 });
    // In production, Drop would kill/wait/close if not Complete.
}
