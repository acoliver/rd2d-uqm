use super::*;

fn validate_initial_event(first: &SuiteManifest) -> Result<(), String> {
    if first.sequence != 0
        || first.finalized
        || first.passed
        || first.first_failure.is_some()
        || first
            .scenarios
            .iter()
            .any(|row| row.state != ScenarioState::NotRun || row.elapsed_ms != 0)
    {
        return Err("native suite journal must begin with the whole unattempted selection".into());
    }
    Ok(())
}

pub(super) fn validate_retained_journal(
    snapshot: &crate::evidence::EvidenceReader,
    manifest: &SuiteManifest,
    index: &SuiteIndex,
) -> Result<(), String> {
    let read = |path: &str| snapshot.read(path).map_err(|error| error.to_string());
    let final_bytes = read("suite-manifest.json")?;
    if read("suite-status.json")? != final_bytes
        || read(&format!("suite-events/{:06}.json", manifest.sequence))? != final_bytes
    {
        return Err("native suite final event/status disagrees with manifest".into());
    }
    let event_paths = index
        .files
        .iter()
        .filter(|file| file.relative_path.starts_with("suite-events/"))
        .map(|file| file.relative_path.clone())
        .collect::<Vec<_>>();
    if manifest.sequence >= index.files.len() as u64
        || event_paths
            != (0..=manifest.sequence)
                .map(|sequence| format!("suite-events/{sequence:06}.json"))
                .collect::<Vec<_>>()
    {
        return Err("native suite journal member set differs from its sequence".into());
    }
    let mut previous = None;
    for sequence in 0..=manifest.sequence {
        let event: SuiteManifest =
            serde_json::from_slice(&read(&format!("suite-events/{sequence:06}.json"))?)
                .map_err(|error| error.to_string())?;
        if event.sequence != sequence
            || event.request != manifest.request
            || event
                .scenarios
                .iter()
                .map(|row| &row.script)
                .ne(manifest.scenarios.iter().map(|row| &row.script))
        {
            return Err("native suite journal selection or sequence drift".into());
        }
        match &previous {
            Some(prior) => validate_transition(prior, &event)?,
            None => validate_initial_event(&event)?,
        }
        previous = Some(event);
    }
    Ok(())
}

pub(super) fn validate_retained_scenarios(
    root: &Path,
    snapshot: &crate::evidence::EvidenceReader,
    manifest: &SuiteManifest,
) -> Result<(), String> {
    for file in snapshot
        .files()
        .iter()
        .filter(|file| file.relative_path.starts_with("scenarios/"))
    {
        let row = manifest
            .scenarios
            .iter()
            .find(|row| {
                file.relative_path
                    .starts_with(&format!("{}/", row.directory))
            })
            .ok_or("native suite retains output for an unselected scenario")?;
        if matches!(row.state, ScenarioState::NotRun) {
            return Err("native suite not-run scenario has retained output".into());
        }
    }
    for (number, row) in manifest.scenarios.iter().enumerate() {
        if row.directory != format!("scenarios/{number:04}") {
            return Err("native suite scenario directory does not match selection".into());
        }
        if let ScenarioState::Completed { manifest: proof } = &row.state {
            let relative = format!("{}/native-acceptance.json", row.directory);
            let bytes = snapshot
                .read(&relative)
                .map_err(|error| error.to_string())?;
            if *proof != crate::retained_identity(&relative, &bytes) {
                return Err("completed native scenario manifest identity mismatch".into());
            }
            let native: uqm_rust::automation::NativeAcceptanceManifest =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            row.script.validate_proof(&native.script, &native.command)?;
            let scenario = root.join(&row.directory);
            uqm_rust::automation::validate_native_acceptance_bundle(&scenario, &native)
                .map_err(|error| format!("offline native scenario proof: {error:?}"))?;
            crate::native_frames::validate_retained_scenario(
                snapshot,
                &format!("{}/", row.directory),
                &native,
            )
            .map_err(|error| {
                format!("native scenario screen check ({}): {error}", row.directory)
            })?;
        }
    }
    Ok(())
}

pub(super) fn validate_outcome(manifest: &SuiteManifest) -> Result<(), String> {
    let mut incomplete = false;
    for (number, row) in manifest.scenarios.iter().enumerate() {
        match &row.state {
            ScenarioState::Completed { .. } if !incomplete => {}
            ScenarioState::NotRun => incomplete = true,
            ScenarioState::Failed { detail }
                if !incomplete
                    && manifest.first_failure.as_ref().is_some_and(|failure| {
                        failure.scenario == Some(number) && failure.detail == *detail
                    }) =>
            {
                incomplete = true
            }
            _ => return Err("native suite has an invalid terminal selection order".into()),
        }
    }
    if manifest.passed != (!incomplete && manifest.first_failure.is_none())
        || (!manifest.passed && manifest.first_failure.is_none())
    {
        return Err("native suite outcome contradicts selection accounting".into());
    }
    if let Some(failure) = &manifest.first_failure {
        if failure.detail.is_empty()
            || failure.scenario.is_some_and(|index| {
                !manifest
                    .scenarios
                    .get(index)
                    .is_some_and(|row| matches!(row.state, ScenarioState::Failed { .. }))
            })
        {
            return Err("native suite first failure contradicts failed row".into());
        }
    }
    Ok(())
}
