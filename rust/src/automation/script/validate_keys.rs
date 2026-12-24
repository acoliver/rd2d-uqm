//! Validation of tick, presentation and key steps.

use super::validate::StepRequirements;
use super::Action;
use crate::automation::error::AutomationError;

/// Validate tick, presentation, and key actions. Returns `None` for other steps.
pub(super) fn validate_key_step(
    step: &Action,
    index: usize,
    path: &str,
    requirements: &mut StepRequirements,
) -> Option<Result<(), AutomationError>> {
    if let Err(reason) = check_values(step) {
        return Some(Err(AutomationError::step(path, index, reason)));
    }
    let outcome = match step {
        // The base callback already accounts for the first wait callback.
        Action::WaitInputTicks(wait) => requirements.add_input_callbacks(
            wait.count.saturating_sub(1),
            index,
            path,
            &format!(": count={}", wait.count),
        ),
        Action::WaitPresentations(wait) => requirements.add_presentations(
            wait.count,
            index,
            path,
            &format!(": count={}", wait.count),
        ),
        Action::SetMenuKey(_) | Action::SetPlayerKey(_) => Ok(()),
        // A tap consumes `hold` admitted input callbacks while held
        // and `settle` admitted input callbacks while settling.
        Action::TapMenuKey(tap) => requirements
            .add_input_callbacks(tap.hold, index, path, &format!(": hold={}", tap.hold))
            .and_then(|()| {
                requirements.add_input_callbacks(
                    tap.settle,
                    index,
                    path,
                    &format!(": settle={}", tap.settle),
                )
            }),
        Action::TapPlayerKey(tap) => requirements.add_input_callbacks(
            tap.hold.saturating_add(tap.settle),
            index,
            path,
            &format!(": hold={}, settle={}", tap.hold, tap.settle),
        ),
        _ => return None,
    };
    Some(outcome)
}

fn check_values(step: &Action) -> Result<(), String> {
    match step {
        Action::WaitPresentations(wait) if wait.count == 0 => {
            Err("wait_presentations count must be positive".to_string())
        }
        Action::SetMenuKey(set) => check_key_value("set_menu_key", set.value.into()),
        Action::SetPlayerKey(set) => check_key_value("set_player_key", set.value.into()),
        Action::TapMenuKey(tap) => {
            check_hold("tap_menu_key", tap.hold)?;
            check_key_value("tap_menu_key", tap.value.into())
        }
        Action::TapPlayerKey(tap) => {
            check_hold("tap_player_key", tap.hold)?;
            check_key_value("tap_player_key", tap.value.into())
        }
        _ => Ok(()),
    }
}

fn check_hold(action: &str, hold: u64) -> Result<(), String> {
    if hold == 0 {
        return Err(format!("{action} hold must be positive"));
    }
    Ok(())
}

fn check_key_value(action: &str, value: u64) -> Result<(), String> {
    if value > 1 {
        return Err(format!("{action} value must be 0 or 1, got {value}"));
    }
    Ok(())
}
