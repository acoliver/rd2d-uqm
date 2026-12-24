//! The fault and teardown matrix the acceptance contract names.
//!
//! A crash, a timeout, a signal, an output-limit kill and an escaped
//! descendant each have to leave diagnostics in the retained bundle and each
//! has to say what became of the process state. These tests drive the
//! controller-side receipt directly with synthetic supervision rows; they are
//! fixtures for the accounting, not evidence that a game ran.

use super::*;

fn pinned(name: &str) -> Scenario {
    Scenario {
        path: format!("rust/scripts/{name}.json"),
        expected_input_ticks: None,
        outer_child_timeout_ms: None,
        addons: Vec::new(),
    }
}

/// A supervision row whose process group was verified empty and whose
/// pipes drained, carrying the fault the caller names.
fn clean_teardown(class: FaultClass) -> ControllerSupervision {
    ControllerSupervision {
        class,
        detail: format!("{class:?} observed by the controller"),
        exit_code: match class {
            FaultClass::Exit => Some(9),
            FaultClass::Completed => Some(0),
            _ => None,
        },
        signal: (class == FaultClass::Signal).then_some(11),
        timed_out: class == FaultClass::Timeout,
        termination_reason: match class {
            FaultClass::Timeout => "timeout".into(),
            FaultClass::OutputLimit => "output-limit".into(),
            FaultClass::EscapedDescendants => "descendant-cleanup".into(),
            _ => "none".into(),
        },
        termination_signal: "none".into(),
        process_group_cleanup: "verified-empty".into(),
        pipe_cleanup: "complete".into(),
        descendant_survivors: (class == FaultClass::EscapedDescendants)
            .then(|| "pid 4242 uqm".to_string()),
        stdout_bytes_seen: 12,
        stderr_bytes_seen: 5,
        stdout_log: None,
        stderr_log: None,
    }
}

fn finalized_failure(
    root: &Path,
    selected: &[Scenario],
    supervision: ControllerSupervision,
    stdout: &[u8],
    stderr: &[u8],
) -> SuiteManifest {
    let mut suite = SuiteAccounting::create(root, selected).unwrap();
    suite.begin(0).unwrap();
    suite
        .record_supervision(0, supervision, stdout, stderr)
        .unwrap();
    suite
        .fail(
            SuitePhase::Execute,
            Some(0),
            "child did not complete".into(),
        )
        .unwrap();
    suite.finish().unwrap();
    validate_accounting(root, selected).unwrap()
}

fn published_teardown(root: &Path, manifest: &SuiteManifest) -> SuiteTeardown {
    read_teardown(root, manifest).unwrap()
}

#[test]
fn unknown_native_cleanup_preserves_failed_diagnostics_without_a_clear_claim() {
    for cleanup in ["unknown", "not-supported"] {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("suite");
        let selected = vec![pinned("a")];
        let mut supervision = clean_teardown(FaultClass::SupervisionFailed);
        supervision.process_group_cleanup = cleanup.into();
        let manifest = finalized_failure(&root, &selected, supervision, b"out", b"err");
        let teardown = published_teardown(&root, &manifest);
        assert!(!manifest.passed && !teardown.process_state_clear);
        assert_eq!(
            teardown.scenarios[0]
                .supervision
                .as_ref()
                .unwrap()
                .process_group_cleanup,
            cleanup
        );
    }
}

#[test]
fn every_child_fault_retains_diagnostics_and_states_its_process_state() {
    for class in [
        FaultClass::Exit,
        FaultClass::Signal,
        FaultClass::Timeout,
        FaultClass::OutputLimit,
        FaultClass::EscapedDescendants,
        FaultClass::LaunchFailed,
        FaultClass::SupervisionFailed,
    ] {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("suite");
        let selected = vec![pinned("a")];
        let manifest = finalized_failure(
            &root,
            &selected,
            clean_teardown(class),
            b"child stdout",
            b"boom!",
        );
        let teardown = published_teardown(&root, &manifest);
        let row = teardown.scenarios[0].supervision.clone().unwrap();

        assert_eq!(row.class, class, "the receipt must keep the observed fault");
        let stdout = row
            .stdout_log
            .as_ref()
            .expect("a faulted child retains its stdout");
        let stderr = row
            .stderr_log
            .as_ref()
            .expect("a faulted child retains its stderr");
        assert_eq!(
            std::fs::read(root.join(&stdout.relative_path)).unwrap(),
            b"child stdout"
        );
        assert_eq!(
            std::fs::read(root.join(&stderr.relative_path)).unwrap(),
            b"boom!"
        );
        assert!(
            !stdout.relative_path.starts_with("scenarios/"),
            "controller output must not join the child's own bundle inventory"
        );

        // An escaped descendant is the only one of these that leaves state
        // behind. A crash, a timeout, a signal or an output-limit kill is a
        // failed run on a clean host.
        let expected_clear = class != FaultClass::EscapedDescendants;
        assert_eq!(
            teardown.process_state_clear, expected_clear,
            "{class:?} reported the wrong process state"
        );
        assert_eq!(row.process_state_clear(), expected_clear);
    }
}

#[test]
fn a_bounded_fault_log_says_how_much_it_dropped() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let oversize = vec![b'x'; (FAULT_LOG_LIMIT as usize) + 4096];
    let mut supervision = clean_teardown(FaultClass::Exit);
    supervision.stdout_bytes_seen = oversize.len() as u64;
    let manifest = finalized_failure(&root, &selected, supervision, &oversize, b"");
    let row = published_teardown(&root, &manifest).scenarios[0]
        .supervision
        .clone()
        .unwrap();

    let stdout = row.stdout_log.unwrap();
    assert_eq!(stdout.byte_length, FAULT_LOG_LIMIT);
    assert_eq!(
        row.stdout_bytes_seen,
        oversize.len() as u64,
        "the receipt keeps the full observed length beside the retained one"
    );
    assert!(
        row.stderr_log.is_none(),
        "an empty stream is not retained as an empty file"
    );
}

#[test]
fn a_receipt_cannot_claim_a_process_state_its_rows_do_not_establish() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let manifest = finalized_failure(
        &root,
        &selected,
        clean_teardown(FaultClass::EscapedDescendants),
        b"out",
        b"err",
    );
    let mut teardown = published_teardown(&root, &manifest);
    assert!(!teardown.process_state_clear);

    teardown.process_state_clear = true;
    republish(&root, &teardown);

    let error = validate_accounting(&root, &selected).unwrap_err();
    assert!(
        error.contains("its own rows do not establish"),
        "a forged clean-teardown claim must be refused: {error}"
    );
}

#[test]
fn a_receipt_cannot_hide_the_descendant_that_made_it_dirty() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let manifest = finalized_failure(
        &root,
        &selected,
        clean_teardown(FaultClass::EscapedDescendants),
        b"out",
        b"err",
    );
    let mut teardown = published_teardown(&root, &manifest);
    teardown.scenarios[0]
        .supervision
        .as_mut()
        .unwrap()
        .descendant_survivors = None;
    republish(&root, &teardown);

    let error = validate_accounting(&root, &selected).unwrap_err();
    assert!(
        error.contains("contradicts the fault class"),
        "an escaped-descendant row without survivors is not that class: {error}"
    );
}

#[test]
fn an_altered_fault_log_is_refused_by_its_recorded_identity() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let manifest = finalized_failure(
        &root,
        &selected,
        clean_teardown(FaultClass::Timeout),
        b"original",
        b"err",
    );
    let teardown = published_teardown(&root, &manifest);
    let log = teardown.scenarios[0]
        .supervision
        .clone()
        .unwrap()
        .stdout_log
        .unwrap();

    std::fs::write(root.join(&log.relative_path), b"rewritten").unwrap();

    let error = validate_accounting(&root, &selected).unwrap_err();
    assert!(
        error.contains("complete inventory mismatch")
            || error.contains("differs from the retained bytes"),
        "{error}"
    );
}

#[test]
fn a_scenario_that_never_ran_cannot_claim_a_supervised_child() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a"), pinned("b")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    suite
        .record_supervision(0, clean_teardown(FaultClass::Exit), b"out", b"err")
        .unwrap();
    suite
        .fail(SuitePhase::Execute, Some(0), "child exited 9".into())
        .unwrap();
    suite.finish().unwrap();
    let manifest = validate_accounting(&root, &selected).unwrap();

    let mut teardown = published_teardown(&root, &manifest);
    assert_eq!(teardown.scenarios[1].supervision, None);
    teardown.scenarios[1].supervision = Some(clean_teardown(FaultClass::Completed));
    republish(&root, &teardown);

    let error = validate_accounting(&root, &selected).unwrap_err();
    assert!(
        error.contains("scenario that never ran"),
        "an unattempted row cannot acquire a child: {error}"
    );
}

#[test]
fn supervision_belongs_to_the_live_attempt_and_is_recorded_once() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a"), pinned("b")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();

    assert!(
        suite
            .record_supervision(0, clean_teardown(FaultClass::Exit), b"", b"")
            .is_err(),
        "a child cannot be recorded before its attempt begins"
    );
    suite.begin(0).unwrap();
    assert!(suite
        .record_supervision(1, clean_teardown(FaultClass::Exit), b"", b"")
        .is_err());
    suite
        .record_supervision(0, clean_teardown(FaultClass::Exit), b"", b"")
        .unwrap();
    assert!(
        suite
            .record_supervision(0, clean_teardown(FaultClass::Exit), b"", b"")
            .is_err(),
        "a second receipt for one attempt would overwrite the first"
    );
}

#[test]
fn an_internally_contradictory_receipt_is_refused_at_the_source() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    let mut supervision = clean_teardown(FaultClass::Timeout);
    supervision.timed_out = false;

    let error = suite
        .record_supervision(0, supervision, b"", b"")
        .unwrap_err();

    assert!(error.contains("contradicts the fault class"), "{error}");
}

#[test]
fn a_preflight_failure_leaves_a_clean_receipt_with_no_children() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite
        .fail(SuitePhase::Preflight, None, "bad pin".into())
        .unwrap();
    suite.finish().unwrap();
    let manifest = validate_accounting(&root, &selected).unwrap();

    let teardown = published_teardown(&root, &manifest);
    assert_eq!(teardown.scenarios[0].supervision, None);
    assert!(
        teardown.process_state_clear,
        "a run that launched nothing left nothing behind"
    );
}

#[test]
fn an_attempt_that_never_reached_a_child_says_so_rather_than_going_silent() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    suite
        .record_supervision(
            0,
            ControllerSupervision::not_launched("evidence capacity exhausted".into()),
            b"",
            b"",
        )
        .unwrap();
    suite
        .fail(
            SuitePhase::Execute,
            Some(0),
            "evidence capacity exhausted".into(),
        )
        .unwrap();
    suite.finish().unwrap();
    let manifest = validate_accounting(&root, &selected).unwrap();

    let teardown = published_teardown(&root, &manifest);
    let row = teardown.scenarios[0].supervision.clone().unwrap();
    assert_eq!(row.class, FaultClass::NotLaunched);
    assert!(
        teardown.process_state_clear,
        "no child existed, so no process state was created"
    );
}

/// Recovery finalizes a journal whose children were supervised by a
/// process that no longer exists. It must not sign for their teardown.
#[test]
fn recovery_never_claims_a_teardown_it_did_not_observe() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    {
        let mut interrupted = SuiteAccounting::create(&root, &selected).unwrap();
        interrupted.begin(0).unwrap();
    }
    let limits = crate::native_config::runtime_contract().inventory_limits;

    let recovered = recover_interrupted(&root, &selected, limits).unwrap();

    let teardown = published_teardown(&root, &recovered);
    assert_eq!(teardown.scenarios[0].supervision, None);
    assert!(
        !teardown.process_state_clear,
        "an interrupted attempt's process state was never observed and is not clear"
    );
    assert!(teardown.scope.contains("no longer exists"));
}

/// Storage runs out exactly when a run is going wrong, so the space to
/// say so is claimed before any scenario is allowed to spend the budget.
#[test]
fn an_exhausted_artifact_budget_still_publishes_its_teardown_receipt() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite.begin(0).unwrap();
    let budget = suite.shared_budget();
    let remaining = budget.remaining().unwrap();
    let mut bytes = remaining.aggregate_bytes;
    let mut claim = 0;
    while bytes > 0 {
        let length = bytes.min(remaining.member_bytes);
        budget.reserve(&format!("exhaust-{claim}"), length).unwrap();
        bytes -= length;
        claim += 1;
    }
    assert!(
        suite.scenario_allowance(0).is_err(),
        "the budget has to actually be exhausted for this to prove anything"
    );

    suite
        .record_supervision(
            0,
            ControllerSupervision::not_launched("evidence capacity exhausted".into()),
            b"",
            b"",
        )
        .unwrap();
    suite
        .fail(
            SuitePhase::Execute,
            Some(0),
            "evidence capacity exhausted".into(),
        )
        .unwrap();
    suite.finish().unwrap();

    let manifest = validate_accounting(&root, &selected).unwrap();
    let teardown = published_teardown(&root, &manifest);
    assert_eq!(
        teardown.scenarios[0].supervision.as_ref().unwrap().class,
        FaultClass::NotLaunched
    );
    assert!(teardown.process_state_clear);
}

#[test]
fn a_finalized_bundle_without_a_teardown_receipt_is_not_a_bundle() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("suite");
    let selected = vec![pinned("a")];
    let mut suite = SuiteAccounting::create(&root, &selected).unwrap();
    suite
        .fail(SuitePhase::Preflight, None, "bad pin".into())
        .unwrap();
    suite.finish().unwrap();
    validate_accounting(&root, &selected).unwrap();

    std::fs::remove_file(root.join(TEARDOWN_RELATIVE)).unwrap();

    assert!(
        validate_accounting(&root, &selected).is_err(),
        "a bundle that dropped its teardown receipt must not validate"
    );
}

/// Replace the published receipt and the index that covers it, so the
/// mutation is exercised against the teardown rules rather than being
/// rejected earlier as an inventory drift.
fn republish(root: &Path, teardown: &SuiteTeardown) {
    let publisher = crate::evidence::EvidencePublisher::open(root).unwrap();
    publisher
        .replace(
            TEARDOWN_RELATIVE,
            &serde_json::to_vec_pretty(teardown).unwrap(),
        )
        .unwrap();
    let manifest: SuiteManifest = serde_json::from_slice(
        &crate::evidence::read_regular_relative(root, "suite-manifest.json").unwrap(),
    )
    .unwrap();
    let index = SuiteIndex {
        schema: "uqm-native-suite-index-v1".into(),
        passed: manifest.passed,
        files: inventory(root).unwrap(),
    };
    publisher
        .replace(
            "suite-index.json",
            &serde_json::to_vec_pretty(&index).unwrap(),
        )
        .unwrap();
}
