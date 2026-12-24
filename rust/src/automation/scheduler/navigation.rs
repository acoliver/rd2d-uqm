use super::{
    advance_to_next, terminated, unchanged, ActionPhase, EffectPlan, SchedulerConfig,
    SchedulerState, SchedulerTransition, TerminalOutcome,
};
use crate::automation::script::Action;

pub(super) fn reduce_navigation_reached(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> SchedulerTransition {
    if !matches!(
        action,
        Action::NavigateToPlanet(_)
            | Action::NavigateToContact(_)
            | Action::NavigateToMoon(_)
            | Action::NavigateToOrbit(_)
            | Action::UseDevice(_)
            | Action::CollectEnergyNode(_)
            | Action::FlyToStar(_)
            | Action::NavigateToHyperspace(_)
            | Action::TurnFlagship(_)
            | Action::CollectPlanetMinerals(_)
            | Action::FightBattle(_)
            | Action::FightSamatra(_)
            | Action::FightEncounter(_)
            | Action::RetreatEncounter(_)
    ) {
        return unchanged(state);
    }
    match state.phase {
        ActionPhase::WaitingForInput | ActionPhase::Navigating { remaining: 1.. } => {
            advance_to_next(state, config, sv, EffectPlan::none())
        }
        ActionPhase::Navigating { remaining: 0 } => {
            terminated(state, sv, TerminalOutcome::SemanticMismatch)
        }
        _ => unchanged(state),
    }
}

fn navigation_budget(action: &Action) -> Option<u64> {
    Some(match action {
        Action::NavigateToContact(step) => step.max_ticks,
        Action::NavigateToPlanet(step) => step.max_ticks,
        Action::NavigateToOrbit(step) => step.max_ticks,
        Action::TurnFlagship(step) => step.max_ticks,
        Action::CollectPlanetMinerals(step) => step.max_ticks,
        Action::FightSamatra(step) => step.max_ticks,
        Action::FightBattle(step)
        | Action::FightEncounter(step)
        | Action::RetreatEncounter(step) => step.max_ticks,
        Action::UseDevice(step) => step.max_ticks,
        Action::CollectEnergyNode(step) => step.max_ticks,
        Action::FlyToStar(step) => step.max_ticks,
        Action::NavigateToHyperspace(step) => step.max_ticks,
        Action::NavigateToMoon(step) => step.max_ticks,
        _ => return None,
    })
}

/// Reduce a navigation request, or decline so the next family may answer.
pub(super) fn reduce_navigation(
    state: &SchedulerState,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    let budget = navigation_budget(action)?;
    let phase = match state.phase {
        ActionPhase::WaitingForInput => ActionPhase::Navigating {
            remaining: budget.saturating_sub(1),
        },
        ActionPhase::Navigating { remaining: 0 } => {
            return Some(terminated(state, sv, TerminalOutcome::SemanticMismatch));
        }
        ActionPhase::Navigating { remaining } => ActionPhase::Navigating {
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
        effects: EffectPlan::none(),
    })
}
