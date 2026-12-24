use super::{
    advance_to_next, terminated, unchanged, valid_action_phase, ActionPhase, EffectPlan,
    SchedulerConfig, SchedulerState, SchedulerTransition, TerminalOutcome,
};
use crate::automation::script::Action;

pub(super) fn reduce_condition_reached(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> SchedulerTransition {
    if !valid_action_phase(action, ActionPhase::WaitingCondition { remaining: 0 }) {
        return unchanged(state);
    }
    match state.phase {
        ActionPhase::WaitingForInput | ActionPhase::WaitingCondition { remaining: 1.. } => {
            advance_to_next(state, config, sv, EffectPlan::none())
        }
        ActionPhase::WaitingCondition { remaining: 0 } => {
            terminated(state, sv, TerminalOutcome::SemanticMismatch)
        }
        _ => unchanged(state),
    }
}

fn condition_budget(action: &Action) -> Option<u64> {
    Some(match action {
        Action::SelectPlanetMenu(step) => step.max_ticks,
        Action::PickBattleShip(step) => step.max_ticks,
        Action::WaitForPlanetSideStart(step) => step.max_ticks,
        Action::WaitForPlanetSideEnd(step) => step.max_ticks,
        Action::WaitForDispatch(step) => step.max_ticks,
        Action::WaitForState(step) => step.max_ticks,
        Action::SelectCommunicationResponse(step) => step.max_ticks,
        Action::SelectResponse(step) => step.max_ticks,
        Action::WaitForCommunicationResponses(step) => step.max_ticks,
        Action::WaitForCommunicationEnd(step) => step.max_ticks,
        Action::WaitForCommunicationReplay(step) => step.max_ticks,
        _ => return None,
    })
}

/// Reduce a wait on an observed condition, or decline so the next family may answer.
pub(super) fn reduce_condition_wait(
    state: &SchedulerState,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    if let Some(transition) = super::battle_waits::reduce(action, state, sv) {
        return Some(transition);
    }
    let budget = condition_budget(action)?;
    let phase = match state.phase {
        ActionPhase::WaitingForInput => ActionPhase::WaitingCondition {
            remaining: budget.saturating_sub(1),
        },
        ActionPhase::WaitingCondition { remaining: 0 } => {
            return Some(SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: super::EffectPlan::none(),
            });
        }
        ActionPhase::WaitingCondition { remaining } => ActionPhase::WaitingCondition {
            remaining: remaining - 1,
        },
        _ => return None,
    };
    Some(SchedulerTransition {
        new_state: SchedulerState {
            phase,
            state_version: sv,
            ..*state
        },
        effects: super::EffectPlan::none(),
    })
}
