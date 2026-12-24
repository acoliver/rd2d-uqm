use super::*;

#[test]
fn complete_publication_history_fits_reserved_manifest_without_dropping_records() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    let limits = runtime_contract().inventory_limits;
    let _scope = crate::automation::native_budget::begin_with_limits(root, limits, limits).unwrap();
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
    let _scope = crate::automation::native_budget::begin_with_limits(root, limits, limits).unwrap();
    let mut remaining = limits.aggregate_bytes - 2 * 1024 * 1024;
    let mut index = 0;
    while remaining > 0 {
        let bytes = remaining.min(limits.member_bytes);
        crate::automation::native_budget::reserve(&root.join(format!("claimed-{index}")), bytes)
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
fn fresh_nonces_are_lowercase_sha256_width_and_distinct() {
    let first = fresh_nonce().unwrap();
    let second = fresh_nonce().unwrap();
    assert_eq!(first.len(), 64);
    assert!(first
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()));
    assert_ne!(first, second);
}
