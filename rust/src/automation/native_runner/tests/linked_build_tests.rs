use super::*;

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
