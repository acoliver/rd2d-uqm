use super::{
    advance_to_next, ActionPhase, EffectPlan, SchedulerConfig, SchedulerState, SchedulerTransition,
};
use crate::automation::script::{Action, TapMenuKeyStep, TapPlayerKeyStep};

/// Reduce a timing wait, or decline so the next family may answer.
pub(super) fn reduce_input_timing(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    Some(match (action, state.phase) {
        // ExpectQuit holds like a readiness wait: the quit the game reports at
        // finalization ends the run, and a game that never quits times out.
        (Action::WaitForMainMenuReady(_) | Action::ExpectQuit(_), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitInputTicks(w), ActionPhase::WaitingForInput) if w.count == 0 => {
            advance_to_next(state, config, sv, EffectPlan::none())
        }

        // Ready wait_input_ticks(n>0): enter WaitCounting(n-1), consuming this callback.
        (Action::WaitInputTicks(w), ActionPhase::WaitingForInput) => {
            if w.count <= 1 {
                advance_to_next(state, config, sv, EffectPlan::none())
            } else {
                SchedulerTransition {
                    new_state: SchedulerState {
                        phase: ActionPhase::WaitCounting {
                            remaining: w.count - 1,
                        },
                        state_version: sv,
                        ..*state
                    },
                    effects: EffectPlan::none(),
                }
            }
        }

        // WaitCounting(n>1): consume one, decrement.
        (Action::WaitInputTicks(_w), ActionPhase::WaitCounting { remaining: r }) if r > 1 => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitCounting { remaining: r - 1 },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }

        // WaitCounting(1): consume last, advance.
        (Action::WaitInputTicks(_w), ActionPhase::WaitCounting { remaining: 1 }) => {
            advance_to_next(state, config, sv, EffectPlan::none())
        }

        // A presentation wait is armed by one input callback and advances only
        // on committed presentations.
        (Action::WaitPresentations(wait), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingPresentations {
                    remaining: wait.count,
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::WaitPresentations(_), ActionPhase::WaitingPresentations { .. }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }

        // set_menu_key: plan one owned-key write, advance on commit.
        _ => return None,
    })
}

/// Reduce a menu key, or decline so the next family may answer.
pub(super) fn reduce_menu_key(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    match (action, state.phase) {
        (Action::SetMenuKey(step), ActionPhase::WaitingForInput) => Some(advance_to_next(
            state,
            config,
            sv,
            EffectPlan {
                write_key: Some((step.key, u8::from(step.value != 0))),
                ..EffectPlan::none()
            },
        )),
        (Action::TapMenuKey(step), ActionPhase::TapHolding { remaining: 1.. }) => {
            Some(reduce_menu_tap(state, config, step, state.phase, sv))
        }
        (
            Action::TapMenuKey(step),
            phase @ (ActionPhase::WaitingForInput
            | ActionPhase::TapReleasePending
            | ActionPhase::TapSettling { .. }),
        ) => Some(reduce_menu_tap(state, config, step, phase, sv)),
        _ => None,
    }
}

fn reduce_menu_tap(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    step: &TapMenuKeyStep,
    phase: ActionPhase,
    sv: u64,
) -> SchedulerTransition {
    let (next_phase, effects, advance) = match phase {
        ActionPhase::TapHolding { remaining } => (
            if remaining == 1 {
                ActionPhase::TapReleasePending
            } else {
                ActionPhase::TapHolding {
                    remaining: remaining.saturating_sub(1),
                }
            },
            EffectPlan {
                write_key: Some((step.key, u8::from(step.value != 0))),
                held_repeat_key: Some(step.key),
                ..EffectPlan::none()
            },
            false,
        ),
        ActionPhase::WaitingForInput => (
            if step.hold == 1 {
                ActionPhase::TapReleasePending
            } else {
                ActionPhase::TapHolding {
                    remaining: step.hold.saturating_sub(1),
                }
            },
            EffectPlan {
                write_key: Some((step.key, u8::from(step.value != 0))),
                ..EffectPlan::none()
            },
            false,
        ),
        ActionPhase::TapReleasePending => {
            let effects = EffectPlan {
                release_key: Some(step.key),
                ..EffectPlan::none()
            };
            if step.settle == 0 {
                return advance_to_next(state, config, sv, effects);
            }
            (
                ActionPhase::TapSettling {
                    remaining: step.settle,
                },
                effects,
                false,
            )
        }
        ActionPhase::TapSettling { remaining: 1 } => (
            ActionPhase::TapSettling { remaining: 0 },
            EffectPlan::none(),
            true,
        ),
        ActionPhase::TapSettling { remaining } => (
            ActionPhase::TapSettling {
                remaining: remaining.saturating_sub(1),
            },
            EffectPlan::none(),
            false,
        ),
        _ => unreachable!(),
    };
    if advance {
        advance_to_next(state, config, sv, effects)
    } else {
        SchedulerTransition {
            new_state: SchedulerState {
                phase: next_phase,
                state_version: sv,
                ..*state
            },
            effects,
        }
    }
}

/// Reduce a player key, or decline so the next family may answer.
pub(super) fn reduce_player_key(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    match (action, state.phase) {
        (Action::SetPlayerKey(step), ActionPhase::WaitingForInput) => Some(advance_to_next(
            state,
            config,
            sv,
            EffectPlan {
                write_player_key: Some((step.key, step.player, u8::from(step.value != 0))),
                ..EffectPlan::none()
            },
        )),
        (
            Action::TapPlayerKey(step),
            phase @ (ActionPhase::WaitingForInput
            | ActionPhase::TapHolding { .. }
            | ActionPhase::TapReleasePending
            | ActionPhase::TapSettling { .. }),
        ) => Some(reduce_player_tap(state, config, step, phase, sv)),
        _ => None,
    }
}

fn reduce_player_tap(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    step: &TapPlayerKeyStep,
    phase: ActionPhase,
    sv: u64,
) -> SchedulerTransition {
    let effects = match phase {
        ActionPhase::WaitingForInput => EffectPlan {
            write_player_key: Some((step.key, step.player, u8::from(step.value != 0))),
            ..EffectPlan::none()
        },
        ActionPhase::TapHolding { .. } => EffectPlan {
            write_player_key: Some((step.key, step.player, u8::from(step.value != 0))),
            ..EffectPlan::none()
        },
        ActionPhase::TapReleasePending => {
            let effects = EffectPlan {
                release_player_key: Some((step.key, step.player)),
                ..EffectPlan::none()
            };
            if step.settle == 0 {
                return advance_to_next(state, config, sv, effects);
            }
            return SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::TapSettling {
                        remaining: step.settle,
                    },
                    state_version: sv,
                    ..*state
                },
                effects,
            };
        }
        ActionPhase::TapSettling { remaining: 1 } => {
            return advance_to_next(state, config, sv, EffectPlan::none())
        }
        ActionPhase::TapSettling { remaining } => {
            return SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::TapSettling {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        _ => unreachable!(),
    };
    let phase = match phase {
        ActionPhase::WaitingForInput if step.hold == 1 => ActionPhase::TapReleasePending,
        ActionPhase::WaitingForInput => ActionPhase::TapHolding {
            remaining: step.hold.saturating_sub(1),
        },
        ActionPhase::TapHolding { remaining: 1 } => ActionPhase::TapReleasePending,
        ActionPhase::TapHolding { remaining } => ActionPhase::TapHolding {
            remaining: remaining.saturating_sub(1),
        },
        _ => unreachable!(),
    };
    SchedulerTransition {
        new_state: SchedulerState {
            phase,
            state_version: sv,
            ..*state
        },
        effects,
    }
}
