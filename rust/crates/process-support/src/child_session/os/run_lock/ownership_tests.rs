use super::*;
use crate::child_session::os::command::{command_executable_digest, verified_command_digest};
use crate::child_session::os::owned_process::{
    owned_process_path, record_owned_process, scan_stale_owned_process, OwnedProcessRecord,
    StaleProcessScan, OWNED_PROCESS_SCHEMA,
};
use crate::child_session::os::process_identity::capture_identity;
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

fn shell_command(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    command
}

fn run_digest() -> String {
    command_executable_digest(&Command::new("/bin/sh")).expect("shell digest")
}

fn acquire_error(root: &TempDir) -> ChildSessionError {
    match RunLock::acquire(root.path(), &run_digest()) {
        Ok(lock) => {
            drop(lock);
            panic!("ownership was granted where it must fail closed");
        }
        Err(error) => error,
    }
}

#[test]
fn executable_digest_mismatch_fails_closed_before_spawn() {
    let command = shell_command("exit 0");
    let actual = command_executable_digest(&command).expect("shell digest");
    let declared = "0".repeat(64);
    assert_ne!(actual, declared);

    let error = verified_command_digest(&command, &declared)
        .expect_err("a digest nobody checked must not be accepted");
    assert!(matches!(
        error,
        ChildSessionError::ExecutableDigestMismatch { declared: d, actual: a, .. }
            if d == declared && a == actual
    ));

    assert_eq!(
        verified_command_digest(&command, &actual).expect("matching digest is accepted"),
        actual
    );
}

#[test]
fn second_acquisition_against_live_owner_fails_with_conflict() {
    let root = TempDir::new().expect("tempdir");
    let digest = run_digest();
    let mut first = RunLock::acquire(root.path(), &digest).expect("first owner");

    let error = acquire_error(&root);
    assert!(matches!(
        error,
        ChildSessionError::RunLockConflict { owner, .. }
            if owner.pid == std::process::id()
    ));

    first.release().expect("release ownership");
    assert!(!lock_paths(root.path()).1.exists());
}

#[test]
fn stale_absent_owner_is_recovered_and_durably_recorded() {
    let root = TempDir::new().expect("tempdir");
    let mut departed = Command::new("/bin/sleep")
        .arg("0.05")
        .spawn()
        .expect("spawn owner fixture");
    let departed_digest =
        command_executable_digest(&Command::new("/bin/sleep")).expect("sleep digest");
    let previous_owner =
        capture_identity(departed.id(), &departed_digest).expect("capture owner fixture identity");
    departed.wait().expect("reap owner fixture");
    assert!(!process_exists(previous_owner.pid).expect("test owner absence"));

    let run_digest = run_digest();
    let stale = RunLockRecord {
        schema: RUN_LOCK_SCHEMA.to_string(),
        owner: previous_owner.clone(),
        run_executable_digest: run_digest.clone(),
    };
    atomic_publish_json(&lock_paths(root.path()).1, &stale, "publish stale fixture")
        .expect("publish stale fixture");

    let mut lock = RunLock::acquire(root.path(), &run_digest).expect("recover stale owner");
    let recovery = lock.recovery().expect("observable recovery").clone();
    assert_eq!(recovery.previous_owner, previous_owner);
    assert!(recovery.record_path.is_file());
    let recovery_bytes = std::fs::read(&recovery.record_path).expect("read recovery record");
    let recovery_json: serde_json::Value =
        serde_json::from_slice(&recovery_bytes).expect("parse recovery record");
    assert_eq!(recovery_json["schema"], "uqm-run-lock-recovery-v1");
    assert_eq!(recovery_json["previous"]["schema"], RUN_LOCK_SCHEMA);
    assert_eq!(
        recovery_json["previous"]["owner"]["pid"],
        previous_owner.pid
    );

    lock.release().expect("release ownership");
    assert!(recovery.record_path.is_file());
    assert!(!lock_paths(root.path()).1.exists());
}

#[test]
fn live_pid_with_mismatched_identity_is_ambiguous_and_untouched() {
    let root = TempDir::new().expect("tempdir");
    let mut forged_owner = current_process_identity().expect("current identity");
    forged_owner.executable_digest = "0".repeat(64);
    let command = shell_command("exit 0");
    let record = RunLockRecord {
        schema: RUN_LOCK_SCHEMA.to_string(),
        owner: forged_owner.clone(),
        run_executable_digest: command_executable_digest(&command).expect("shell digest"),
    };
    let record_path = lock_paths(root.path()).1;
    atomic_publish_json(&record_path, &record, "publish ambiguous fixture")
        .expect("publish ambiguous fixture");

    let error = acquire_error(&root);
    assert!(matches!(
        error,
        ChildSessionError::RunLockAmbiguous {
            owner: Some(owner),
            ..
        } if *owner == forged_owner
    ));
    assert!(process_exists(std::process::id()).expect("current process remains live"));
    assert!(
        record_path.is_file(),
        "ambiguous evidence must be preserved"
    );
}

#[test]
fn malformed_owner_record_fails_closed_and_is_preserved() {
    let root = TempDir::new().expect("tempdir");
    let record_path = lock_paths(root.path()).1;
    std::fs::write(&record_path, b"{not-json").expect("publish malformed fixture");

    let error = acquire_error(&root);
    assert!(matches!(
        error,
        ChildSessionError::RunLockAmbiguous { owner: None, .. }
    ));
    assert_eq!(
        std::fs::read(&record_path).expect("read preserved malformed record"),
        b"{not-json"
    );
}

fn run_root_in(parent: &TempDir) -> PathBuf {
    let root = parent.path().join("output");
    std::fs::create_dir(&root).expect("create run root");
    root
}

fn spawn_sleeper() -> (std::process::Child, ProcessIdentity) {
    let child = Command::new("/bin/sleep")
        .arg("60")
        .spawn()
        .expect("spawn sleeper");
    let digest = command_executable_digest(&Command::new("/bin/sleep")).expect("sleep digest");
    let identity = capture_identity(child.id(), &digest).expect("capture sleeper identity");
    (child, identity)
}

#[test]
fn a_verified_stale_process_is_reclaimed() {
    let parent = TempDir::new().expect("tempdir");
    let root = run_root_in(&parent);
    let (mut sleeper, identity) = spawn_sleeper();
    record_owned_process(&root, &identity).expect("record owned process");

    let scan = scan_stale_owned_process(&root, Duration::from_secs(5))
        .expect("a verified leftover is reclaimable");
    match scan {
        StaleProcessScan::Reclaimed {
            identity: reclaimed,
            term_sent,
            ..
        } => {
            assert_eq!(reclaimed, identity);
            assert!(term_sent, "termination must be attempted before killing");
        }
        other => panic!("expected the leftover to be reclaimed, got {other:?}"),
    }
    // This test is the reclaimed process's parent, so the pid stays
    // resolvable as a zombie until it is reaped here. In production the
    // parent is a departed supervisor and init reaps it.
    let status = sleeper.wait().expect("reap the reclaimed process");
    assert!(!status.success(), "the process was signalled, not exited");
    assert!(!process_exists(identity.pid).expect("test reclaimed process"));

    assert!(matches!(
        scan_stale_owned_process(&root, Duration::from_secs(1)).expect("rescan"),
        StaleProcessScan::NoRecord
    ));
}

#[test]
fn a_live_process_that_does_not_match_is_ambiguous_and_left_running() {
    let parent = TempDir::new().expect("tempdir");
    let root = run_root_in(&parent);
    let (mut sleeper, mut identity) = spawn_sleeper();
    // Same live pid, different image: exactly the pid-reuse case that
    // must never be signalled.
    identity.executable_digest = "0".repeat(64);
    record_owned_process(&root, &identity).expect("record owned process");

    let error = scan_stale_owned_process(&root, Duration::from_secs(1))
        .expect_err("an inexact match must fail closed");
    assert!(matches!(
        error,
        ChildSessionError::RunLockAmbiguous { owner: Some(owner), .. }
            if owner.pid == identity.pid
    ));
    assert!(
        process_exists(identity.pid).expect("test bystander"),
        "an ambiguous process must be left running"
    );

    sleeper.kill().expect("stop bystander");
    let _ = sleeper.wait();
}

#[test]
fn the_scan_records_what_it_acted_on() {
    let parent = TempDir::new().expect("tempdir");
    let root = run_root_in(&parent);
    let (mut sleeper, identity) = spawn_sleeper();
    record_owned_process(&root, &identity).expect("record owned process");

    let published = owned_process_path(&root);
    assert!(
        published.is_file(),
        "the supervised process must be recorded beside the root, not inside it"
    );
    let record: OwnedProcessRecord =
        serde_json::from_slice(&std::fs::read(&published).expect("read record"))
            .expect("parse record");
    assert_eq!(record.schema, OWNED_PROCESS_SCHEMA);
    assert_eq!(record.identity, identity);
    assert!(std::fs::read_dir(&root)
        .expect("read root")
        .next()
        .is_none());

    sleeper.kill().expect("stop fixture");
    let _ = sleeper.wait();
}

#[test]
fn ownership_metadata_stays_out_of_the_run_root() {
    let parent = TempDir::new().expect("tempdir");
    let run_root = parent.path().join("output");
    std::fs::create_dir(&run_root).expect("create run root");

    let mut owner = RunLock::acquire(&run_root, &run_digest()).expect("owner");
    let inside: Vec<_> = std::fs::read_dir(&run_root)
        .expect("read run root")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(
        inside.is_empty(),
        "a run root is an inventoried evidence tree and must hold no ownership files: {inside:?}"
    );

    owner.release().expect("release ownership");
}

#[test]
fn ownership_is_released_when_the_owner_unwinds() {
    let root = TempDir::new().expect("tempdir");
    let digest = run_digest();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _owner = RunLock::acquire(root.path(), &digest).expect("owner");
        panic!("run failed while holding ownership");
    }));
    assert!(panicked.is_err(), "the fixture must unwind");
    assert!(!lock_paths(root.path()).1.exists());

    let mut next = RunLock::acquire(root.path(), &digest)
        .expect("an unwound owner must leave the root acquirable");
    assert!(next.recovery().is_none(), "no stale record to recover");
    next.release().expect("release ownership");
}
