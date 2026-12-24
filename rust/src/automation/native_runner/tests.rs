use super::*;

mod capture_tests;
mod checkpoint_tests;
mod content_tests;
mod evidence_tests;
mod linked_build_tests;
mod observer_tests;
mod outcome_tests;

static CWD_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

fn acceptance_policy() -> NativeAcceptancePolicy {
    NativeAcceptancePolicy {
        stable_presentation_floor: 120,
        playable_presentation_floor: 300,
        battle_frame_floor: 300,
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
