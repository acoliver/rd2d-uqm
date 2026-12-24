use super::*;

fn test_scenario() -> Scenario {
    Scenario {
        path: "rust/scripts/battle-v1.json".into(),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }
}

#[test]
fn interrupted_recovery_cleanup_is_restartable_at_every_remove_and_replace() {
    let selected = vec![test_scenario()];
    let limits = crate::native_config::runtime_contract().inventory_limits;
    for boundary in [
        "remove:suite-manifest.json",
        "remove:suite-teardown.json",
        "remove:suite-gallery.json",
        "remove:suite-gallery.html",
        "remove:suite-index.json",
        "remove:final-event",
        "replace:suite-status.json",
        "remove:suite-finalization-intent.json",
        "recovery-failure",
        "suite-finalization-intent.json",
        "suite-final-event",
        "suite-status.json",
        "suite-manifest.json",
        TEARDOWN_RELATIVE,
        "suite-gallery.json",
        "suite-gallery.html",
        "before:suite-index.json",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("suite");
        let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
        suite
            .fail(SuitePhase::Build, None, "build interrupted".into())
            .unwrap();
        suite
            .finish_with(|name| {
                if name == "suite-gallery.html" {
                    Err("torn finalization".into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        let prior = retained_status(&root).unwrap().unwrap();
        let event_path = root.join(format!("suite-events/{:06}.json", prior.sequence));
        let immutable = std::fs::read(&event_path).unwrap();
        recover_interrupted_with(&root, &selected, limits, |name| {
            if name == boundary {
                Err("cleanup interruption".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        let recovered = recover_interrupted(&root, &selected, limits)
            .unwrap_or_else(|error| panic!("{boundary}: {error}"));
        assert!(recovered.finalized && !recovered.passed, "{boundary}");
        assert_eq!(recovered.first_failure.unwrap().detail, "build interrupted");
        assert_eq!(std::fs::read(&event_path).unwrap(), immutable);
        assert_eq!(recovered.scenarios[0].state, ScenarioState::NotRun);
        assert!(validate_accounting(&root, &selected).is_ok(), "{boundary}");
    }
}

#[test]
fn recovery_intent_cannot_rewrite_the_prior_immutable_event() {
    let selected = vec![test_scenario()];
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("suite");
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite
        .fail(SuitePhase::Build, None, "original failure".into())
        .unwrap();
    suite
        .finish_with(|name| {
            if name == "suite-status.json" {
                Err("interrupt".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    let path = root.join("suite-finalization-intent.json");
    let mut intent: SuiteManifest = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    intent.first_failure.as_mut().unwrap().detail = "forged diagnosis".into();
    std::fs::write(path, serde_json::to_vec_pretty(&intent).unwrap()).unwrap();
    assert!(recover_interrupted(
        &root,
        &selected,
        crate::native_config::runtime_contract().inventory_limits
    )
    .unwrap_err()
    .contains("contradicts the journal"));
}

#[test]
fn every_interrupted_final_document_recovers_without_execution_or_success() {
    let selected = vec![test_scenario()];
    let limits = crate::native_config::runtime_contract().inventory_limits;
    for boundary in [
        "suite-finalization-intent.json",
        "suite-final-event",
        "suite-status.json",
        "suite-manifest.json",
        TEARDOWN_RELATIVE,
        "suite-gallery.json",
        "suite-gallery.html",
        "before:suite-index.json",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("suite");
        let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
        suite
            .fail(SuitePhase::Build, None, "build interrupted".into())
            .unwrap();
        let error = suite
            .finish_with(|name| {
                if name == boundary {
                    Err("interruption injected".into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert!(error.contains("injected"));
        drop(suite);
        let recovered = recover_interrupted(&root, &selected, limits).unwrap();
        assert!(recovered.finalized && !recovered.passed, "{boundary}");
        assert_eq!(recovered.scenarios[0].state, ScenarioState::NotRun);
        assert!(validate_accounting(&root, &selected).is_ok(), "{boundary}");
    }
}

#[test]
fn success_teardown_requires_a_completed_drained_verified_child() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("suite");
    let selected = vec![Scenario {
        path: "rust/scripts/fixture.json".into(),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite
        .fail(SuitePhase::Build, None, "fixture".into())
        .unwrap();
    suite.finish().unwrap();
    let mut manifest = validate_accounting(&root, &selected).unwrap();
    manifest.passed = true;
    manifest.first_failure = None;
    manifest.scenarios[0].state = ScenarioState::Completed {
        manifest: crate::retained_identity("fixture", b"fixture"),
    };
    let clean = ControllerSupervision {
        class: FaultClass::Completed,
        detail: "completed".into(),
        exit_code: Some(0),
        signal: None,
        timed_out: false,
        termination_reason: "none".into(),
        termination_signal: "none".into(),
        process_group_cleanup: "verified-empty".into(),
        pipe_cleanup: "complete".into(),
        descendant_survivors: None,
        stdout_bytes_seen: 0,
        stderr_bytes_seen: 0,
        stdout_log: None,
        stderr_log: None,
    };
    for mutation in 0..7 {
        let mut row = clean.clone();
        match mutation {
            1 => row = ControllerSupervision::not_launched("not launched".into()),
            2 => row.pipe_cleanup = "unknown".into(),
            3 => row.process_group_cleanup = "unknown".into(),
            5 => row.process_group_cleanup = "not-supported".into(),
            6 => row.termination_signal = "SIGTERM".into(),
            _ => {}
        }
        let rows = vec![if mutation == 0 { None } else { Some(row) }];
        let receipt = SuiteTeardown::build(&manifest, &rows);
        crate::evidence::EvidencePublisher::open(&root)
            .unwrap()
            .replace(
                TEARDOWN_RELATIVE,
                &serde_json::to_vec_pretty(&receipt).unwrap(),
            )
            .unwrap();
        let snapshot = crate::evidence::EvidenceReader::open_native(&root).unwrap();
        assert_eq!(
            validate_teardown(&snapshot, &manifest).is_ok(),
            mutation == 4,
            "mutation {mutation}"
        );
    }
}
