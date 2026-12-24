use super::*;

fn test_limits() -> uqm_rust::automation::native_window::NativeInventoryLimits {
    crate::native_config::runtime_contract().inventory_limits
}

fn pinned(name: &str) -> Scenario {
    Scenario {
        path: format!("rust/scripts/{name}.json"),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }
}

fn refused_claim(root: &Path, selected: &[Scenario]) -> String {
    match from_request(Some(root), selected) {
        Ok(_) => panic!("a root another run already claimed must not be claimed again"),
        Err(error) => error,
    }
}

/// An interrupted run leaves a journal that no reader accepts, and the run
/// that finds it must not simply begin again over the top of it.
#[test]
fn an_interrupted_journal_is_finalized_instead_of_restarted() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a"), pinned("b")];
    {
        let mut interrupted = SuiteAccounting::create(&root, &selected).unwrap();
        interrupted.begin(0).unwrap();
        // The process stops here: no failure recorded, nothing finalized.
    }
    assert!(!root.join("suite-manifest.json").exists());
    let interrupted_status = retained_status(&root).unwrap().unwrap();
    assert!(!interrupted_status.finalized);
    assert!(
        validate_accounting(&root, &selected).is_err(),
        "an unfinished journal is not a bundle"
    );

    let recovered = recover_interrupted(&root, &selected, test_limits()).unwrap();
    assert!(recovered.finalized && !recovered.passed);
    let failure = recovered.first_failure.clone().unwrap();
    assert_eq!(failure.phase, SuitePhase::Execute);
    assert_eq!(failure.scenario, Some(0));
    assert!(failure.detail.contains("interrupted"), "{}", failure.detail);
    assert!(
        matches!(recovered.scenarios[0].state, ScenarioState::Failed { .. })
            && recovered.scenarios[1].state == ScenarioState::NotRun
    );
    // The attempt's duration was measured by a process that is gone, so the
    // recovery keeps what the journal recorded rather than inventing one.
    assert_eq!(
        recovered.scenarios[0].elapsed_ms,
        interrupted_status.scenarios[0].elapsed_ms
    );
    assert!(recovered.elapsed_ms >= interrupted_status.elapsed_ms);
    assert_eq!(
        recovered,
        validate_accounting(&root, &selected).unwrap(),
        "the recovered bundle must validate as the failure bundle it is"
    );
    assert!(
        recover_interrupted(&root, &selected, test_limits()).is_err(),
        "a finalized journal is not recoverable a second time"
    );
}

/// Recovery keeps the interruption attached to the run that was actually
/// interrupted, so a journal cannot be adopted by a different request.
#[test]
fn recovery_refuses_a_journal_requested_for_another_selection() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    {
        let _interrupted = SuiteAccounting::create(&root, &selected).unwrap();
    }
    let error = recover_interrupted(&root, &[pinned("b")], test_limits()).unwrap_err();
    assert!(error.contains("different selection"), "{error}");
    // Nothing was published over the retained journal.
    assert!(!root.join("suite-manifest.json").exists());
    assert!(!retained_status(&root).unwrap().unwrap().finalized);
}

/// A run interrupted before any scenario was attempted still publishes a
/// bundle that says so, rather than one that omits the selection.
#[test]
fn a_journal_interrupted_before_execution_names_the_phase_it_reached() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    {
        let _interrupted = SuiteAccounting::create(&root, &selected).unwrap();
    }
    let recovered = recover_interrupted(&root, &selected, test_limits()).unwrap();
    let failure = recovered.first_failure.clone().unwrap();
    assert_eq!(failure.phase, SuitePhase::Preflight);
    assert_eq!(failure.scenario, None);
    assert_eq!(recovered.scenarios[0].state, ScenarioState::NotRun);
    validate_accounting(&root, &selected).unwrap();
}

/// The claim path is where a restart would actually happen, so it is the
/// path that has to refuse one.
#[test]
fn claiming_an_occupied_root_recovers_it_and_reports_the_interruption() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    {
        let mut interrupted = SuiteAccounting::create(&root, &selected).unwrap();
        interrupted.begin(0).unwrap();
    }
    let error = refused_claim(&root, &selected);
    assert!(error.contains("recovered as a failure bundle"), "{error}");
    let manifest = validate_accounting(&root, &selected).unwrap();
    assert!(manifest.finalized && !manifest.passed);

    // The recovered bundle is now final, so a later claim refuses it
    // outright instead of recovering it again.
    let error = refused_claim(&root, &selected);
    assert!(error.contains("already holds a finalized run"), "{error}");
    assert_eq!(manifest, validate_accounting(&root, &selected).unwrap());
}

#[test]
fn scenario_reservations_exhaust_before_launch_and_keep_failure_index() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![Scenario {
        path: "rust/scripts/a.json".into(),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    assert!(suite.begin(0).is_err());
    let budget = suite.shared_budget();
    let remaining = budget.remaining().unwrap();
    let mut bytes = remaining.aggregate_bytes;
    let mut count = 0;
    while bytes > 0 {
        let length = bytes.min(remaining.member_bytes);
        budget
            .reserve(&format!("unwritten-{count}"), length)
            .unwrap();
        bytes -= length;
        count += 1;
    }
    assert!(suite.scenario_allowance(0).is_err());
    assert!(!suite.directory(0).unwrap().exists());
    conclude(
        &mut suite,
        Err("exhausted before launch".into()),
        SuitePhase::Execute,
    )
    .unwrap_err();
    let manifest = validate_accounting(&root, &selected).unwrap();
    assert!(!manifest.passed);
    assert_eq!(
        manifest.first_failure.unwrap().detail,
        "exhausted before launch"
    );
}

#[test]
fn scenario_accounting_charges_empty_directories_and_refuses_links_and_reuse() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![Scenario {
        path: "rust/scripts/a.json".into(),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    let scenario = suite.directory(0).unwrap();
    std::fs::create_dir_all(scenario.join("empty/nested")).unwrap();
    std::fs::write(scenario.join("payload"), b"123").unwrap();
    let before = suite.budget.remaining().unwrap();
    suite.account_scenario(0).unwrap();
    let after = suite.budget.remaining().unwrap();
    assert_eq!(before.member_count - after.member_count, 3);
    assert_eq!(before.aggregate_bytes - after.aggregate_bytes, 3);
    assert!(suite.account_scenario(0).is_err());
    std::fs::remove_file(scenario.join("payload")).unwrap();
    std::os::unix::fs::symlink(temporary.path(), scenario.join("escape")).unwrap();
    assert!(suite
        .account_scenario(0)
        .unwrap_err()
        .contains("nonregular"));
}

#[test]
fn not_run_rows_cannot_hide_reindexed_scenario_outputs() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![Scenario {
        path: "rust/scripts/a.json".into(),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite
        .fail(SuitePhase::Preflight, None, "bad pin".into())
        .unwrap();
    suite.finish().unwrap();
    suite
        .publisher
        .create("scenarios/0000/native-acceptance.json", b"{}")
        .unwrap();
    let index = SuiteIndex {
        schema: "uqm-native-suite-index-v1".into(),
        passed: false,
        files: inventory(&root).unwrap(),
    };
    suite
        .publisher
        .replace(
            "suite-index.json",
            &serde_json::to_vec_pretty(&index).unwrap(),
        )
        .unwrap();
    assert!(validate_accounting(&root, &selected).is_err());
}

#[test]
fn rewritten_attempt_history_is_rejected_even_with_updated_index_hashes() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![Scenario {
        path: "rust/scripts/a.json".into(),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    suite
        .fail(SuitePhase::Execute, Some(0), "failure".into())
        .unwrap();
    suite.finish().unwrap();
    let event_path = "suite-events/000001.json";
    let mut event: SuiteManifest =
        serde_json::from_slice(&crate::evidence::read_regular_relative(&root, event_path).unwrap())
            .unwrap();
    event.scenarios[0].state = ScenarioState::NotRun;
    suite
        .publisher
        .replace(event_path, &serde_json::to_vec_pretty(&event).unwrap())
        .unwrap();
    let index = SuiteIndex {
        schema: "uqm-native-suite-index-v1".into(),
        passed: false,
        files: inventory(&root).unwrap(),
    };
    suite
        .publisher
        .replace(
            "suite-index.json",
            &serde_json::to_vec_pretty(&index).unwrap(),
        )
        .unwrap();
    assert!(validate_accounting(&root, &selected).is_err());
}
