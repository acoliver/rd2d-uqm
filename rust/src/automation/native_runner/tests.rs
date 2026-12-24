use super::*;
static CWD_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn complete_publication_history_fits_reserved_manifest_without_dropping_records() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let limits = runtime_contract().inventory_limits;
    let _scope = super::super::native_budget::begin_with_limits(root, limits, limits).unwrap();
    let publications: Vec<_> = (1..=1500)
        .map(|count| {
            serde_json::json!({
                "state": {
                    "schema": "uqm-native-window-state-v1",
                    "nonce": "a".repeat(64), "pid": 1234, "sdl_window_id": 1,
                    "window_token": null,
                    "committed_presentation": count, "shown": true,
                    "requested_client_bounds": {"x":80,"y":80,"width":1280,"height":960},
                    "client_bounds": {"x":80,"y":80,"width":1280,"height":960},
                    "semantic": {"trace_record_count":count * 2,
                        "accepted_player_inputs":0,"verified_battle_frames":0}
                },
                "acknowledgement": {
                    "schema":"uqm-native-window-ack-v1", "nonce":"a".repeat(64),
                    "committed_presentation":count
                }
            })
        })
        .collect();
    let value = serde_json::json!({"publications":publications});
    assert!(serde_json::to_vec_pretty(&value).unwrap().len() > 1024 * 1024);
    let path = root.join("native-acceptance.json");
    write_json_atomic(&path, &value).unwrap();
    let retained = fs::read(path).unwrap();
    assert!(retained.len() <= 1024 * 1024);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&retained).unwrap(),
        value
    );
}

#[test]
fn finished_evidence_is_synced_only_when_it_is_a_regular_file() {
    let temporary = tempfile::tempdir().unwrap();
    let regular = temporary.path().join("trace.jsonl");
    fs::write(&regular, b"{}\n").unwrap();
    sync_regular_file(&regular).unwrap();
    assert!(sync_regular_file(&temporary.path().join("missing")).is_err());
    assert!(sync_regular_file(temporary.path()).is_err());
    let link = temporary.path().join("link");
    std::os::unix::fs::symlink(&regular, &link).unwrap();
    assert!(sync_regular_file(&link).is_err());
}

#[test]
fn native_setup_failure_retains_nonempty_config_before_cleanup() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::create_dir(root.join("config")).unwrap();
    fs::write(root.join("config/uqm.cfg"), b"volume=17\n").unwrap();
    let policy = NativeAcceptancePolicy {
        stable_presentation_floor: 120,
        playable_presentation_floor: 300,
        battle_frame_floor: 300,
    };
    publish_setup_failure(
        root,
        1,
        &"a".repeat(64),
        runtime_contract(),
        policy,
        false,
        "injected preparation failure",
    )
    .unwrap();
    assert_eq!(
        fs::read(root.join("config-final/uqm.cfg")).unwrap(),
        b"volume=17\n"
    );
    assert!(!root.join("config").exists());
}

#[test]
fn native_configuration_and_runtime_keep_envelope_names_and_refuse_collisions() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    fs::create_dir(root.join("config")).unwrap();
    fs::create_dir(root.join("runtime-automation")).unwrap();
    fs::write(root.join("config/native-acceptance.json"), b"config").unwrap();
    fs::write(
        root.join("runtime-automation/native-acceptance-failure.json"),
        b"runtime",
    )
    .unwrap();
    retain_and_remove_config(root, runtime_contract().inventory_limits).unwrap();
    retain_automation(root, runtime_contract().inventory_limits).unwrap();
    assert_eq!(
        fs::read(root.join("config-final/native-acceptance.json")).unwrap(),
        b"config"
    );
    assert_eq!(
        fs::read(root.join("automation/native-acceptance-failure.json")).unwrap(),
        b"runtime"
    );
    fs::create_dir(root.join("config")).unwrap();
    fs::write(root.join("config/native-acceptance.json"), b"replacement").unwrap();
    assert!(retain_and_remove_config(root, runtime_contract().inventory_limits).is_err());
    assert_eq!(
        fs::read(root.join("config-final/native-acceptance.json")).unwrap(),
        b"config"
    );
    assert!(!root.join("config").exists());
}

#[test]
fn native_config_budget_exhaustion_keeps_reserved_failure_diagnostic_and_cleans_scratch() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let limits = runtime_contract().inventory_limits;
    let _scope = super::super::native_budget::begin_with_limits(root, limits, limits).unwrap();
    let mut remaining = limits.aggregate_bytes - 2 * 1024 * 1024;
    let mut index = 0;
    while remaining > 0 {
        let bytes = remaining.min(limits.member_bytes);
        super::super::native_budget::reserve(&root.join(format!("claimed-{index}")), bytes)
            .unwrap();
        remaining -= bytes;
        index += 1;
    }
    fs::create_dir(root.join("config")).unwrap();
    fs::write(root.join("config/uqm.cfg"), b"nonempty").unwrap();
    let error = retain_and_remove_config(root, limits).unwrap_err();
    assert!(!root.join("config").exists());
    assert!(!root.join("config-final/uqm.cfg").exists());
    publish_setup_failure(
        root,
        1,
        &"a".repeat(64),
        runtime_contract(),
        acceptance_policy(),
        false,
        &error,
    )
    .unwrap();
    let manifest: NativeAcceptanceSetupFailureManifest =
        serde_json::from_slice(&fs::read(root.join("native-acceptance-failure.json")).unwrap())
            .unwrap();
    assert!(!manifest.passed);
    assert_eq!(manifest.error, error);
    validate_native_acceptance_setup_failure_bundle(root, &manifest).unwrap();
}

fn runtime_contract() -> NativeWindowRuntimeContract {
    NativeWindowRuntimeContract {
        expected_input_ticks: None,
        capture_timeout_ms: 30_000,
        capture_kill_grace_ms: 5_000,
        observer_timeout_ms: 40_000,
        observer_kill_grace_ms: 5_000,
        acknowledgement_timeout_ms: 95_000,
        outer_child_timeout_ms: 300_000,
        outer_child_kill_grace_ms: 5_000,
        child_stdout_budget_bytes: 16 * 1024 * 1024,
        child_stderr_budget_bytes: 16 * 1024 * 1024,
        observer_response_budget_bytes: 64 * 1024,
        capture_budget_bytes: 64 * 1024 * 1024,
        content_expansion_budget_bytes: 32 * 1024 * 1024,
        inventory_limits: NativeInventoryLimits {
            member_count: 10_000,
            member_bytes: 64 * 1024 * 1024,
            aggregate_bytes: 256 * 1024 * 1024,
            path_bytes: 4096,
            aggregate_path_bytes: 8 * 1024 * 1024,
        },
        expected_client_bounds: NativeWindowBounds {
            x: 80,
            y: 80,
            width: 1280,
            height: 960,
        },
    }
}

fn observer_for_helper_test(
    scratch_root: &Path,
    executable: PathBuf,
    contract: NativeWindowRuntimeContract,
) -> BoundedNativeObserver {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = fs::symlink_metadata(scratch_root).unwrap();
    BoundedNativeObserver {
        executable: executable.clone(),
        executable_digest: command_executable_digest(&Command::new(&executable)).unwrap(),
        helper_script: None,
        scratch_root: scratch_root.to_path_buf(),
        scratch_directory: open_directory_path_nofollow(scratch_root).unwrap(),
        scratch_identity: (metadata.dev(), metadata.ino()),
        members: std::collections::BTreeSet::new(),
        cleaned: false,
        sequence: 0,
        contract,
    }
}

#[test]
fn observer_fixture_accepts_trusted_system_program_symlinks(
) -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;

    let temporary = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmp");
    fs::create_dir_all(&temporary)?;
    let base = tempfile::Builder::new()
        .prefix("observer-fixture-")
        .tempdir_in(temporary)?;
    let scratch = base.path().join("scratch");
    fs::create_dir(&scratch)?;
    let executable = base.path().join("echo");
    symlink("/bin/echo", &executable)?;
    let observer = observer_for_helper_test(&scratch, executable, runtime_contract());
    assert_eq!(
        observer.executable_digest,
        command_executable_digest(&Command::new("/bin/echo"))?
    );
    observer.finish()?;
    assert!(!scratch.exists());
    Ok(())
}

fn acceptance_policy() -> NativeAcceptancePolicy {
    NativeAcceptancePolicy {
        stable_presentation_floor: 120,
        playable_presentation_floor: 300,
        battle_frame_floor: 300,
    }
}

fn linked_build_receipt_for_cargo_test() -> NativeLinkedBuildReceipt {
    fn input(path: &str) -> NativeRetainedInput {
        NativeRetainedInput {
            relative_path: path.to_string(),
            byte_length: 1,
            sha256: "a".repeat(64),
        }
    }
    NativeLinkedBuildReceipt {
        schema: NATIVE_LINKED_BUILD_RECEIPT_SCHEMA.to_string(),
        source_sha: "a".repeat(40),
        cargo_command: Vec::new(),
        feature: "audio_heart,debug-process".to_string(),
        cargo_executable_path: "/target/release/uqm".to_string(),
        cargo_rust_archive_path: "/target/release/deps/libuqm_rust-test.rlib".to_string(),
        cargo_out_dir: "/target/release/build/uqm-test/out".to_string(),
        executable: input("inputs/uqm"),
        cargo_messages: input("inputs/linked-build/cargo-messages.jsonl"),
        rust_archive: input("inputs/linked-build/rust-archive.rlib"),
        cargo_manifest: input("inputs/linked-build/Cargo.toml"),
        cargo_lock: input("inputs/linked-build/Cargo.lock"),
    }
}

fn child_state(
    nonce: &str,
    pid: u32,
    bounds: NativeWindowBounds,
    presentation: u64,
    input_events: u64,
    battle_frames: u64,
) -> NativeWindowChildState {
    NativeWindowChildState {
        trace_prefix: None,
        schema: crate::automation::NATIVE_WINDOW_STATE_SCHEMA.to_string(),
        nonce: nonce.to_string(),
        pid,
        sdl_window_id: Some(1),
        window_token: None,
        os_window: None,
        committed_presentation: presentation,
        shown: true,
        requested_client_bounds: bounds,
        client_bounds: bounds,
        semantic: crate::automation::NativeWindowSemanticSnapshot {
            trace_record_count: presentation,
            accepted_player_inputs: input_events,
            verified_battle_frames: battle_frames,
        },
    }
}

fn final_publication_session(
    root: &Path,
    final_state: &NativeWindowChildState,
    prior_state: &NativeWindowChildState,
) -> (NativeObservationSession, ProcessIdentity) {
    let automation = root.join("automation");
    fs::create_dir(&automation).unwrap();
    let state_path = automation.join("native-window-state.json");
    let ack_path = automation.join("native-window-ack.json");
    fs::write(&state_path, serde_json::to_vec(final_state).unwrap()).unwrap();
    let identity = ProcessIdentity {
        pid: final_state.pid,
        start_time: "test-start".to_string(),
        executable_digest: "a".repeat(64),
    };
    let acknowledgement = NativeWindowAck {
        schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
        nonce: final_state.nonce.clone(),
        committed_presentation: prior_state.committed_presentation,
    };
    let policy = acceptance_policy();
    let session = NativeObservationSession {
        backing_verification: Ok(()),
        state_reader: NativeWindowStateReader::bind(&state_path, 64 * 1024).unwrap(),
        ack_publisher: NativeWindowAckPublisher::bind(&ack_path).unwrap(),
        screenshots: root.join("screenshots"),
        evidence_root: root.to_path_buf(),
        nonce: final_state.nonce.clone(),
        requested_bounds: final_state.requested_client_bounds,
        acceptance_policy: policy,
        proof: NativeWindowProof::new(
            native_identity(&identity, &final_state.nonce),
            final_state.requested_client_bounds,
            policy,
        ),
        last_presentation: prior_state.committed_presentation,
        provisional_window_id: None,
        first_visible_presentation: None,
        recorded_input_events: prior_state.semantic.accepted_player_inputs,
        recorded_battle_frames: prior_state.semantic.verified_battle_frames,
        playable_captured: false,
        checkpoint_count: 0,
        trace_limit: runtime_contract().inventory_limits.member_bytes,
        trace_path: root.join("automation/trace.jsonl"),
        trace_cursor: Default::default(),
        publications: vec![NativeWindowPublication {
            acknowledgement,
            state: prior_state.clone(),
        }],
    };
    (session, identity)
}

#[test]
fn checkpoint_publication_cannot_be_acknowledged_without_its_os_capture() {
    use crate::automation::trace::{CheckpointEvidence, PresentationEvidence, RecordKind};
    let root = tempfile::tempdir().unwrap();
    let bounds = runtime_contract().expected_client_bounds;
    let nonce = "a".repeat(64);
    let prior = child_state(&nonce, 123, bounds, 0, 0, 0);
    let mut state = child_state(&nonce, 123, bounds, 1, 0, 0);
    let (mut session, identity) = final_publication_session(root.path(), &state, &prior);
    let source = br#"{"version":1,"name":"capture","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"menu"},{"action":"finish"}]}"#;
    let script =
        validate_script(parse_script(source, "script.json").unwrap(), "script.json").unwrap();
    let plan = crate::automation::native_checkpoint::NativeCheckpointPlan::derive(source, &script)
        .unwrap();
    let frame = PresentationEvidence {
        count: 1,
        generation: 1,
        width: 320,
        height: 240,
    };
    let mut capture = crate::automation::capture_trace_record(
        1,
        0,
        crate::automation::scheduler::CaptureGeneration(1),
        "menu",
    );
    capture.presentation = Some(frame);
    let mut presented = capture.clone();
    presented.sequence = 0;
    presented.kind = RecordKind::Presentation;
    let mut marker = capture.clone();
    marker.sequence = 2;
    marker.kind = RecordKind::Checkpoint;
    marker.checkpoint = Some(CheckpointEvidence {
        id: plan.checkpoints[0].id.clone(),
    });
    let records = vec![presented, capture, marker];
    fs::write(
        root.path().join("automation/trace.jsonl"),
        records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    state.semantic = native_window_trace_semantic_snapshot(&records).unwrap();
    fs::write(
        root.path().join("automation/native-window-state.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    session.proof = NativeWindowProof::new(
        native_identity(&identity, &nonce),
        bounds,
        acceptance_policy(),
    )
    .for_script(plan);
    assert_eq!(session.pending_checkpoints(&state).unwrap(), vec![0]);
    assert!(session.acknowledge_publication(&state).is_err());
    assert!(session.hold_unbound_publication(&state).is_ok());
    assert!(session.observe_final_publication(&identity).is_err());
    assert_eq!(session.last_presentation, 0);
    assert!(!root
        .path()
        .join("automation/native-window-ack.json")
        .exists());
    let mut changed = records;
    changed[2].checkpoint.as_mut().unwrap().id.push('x');
    fs::write(
        root.path().join("automation/trace.jsonl"),
        changed
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    assert!(session.pending_checkpoints(&state).is_err());
}

#[test]
fn checkpoint_polls_follow_a_growing_trace_and_reject_regressions_and_wrong_frames() {
    use crate::automation::trace::{CheckpointEvidence, PresentationEvidence, RecordKind};
    let root = tempfile::tempdir().unwrap();
    let bounds = runtime_contract().expected_client_bounds;
    let nonce = "a".repeat(64);
    let prior = child_state(&nonce, 123, bounds, 0, 0, 0);
    let state = child_state(&nonce, 123, bounds, 1, 0, 0);
    let (mut session, identity) = final_publication_session(root.path(), &state, &prior);
    let source = br#"{"version":1,"name":"capture","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"menu"},{"action":"finish"}]}"#;
    let script =
        validate_script(parse_script(source, "script.json").unwrap(), "script.json").unwrap();
    let plan = crate::automation::native_checkpoint::NativeCheckpointPlan::derive(source, &script)
        .unwrap();
    let frame = PresentationEvidence {
        count: 1,
        generation: 1,
        width: 320,
        height: 240,
    };
    let mut capture = crate::automation::capture_trace_record(
        1,
        0,
        crate::automation::scheduler::CaptureGeneration(1),
        "menu",
    );
    capture.presentation = Some(frame);
    let mut presented = capture.clone();
    presented.sequence = 0;
    presented.kind = RecordKind::Presentation;
    let mut marker = capture.clone();
    marker.sequence = 2;
    marker.kind = RecordKind::Checkpoint;
    marker.checkpoint = Some(CheckpointEvidence {
        id: plan.checkpoints[0].id.clone(),
    });
    let records = [presented, capture, marker];
    fs::write(
        root.path().join("automation/trace.jsonl"),
        records
            .iter()
            .map(|record| record.to_jsonl().unwrap())
            .collect::<String>(),
    )
    .unwrap();
    session.proof = NativeWindowProof::new(
        native_identity(&identity, &nonce),
        bounds,
        acceptance_policy(),
    )
    .for_script(plan);
    let covering = |count: usize, presentation: u64| {
        let mut covered = child_state(&nonce, 123, bounds, presentation, 0, 0);
        covered.semantic = native_window_trace_semantic_snapshot(&records[..count]).unwrap();
        covered
    };

    assert_eq!(
        session.pending_checkpoints(&covering(2, 1)).unwrap(),
        Vec::<usize>::new()
    );
    assert_eq!(
        session.pending_checkpoints(&covering(3, 1)).unwrap(),
        vec![0]
    );
    assert_eq!(
        session.pending_checkpoints(&covering(3, 1)).unwrap(),
        vec![0]
    );
    let wrong_frame = session.pending_checkpoints(&covering(3, 2)).unwrap_err();
    assert!(wrong_frame
        .to_string()
        .contains("missed its committed presentation"));

    session.checkpoint_count = 1;
    assert_eq!(
        session.pending_checkpoints(&covering(3, 1)).unwrap(),
        Vec::<usize>::new()
    );
    let regressed = session.pending_checkpoints(&covering(2, 1)).unwrap_err();
    assert!(regressed
        .to_string()
        .contains("committed checkpoints regressed"));
    let mut mismatched = covering(3, 1);
    mismatched.semantic.accepted_player_inputs += 1;
    let mismatch = session.pending_checkpoints(&mismatched).unwrap_err();
    assert!(mismatch
        .to_string()
        .contains("trace cursor differs from publication"));
    assert!(!root
        .path()
        .join("automation/native-window-ack.json")
        .exists());
}

/// The shared verifier rejects a committed publication whose prefix
/// claim does not match the journal bytes, and the stricter policy refuses
/// a publication that carries no commitment at all.
#[test]
fn checkpoint_prefix_verifier_enforces_its_commitment_policy() {
    use crate::automation::trace::{CheckpointEvidence, PresentationEvidence, RecordKind};
    let root = tempfile::tempdir().unwrap();
    let bounds = runtime_contract().expected_client_bounds;
    let nonce = "a".repeat(64);
    let prior = child_state(&nonce, 123, bounds, 0, 0, 0);
    let state = child_state(&nonce, 123, bounds, 1, 0, 0);
    let (mut session, identity) = final_publication_session(root.path(), &state, &prior);
    let source = br#"{"version":1,"name":"capture","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"menu"},{"action":"finish"}]}"#;
    let script =
        validate_script(parse_script(source, "script.json").unwrap(), "script.json").unwrap();
    let plan = crate::automation::native_checkpoint::NativeCheckpointPlan::derive(source, &script)
        .unwrap();
    let frame = PresentationEvidence {
        count: 1,
        generation: 1,
        width: 320,
        height: 240,
    };
    let mut capture = crate::automation::capture_trace_record(
        1,
        0,
        crate::automation::scheduler::CaptureGeneration(1),
        "menu",
    );
    capture.presentation = Some(frame);
    let mut presented = capture.clone();
    presented.sequence = 0;
    presented.kind = RecordKind::Presentation;
    let mut marker = capture.clone();
    marker.sequence = 2;
    marker.kind = RecordKind::Checkpoint;
    marker.checkpoint = Some(CheckpointEvidence {
        id: plan.checkpoints[0].id.clone(),
    });
    let records = [presented, capture, marker];
    let journal = records
        .iter()
        .map(|record| record.to_jsonl().unwrap())
        .collect::<String>();
    fs::write(root.path().join("automation/trace.jsonl"), &journal).unwrap();
    session.proof = NativeWindowProof::new(
        native_identity(&identity, &nonce),
        bounds,
        acceptance_policy(),
    )
    .for_script(plan);
    let trace_path = root.path().join("automation/trace.jsonl");

    // A valid v3 commitment covering the whole journal verifies.
    let mut committed = child_state(&nonce, 123, bounds, 1, 0, 0);
    committed.schema =
        super::super::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string();
    committed.sdl_window_id = None;
    committed.window_token = Some(1);
    committed.os_window =
        Some(crate::automation::native_window::NativeOsWindow::MacosWindowNumber(1));
    committed.semantic = native_window_trace_semantic_snapshot(&records).unwrap();
    committed.trace_prefix = Some(super::super::native_window::NativeTracePrefix {
        byte_length: journal.len() as u64,
        sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
    });
    let mut cursor = super::super::native_trace_cursor::TraceCursor::default();
    assert_eq!(
        verify_checkpoint_prefix(
            &mut cursor,
            &trace_path,
            session.trace_limit,
            session.proof.checkpoint_plan(),
            &committed,
            0,
            CheckpointPolicy::CommittedPrefixOnly,
        )
        .unwrap(),
        vec![0]
    );

    // A commitment over the wrong bytes is rejected under either policy.
    let mut mismatched = committed.clone();
    mismatched.trace_prefix = Some(super::super::native_window::NativeTracePrefix {
        byte_length: (journal.len() - 1) as u64,
        sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
    });
    let mut cursor = super::super::native_trace_cursor::TraceCursor::default();
    let mismatch = verify_checkpoint_prefix(
        &mut cursor,
        &trace_path,
        session.trace_limit,
        session.proof.checkpoint_plan(),
        &mismatched,
        0,
        CheckpointPolicy::CommittedPrefixOnly,
    )
    .unwrap_err();
    assert!(mismatch
        .to_string()
        .contains("native trace prefix commitment mismatch"));

    // The stricter policy refuses a publication with no commitment; the
    // macOS path still tolerates one.
    let mut uncommitted = committed.clone();
    uncommitted.schema = crate::automation::NATIVE_WINDOW_STATE_SCHEMA.to_string();
    uncommitted.trace_prefix = None;
    let mut cursor = super::super::native_trace_cursor::TraceCursor::default();
    let refused = verify_checkpoint_prefix(
        &mut cursor,
        &trace_path,
        session.trace_limit,
        session.proof.checkpoint_plan(),
        &uncommitted,
        0,
        CheckpointPolicy::CommittedPrefixOnly,
    )
    .unwrap_err();
    assert!(refused
        .to_string()
        .contains("native publication has no committed trace prefix"));

    let plan = session.proof.checkpoint_plan();
    let strict = CheckpointPolicy::CommittedPrefixOnly;
    let checked = verified_checkpoints(
        &mut cursor,
        &trace_path,
        session.trace_limit,
        plan,
        &committed,
        0,
        strict,
    )
    .unwrap();
    assert_eq!(checked[0].reference.as_ref().unwrap().filename, "menu.png");
    assert_eq!(checked[0].reference.as_ref().unwrap().trace_sequence, 1);

    for (schema, count, plan, diagnostic) in [
        (
            crate::automation::NATIVE_WINDOW_STATE_SCHEMA,
            3,
            plan,
            "no committed trace prefix",
        ),
        (committed.schema.as_str(), 0, plan, "no trace records"),
        (committed.schema.as_str(), 2, plan, "record count differs"),
        (
            committed.schema.as_str(),
            3,
            None,
            "requires a checkpoint plan",
        ),
    ] {
        let mut invalid = committed.clone();
        invalid.schema = schema.into();
        invalid.semantic.trace_record_count = count;
        let error = verified_checkpoints(
            &mut cursor,
            &trace_path,
            session.trace_limit,
            plan,
            &invalid,
            0,
            strict,
        )
        .unwrap_err();
        assert!(error.to_string().contains(diagnostic), "{error}");
    }
    let mut cursor = super::super::native_trace_cursor::TraceCursor::default();
    assert!(verify_checkpoint_prefix(
        &mut cursor,
        &trace_path,
        session.trace_limit,
        session.proof.checkpoint_plan(),
        &uncommitted,
        0,
        CheckpointPolicy::PermissivePrefix,
    )
    .is_ok());
}

/// A checkpoint marker that commits at the wrong presentation is rejected
/// by the shared verifier even when the prefix commitment is exact.
#[test]
fn checkpoint_prefix_verifier_rejects_a_new_checkpoint_at_the_wrong_presentation() {
    use crate::automation::trace::{CheckpointEvidence, PresentationEvidence, RecordKind};
    let root = tempfile::tempdir().unwrap();
    let bounds = runtime_contract().expected_client_bounds;
    let nonce = "a".repeat(64);
    let prior = child_state(&nonce, 123, bounds, 0, 0, 0);
    let state = child_state(&nonce, 123, bounds, 1, 0, 0);
    let (mut session, identity) = final_publication_session(root.path(), &state, &prior);
    let source = br#"{"version":1,"name":"capture","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"menu"},{"action":"finish"}]}"#;
    let script =
        validate_script(parse_script(source, "script.json").unwrap(), "script.json").unwrap();
    let plan = crate::automation::native_checkpoint::NativeCheckpointPlan::derive(source, &script)
        .unwrap();
    let frame = PresentationEvidence {
        count: 1,
        generation: 1,
        width: 320,
        height: 240,
    };
    let mut capture = crate::automation::capture_trace_record(
        1,
        0,
        crate::automation::scheduler::CaptureGeneration(1),
        "menu",
    );
    capture.presentation = Some(frame);
    let mut presented = capture.clone();
    presented.sequence = 0;
    presented.kind = RecordKind::Presentation;
    let mut marker = capture.clone();
    marker.sequence = 2;
    marker.kind = RecordKind::Checkpoint;
    marker.checkpoint = Some(CheckpointEvidence {
        id: plan.checkpoints[0].id.clone(),
    });
    let records = [presented, capture, marker];
    let journal = records
        .iter()
        .map(|record| record.to_jsonl().unwrap())
        .collect::<String>();
    fs::write(root.path().join("automation/trace.jsonl"), &journal).unwrap();
    session.proof = NativeWindowProof::new(
        native_identity(&identity, &nonce),
        bounds,
        acceptance_policy(),
    )
    .for_script(plan);
    let trace_path = root.path().join("automation/trace.jsonl");

    // The marker committed at presented frame 1, but the publication
    // claims a different committed presentation.
    let mut state = child_state(&nonce, 123, bounds, 2, 0, 0);
    state.schema = super::super::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string();
    state.sdl_window_id = None;
    state.window_token = Some(1);
    state.os_window = Some(crate::automation::native_window::NativeOsWindow::MacosWindowNumber(1));
    state.semantic = native_window_trace_semantic_snapshot(&records).unwrap();
    state.trace_prefix = Some(super::super::native_window::NativeTracePrefix {
        byte_length: journal.len() as u64,
        sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
    });
    let mut cursor = super::super::native_trace_cursor::TraceCursor::default();
    let wrong_frame = verify_checkpoint_prefix(
        &mut cursor,
        &trace_path,
        session.trace_limit,
        session.proof.checkpoint_plan(),
        &state,
        0,
        CheckpointPolicy::CommittedPrefixOnly,
    )
    .unwrap_err();
    assert!(wrong_frame
        .to_string()
        .contains("native checkpoint missed its committed presentation"));
}

#[test]
fn prebinding_hold_leaves_acknowledgement_for_the_visible_boundary() {
    let root = tempfile::tempdir().unwrap();
    let nonce = "a".repeat(64);
    let bounds = runtime_contract().expected_client_bounds;
    let prior = child_state(&nonce, 123, bounds, 9, 3, 301);
    let next = child_state(&nonce, 123, bounds, 10, 8, 309);
    let (mut session, identity) = final_publication_session(root.path(), &next, &prior);
    session.hold_unbound_publication(&next).unwrap();
    assert_eq!(session.last_presentation, 9);
    assert!(!root
        .path()
        .join("automation/native-window-ack.json")
        .exists());
    session.observe_final_publication(&identity).unwrap();
    assert_eq!(session.recorded_input_events, 8);
    assert_eq!(session.recorded_battle_frames, 309);
    let regressed = child_state(&nonce, 123, bounds, 11, 7, 310);
    assert!(session.acknowledge_publication(&regressed).is_err());
    assert_eq!(session.last_presentation, 10);
}

#[test]
fn final_publication_drain_accepts_only_the_next_nonregressing_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let nonce = "a".repeat(64);
    let bounds = runtime_contract().expected_client_bounds;
    let prior = child_state(&nonce, 123, bounds, 9, 3, 301);
    let final_state = child_state(&nonce, 123, bounds, 10, 8, 309);
    let (mut session, identity) = final_publication_session(root.path(), &final_state, &prior);

    session.observe_final_publication(&identity).unwrap();

    assert_eq!(session.last_presentation, 10);
    assert_eq!(session.recorded_input_events, 8);
    assert_eq!(session.recorded_battle_frames, 309);
    assert_eq!(session.publications.last().unwrap().state, final_state);
    let acknowledgement: NativeWindowAck = serde_json::from_slice(
        &fs::read(root.path().join("automation/native-window-ack.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(acknowledgement.committed_presentation, 10);
}

#[test]
fn final_publication_drain_accepts_gaps_but_rejects_regressions_and_rewrites() {
    let nonce = "a".repeat(64);
    let bounds = runtime_contract().expected_client_bounds;
    let prior = child_state(&nonce, 123, bounds, 9, 3, 301);

    let root = tempfile::tempdir().unwrap();
    let skipped = child_state(&nonce, 123, bounds, 11, 8, 309);
    let (mut session, identity) = final_publication_session(root.path(), &skipped, &prior);
    session.observe_final_publication(&identity).unwrap();

    let root = tempfile::tempdir().unwrap();
    let regressed = child_state(&nonce, 123, bounds, 10, 2, 309);
    let (mut session, identity) = final_publication_session(root.path(), &regressed, &prior);
    assert!(session.observe_final_publication(&identity).is_err());

    let root = tempfile::tempdir().unwrap();
    let rewritten = child_state(&nonce, 123, bounds, 9, 4, 301);
    let (mut session, identity) = final_publication_session(root.path(), &rewritten, &prior);
    assert!(session.observe_final_publication(&identity).is_err());
}

fn cargo_messages_for_test(package_id: &str, archive_package_id: &str) -> Vec<u8> {
    [
        serde_json::json!({
            "reason": "compiler-artifact",
            "package_id": package_id,
            "target": {"name": "uqm", "kind": ["bin"]},
            "executable": "/target/release/uqm",
            "filenames": []
        }),
        serde_json::json!({
            "reason": "compiler-artifact",
            "package_id": archive_package_id,
            "target": {"name": "uqm_rust", "kind": ["rlib"]},
            "executable": null,
            "filenames": ["/target/release/deps/libuqm_rust-test.rlib"]
        }),
        serde_json::json!({
            "reason": "build-script-executed",
            "package_id": package_id.replace("#uqm@", "/crates/platform#uqm-platform@"),
            "out_dir": "/target/release/build/uqm-test/out"
        }),
        serde_json::json!({"reason": "build-finished", "success": true}),
    ]
    .into_iter()
    .map(|message| format!("{message}\n"))
    .collect::<String>()
    .into_bytes()
}

#[test]
fn linked_build_cargo_replay_rejects_cross_package_artifacts_and_duplicate_completion() {
    let receipt = linked_build_receipt_for_cargo_test();
    let package_id = "path+file:///checkout/rust#uqm@0.8.0";
    let valid = cargo_messages_for_test(package_id, package_id);
    validate_linked_build_cargo_messages(&receipt, &valid).unwrap();

    let mismatched = cargo_messages_for_test(package_id, "registry+test#uqm@0.8.0");
    assert!(validate_linked_build_cargo_messages(&receipt, &mismatched).is_err());

    let mut duplicate_completion = valid;
    duplicate_completion.extend_from_slice(b"{\"reason\":\"build-finished\",\"success\":true}\n");
    assert!(validate_linked_build_cargo_messages(&receipt, &duplicate_completion).is_err());
}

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
fn observer_helper_that_never_responds_is_terminated_killed_and_reaped() {
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    sys::process::before_exec(&mut command, || sys::signal::ignore(sys::SIGTERM));
    let scratch = tempfile::tempdir().unwrap();
    let executable = PathBuf::from("/bin/sleep");
    let mut observer = observer_for_helper_test(
        scratch.path(),
        executable,
        NativeWindowRuntimeContract {
            observer_timeout_ms: 10,
            observer_kill_grace_ms: 10,
            ..runtime_contract()
        },
    );
    let started = std::time::Instant::now();
    let error = observer.run_helper(command, "test", 1).unwrap_err();

    assert!(error.to_string().contains("term=true, kill=true"));
    assert!(started.elapsed() < Duration::from_secs(2));
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

/// A helper whose first capture reports a `screencapture` timeout after
/// leaving the dot-prefixed temporary image behind, and whose later
/// captures succeed.
fn hung_then_healthy_capture_helper(directory: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let path = directory.join("helper.sh");
    let script = format!(
        "#!/bin/sh\nmarker='{marker}'\ncapture=\"$4\"\nresponse=\"$6\"\n\
             if [ ! -e \"$marker\" ]; then\n\
             : > \"$marker\"\n\
             printf complete > \"$(dirname \"$capture\")/.$(basename \"$capture\")\"\n\
             printf '%s' '{timeout}' > \"$response\"\n\
             else\n\
             printf png > \"$capture\"\n\
             printf '%s' '{ok}' > \"$response\"\n\
             fi\n",
        marker = directory.join("first-attempt-ran").display(),
        timeout = r#"{"schema":"uqm-native-observer-helper-v1","result":{"captured":{"Err":{"capture_timed_out":"supervise screencapture: child timed out (term=true, kill=false)"}}}}"#,
        ok = r#"{"schema":"uqm-native-observer-helper-v1","result":{"captured":{"Ok":null}}}"#,
    );
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn observer_for_capture_helper_test(
    scratch_root: &Path,
    script: PathBuf,
    contract: NativeWindowRuntimeContract,
) -> BoundedNativeObserver {
    // Read the generated script through an interpreter. Executing its inode
    // directly races writable descriptors inherited by concurrent forks.
    let interpreter = fs::canonicalize("/bin/sh").unwrap();
    let mut observer = observer_for_helper_test(scratch_root, interpreter, contract);
    observer.helper_script = Some(script);
    observer
}

#[test]
fn hung_screencapture_is_discarded_and_retried_once_inside_the_barrier() {
    let helper_directory = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut observer = observer_for_capture_helper_test(
        scratch.path(),
        hung_then_healthy_capture_helper(helper_directory.path()),
        runtime_contract(),
    );

    let captured = observer.capture(7, Instant::now()).unwrap();

    assert_eq!(captured.bytes, b"png");
    assert_eq!(captured.attempts.len(), 2);
    assert!(captured.attempts[0].retried);
    assert!(!scratch.path().join(".capture-0.png").exists());
    assert!(!scratch.path().join("capture-0.png").exists());
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn hung_screencapture_without_barrier_budget_fails_and_leaves_nothing_behind() {
    let helper_directory = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut observer = observer_for_capture_helper_test(
        scratch.path(),
        hung_then_healthy_capture_helper(helper_directory.path()),
        runtime_contract(),
    );
    let barrier_started = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("monotonic clock has run for a minute");

    let error = observer.capture(7, barrier_started).err().unwrap();

    assert!(
        matches!(error, NativeWindowObserverError::CaptureTimedOut(_)),
        "expected the helper's capture timeout, got {error:?}"
    );
    assert!(!scratch.path().join(".capture-0.png").exists());
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn capture_timeout_is_independent_of_an_inherited_script_writer() {
    let helper_directory = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let script = hung_then_healthy_capture_helper(helper_directory.path());
    // A concurrent fork can retain this writable inode until its exec,
    // even though the descriptor is close-on-exec.
    let writer = fs::OpenOptions::new().write(true).open(&script).unwrap();
    let mut observer = observer_for_capture_helper_test(scratch.path(), script, runtime_contract());
    let barrier_started = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("monotonic clock has run for a minute");

    let error = observer.capture(7, barrier_started).err().unwrap();

    assert!(
        matches!(error, NativeWindowObserverError::CaptureTimedOut(_)),
        "expected the helper's capture timeout, got {error:?}"
    );
    assert!(!scratch.path().join(".capture-0.png").exists());
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
    drop(writer);
}

#[test]
fn observer_helper_output_flood_is_typed_and_group_cleaned() {
    let scratch = tempfile::tempdir().unwrap();
    let executable = ["/bin/bash", "/usr/bin/bash", "/bin/sh"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| {
            fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
        })
        .expect("a regular shell executable is required for the observer flood test");
    let mut observer = observer_for_helper_test(
        scratch.path(),
        executable.clone(),
        NativeWindowRuntimeContract {
            observer_response_budget_bytes: 128,
            ..runtime_contract()
        },
    );
    let mut command = Command::new(&executable);

    command.args(["-c", "while :; do printf 0123456789abcdef; done"]);
    let error = observer.run_helper(command, "flood", 1).unwrap_err();
    assert!(matches!(
        error,
        NativeWindowObserverError::OutputLimit {
            stream,
            limit_bytes: 128
        } if stream == "stdout"
    ));
    observer.finish().unwrap();
    assert!(!scratch.path().exists());
}

#[test]
fn observer_cleanup_stays_bound_when_the_visible_root_is_replaced() {
    let base = tempfile::tempdir().unwrap();
    let scratch = base.path().join("scratch");
    fs::create_dir(&scratch).unwrap();
    let executable = PathBuf::from("/bin/echo");
    let mut observer = observer_for_helper_test(&scratch, executable, runtime_contract());
    let member = observer.next_path("response", "json").unwrap();
    fs::write(&member, b"retained").unwrap();

    let retained = base.path().join("retained-scratch");
    fs::rename(&scratch, &retained).unwrap();
    fs::create_dir(&scratch).unwrap();
    fs::write(scratch.join("unrelated"), b"do not remove").unwrap();

    assert!(observer.finish().is_err());
    assert!(!retained.join("response-0.json").exists());
    assert_eq!(
        fs::read(scratch.join("unrelated")).unwrap(),
        b"do not remove"
    );
}

#[test]
fn observer_member_reads_reject_symlink_replacement() {
    use std::os::unix::fs::symlink;

    let scratch = tempfile::tempdir().unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    fs::write(outside.path(), b"outside").unwrap();
    let executable = PathBuf::from("/bin/echo");
    let mut observer = observer_for_helper_test(scratch.path(), executable, runtime_contract());
    let member = observer.next_path("response", "json").unwrap();
    symlink(outside.path(), &member).unwrap();

    assert!(observer.read_member(&member, 1024).is_err());
    observer.finish().unwrap();
    assert_eq!(fs::read(outside.path()).unwrap(), b"outside");
}

#[test]
fn fresh_root_remains_bound_when_its_path_is_replaced() {
    use std::os::unix::fs::{symlink, PermissionsExt as _};
    let _cwd_guard = CWD_TEST_LOCK.lock().unwrap();

    let parent = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let requested = parent.path().join("evidence");
    let retained = parent.path().join("retained");
    let root = create_fresh_root(&requested).unwrap();
    assert_eq!(
        fs::metadata(&requested).unwrap().permissions().mode() & 0o777,
        0o750
    );
    fs::rename(&requested, &retained).unwrap();
    symlink(outside.path(), &requested).unwrap();

    fs::write(root.path().join("proof"), b"bound").unwrap();

    assert_eq!(fs::read(retained.join("proof")).unwrap(), b"bound");
    assert!(!outside.path().join("proof").exists());
    fs::remove_file(requested).unwrap();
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
#[test]
fn selected_linked_executable_identity_must_match_retained_copy() {
    let retained = NativeRetainedInput {
        relative_path: "inputs/uqm".to_string(),
        byte_length: 42,
        sha256: "a".repeat(64),
    };
    validate_expected_executable(&retained, 42, &"a".repeat(64)).unwrap();
    assert!(validate_expected_executable(&retained, 41, &"a".repeat(64)).is_err());
    assert!(validate_expected_executable(&retained, 42, &"b".repeat(64)).is_err());
}

#[test]
fn fresh_nonces_are_lowercase_sha256_width_and_distinct() {
    let first = fresh_nonce().unwrap();
    let second = fresh_nonce().unwrap();
    assert_eq!(first.len(), 64);
    assert!(first
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
    assert_ne!(first, second);
}

#[cfg(target_os = "macos")]
#[test]
fn spawned_child_backing_matches_retained_executable_identity() {
    let root = tempfile::tempdir().unwrap();
    let executable = Path::new("/bin/sleep");
    let (byte_length, sha256) = regular_file_identity(executable).unwrap();
    let expected = NativeRetainedInput {
        relative_path: "inputs/sleep".to_string(),
        byte_length,
        sha256,
    };
    let mut command = Command::new(executable);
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
            executable_digest: expected.sha256.clone(),
        },
    )
    .unwrap();
    verify_spawned_executable(session.identity(), executable, &expected).unwrap();
    let mut forged = expected.clone();
    forged.sha256 = "0".repeat(64);
    assert!(verify_spawned_executable(session.identity(), executable, &forged).is_err());
    assert!(session
        .finish_observing(|_| Err(io::Error::other("test complete")))
        .is_err());
}

#[test]
fn bounded_linked_copy_rejects_oversize_without_publishing_output() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let destination = root.path().join("destination");
    fs::write(&source, b"too-large").unwrap();

    assert!(copy_regular_bounded(&source, &destination, 1).is_err());
    assert!(!destination.exists());
}

#[cfg(unix)]
#[test]
fn bounded_executable_copy_is_readable_by_the_containment_group_but_not_writable() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let destination = root.path().join("destination");
    fs::write(&source, b"executable").unwrap();

    copy_executable_bounded(&source, &destination, 1024).unwrap();

    assert_eq!(fs::read(&destination).unwrap(), b"executable");
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o7777,
        0o550
    );
}

#[cfg(unix)]
#[test]
fn bounded_regular_copy_is_readable_by_the_containment_group_but_not_writable() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let destination = root.path().join("destination");
    fs::write(&source, b"content").unwrap();

    copy_regular_bounded(&source, &destination, 1024).unwrap();

    assert_eq!(fs::read(&destination).unwrap(), b"content");
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o7777,
        0o640
    );
}

#[test]
fn bounded_linked_copy_refuses_to_clobber_retained_output() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let destination = root.path().join("destination");
    fs::write(&source, b"replacement").unwrap();
    fs::write(&destination, b"retained").unwrap();

    assert!(copy_regular_bounded(&source, &destination, 1024).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"retained");
}

#[test]
fn bounded_linked_copy_rejects_growth_and_truncation_without_retaining_partials() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let grown = root.path().join("grown");
    let truncated = root.path().join("truncated");

    assert!(copy_bounded_reader(&b"abcd"[..], &source, &grown, 3, 3).is_err());
    assert!(!grown.exists());
    assert!(copy_bounded_reader(&b"abc"[..], &source, &truncated, 4, 4).is_err());
    assert!(!truncated.exists());
}

#[test]
fn content_discovery_requires_exactly_one_regular_package() {
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("uqm-0.8.0-content.uqm");
    fs::write(&package, b"content").unwrap();
    assert_eq!(find_content_package(root.path()).unwrap(), package);

    fs::write(root.path().join("duplicate.uqm"), b"duplicate").unwrap();
    assert!(find_content_package(root.path()).is_err());
}

#[test]
fn content_materialization_removes_partial_output_after_a_conflict() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"first").unwrap();
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"second").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!content_root.join("data").exists());
}

#[test]
fn content_materialization_rejects_the_declared_expansion_before_writing() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"too large").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1, None).is_err());
    assert!(!content_root.join("data").exists());
}

#[test]
fn content_materialization_rejects_parent_traversal() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("../escape.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"must not escape").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!root.path().join("escape.txt").exists());
}

#[test]
fn content_materialization_preserves_the_retained_version_marker() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("version", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"forged\n").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();
    fs::write(content_root.join("version"), b"0.8.0\n").unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert_eq!(fs::read(content_root.join("version")).unwrap(), b"0.8.0\n");
}

#[test]
fn content_materialization_rejects_a_changed_retained_package_identity() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"content").unwrap();
    archive.finish().unwrap();
    let (byte_length, sha256) = regular_file_identity(&package).unwrap();
    let mut expected = NativeRetainedInput {
        relative_path: "inputs/content/packages/content.uqm".to_string(),
        byte_length,
        sha256,
    };
    expected.sha256 = "0".repeat(64);
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, Some(&expected)).is_err());
    assert!(!content_root.join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_materialization_is_readable_by_the_containment_group_but_not_writable() {
    use std::os::unix::fs::PermissionsExt as _;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"content").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    let mut materialized =
        materialize_content_package(&package, &content_root, 1024, None).unwrap();
    assert_eq!(
        fs::metadata(content_root.join("data"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o750
    );
    assert_eq!(
        fs::metadata(content_root.join("data/value.txt"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o640
    );
    materialized.cleanup().unwrap();
}

#[test]
fn content_materialization_rejects_an_oversized_archive_name() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file(
            "a".repeat(MAX_CONTENT_ARCHIVE_ENTRY_NAME_BYTES + 1),
            SimpleFileOptions::default(),
        )
        .unwrap();
    archive.write_all(b"content").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(fs::read_dir(&content_root).unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn observer_output_rejects_symlinks_and_fifos_without_blocking() {
    use std::os::unix::fs::{symlink, OpenOptionsExt as _};

    let root = tempfile::tempdir().unwrap();
    let regular = root.path().join("regular");
    let linked = root.path().join("linked");
    let fifo = root.path().join("fifo");
    fs::write(&regular, b"outside").unwrap();
    symlink(&regular, &linked).unwrap();
    assert!(read_bounded_regular(&linked, 1024).is_err());

    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    assert!(fs::OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_NONBLOCK)
        .open(&fifo)
        .is_ok());
    assert!(read_bounded_regular(&fifo, 1024).is_err());
}

#[cfg(unix)]
#[test]
fn content_materialization_rejects_archive_symlinks() {
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .add_symlink(
            "data/link",
            "../../escape.txt",
            SimpleFileOptions::default(),
        )
        .unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!content_root.join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_materialization_never_follows_an_existing_symlink() {
    use std::os::unix::fs::symlink;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"must not escape").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    fs::create_dir(&content_root).unwrap();
    symlink(outside.path(), content_root.join("data")).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!outside.path().join("value.txt").exists());
}

#[cfg(unix)]
#[test]
fn content_materialization_rejects_a_symlink_content_root() {
    use std::os::unix::fs::symlink;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"must not escape").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    symlink(outside.path(), &content_root).unwrap();

    assert!(materialize_content_package(&package, &content_root, 1024, None).is_err());
    assert!(!outside.path().join("data").exists());
}

#[cfg(unix)]
#[test]
fn content_cleanup_remains_bound_after_the_root_path_is_replaced() {
    use std::os::unix::fs::symlink;
    use zip::write::SimpleFileOptions;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let package = root.path().join("content.uqm");
    let file = fs::File::create(&package).unwrap();
    let mut archive = zip::ZipWriter::new(file);
    archive
        .start_file("data/value.txt", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"retained").unwrap();
    archive.finish().unwrap();
    let content_root = root.path().join("retained-content");
    let moved_root = root.path().join("retained-content-moved");
    fs::create_dir(&content_root).unwrap();
    let mut materialized =
        materialize_content_package(&package, &content_root, 1024, None).unwrap();
    fs::rename(&content_root, &moved_root).unwrap();
    symlink(outside.path(), &content_root).unwrap();

    materialized.cleanup().unwrap();
    assert!(materialized.is_removed().unwrap());
    assert!(!moved_root.join("data").exists());
    assert!(!outside.path().join("data").exists());
}

#[test]
fn screenshot_publication_is_atomic_and_refuses_to_clobber() {
    let root = tempfile::tempdir().unwrap();
    let destination = root.path().join("stable.png");
    write_bytes_atomic_noclobber(&destination, b"first").unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"first");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    assert!(!root.path().join("stable.png.tmp").exists());

    assert!(write_bytes_atomic_noclobber(&destination, b"second").is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"first");
    assert!(!root.path().join("stable.png.tmp").exists());
}

#[cfg(unix)]
#[test]
fn screenshot_publication_rejects_a_replaced_parent_directory() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let screenshots = root.path().join("screenshots");
    let retained = root.path().join("screenshots-retained");
    fs::create_dir(&screenshots).unwrap();
    fs::rename(&screenshots, &retained).unwrap();
    symlink(outside.path(), &screenshots).unwrap();

    let destination = screenshots.join("stable.png");
    assert!(write_bytes_atomic_noclobber(&destination, b"capture").is_err());
    assert!(!outside.path().join("stable.png").exists());
    assert!(!retained.join("stable.png").exists());
}

#[test]
fn native_capture_is_cropped_and_density_normalized_to_client_bounds() {
    use image::GenericImageView as _;

    let mut source = image::RgbaImage::from_pixel(6, 6, image::Rgba([1, 2, 3, 255]));
    for y in 2..6 {
        for x in 2..6 {
            source.put_pixel(x, y, image::Rgba([20, 40, 60, 255]));
        }
    }
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(source)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let os_bounds = NativeWindowBounds {
        x: 10,
        y: 20,
        width: 3,
        height: 3,
    };
    let client_bounds = NativeWindowBounds {
        x: 11,
        y: 21,
        width: 2,
        height: 2,
    };

    let normalized =
        normalize_native_capture(encoded.get_ref(), os_bounds, client_bounds, 64 * 1024).unwrap();
    let decoded =
        image::load_from_memory_with_format(&normalized, image::ImageFormat::Png).unwrap();
    assert_eq!(decoded.dimensions(), (2, 2));
    assert_eq!(decoded.to_rgba8().get_pixel(0, 0).0, [20, 40, 60, 255]);
}

#[test]
fn playable_screenshot_requires_a_material_scene_change() {
    fn png(image: image::RgbaImage) -> Vec<u8> {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        encoded.into_inner()
    }

    let stable = image::RgbaImage::from_pixel(20, 20, image::Rgba([10, 20, 30, 255]));
    let mut noise = stable.clone();
    noise.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
    let mut playable = stable.clone();
    for x in 0..4 {
        playable.put_pixel(x, 0, image::Rgba([200, 100, 50, 255]));
    }

    assert!(validate_playable_screenshot_difference(&png(stable.clone()), &png(stable)).is_err());
    assert!(validate_playable_screenshot_difference(
        &png(image::RgbaImage::from_pixel(
            20,
            20,
            image::Rgba([10, 20, 30, 255]),
        )),
        &png(noise),
    )
    .is_err());
    assert!(validate_playable_screenshot_difference(
        &png(image::RgbaImage::from_pixel(
            20,
            20,
            image::Rgba([10, 20, 30, 255]),
        )),
        &png(playable),
    )
    .is_ok());
}

#[test]
fn startup_binding_holds_the_first_frame_until_os_bounds_match_and_stays_strict() {
    let root = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let bounds = NativeWindowBounds {
        x: 80,
        y: 48,
        width: 1280,
        height: 960,
    };
    let nonce = "a".repeat(64);
    let prior = child_state(&nonce, 123, bounds, 0, 0, 0);
    let state = child_state(&nonce, 123, bounds, 1, 0, 0);
    let (mut session, mut identity) = final_publication_session(root.path(), &state, &prior);
    identity.start_time = "1234".to_string();
    session.proof = NativeWindowProof::new(
        native_identity(&identity, &nonce),
        bounds,
        acceptance_policy(),
    );
    let response = root.path().join("observer-response.json");
    let helper = root.path().join("observer.sh");
    fs::write(&helper, format!("cat '{}' > \"$5\"\n", response.display())).unwrap();
    let mut observer = observer_for_capture_helper_test(scratch.path(), helper, runtime_contract());
    let mut observed = ObservedNativeWindow {
        window_id: 44_504,
        os_bounds: bounds,
        visible: true,
        minimized: false,
    };
    let write_response = |observed| {
        fs::write(
            &response,
            serde_json::to_vec(&NativeObserverHelperResponse {
                schema: NATIVE_OBSERVER_HELPER_SCHEMA.to_string(),
                result: NativeObserverHelperResult::Observed(Ok(observed)),
            })
            .unwrap(),
        )
        .unwrap();
    };
    let ack = root.path().join("automation/native-window-ack.json");
    for os_bounds in [
        NativeWindowBounds {
            x: 82,
            y: 50,
            width: 1276,
            height: 956,
        },
        NativeWindowBounds {
            x: 79,
            y: 47,
            width: 1282,
            height: 962,
        },
    ] {
        observed.os_bounds = os_bounds;
        write_response(observed);
        session.observe(&identity, &mut observer).unwrap();
        assert_eq!(session.provisional_window_id, Some(observed.window_id));
        assert_eq!(session.proof.bound_window_id(), None);
        assert_eq!(session.first_visible_presentation, None);
        assert_eq!(session.last_presentation, 0);
        assert!(!ack.exists());
    }
    observed.os_bounds = bounds;
    write_response(observed);
    session.observe(&identity, &mut observer).unwrap();
    assert_eq!(session.proof.bound_window_id(), Some(observed.window_id));
    assert_eq!(session.first_visible_presentation, Some(1));
    assert_eq!(session.last_presentation, 1);
    let acknowledged_bytes = fs::read(&ack).unwrap();
    let acknowledgement: NativeWindowAck = serde_json::from_slice(&acknowledged_bytes).unwrap();
    assert_eq!(acknowledgement.committed_presentation, 1);

    let next = child_state(&nonce, 123, bounds, 121, 0, 0);
    fs::write(
        root.path().join("automation/native-window-state.json"),
        serde_json::to_vec(&next).unwrap(),
    )
    .unwrap();
    observed.os_bounds.width += 1;
    write_response(observed);
    let error = session.observe(&identity, &mut observer).unwrap_err();
    assert!(error.to_string().contains("BindingChanged"), "{error}");
    assert_eq!(session.last_presentation, 1);
    assert_eq!(fs::read(&ack).unwrap(), acknowledged_bytes);
}

#[test]
fn provisional_window_identity_survives_geometry_convergence() {
    let client_bounds = NativeWindowBounds {
        x: 80,
        y: 80,
        width: 1280,
        height: 960,
    };
    let mut provisional = None;
    let transitional = ObservedNativeWindow {
        window_id: 22_402,
        os_bounds: NativeWindowBounds {
            x: 321,
            y: 31,
            width: 1278,
            height: 990,
        },
        visible: true,
        minimized: false,
    };
    assert!(!bind_provisional_window(&mut provisional, &transitional, client_bounds).unwrap());
    assert_eq!(provisional, Some(transitional.window_id));

    let converged = ObservedNativeWindow {
        window_id: transitional.window_id,
        os_bounds: NativeWindowBounds {
            x: 80,
            y: 48,
            width: 1280,
            height: 992,
        },
        visible: true,
        minimized: false,
    };
    assert!(!bind_provisional_window(&mut provisional, &converged, client_bounds).unwrap());
    let outline = ObservedNativeWindow {
        os_bounds: NativeWindowBounds {
            x: 79,
            y: 79,
            width: 1282,
            height: 962,
        },
        ..converged
    };
    assert!(!bind_provisional_window(&mut provisional, &outline, client_bounds).unwrap());
    let converged = ObservedNativeWindow {
        os_bounds: client_bounds,
        ..converged
    };
    assert!(bind_provisional_window(&mut provisional, &converged, client_bounds).unwrap());

    let replacement = ObservedNativeWindow {
        window_id: converged.window_id + 1,
        ..converged
    };
    assert!(bind_provisional_window(&mut provisional, &replacement, client_bounds).is_err());
}

#[test]
fn post_capture_observation_rejects_visibility_identity_and_bounds_races() {
    let before = ObservedNativeWindow {
        window_id: 41,
        os_bounds: NativeWindowBounds {
            x: 10,
            y: 20,
            width: 640,
            height: 480,
        },
        visible: true,
        minimized: false,
    };
    assert!(NativeObservationSession::validate_post_capture_window(&before, &before).is_ok());

    let mut changed = before;
    changed.minimized = true;
    assert!(NativeObservationSession::validate_post_capture_window(&before, &changed).is_err());
    changed = before;
    changed.window_id += 1;
    assert!(NativeObservationSession::validate_post_capture_window(&before, &changed).is_err());
    changed = before;
    changed.os_bounds.width += 1;
    assert!(NativeObservationSession::validate_post_capture_window(&before, &changed).is_err());
}

#[cfg(unix)]
#[test]
fn content_discovery_rejects_symlinks() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("target.uqm");
    fs::write(&target, b"content").unwrap();
    symlink(&target, root.path().join("alias.uqm")).unwrap();
    assert!(find_content_package(root.path()).is_err());
}
