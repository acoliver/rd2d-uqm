use super::*;
use crate::child_session::os::cleanup::{
    group_wait_exhausted_detail, partial_spawn_failure, reap_until_with, record_group_wait_result,
    remember_cleanup_failure,
};
use crate::child_session::os::errors::StreamKind;
use crate::child_session::os::receipt::{receipt_from, ChildSessionFailure, WaitOutcome};
use crate::child_session::output::DrainResult;
use crate::child_session::ProcessIdentity;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

#[test]
fn leader_anchor_remains_owned_from_observation_through_signal_boundary() {
    let mut anchor = LeaderAnchor {
        pid: 123,
        monitor_anchor_pid: None,
        observed: true,
        reaped: false,
    };
    assert!(anchor.permits_group_operation());
    anchor.mark_reaped().unwrap();
    assert!(!anchor.permits_group_operation());
    assert!(matches!(
        anchor.mark_reaped(),
        Err(ChildSessionError::CleanupState { .. })
    ));
}

#[test]
fn bounded_reap_reports_deadline_without_blocking_wait() {
    let mut attempts = 0;
    let result = reap_until_with(Instant::now(), || {
        attempts += 1;
        Ok::<Option<()>, io::Error>(None)
    })
    .unwrap();
    assert_eq!(result, None);
    assert_eq!(attempts, 1);
}

#[test]
fn bounded_reap_propagates_observation_failure() {
    let error = reap_until_with::<(), _>(Instant::now() + Duration::from_secs(1), || {
        Err(io::Error::other("injected wait failure"))
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "injected wait failure");
}

#[test]
fn cleanup_diagnostics_retain_inspection_errno_after_timeout() {
    use std::os::unix::process::ExitStatusExt;

    let mut failure = Some(ChildSessionError::Timeout {
        term_sent: true,
        kill_sent: true,
    });
    let mut cleanup_diagnostics = Vec::new();
    let inspection = io::Error::from_raw_os_error(sys::EACCES);
    let expected = format!("ProcessGroup({inspection:?})");
    let group_empty = record_group_wait_result(
        Err(ChildSessionError::ProcessGroup(inspection)),
        &mut failure,
        &mut cleanup_diagnostics,
    );
    assert!(!group_empty);
    assert!(matches!(failure, Some(ChildSessionError::Timeout { .. })));
    assert_eq!(
        cleanup_diagnostics.as_slice(),
        std::slice::from_ref(&expected)
    );

    let outcome = WaitOutcome {
        status: Some(ExitStatus::from_raw(sys::SIGKILL)),
        descendants_observed: false,
        term_sent: true,
        kill_sent: true,
        group_empty,
        failure,
        cleanup_diagnostics,
    };
    let identity = ProcessIdentity {
        pid: 123,
        start_time: "fixture-start".into(),
        executable_digest: "fixture-digest".into(),
    };
    let drained = || {
        Ok(DrainResult {
            reached_eof: true,
            ..DrainResult::default()
        })
    };
    let receipt = receipt_from(
        &identity,
        &outcome,
        &mut drained(),
        &mut drained(),
        group_empty,
    );
    assert!(!receipt.orphan_check_passed);
    assert!(receipt.output_drained);
    assert_eq!(receipt.signal, Some(sys::SIGKILL));
    assert_eq!(
        receipt.cleanup_diagnostics.as_slice(),
        std::slice::from_ref(&expected)
    );
    let failure = ChildSessionFailure {
        error: outcome.failure.unwrap(),
        receipt: Box::new(receipt),
    };
    assert!(failure.to_string().contains(&expected));
}

#[test]
fn cleanup_diagnostics_distinguish_unobserved_leader_from_live_member() {
    let mut anchor = LeaderAnchor {
        pid: 123,
        monitor_anchor_pid: Some(124),
        observed: false,
        reaped: false,
    };
    let mut failure = None;
    let mut diagnostics = Vec::new();
    assert!(!record_group_wait_result(
        Ok(Some(group_wait_exhausted_detail(&anchor, None))),
        &mut failure,
        &mut diagnostics,
    ));
    anchor.observed = true;
    assert!(!record_group_wait_result(
        Ok(Some(group_wait_exhausted_detail(&anchor, Some(125)))),
        &mut failure,
        &mut diagnostics,
    ));
    assert!(record_group_wait_result(
        Ok(None),
        &mut failure,
        &mut diagnostics
    ));
    assert!(failure.is_none());
    assert_eq!(diagnostics, [
        "group 123 cleanup grace exhausted: leader_observed=false, live_member=None, ignored=[123, 124]",
        "group 123 cleanup grace exhausted: leader_observed=true, live_member=Some(125), ignored=[123, 124]",
    ]);
}

#[test]
fn cleanup_diagnostics_do_not_replace_the_first_cleanup_error() {
    let mut failure = None;
    let mut diagnostics = Vec::new();
    for errno in [sys::EACCES, sys::ESRCH] {
        remember_cleanup_failure(
            &mut failure,
            &mut diagnostics,
            ChildSessionError::ProcessGroup(io::Error::from_raw_os_error(errno)),
        );
    }
    assert!(
        matches!(failure, Some(ChildSessionError::ProcessGroup(ref error))
        if error.raw_os_error() == Some(sys::EACCES))
    );
    assert_eq!(diagnostics.len(), 2);
}

#[test]
fn missing_reap_observation_cannot_become_an_exit_code() {
    let identity = ProcessIdentity {
        pid: 123,
        start_time: "test".into(),
        executable_digest: "test".into(),
    };
    let outcome = WaitOutcome {
        status: None,
        descendants_observed: false,
        term_sent: false,
        kill_sent: true,
        group_empty: false,
        failure: Some(ChildSessionError::ReapTimeout { pid: 123 }),
        cleanup_diagnostics: vec!["reap failed".into()],
    };
    let receipt = receipt_from(
        &identity,
        &outcome,
        &mut Err(ChildSessionError::JoinPanic {
            stream: StreamKind::Stdout,
        }),
        &mut Err(ChildSessionError::ReaderCompletionTimeout {
            stream: StreamKind::Stderr,
        }),
        false,
    );
    assert!(receipt.reaped_status.is_none());
    assert!(receipt.exit_code.is_none() && receipt.signal.is_none());
    assert!(!receipt.orphan_check_passed && !receipt.output_drained);
    assert_eq!(receipt.cleanup_diagnostics, ["reap failed"]);
}

#[test]
fn partial_reader_admission_keeps_first_failure_and_cleanup_diagnostic() {
    let error = partial_spawn_failure(
        ChildSessionError::ReaderStart {
            stream: StreamKind::Stderr,
            error: io::Error::other("injected reader admission failure"),
        },
        Err(ChildSessionError::ReapTimeout { pid: 123 }),
    );
    let detail = error.to_string();
    assert!(detail
        .starts_with("reader thread start failed for Stderr: injected reader admission failure"));
    assert!(detail.contains("cleanup: child reap deadline expired for pid 123"));
}

#[test]
fn reaped_anchor_observation_returns_io_failure() {
    let mut anchor = LeaderAnchor {
        pid: 123,
        monitor_anchor_pid: None,
        observed: true,
        reaped: true,
    };
    assert_eq!(
        anchor.observe().unwrap_err().to_string(),
        "cannot observe a reaped leader anchor"
    );
}
