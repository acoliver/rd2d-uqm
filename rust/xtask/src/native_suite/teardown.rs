use super::*;

impl ControllerSupervision {
    /// Refuse a row whose fields contradict the class it declares.
    pub(super) fn self_consistent(&self) -> bool {
        let neutral = self.never_launched();
        if self.detail.is_empty() {
            return false;
        }
        match self.class {
            FaultClass::NotLaunched => neutral,
            FaultClass::Completed => !neutral && self.finished_cleanly(),
            FaultClass::Timeout => !neutral && self.timed_out,
            FaultClass::Signal => !neutral && self.signal.is_some(),
            FaultClass::Exit => {
                !neutral && self.signal.is_none() && self.exit_code.is_some_and(|code| code != 0)
            }
            FaultClass::OutputLimit => !neutral && self.termination_reason == "output-limit",
            FaultClass::EscapedDescendants => !neutral && self.descendant_survivors.is_some(),
            FaultClass::LaunchFailed | FaultClass::SupervisionFailed => !neutral,
        }
    }

    fn never_launched(&self) -> bool {
        self.termination_reason == NOT_LAUNCHED
            && self.termination_signal == NOT_LAUNCHED
            && self.process_group_cleanup == NOT_LAUNCHED
            && self.pipe_cleanup == NOT_LAUNCHED
            && self.exit_code.is_none()
            && self.signal.is_none()
            && !self.timed_out
            && self.descendant_survivors.is_none()
            && self.stdout_log.is_none()
            && self.stderr_log.is_none()
    }

    fn finished_cleanly(&self) -> bool {
        self.exit_code == Some(0)
            && self.signal.is_none()
            && !self.timed_out
            && self.termination_reason == "none"
            && self.termination_signal == "none"
            && self.process_state_clear()
            && self.stdout_log.is_none()
            && self.stderr_log.is_none()
    }
}

/// Read and check a finalized bundle's teardown receipt.
///
/// A receipt is refused when it covers a different selection, when a row
/// contradicts the class it declares, when a scenario the suite recorded as
/// completed carries a faulted child, when a row that was never attempted
/// claims a supervised child, when a retained log is absent or altered, or
/// when the clean-teardown claim is not the one the rows actually derive.
pub(super) fn validate_teardown(
    snapshot: &crate::evidence::EvidenceReader,
    manifest: &SuiteManifest,
) -> Result<SuiteTeardown, String> {
    let bytes = snapshot
        .read(TEARDOWN_RELATIVE)
        .map_err(|error| format!("read {TEARDOWN_RELATIVE}: {error}"))?;
    let teardown: SuiteTeardown = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse {TEARDOWN_RELATIVE}: {error}"))?;
    if teardown.schema != TEARDOWN_SCHEMA
        || teardown.scope != SuiteTeardown::SCOPE
        || teardown.scenarios.len() != manifest.scenarios.len()
    {
        return Err(
            "native suite teardown receipt does not describe this suite's selection".into(),
        );
    }
    for (index, (row, accounting)) in teardown
        .scenarios
        .iter()
        .zip(&manifest.scenarios)
        .enumerate()
    {
        check_row(snapshot, manifest.passed, index, row, accounting)?;
    }
    if teardown.process_state_clear != derive_process_state_clear(manifest, &teardown.scenarios) {
        return Err(
            "native suite teardown claims a process state its own rows do not establish".into(),
        );
    }
    if manifest.passed && !teardown.process_state_clear {
        return Err("passed native suite did not establish clean process state".into());
    }
    Ok(teardown)
}

fn check_row(
    snapshot: &crate::evidence::EvidenceReader,
    passed: bool,
    index: usize,
    row: &TeardownRow,
    accounting: &ScenarioAccounting,
) -> Result<(), String> {
    if row.scenario != index
        || row.directory != accounting.directory
        || row.script != accounting.script
    {
        return Err("native suite teardown row does not match its scenario".into());
    }
    if passed
        && (!matches!(accounting.state, ScenarioState::Completed { .. })
            || !matches!(
                row.supervision
                    .as_ref()
                    .map(|supervision| supervision.class),
                Some(FaultClass::Completed)
            ))
    {
        return Err(format!(
            "passed native suite scenario {index} lacks completed controller supervision"
        ));
    }
    let Some(supervision) = &row.supervision else {
        return Ok(());
    };
    if accounting.state == ScenarioState::NotRun {
        return Err(
            "native suite teardown claims a supervised child for a scenario that never ran".into(),
        );
    }
    if !supervision.self_consistent() {
        return Err(format!(
            "native suite teardown row {index} contradicts the fault class it declares"
        ));
    }
    if matches!(accounting.state, ScenarioState::Completed { .. })
        && !matches!(
            supervision.class,
            FaultClass::Completed | FaultClass::NotLaunched
        )
    {
        return Err(
            "native suite recorded a completed scenario whose child did not complete".into(),
        );
    }
    check_logs(snapshot, supervision)
}

fn check_logs(
    snapshot: &crate::evidence::EvidenceReader,
    supervision: &ControllerSupervision,
) -> Result<(), String> {
    for log in [&supervision.stdout_log, &supervision.stderr_log]
        .into_iter()
        .flatten()
    {
        let retained = snapshot
            .identity(&log.relative_path)
            .map_err(|error| format!("read {}: {error}", log.relative_path))?;
        if retained != log {
            return Err(format!(
                "native suite teardown log {} differs from the retained bytes",
                log.relative_path
            ));
        }
    }
    Ok(())
}
