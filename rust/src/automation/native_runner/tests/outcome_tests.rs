use super::*;

#[cfg(target_os = "macos")]
#[test]
fn runner_requires_an_absolute_evidence_root_before_inspecting_inputs() {
    let digest = "0".repeat(64);
    let error = run(RunInputs {
        executable: Path::new("missing-executable"),
        content: Path::new("missing-content"),
        script: Path::new("missing-script"),
        root: Path::new("relative-evidence"),
        expected_executable_length: 1,
        expected_executable_sha256: &digest,
        runtime_contract: runtime_contract(),
        acceptance_policy: acceptance_policy(),
        linked_build_proof: Path::new("missing-linked-build-proof"),
        linked_build_member_limit: 1,
    })
    .unwrap_err();
    assert_eq!(error, "evidence root must be absolute");
}

#[cfg(target_os = "macos")]
#[test]
fn runner_rejects_every_relative_runtime_input_before_metadata_access() {
    for (label, executable, content, script) in [
        (
            "executable",
            Path::new("relative-executable"),
            Path::new("/missing-content"),
            Path::new("/missing-script"),
        ),
        (
            "content",
            Path::new("/missing-executable"),
            Path::new("relative-content"),
            Path::new("/missing-script"),
        ),
        (
            "script",
            Path::new("/missing-executable"),
            Path::new("/missing-content"),
            Path::new("relative-script"),
        ),
    ] {
        let error = validate_run_paths(executable, content, script).unwrap_err();
        assert!(error.starts_with(&format!("{label} path must be absolute:")));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn pre_spawn_failure_publishes_a_typed_self_validating_envelope() {
    let parent = tempfile::tempdir().unwrap();
    let _cwd_guard = CWD_TEST_LOCK.lock().unwrap();
    let content = parent.path().join("content");
    let script = parent.path().join("script.json");
    let evidence = parent.path().join("evidence");
    fs::create_dir(&content).unwrap();
    fs::write(content.join("bad.uqm"), b"not reached").unwrap();
    fs::write(&script, b"not reached").unwrap();
    let digest = "0".repeat(64);

    let run_error = run(RunInputs {
        executable: Path::new("/usr/bin/true"),
        content: &content,
        script: &script,
        root: &evidence,
        expected_executable_length: 1,
        expected_executable_sha256: &digest,
        runtime_contract: runtime_contract(),
        acceptance_policy: acceptance_policy(),
        linked_build_proof: parent.path(),
        linked_build_member_limit: 1,
    })
    .unwrap_err();
    let bytes = fs::read(evidence.join("native-acceptance-failure.json"))
        .unwrap_or_else(|error| panic!("{run_error}; read setup failure manifest: {error}"));
    let manifest: NativeAcceptanceSetupFailureManifest = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        manifest.failure_contract,
        NativeAcceptanceSetupFailureContract::Preparation
    );
    assert_eq!(manifest.error, run_error);
    assert_ne!(manifest.error, "evidence root must be absolute");
    validate_native_acceptance_setup_failure_bundle(&evidence, &manifest).unwrap();
}

#[test]
fn typed_observer_failure_preserves_truthful_child_cleanup_receipt() {
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    let session = ChildSession::spawn(
        command,
        ChildSessionConfig {
            stdout_log: root.path().join("stdout.log"),
            stderr_log: root.path().join("stderr.log"),
            stdout_budget: 1024,
            stderr_budget: 1024,
            timeout: Duration::from_secs(30),
            grace: Duration::from_millis(10),
            executable_digest: command_executable_digest(&Command::new("/bin/sleep")).unwrap(),
        },
    )
    .unwrap();
    let failure = session
        .finish_observing(|_| Err(io::Error::other("native observation failed")))
        .unwrap_err();
    assert!(matches!(&failure.error, ChildSessionError::Observer(_)));
    let detail = format!("{failure}");

    let clean_observer = runtime_failure(
        Some((&failure.error, detail.clone())),
        ChildTerminalOutcome {
            exit_code: Some(0),
            signal: None,
            term_sent: false,
            kill_sent: false,
        },
        Err("scratch root identity changed".to_string()),
        true,
        true,
    )
    .unwrap();
    assert_eq!(
        clean_observer.as_ref().map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::Observer)
    );
    assert!(clean_observer.as_ref().is_some_and(|failure| failure
        .1
        .contains("observer cleanup failed: scratch root identity changed")));

    let receipt = &failure.receipt;
    let signaled_after_observer = runtime_failure(
        Some((&failure.error, detail)),
        ChildTerminalOutcome {
            exit_code: receipt.exit_code,
            signal: receipt.signal,
            term_sent: receipt.term_sent,
            kill_sent: receipt.kill_sent,
        },
        Ok(()),
        true,
        true,
    )
    .unwrap();
    assert_eq!(
        signaled_after_observer.as_ref().map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::Observer)
    );
    assert!(receipt.term_sent || receipt.kill_sent);
}

#[test]
fn setup_failure_contract_tracks_whether_child_spawn_was_attempted() {
    assert_eq!(
        setup_failure_contract(false),
        NativeAcceptanceSetupFailureContract::Preparation
    );
    assert_eq!(
        setup_failure_contract(true),
        NativeAcceptanceSetupFailureContract::ChildSpawn
    );
}

#[test]
fn actual_child_session_supervision_error_uses_supervision_contract() {
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    let session = ChildSession::spawn(
        command,
        ChildSessionConfig {
            stdout_log: root.path().join("stdout.log"),
            stderr_log: root.path().join("stderr.log"),
            stdout_budget: 1024,
            stderr_budget: 1024,
            timeout: Duration::from_millis(20),
            grace: Duration::from_millis(10),
            executable_digest: command_executable_digest(&Command::new("/bin/sleep")).unwrap(),
        },
    )
    .unwrap();
    let failure = session.finish_observing(|_| Ok(())).unwrap_err();
    assert!(!matches!(&failure.error, ChildSessionError::Observer(_)));
    let detail = format!("{failure}");
    let receipt = &failure.receipt;
    let classified = runtime_failure(
        Some((&failure.error, detail)),
        ChildTerminalOutcome {
            exit_code: receipt.exit_code,
            signal: receipt.signal,
            term_sent: receipt.term_sent,
            kill_sent: receipt.kill_sent,
        },
        Ok(()),
        true,
        true,
    )
    .unwrap();
    assert_eq!(
        classified.as_ref().map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::ChildSupervision)
    );
}

#[test]
fn child_supervisor_deadline_is_the_outer_timeout_of_the_scenario_contract() {
    let root = Path::new("/evidence");
    let short = runtime_contract();
    let mut long = short;
    long.outer_child_timeout_ms = 900_000;
    assert!(long.has_valid_deadline_order());

    let short_config = child_session_config(root, short, "d".repeat(64));
    let long_config = child_session_config(root, long, "d".repeat(64));
    assert_eq!(short_config.timeout, Duration::from_secs(300));
    assert_eq!(long_config.timeout, Duration::from_secs(900));
    assert_eq!(long_config.grace, short_config.grace);
    assert_eq!(long_config.stdout_budget, short_config.stdout_budget);
    assert_eq!(long_config.stderr_budget, short_config.stderr_budget);
    assert_eq!(long_config.stdout_log, root.join("stdout.log"));
}

#[test]
fn runtime_contract_leaves_acknowledgement_inside_outer_child_bound() {
    let contract = runtime_contract();
    assert!(contract.has_valid_deadline_order());
    assert!(contract.acknowledgement_timeout() < contract.outer_child_timeout());
}

#[test]
fn child_terminal_state_has_a_causal_failure_contract() {
    assert!(child_exit_failure(Some(0), None).is_none());
    assert_eq!(
        child_exit_failure(Some(1), None).map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::ChildExit)
    );
    assert_eq!(
        child_exit_failure(None, Some(15)).map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::ChildExit)
    );
    assert_eq!(
        child_exit_failure(None, None).map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::ChildSupervision)
    );
    assert_eq!(
        child_exit_failure(Some(0), Some(15)).map(|failure| failure.0),
        Some(NativeAcceptanceFailureContract::ChildSupervision)
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn runner_rejects_unsupported_platform_before_inspecting_inputs() {
    let digest = "0".repeat(64);
    let error = run(RunInputs {
        executable: Path::new("missing-executable"),
        content: Path::new("missing-content"),
        script: Path::new("missing-script"),
        root: Path::new("/tmp/uqm-native-acceptance-unsupported-test"),
        expected_executable_length: 1,
        expected_executable_sha256: &digest,
        runtime_contract: runtime_contract(),
        acceptance_policy: acceptance_policy(),
        linked_build_proof: Path::new("missing-linked-build-proof"),
        linked_build_member_limit: 1,
    })
    .unwrap_err();
    assert_eq!(
        error,
        "native-window acceptance is unsupported on this platform"
    );
}
