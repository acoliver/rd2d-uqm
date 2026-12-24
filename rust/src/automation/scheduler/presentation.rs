use super::{
    advance_to_next, validate_capture_completion, ActionPhase, CaptureGeneration,
    CaptureValidation, EffectPlan, SchedulerConfig, SchedulerState, SchedulerTransition,
    TerminalOutcome,
};
use crate::automation::script::Action;

/// Process a committed-present callback.
pub(super) fn reduce_committed_present(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    generation: CaptureGeneration,
    action: &Action,
    sv: u64,
) -> SchedulerTransition {
    if let (Action::WaitPresentations(wait), ActionPhase::WaitingPresentations { remaining }) =
        (action, state.phase)
    {
        return reduce_presentation_wait(state, config, wait.count, remaining, sv);
    }
    reduce_capture_present(state, config, generation, action, sv)
}

fn reduce_presentation_wait(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    count: u64,
    remaining: u64,
    sv: u64,
) -> SchedulerTransition {
    match remaining {
        1 => advance_to_next(
            state,
            config,
            sv,
            EffectPlan {
                complete_presentation_wait: Some(count),
                ..EffectPlan::none()
            },
        ),
        2.. => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingPresentations {
                    remaining: remaining - 1,
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        0 => SchedulerTransition {
            new_state: SchedulerState {
                terminal: Some(TerminalOutcome::SemanticMismatch),
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
    }
}

fn reduce_capture_present(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    generation: CaptureGeneration,
    action: &Action,
    sv: u64,
) -> SchedulerTransition {
    let ActionPhase::WaitingCapture {
        generation: pending,
    } = state.phase
    else {
        return unchanged_version(state, sv);
    };
    if !matches!(action, Action::Capture(_)) {
        return unchanged_version(state, sv);
    }
    match validate_capture_completion(pending, generation, false) {
        CaptureValidation::Match => advance_to_next(
            state,
            config,
            sv,
            EffectPlan {
                complete_capture: Some(generation),
                ..EffectPlan::none()
            },
        ),
        CaptureValidation::Zero
        | CaptureValidation::Stale
        | CaptureValidation::Duplicate
        | CaptureValidation::Future => SchedulerTransition {
            new_state: SchedulerState {
                terminal: Some(TerminalOutcome::CaptureMismatch),
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
    }
}

fn unchanged_version(state: &SchedulerState, sv: u64) -> SchedulerTransition {
    SchedulerTransition {
        new_state: SchedulerState {
            state_version: sv,
            ..*state
        },
        effects: EffectPlan::none(),
    }
}

/// Process a typed menu-transition event.
pub(super) fn reduce_menu_transition(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    from: u8,
    to: u8,
    sv: u64,
) -> SchedulerTransition {
    if state.phase != ActionPhase::WaitingSemantic {
        return SchedulerTransition {
            new_state: SchedulerState {
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        };
    }

    // Look up the expected transition for this step.
    // Transitions are indexed by their position in the script, not by step_index.
    // We need to find the transition that corresponds to the current action.
    // Since AssertMainMenuTransition actions map to transitions in order,
    // we count how many transitions precede this step.
    let mut transition_idx = 0;
    for (i, action) in config.actions.iter().enumerate() {
        if i >= state.step_index {
            break;
        }
        if matches!(action, Action::AssertMainMenuTransition(_)) {
            transition_idx += 1;
        }
    }

    if let Some(expected) = config.transitions.get(transition_idx) {
        if expected.from.as_u8() == from && expected.to.as_u8() == to {
            advance_to_next(state, config, sv, EffectPlan::none())
        } else {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
    } else {
        SchedulerTransition {
            new_state: SchedulerState {
                terminal: Some(TerminalOutcome::SemanticMismatch),
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        }
    }
}
