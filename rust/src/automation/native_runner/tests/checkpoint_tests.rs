use super::*;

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
        crate::automation::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string();
    committed.sdl_window_id = None;
    committed.window_token = Some(1);
    committed.os_window =
        Some(crate::automation::native_window::NativeOsWindow::MacosWindowNumber(1));
    committed.semantic = native_window_trace_semantic_snapshot(&records).unwrap();
    committed.trace_prefix = Some(crate::automation::native_window::NativeTracePrefix {
        byte_length: journal.len() as u64,
        sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
    });
    let mut cursor = crate::automation::native_trace_cursor::TraceCursor::default();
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
    mismatched.trace_prefix = Some(crate::automation::native_window::NativeTracePrefix {
        byte_length: (journal.len() - 1) as u64,
        sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
    });
    let mut cursor = crate::automation::native_trace_cursor::TraceCursor::default();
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
    let mut cursor = crate::automation::native_trace_cursor::TraceCursor::default();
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
    let mut cursor = crate::automation::native_trace_cursor::TraceCursor::default();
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
    state.schema =
        crate::automation::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.to_string();
    state.sdl_window_id = None;
    state.window_token = Some(1);
    state.os_window = Some(crate::automation::native_window::NativeOsWindow::MacosWindowNumber(1));
    state.semantic = native_window_trace_semantic_snapshot(&records).unwrap();
    state.trace_prefix = Some(crate::automation::native_window::NativeTracePrefix {
        byte_length: journal.len() as u64,
        sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
    });
    let mut cursor = crate::automation::native_trace_cursor::TraceCursor::default();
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
