use super::*;

#[test]
fn macos_process_identity_is_epoch_microseconds_for_apple_report_correlation() {
    let start = crate::automation::child_session::process_start_micros(std::process::id()).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros();
    assert!(start > 1_000_000_000_000_000 && u128::from(start) <= now);
}

#[test]
fn crash_timestamp_rejects_invalid_calendar_and_unbounded_years() {
    for time in [
        "2026-02-29 12:00:00.000 +0000",
        "2026-04-31 12:00:00.000 +0000",
        "2147483647-01-01 12:00:00.000 +0000",
        "2026-13-01 12:00:00.000 +0000",
    ] {
        assert_eq!(apple_timestamp_micros(time), None, "{time}");
    }
    assert!(apple_timestamp_micros("2024-02-29 12:00:00.000 +0000").is_some());
}

#[test]
fn apple_two_document_reports_bind_exact_pid_executable_and_launch_time() {
    let start = apple_timestamp_micros("2026-01-01 12:00:00.123 +0000").unwrap();
    let process = NativeProcessIdentity {
        pid: 123,
        start_time: start.to_string(),
        nonce: "fixture".into(),
        executable_sha256: "a".repeat(64),
    };
    let report = serde_json::json!({"pid": 123, "procPath": "/exact/uqm", "procLaunch": "2026-01-01 12:00:00.123 +0000", "captureTime": "2026-01-01 12:00:01.000 +0000"});
    let bytes =
        |report: &serde_json::Value| format!("{{\"bug_type\":\"309\"}}\n{report}").into_bytes();
    assert!(crash_report_matches(
        &bytes(&report),
        &process,
        "/exact/uqm"
    ));
    for (field, value) in [
        ("pid", serde_json::json!(1234)),
        ("procPath", serde_json::json!("/different/uqm")),
        (
            "procLaunch",
            serde_json::json!("2025-12-01 12:00:00.123 +0000"),
        ),
        (
            "captureTime",
            serde_json::json!("2025-12-31 12:00:01.000 +0000"),
        ),
    ] {
        let mut forged = report.clone();
        forged[field] = value;
        assert!(
            !crash_report_matches(&bytes(&forged), &process, "/exact/uqm"),
            "{field}"
        );
    }
    assert!(!crash_report_matches(
        b"unknown Apple report",
        &process,
        "/exact/uqm"
    ));
    assert_eq!(
        apple_timestamp_micros("2026-01-01 04:00:00.123 -0800"),
        Some(start)
    );
}
