use super::*;

fn selection() -> Vec<Scenario> {
    ["a", "b", "c"]
        .map(|id| Scenario {
            path: format!("rust/scripts/{id}.json"),
            expected_input_ticks: None,
            outer_child_timeout_ms: None,
            addons: Vec::new(),
        })
        .to_vec()
}

#[test]
fn failed_member_preserves_exact_selection_and_unattempted_suffix_offline() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("suite");
    let selected = selection();
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    suite
        .fail(SuitePhase::Execute, Some(0), "observer failed".into())
        .unwrap();
    suite.finish().unwrap();
    let manifest = validate_accounting(&root, &selected).unwrap();
    assert!(matches!(
        manifest.scenarios[0].state,
        ScenarioState::Failed { .. }
    ));
    assert!(manifest.scenarios[1..]
        .iter()
        .all(|row| matches!(row.state, ScenarioState::NotRun)));
    assert!(!manifest.passed);
    assert!(validate_accounting(&root, &selected[..2]).is_err());
    std::fs::write(root.join("unindexed.txt"), b"drift").unwrap();
    assert!(validate_accounting(&root, &selected).is_err());
}

#[test]
fn preflight_failure_is_durable_and_reentry_cannot_overwrite_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("suite");
    let selected = selection();
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite
        .fail(SuitePhase::Preflight, None, "digest mismatch".into())
        .unwrap();
    suite.finish().unwrap();
    let before = std::fs::read(root.join("suite-manifest.json")).unwrap();
    assert!(SuiteAccounting::create(&root, &selected).is_err());
    assert_eq!(
        before,
        std::fs::read(root.join("suite-manifest.json")).unwrap()
    );
    let manifest = validate_accounting(&root, &selected).unwrap();
    assert!(manifest
        .scenarios
        .iter()
        .all(|row| matches!(row.state, ScenarioState::NotRun)));
}

#[test]
fn unfinished_attempt_cannot_be_reported_as_complete_or_skipped() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("suite");
    let selected = selection();
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    assert!(suite.begin(1).is_err());
    suite.begin(0).unwrap();
    assert!(suite.finish().is_err());
    assert!(
        suite.complete(0).is_err(),
        "child exit alone cannot complete a row"
    );
}

#[test]
fn every_script_is_admitted_without_rewriting_actions() {
    let repository = crate::cli::repository_root().unwrap();
    let root = repository.as_path();
    let scenarios = crate::native_config::scenarios(root).unwrap();
    let admitted = preflight(root, &scenarios).unwrap();
    assert_eq!(admitted.len(), scenarios.len());
    for admission in &admitted {
        let wall_ms = admission.script.expected_input_ticks.map_or(
            u128::from(admission.budgets.max_wallclock_seconds) * 1000,
            |ticks| {
                uqm_rust::automation::native_timing::wall_budget(ticks)
                    .unwrap()
                    .as_millis()
            },
        );
        let expected = if wall_ms > 300_000 {
            (wall_ms as u64 + 95_000 + 5_000).max(900_000)
        } else {
            300_000
        };
        assert_eq!(
            admission.outer_child_timeout_ms, expected,
            "{}",
            admission.script.path
        );
    }
    for admission in admitted {
        let path = root.join(&admission.script.path);
        let bytes = std::fs::read(&path).unwrap();
        let script = validate_script(parse_script(&bytes, &path).unwrap(), &path).unwrap();
        assert_eq!(admission.budgets, script.budgets());
        assert_eq!(admission.action_count, script.steps().len());
    }
}

#[test]
fn preflight_reports_every_bad_script_and_never_accepts_an_empty_selection() {
    let repository = crate::cli::repository_root().unwrap();
    let root = repository.as_path();
    let scripts: Vec<Scenario> = (0..2)
        .map(|index| Scenario {
            path: format!("rust/scripts/missing-{index}.json"),
            expected_input_ticks: None,
            outer_child_timeout_ms: None,
            addons: Vec::new(),
        })
        .collect();
    let error = preflight(root, &scripts).unwrap_err();
    for script in scripts {
        assert!(error.contains(&script.path));
    }
    assert!(preflight(root, &[]).unwrap_err().contains("empty"));
}
