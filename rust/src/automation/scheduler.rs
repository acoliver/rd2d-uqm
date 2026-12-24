//! Pure scheduler reducer and capture-generation model.
//!
//! Implements execution-contract §2.3 (scheduler reducer table) and §2.4
//! (capture generation) exactly, as pure typed types with no side effects.
//!
//! @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
//! @requirement REQ-SCHED-001..003, REQ-DET-001

mod assertions;
mod battle_waits;
mod capture_validation;
mod condition_wait;
mod input_keys;
mod navigation;
mod presentation;
#[cfg(test)]
mod script_run_tests;
mod state;

use assertions::reduce_capture_and_assertion;
pub use capture_validation::{validate_capture_completion, CaptureGeneration, CaptureValidation};
use condition_wait::{reduce_condition_reached, reduce_condition_wait};
use input_keys::{reduce_input_timing, reduce_menu_key, reduce_player_key};
use navigation::{reduce_navigation, reduce_navigation_reached};
use presentation::{reduce_committed_present, reduce_menu_transition};

use crate::automation::script::{Action, MainMenuTransition, MenuKey, PlayerKey, PlayerSlot};

// ===========================================================================
//  Scheduler state
// ===========================================================================

/// Within-action processing phase.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-002
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionPhase {
    /// Waiting for the first admitted input callback.
    WaitingForInput,
    /// Waiting for `remaining` admitted input callbacks (wait_input_ticks).
    WaitCounting { remaining: u64 },
    /// Waiting for `remaining` committed presentation callbacks.
    WaitingPresentations { remaining: u64 },
    /// Tap is holding: planning held value each admitted input.
    TapHolding { remaining: u64 },
    /// Tap just released; needs one more admitted input to begin settling.
    TapReleasePending,
    /// Tap is settling: consuming admitted input callbacks.
    TapSettling { remaining: u64 },
    /// Driving the real flagship toward a planet with a bounded callback budget.
    Navigating { remaining: u64 },
    /// Waiting for a runtime-observed semantic condition with a bounded budget.
    WaitingCondition { remaining: u64 },
    /// Waiting for a committed present with a matching capture generation.
    WaitingCapture { generation: CaptureGeneration },
    /// Waiting for a typed main-menu transition event.
    WaitingSemantic,
}

/// Terminal outcome types.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-DET-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TerminalOutcome {
    /// Script completed normally via `finish`.
    FinishComplete,
    /// Semantic assertion mismatch (wrong from/to).
    SemanticMismatch,
    /// Active capture generation mismatch.
    CaptureMismatch,
    /// State version overflow (REQ-SCHED-003 checked arithmetic).
    StateVersionOverflow,
    /// Capture generation overflow (REQ-SCHED-003 checked arithmetic).
    CaptureGenerationOverflow,
    /// The step index or action phase cannot occur in a valid scheduler run.
    InvalidState,
}

/// The scheduler's state: current step index, within-action phase, state
/// version, capture metadata, and terminal outcome (if any).
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001, REQ-DET-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchedulerState {
    pub step_index: usize,
    pub phase: ActionPhase,
    pub state_version: u64,
    pub capture_generation: CaptureGeneration,
    pub terminal: Option<TerminalOutcome>,
}

// ===========================================================================
//  Scheduler events and effects
// ===========================================================================

/// Events consumed by the scheduler reducer.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchedulerEvent {
    /// An input callback admitted by the watchdog.
    AdmittedInput,
    /// A semantic capture boundary observed by the current mode.
    CaptureCheckpoint(super::script::CaptureWhen),
    /// A committed present carrying a capture generation (0 = no capture).
    CommittedPresent { generation: CaptureGeneration },
    /// Real navigation entered the requested planet's inner system.
    NavigationReached,
    /// A runtime-observed condition required by the current action was reached.
    ConditionReached,
    /// The production restart menu finished initialization and accepts input.
    MainMenuReady,
    /// An observed typed main-menu transition.
    MenuTransition { from: u8, to: u8 },
}

/// Planned effects produced by the scheduler reducer.
///
/// These are declarative: the actual execution (C/SDL/file operations)
/// happens in later phases. The reducer only *plans* them.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct EffectPlan {
    /// Write an owned menu key to `value` (0 or 1).
    pub write_key: Option<(MenuKey, u8)>,
    /// Release an owned menu key (write 0).
    pub release_key: Option<MenuKey>,
    /// A tapped menu key that this update only holds down after the press
    /// that already registered. Its production auto-repeat pulse must not
    /// register as another press.
    pub held_repeat_key: Option<MenuKey>,
    /// Write an owned gameplay key to `value` for the step's player.
    pub write_player_key: Option<(PlayerKey, PlayerSlot, u8)>,
    /// Release an owned gameplay key for the step's player.
    pub release_player_key: Option<(PlayerKey, PlayerSlot)>,
    /// Arm capture with this generation.
    pub arm_capture: Option<CaptureGeneration>,
    /// Complete a capture with this generation.
    pub complete_capture: Option<CaptureGeneration>,
    /// Complete a committed-presentation wait with this requested count.
    pub complete_presentation_wait: Option<u64>,
}

impl EffectPlan {
    /// An empty effect plan (no effects).
    #[must_use]
    pub const fn none() -> Self {
        Self {
            write_key: None,
            release_key: None,
            held_repeat_key: None,
            write_player_key: None,
            release_player_key: None,
            arm_capture: None,
            complete_capture: None,
            complete_presentation_wait: None,
        }
    }

    /// `true` if this plan has no effects.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.write_key.is_none()
            && self.release_key.is_none()
            && self.held_repeat_key.is_none()
            && self.write_player_key.is_none()
            && self.release_player_key.is_none()
            && self.arm_capture.is_none()
            && self.complete_capture.is_none()
            && self.complete_presentation_wait.is_none()
    }
}

/// The result of a scheduler reducer transition.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SchedulerTransition {
    /// Proposed new state (commit only if state_version matches).
    pub new_state: SchedulerState,
    /// Planned effects for the external layer to execute.
    pub effects: EffectPlan,
}

// ===========================================================================
//  Scheduler config
// ===========================================================================

/// Immutable scheduler configuration: the validated actions and transitions.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-DET-001
#[derive(Debug, Clone)]
pub struct SchedulerConfig<'a> {
    pub actions: &'a [Action],
    pub transitions: &'a [MainMenuTransition],
}

// ===========================================================================
//  Pure scheduler reducer (execution-contract §2.3 table)
// ===========================================================================

/// Apply the scheduler reducer for one admitted event.
///
/// Terminal state is absorbing: the reducer returns the same state with no
/// effects.
///
fn valid_action_phase(action: &Action, phase: ActionPhase) -> bool {
    match action {
        Action::WaitInputTicks(_) => matches!(
            phase,
            ActionPhase::WaitingForInput | ActionPhase::WaitCounting { .. }
        ),
        Action::WaitPresentations(_) => matches!(
            phase,
            ActionPhase::WaitingForInput | ActionPhase::WaitingPresentations { .. }
        ),
        Action::TapMenuKey(_) | Action::TapPlayerKey(_) => matches!(
            phase,
            ActionPhase::WaitingForInput
                | ActionPhase::TapHolding { .. }
                | ActionPhase::TapReleasePending
                | ActionPhase::TapSettling { .. }
        ),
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
        | Action::RetreatEncounter(_) => {
            matches!(
                phase,
                ActionPhase::WaitingForInput | ActionPhase::Navigating { .. }
            )
        }
        Action::WaitForPlanetSideStart(_)
        | Action::WaitForPlanetSideEnd(_)
        | Action::SelectPlanetMenu(_)
        | Action::PickBattleShip(_)
        | Action::WaitForBattleFrames(_)
        | Action::WaitForPkunkRebirth(_)
        | Action::WaitForBattleShipLoss(_)
        | Action::WaitForDispatch(_)
        | Action::WaitForState(_)
        | Action::SelectResponse(_)
        | Action::SelectCommunicationResponse(_)
        | Action::WaitForCommunicationResponses(_)
        | Action::WaitForCommunicationEnd(_)
        | Action::WaitForCommunicationReplay(_) => matches!(
            phase,
            ActionPhase::WaitingForInput | ActionPhase::WaitingCondition { .. }
        ),
        Action::Capture(_) => matches!(
            phase,
            ActionPhase::WaitingForInput | ActionPhase::WaitingCapture { .. }
        ),
        Action::AssertMainMenuTransition(_) => matches!(
            phase,
            ActionPhase::WaitingForInput | ActionPhase::WaitingSemantic
        ),
        Action::WaitForMainMenuReady(_) => phase == ActionPhase::WaitingForInput,
        _ => phase == ActionPhase::WaitingForInput,
    }
}

/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001, REQ-SCHED-002, REQ-DET-001
#[must_use]
pub fn scheduler_reduce(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    event: SchedulerEvent,
) -> SchedulerTransition {
    // Terminal state is absorbing.
    if state.is_terminal() {
        return unchanged(state);
    }

    // REQ-SCHED-003: state_version uses checked arithmetic; overflow is
    // a typed terminal failure, keeping the old state_version because
    // there is no next value.
    let Some(sv) = state.state_version.checked_add(1) else {
        return terminated(
            state,
            state.state_version,
            TerminalOutcome::StateVersionOverflow,
        );
    };

    let Some(current_action) = config.actions.get(state.step_index) else {
        return terminated(state, sv, TerminalOutcome::InvalidState);
    };
    if !valid_action_phase(current_action, state.phase) {
        return terminated(state, sv, TerminalOutcome::InvalidState);
    }

    match event {
        SchedulerEvent::AdmittedInput if matches!(current_action, Action::Capture(step) if step.when.is_some()) => {
            unchanged(state)
        }
        SchedulerEvent::AdmittedInput => reduce_admitted_input(state, config, current_action, sv),
        SchedulerEvent::CaptureCheckpoint(when)
            if matches!(current_action, Action::Capture(step) if step.when == Some(when))
                && state.phase == ActionPhase::WaitingForInput =>
        {
            reduce_admitted_input(state, config, current_action, sv)
        }
        SchedulerEvent::CaptureCheckpoint(_) => unchanged(state),
        SchedulerEvent::CommittedPresent { generation } => {
            reduce_committed_present(state, config, generation, current_action, sv)
        }
        SchedulerEvent::NavigationReached => {
            reduce_navigation_reached(state, config, current_action, sv)
        }
        SchedulerEvent::ConditionReached => {
            reduce_condition_reached(state, config, current_action, sv)
        }
        SchedulerEvent::MainMenuReady
            if matches!(current_action, Action::WaitForMainMenuReady(_)) =>
        {
            advance_to_next(state, config, sv, EffectPlan::none())
        }
        SchedulerEvent::MainMenuReady => unchanged(state),
        SchedulerEvent::MenuTransition { from, to } => {
            reduce_menu_transition(state, config, from, to, sv)
        }
    }
}

/// The same state again, with no effects and the old state_version.
fn unchanged(state: &SchedulerState) -> SchedulerTransition {
    SchedulerTransition {
        new_state: *state,
        effects: EffectPlan::none(),
    }
}

/// The same state as a terminal outcome, with no effects.
fn terminated(
    state: &SchedulerState,
    state_version: u64,
    outcome: TerminalOutcome,
) -> SchedulerTransition {
    SchedulerTransition {
        new_state: SchedulerState {
            terminal: Some(outcome),
            state_version,
            ..*state
        },
        effects: EffectPlan::none(),
    }
}

/// Process an admitted input callback.
///
/// Each family below answers only for the actions it owns, and the families
/// are disjoint, so the order they are consulted in does not change behaviour.
fn reduce_admitted_input(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> SchedulerTransition {
    if let Some(transition) = reduce_input_timing(state, config, action, sv) {
        return transition;
    }
    if let Some(transition) = reduce_menu_key(state, config, action, sv) {
        return transition;
    }
    if let Some(transition) = reduce_player_key(state, config, action, sv) {
        return transition;
    }
    if let Some(transition) = reduce_navigation(state, action, sv) {
        return transition;
    }
    if let Some(transition) = reduce_condition_wait(state, action, sv) {
        return transition;
    }
    if let Some(transition) = reduce_capture_and_assertion(state, config, action, sv) {
        return transition;
    }

    // Any event/action pair not handled above is impossible for this phase.
    SchedulerTransition {
        new_state: SchedulerState {
            terminal: Some(TerminalOutcome::InvalidState),
            state_version: sv,
            ..*state
        },
        effects: EffectPlan::none(),
    }
}

/// Advance to the next action in the script, handling zero-callback chaining.
fn advance_to_next(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    sv: u64,
    initial_effects: EffectPlan,
) -> SchedulerTransition {
    let next_index = state.step_index + 1;

    // Only zero-tick waits may chain. Assertions must remain current until
    // the coordinator verifies runtime state before their input callback.
    if let Some(next_action) = config.actions.get(next_index) {
        match next_action {
            Action::WaitInputTicks(w) if w.count == 0 => {
                // Chain: emit initial_effects, advance past this step too.
                let combined = initial_effects;
                let chained_state = SchedulerState {
                    step_index: next_index,
                    phase: ActionPhase::WaitingForInput,
                    state_version: sv,
                    ..*state
                };
                return advance_to_next(&chained_state, config, sv, combined);
            }
            _ => {}
        }
    }

    SchedulerTransition {
        new_state: SchedulerState {
            step_index: next_index,
            phase: ActionPhase::WaitingForInput,
            state_version: sv,
            ..*state
        },
        effects: initial_effects,
    }
}

// ===========================================================================
//  Unit tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::script::{
        ActivityAssertion, CaptureStep, MainMenuTransitionDto, NavigateToHyperspaceStep,
        NavigateToMoonStep, SetMenuKeyStep, SetPlayerKeyStep, TapMenuKeyStep, TapPlayerKeyStep,
        WaitForBattleFramesStep, WaitForCommunicationEndStep, WaitForCommunicationReplayStep,
        WaitForDispatchStep, WaitForMainMenuReadyStep, WaitInputTicksStep, WaitPresentationsStep,
    };
    use crate::mainloop::restart_menu::types::RestartMenuItem;

    fn explore_script() -> crate::automation::ValidatedScript {
        let path = std::path::Path::new("explore-planet-v1.json");
        crate::automation::validate_script(
            crate::automation::parse_script(
                include_bytes!("../../scripts/explore-planet-v1.json"),
                path,
            )
            .unwrap(),
            path,
        )
        .unwrap()
    }

    fn cfg(actions: &[Action]) -> SchedulerConfig<'_> {
        SchedulerConfig {
            actions,
            transitions: &[],
        }
    }

    fn cfg_with_trans<'a>(
        actions: &'a [Action],
        transitions: &'a [MainMenuTransition],
    ) -> SchedulerConfig<'a> {
        SchedulerConfig {
            actions,
            transitions,
        }
    }

    mod tests_capture;
    /// #213: the explore scenario must establish hyperspace through a real new
    /// game and real flight, never through Down (which focuses Load Game on
    /// the restart menu) or a start scene.
    mod tests_input;
    mod tests_waits;
}

#[cfg(test)]
mod budgeted_wait_tests;
