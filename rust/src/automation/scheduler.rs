//! Pure scheduler reducer and capture-generation model.
//!
//! Implements execution-contract §2.3 (scheduler reducer table) and §2.4
//! (capture generation) exactly, as pure typed types with no side effects.
//!
//! @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
//! @requirement REQ-SCHED-001..003, REQ-DET-001

mod assertions;
mod battle_waits;
#[cfg(test)]
mod script_run_tests;
mod state;
use assertions::reduce_capture_and_assertion;

use crate::automation::script::{Action, MainMenuTransition, MenuKey, PlayerKey, PlayerSlot};

// ===========================================================================
//  Capture generation model (execution-contract §2.4)
// ===========================================================================

/// A nonzero capture generation. `0` means "no capture requested".
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CaptureGeneration(pub u64);

impl CaptureGeneration {
    /// `true` if this generation is armed (nonzero).
    #[must_use]
    pub const fn is_armed(self) -> bool {
        self.0 != 0
    }

    /// Reserve the next nonzero generation using checked add.
    ///
    /// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
    /// @requirement REQ-SCHED-001, REQ-SCHED-003
    #[must_use]
    pub fn next(self) -> Option<CaptureGeneration> {
        self.0.checked_add(1).map(CaptureGeneration)
    }
}

/// Result of validating a capture completion against the pending request.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureValidation {
    /// Generation matches — completion allowed.
    Match,
    /// Generation is zero — no capture was armed.
    Zero,
    /// Generation is stale — it is less than the pending request.
    Stale,
    /// Generation is a duplicate — it equals an already-completed request.
    Duplicate,
    /// Generation is in the future — it exceeds the pending request.
    Future,
}

/// Validate a capture completion against pending metadata.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P02
/// @requirement REQ-SCHED-001
#[must_use]
pub fn validate_capture_completion(
    pending: CaptureGeneration,
    completed: CaptureGeneration,
    already_completed: bool,
) -> CaptureValidation {
    if completed.0 == 0 {
        return CaptureValidation::Zero;
    }
    if already_completed {
        return CaptureValidation::Duplicate;
    }
    if !pending.is_armed() {
        // Nothing pending — any nonzero is stale (nothing to complete).
        return CaptureValidation::Stale;
    }
    match completed.0.cmp(&pending.0) {
        std::cmp::Ordering::Equal => CaptureValidation::Match,
        std::cmp::Ordering::Less => CaptureValidation::Stale,
        std::cmp::Ordering::Greater => CaptureValidation::Future,
    }
}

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

/// Process a navigation-reached event.
fn reduce_navigation_reached(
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

/// Process a condition-reached event.
fn reduce_condition_reached(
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

/// Reduce a timing wait, or decline so the next family may answer.
fn reduce_input_timing(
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
fn reduce_menu_key(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    Some(match (action, state.phase) {
        (Action::SetMenuKey(s), ActionPhase::WaitingForInput) => {
            let effects = EffectPlan {
                write_key: Some((s.key, if s.value != 0 { 1 } else { 0 })),
                ..EffectPlan::none()
            };
            advance_to_next(state, config, sv, effects)
        }

        // tap Hold(n>1): plan held value for this update; commit to Hold(n-1).
        (Action::TapMenuKey(t), ActionPhase::TapHolding { remaining }) if remaining > 1 => {
            let effects = EffectPlan {
                write_key: Some((t.key, if t.value != 0 { 1 } else { 0 })),
                held_repeat_key: Some(t.key),
                ..EffectPlan::none()
            };
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::TapHolding {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects,
            }
        }

        // tap Hold(1): plan held value for this update; commit to ReleasePending.
        (Action::TapMenuKey(t), ActionPhase::TapHolding { remaining: 1 }) => {
            let effects = EffectPlan {
                write_key: Some((t.key, if t.value != 0 { 1 } else { 0 })),
                held_repeat_key: Some(t.key),
                ..EffectPlan::none()
            };
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::TapReleasePending,
                    state_version: sv,
                    ..*state
                },
                effects,
            }
        }

        // Initial tap entry from WaitingForInput.
        (Action::TapMenuKey(t), ActionPhase::WaitingForInput) => {
            if t.hold == 1 {
                // Hold(1) → ReleasePending in the same callback.
                let effects = EffectPlan {
                    write_key: Some((t.key, if t.value != 0 { 1 } else { 0 })),
                    ..EffectPlan::none()
                };
                SchedulerTransition {
                    new_state: SchedulerState {
                        phase: ActionPhase::TapReleasePending,
                        state_version: sv,
                        ..*state
                    },
                    effects,
                }
            } else {
                // hold > 1 → TapHolding(hold-1)
                let effects = EffectPlan {
                    write_key: Some((t.key, if t.value != 0 { 1 } else { 0 })),
                    ..EffectPlan::none()
                };
                SchedulerTransition {
                    new_state: SchedulerState {
                        phase: ActionPhase::TapHolding {
                            remaining: t.hold.saturating_sub(1),
                        },
                        state_version: sv,
                        ..*state
                    },
                    effects,
                }
            }
        }

        // ReleasePending: plan release before this update; commit to Settle(m) or next action.
        (Action::TapMenuKey(t), ActionPhase::TapReleasePending) => {
            let effects = EffectPlan {
                release_key: Some(t.key),
                ..EffectPlan::none()
            };
            if t.settle == 0 {
                advance_to_next(state, config, sv, effects)
            } else {
                SchedulerTransition {
                    new_state: SchedulerState {
                        phase: ActionPhase::TapSettling {
                            remaining: t.settle,
                        },
                        state_version: sv,
                        ..*state
                    },
                    effects,
                }
            }
        }

        // Settle(1): consume last, advance.
        (Action::TapMenuKey(_t), ActionPhase::TapSettling { remaining: 1 }) => {
            advance_to_next(state, config, sv, EffectPlan::none())
        }
        // Settle(n>1): consume one, decrement.
        (Action::TapMenuKey(_t), ActionPhase::TapSettling { remaining }) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::TapSettling {
                    remaining: remaining.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        _ => return None,
    })
}

/// Reduce a player key, or decline so the next family may answer.
fn reduce_player_key(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    Some(match (action, state.phase) {
        (Action::SetPlayerKey(s), ActionPhase::WaitingForInput) => {
            let effects = EffectPlan {
                write_player_key: Some((s.key, s.player, u8::from(s.value != 0))),
                ..EffectPlan::none()
            };
            advance_to_next(state, config, sv, effects)
        }
        (Action::TapPlayerKey(t), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: if t.hold == 1 {
                    ActionPhase::TapReleasePending
                } else {
                    ActionPhase::TapHolding {
                        remaining: t.hold.saturating_sub(1),
                    }
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan {
                write_player_key: Some((t.key, t.player, u8::from(t.value != 0))),
                ..EffectPlan::none()
            },
        },
        (Action::TapPlayerKey(t), ActionPhase::TapHolding { remaining }) => SchedulerTransition {
            new_state: SchedulerState {
                phase: if remaining == 1 {
                    ActionPhase::TapReleasePending
                } else {
                    ActionPhase::TapHolding {
                        remaining: remaining.saturating_sub(1),
                    }
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan {
                write_player_key: Some((t.key, t.player, u8::from(t.value != 0))),
                ..EffectPlan::none()
            },
        },
        (Action::TapPlayerKey(t), ActionPhase::TapReleasePending) => {
            let effects = EffectPlan {
                release_player_key: Some((t.key, t.player)),
                ..EffectPlan::none()
            };
            if t.settle == 0 {
                advance_to_next(state, config, sv, effects)
            } else {
                SchedulerTransition {
                    new_state: SchedulerState {
                        phase: ActionPhase::TapSettling {
                            remaining: t.settle,
                        },
                        state_version: sv,
                        ..*state
                    },
                    effects,
                }
            }
        }
        (Action::TapPlayerKey(_), ActionPhase::TapSettling { remaining: 1 }) => {
            advance_to_next(state, config, sv, EffectPlan::none())
        }
        (Action::TapPlayerKey(_), ActionPhase::TapSettling { remaining }) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::TapSettling {
                    remaining: remaining.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        _ => return None,
    })
}

/// Reduce a navigation request, or decline so the next family may answer.
fn reduce_navigation(
    state: &SchedulerState,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    Some(match (action, state.phase) {
        (Action::NavigateToContact(navigation), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::Navigating {
                        remaining: navigation.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::NavigateToPlanet(navigation), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::Navigating {
                        remaining: navigation.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::NavigateToPlanet(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::NavigateToContact(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::NavigateToMoon(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::NavigateToOrbit(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::UseDevice(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::CollectEnergyNode(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::FlyToStar(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::NavigateToHyperspace(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::TurnFlagship(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::CollectPlanetMinerals(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::FightSamatra(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::FightEncounter(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::RetreatEncounter(_), ActionPhase::Navigating { remaining: 0 })
        | (Action::FightBattle(_), ActionPhase::Navigating { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::NavigateToPlanet(_), ActionPhase::Navigating { remaining })
        | (Action::NavigateToContact(_), ActionPhase::Navigating { remaining })
        | (Action::NavigateToMoon(_), ActionPhase::Navigating { remaining })
        | (Action::NavigateToOrbit(_), ActionPhase::Navigating { remaining })
        | (Action::UseDevice(_), ActionPhase::Navigating { remaining })
        | (Action::CollectEnergyNode(_), ActionPhase::Navigating { remaining })
        | (Action::FlyToStar(_), ActionPhase::Navigating { remaining })
        | (Action::NavigateToHyperspace(_), ActionPhase::Navigating { remaining })
        | (Action::TurnFlagship(_), ActionPhase::Navigating { remaining })
        | (Action::CollectPlanetMinerals(_), ActionPhase::Navigating { remaining })
        | (Action::FightSamatra(_), ActionPhase::Navigating { remaining })
        | (Action::FightEncounter(_), ActionPhase::Navigating { remaining })
        | (Action::RetreatEncounter(_), ActionPhase::Navigating { remaining })
        | (Action::FightBattle(_), ActionPhase::Navigating { remaining }) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: remaining - 1,
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::NavigateToOrbit(navigation), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::Navigating {
                        remaining: navigation.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::TurnFlagship(turn), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: turn.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::CollectPlanetMinerals(collect), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::Navigating {
                        remaining: collect.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::FightSamatra(fight), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: fight.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (
            Action::FightBattle(fight)
            | Action::FightEncounter(fight)
            | Action::RetreatEncounter(fight),
            ActionPhase::WaitingForInput,
        ) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: fight.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::UseDevice(step), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: step.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::CollectEnergyNode(step), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: step.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::FlyToStar(flight), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: flight.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::NavigateToHyperspace(navigation), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::Navigating {
                        remaining: navigation.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::NavigateToMoon(navigation), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::Navigating {
                    remaining: navigation.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        _ => return None,
    })
}

/// Reduce a wait on an observed condition, or decline so the next family may answer.
fn reduce_condition_wait(
    state: &SchedulerState,
    action: &Action,
    sv: u64,
) -> Option<SchedulerTransition> {
    if let Some(transition) = battle_waits::reduce(action, state, sv) {
        return Some(transition);
    }
    Some(match (action, state.phase) {
        (Action::SelectPlanetMenu(select), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: select.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::PickBattleShip(pick), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: pick.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::PickBattleShip(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::PickBattleShip(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining - 1,
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::SelectPlanetMenu(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::SelectPlanetMenu(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining - 1,
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForPlanetSideStart(wait), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: wait.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForPlanetSideStart(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForPlanetSideStart(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining - 1,
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForPlanetSideEnd(wait), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: wait.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::WaitForPlanetSideEnd(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForPlanetSideEnd(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining - 1,
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForDispatch(wait), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: wait.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::WaitForDispatch(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForDispatch(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForState(wait), ActionPhase::WaitingForInput) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: wait.max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::WaitForState(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForState(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (
            Action::SelectCommunicationResponse(
                crate::automation::script::SelectCommunicationResponseStep { max_ticks, .. },
            )
            | Action::SelectResponse(crate::automation::script::SelectResponseStep {
                max_ticks, ..
            }),
            ActionPhase::WaitingForInput,
        ) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: max_ticks.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (
            Action::SelectCommunicationResponse(_) | Action::SelectResponse(_),
            ActionPhase::WaitingCondition { remaining: 0 },
        ) => SchedulerTransition {
            new_state: SchedulerState {
                terminal: Some(TerminalOutcome::SemanticMismatch),
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (
            Action::SelectCommunicationResponse(_) | Action::SelectResponse(_),
            ActionPhase::WaitingCondition { remaining },
        ) => SchedulerTransition {
            new_state: SchedulerState {
                phase: ActionPhase::WaitingCondition {
                    remaining: remaining.saturating_sub(1),
                },
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::WaitForCommunicationResponses(wait), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: wait.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (
            Action::WaitForCommunicationResponses(_),
            ActionPhase::WaitingCondition { remaining: 0 },
        ) => SchedulerTransition {
            new_state: SchedulerState {
                terminal: Some(TerminalOutcome::SemanticMismatch),
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        },
        (Action::WaitForCommunicationResponses(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForCommunicationEnd(wait), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: wait.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForCommunicationEnd(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForCommunicationEnd(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForCommunicationReplay(wait), ActionPhase::WaitingForInput) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: wait.max_ticks.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForCommunicationReplay(_), ActionPhase::WaitingCondition { remaining: 0 }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    terminal: Some(TerminalOutcome::SemanticMismatch),
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        (Action::WaitForCommunicationReplay(_), ActionPhase::WaitingCondition { remaining }) => {
            SchedulerTransition {
                new_state: SchedulerState {
                    phase: ActionPhase::WaitingCondition {
                        remaining: remaining.saturating_sub(1),
                    },
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
        // capture: arm once, commit to WaitingCapture.
        _ => return None,
    })
}

/// Process a committed-present callback.
fn reduce_committed_present(
    state: &SchedulerState,
    config: &SchedulerConfig<'_>,
    generation: CaptureGeneration,
    action: &Action,
    sv: u64,
) -> SchedulerTransition {
    if let (Action::WaitPresentations(wait), ActionPhase::WaitingPresentations { remaining }) =
        (action, state.phase)
    {
        return match remaining {
            1 => advance_to_next(
                state,
                config,
                sv,
                EffectPlan {
                    complete_presentation_wait: Some(wait.count),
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
        };
    }

    // Only WaitingCapture consumes other presents.
    if let ActionPhase::WaitingCapture {
        generation: pending,
    } = state.phase
    {
        if let Action::Capture(_) = action {
            match validate_capture_completion(pending, generation, false) {
                CaptureValidation::Match => {
                    let effects = EffectPlan {
                        complete_capture: Some(generation),
                        ..EffectPlan::none()
                    };
                    // Advance to next action.
                    advance_to_next(state, config, sv, effects)
                }
                CaptureValidation::Zero
                | CaptureValidation::Stale
                | CaptureValidation::Duplicate
                | CaptureValidation::Future => {
                    // Active mismatch is terminal.
                    SchedulerTransition {
                        new_state: SchedulerState {
                            terminal: Some(TerminalOutcome::CaptureMismatch),
                            state_version: sv,
                            ..*state
                        },
                        effects: EffectPlan::none(),
                    }
                }
            }
        } else {
            SchedulerTransition {
                new_state: SchedulerState {
                    state_version: sv,
                    ..*state
                },
                effects: EffectPlan::none(),
            }
        }
    } else {
        // Present in non-capture state: no effect.
        SchedulerTransition {
            new_state: SchedulerState {
                state_version: sv,
                ..*state
            },
            effects: EffectPlan::none(),
        }
    }
}

/// Process a typed menu-transition event.
fn reduce_menu_transition(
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

    mod tests_capture;
    /// #213: the explore scenario must establish hyperspace through a real new
    /// game and real flight, never through Down (which focuses Load Game on
    /// the restart menu) or a start scene.
    mod tests_input;
    mod tests_waits;
}

#[cfg(test)]
mod budgeted_wait_tests;
