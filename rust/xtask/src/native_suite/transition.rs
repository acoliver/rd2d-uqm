use super::*;

pub(super) fn validate_transition(
    previous: &SuiteManifest,
    next: &SuiteManifest,
) -> Result<(), String> {
    if previous.finalized
        || next.sequence != previous.sequence + 1
        || next.elapsed_ms < previous.elapsed_ms
        || next.schema != previous.schema
        || next.request != previous.request
        || next.scenarios.len() != previous.scenarios.len()
        || previous
            .first_failure
            .as_ref()
            .is_some_and(|failure| next.first_failure.as_ref() != Some(failure))
    {
        return Err("native suite journal rewrites an established event".into());
    }
    let changed = changed_rows(previous, next)?;
    if next.finalized {
        if !changed.is_empty() || previous.first_failure != next.first_failure {
            return Err("native suite finalization cannot rewrite execution".into());
        }
        return validate_outcome(next);
    }
    if next.passed {
        return Err("unfinished native suite cannot pass".into());
    }
    let valid = match changed.as_slice() {
        [] => stopped_between_scenarios(previous, next),
        [index] if previous.first_failure.is_none() => valid_step(previous, next, *index),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("native suite journal contains an invalid execution transition".into())
    }
}

fn changed_rows(previous: &SuiteManifest, next: &SuiteManifest) -> Result<Vec<usize>, String> {
    let mut changed = Vec::new();
    for (index, (before, after)) in previous.scenarios.iter().zip(&next.scenarios).enumerate() {
        if before.script != after.script
            || before.directory != after.directory
            || after.elapsed_ms < before.elapsed_ms
        {
            return Err("native suite journal rewrites scenario identity or duration".into());
        }
        if before != after {
            changed.push(index);
        }
    }
    Ok(changed)
}

/// A failure outside any scenario, recorded while none is running.
fn stopped_between_scenarios(previous: &SuiteManifest, next: &SuiteManifest) -> bool {
    previous.first_failure.is_none()
        && next
            .first_failure
            .as_ref()
            .is_some_and(|failure| failure.scenario.is_none() && !failure.detail.is_empty())
        && next
            .scenarios
            .iter()
            .all(|row| !matches!(row.state, ScenarioState::Attempted))
}

fn valid_step(previous: &SuiteManifest, next: &SuiteManifest, index: usize) -> bool {
    let before = &previous.scenarios[index];
    let after = &next.scenarios[index];
    match (&before.state, &after.state) {
        (ScenarioState::NotRun, ScenarioState::Attempted) => {
            next.first_failure.is_none()
                && after.elapsed_ms == 0
                && previous.scenarios[..index]
                    .iter()
                    .all(|row| matches!(row.state, ScenarioState::Completed { .. }))
                && previous.scenarios[index..]
                    .iter()
                    .all(|row| row.state == ScenarioState::NotRun)
        }
        (ScenarioState::Attempted, ScenarioState::Completed { .. }) => next.first_failure.is_none(),
        (ScenarioState::Attempted, ScenarioState::Failed { detail }) => {
            next.first_failure.as_ref().is_some_and(|failure| {
                failure.scenario == Some(index) && failure.detail == *detail && !detail.is_empty()
            })
        }
        _ => false,
    }
}
