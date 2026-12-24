use super::*;

pub(super) fn recover_interrupted_with(
    root: &Path,
    selected: &[Scenario],
    limits: uqm_rust::automation::native_window::NativeInventoryLimits,
    mut boundary: impl FnMut(&str) -> Result<(), String>,
) -> Result<SuiteManifest, String> {
    let (status, request) = unfinished_journal(root, selected)?;
    undo_finalization(root, &status, &mut boundary)?;
    let active = status
        .scenarios
        .iter()
        .position(|row| matches!(row.state, ScenarioState::Attempted));
    let mut suite = resume(root, status, request.len(), limits)?;
    // Whatever the interrupted run retained is charged before anything else is
    // published, so recovery cannot exceed the budget that run was held to.
    for index in 0..suite.manifest.scenarios.len() {
        suite.account_scenario(index)?;
    }
    let (phase, detail) = interruption(active);
    let retained_elapsed = active.map(|index| suite.manifest.scenarios[index].elapsed_ms);
    if suite.manifest.first_failure.is_none() {
        suite.record_failure(phase, active, detail, retained_elapsed)?;
    }
    boundary("recovery-failure")?;
    suite.finish_with(&mut boundary)?;
    validate_accounting(root, selected)
}

/// The unfinished journal in `root` and its request, which must be for `selected`.
fn unfinished_journal(
    root: &Path,
    selected: &[Scenario],
) -> Result<(SuiteManifest, Vec<u8>), String> {
    let status = retained_status(root)?
        .ok_or_else(|| format!("native suite root {} holds no journal", root.display()))?;
    if status.finalized {
        return Err(format!(
            "native suite journal in {} is already final",
            root.display()
        ));
    }
    if status.schema != "uqm-native-suite-v1" {
        return Err(format!(
            "retained suite journal schema {:?} is not uqm-native-suite-v1",
            status.schema
        ));
    }
    let request = crate::evidence::read_regular_relative(root, "suite-request.json")
        .map_err(|error| format!("read retained suite request: {error}"))?;
    let expected = serde_json::to_vec_pretty(selected).map_err(|error| error.to_string())?;
    if request != expected
        || status.request != crate::retained_identity("suite-request.json", &request)
        || status
            .scenarios
            .iter()
            .map(|row| row.script.clone())
            .collect::<Vec<_>>()
            != selected
    {
        return Err(format!(
            "native suite journal in {} was requested for a different selection",
            root.display()
        ));
    }
    Ok((status, request))
}

/// Remove what a half-finished finalization published.
fn undo_finalization(
    root: &Path,
    status: &SuiteManifest,
    boundary: &mut impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let publisher =
        crate::evidence::EvidencePublisher::open(root).map_err(|error| error.to_string())?;
    let has_intent =
        match crate::evidence::read_regular_relative(root, "suite-finalization-intent.json") {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.to_string()),
        };
    if !has_intent {
        return Ok(());
    }
    for name in [
        "suite-manifest.json",
        TEARDOWN_RELATIVE,
        "suite-gallery.json",
        "suite-gallery.html",
        "suite-index.json",
    ] {
        match publisher.remove(name) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        boundary(&format!("remove:{name}"))?;
    }
    match publisher.remove(&format!(
        "suite-events/{:06}.json",
        status
            .sequence
            .checked_add(1)
            .ok_or("retained suite sequence overflow")?
    )) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    boundary("remove:final-event")?;
    // The intent remains the recovery authority until the prior status is
    // durably restored. Removal and replacement can each be interrupted.
    publisher
        .replace(
            "suite-status.json",
            &serde_json::to_vec_pretty(status).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
    boundary("replace:suite-status.json")?;
    publisher
        .remove("suite-finalization-intent.json")
        .map_err(|error| error.to_string())?;
    boundary("remove:suite-finalization-intent.json")?;
    Ok(())
}

fn resume(
    root: &Path,
    status: SuiteManifest,
    request_bytes: usize,
    limits: uqm_rust::automation::native_window::NativeInventoryLimits,
) -> Result<SuiteAccounting, String> {
    let budget = uqm_rust::automation::native_artifacts::ArtifactBudget::new(limits);
    budget.reserve("suite-request.json", request_bytes as u64)?;
    budget.reserve_directory("scenarios")?;
    let diagnostics =
        reserve_suite_diagnostics(&budget, limits, status.scenarios.len(), request_bytes)?;
    let carried_ms = status.elapsed_ms;
    let sequence = status
        .sequence
        .checked_add(1)
        .ok_or("retained suite sequence overflow")?;
    // Recovery supervised none of these children. Every slot stays empty, so
    // the published receipt cannot claim a teardown this process never saw.
    let teardown = vec![None; status.scenarios.len()];
    Ok(SuiteAccounting {
        root: root.to_path_buf(),
        publisher: crate::evidence::EvidencePublisher::open(root)
            .map_err(|error| error.to_string())?,
        manifest: SuiteManifest { sequence, ..status },
        started: std::time::Instant::now(),
        carried_ms,
        member_started: None,
        budget,
        diagnostics,
        teardown,
    })
}

fn interruption(active: Option<usize>) -> (SuitePhase, String) {
    match active {
        Some(index) => (
            SuitePhase::Execute,
            format!(
                "native suite run was interrupted while scenario {index} was attempted; the attempt's duration was never measured"
            ),
        ),
        None => (
            SuitePhase::Preflight,
            "native suite run was interrupted before any scenario was attempted".to_string(),
        ),
    }
}
