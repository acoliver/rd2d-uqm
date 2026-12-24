use super::*;

#[test]
fn planet_side_end_advances_only_when_the_session_settles() {
    use crate::automation::script::{PlanetSideOutcomeName, WaitForPlanetSideEndStep};
    let actions = [
        Action::WaitForPlanetSideEnd(WaitForPlanetSideEndStep {
            outcome: PlanetSideOutcomeName::Returned,
            max_ticks: 3,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);

    let started = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        started.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 2 }
    );

    // Ticking while the session is still running must not advance the step.
    let waiting = scheduler_reduce(&started.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(waiting.new_state.step_index, 0);
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 1 }
    );

    // The coordinator reports the settled session as a reached condition.
    let reached = scheduler_reduce(
        &waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );
    assert_eq!(reached.new_state.step_index, 1);
    assert_eq!(reached.new_state.terminal, None);
}

#[test]
fn planet_side_end_budget_exhaustion_is_terminal() {
    use crate::automation::script::{PlanetSideOutcomeName, WaitForPlanetSideEndStep};
    let actions = [Action::WaitForPlanetSideEnd(WaitForPlanetSideEndStep {
        outcome: PlanetSideOutcomeName::Returned,
        max_ticks: 1,
    })];
    let config = cfg(&actions);

    let started = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        started.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 0 }
    );

    let expired = scheduler_reduce(&started.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch),
        "a trip that never settles must fail the proof"
    );
}

#[test]
fn moon_navigation_budget_exhaustion_is_terminal() {
    let actions = [Action::NavigateToMoon(NavigateToMoonStep {
        planet: 2,
        moon: 0,
        max_ticks: 1,
        encounter_response: None,
    })];
    let config = cfg(&actions);
    let started = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        started.new_state.phase,
        ActionPhase::Navigating { remaining: 0 }
    );

    let expired = scheduler_reduce(&started.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

#[test]
fn communication_wait_advances_only_on_condition() {
    let actions = [
        Action::WaitForCommunicationEnd(WaitForCommunicationEndStep {
            minimum_completions: 1,
            max_ticks: 3,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 2 }
    );
    let reached = scheduler_reduce(
        &waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );

    assert_eq!(reached.new_state.step_index, 1);
    assert_eq!(reached.new_state.terminal, None);
    let finished = scheduler_reduce(&reached.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        finished.new_state.terminal,
        Some(TerminalOutcome::FinishComplete)
    );
}

#[test]
fn communication_replay_wait_advances_only_on_condition() {
    let actions = [
        Action::WaitForCommunicationReplay(WaitForCommunicationReplayStep { max_ticks: 3 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 2 }
    );
    let reached = scheduler_reduce(
        &waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );

    assert_eq!(reached.new_state.step_index, 1);
    assert_eq!(reached.new_state.terminal, None);
}

#[test]
fn communication_response_wait_holds_until_condition_and_expires_as_a_mismatch() {
    use crate::automation::script::WaitForCommunicationResponsesStep;
    let actions = [
        Action::WaitForCommunicationResponses(WaitForCommunicationResponsesStep {
            minimum: 2,
            max_ticks: 3,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    )
    .new_state;
    assert_eq!(state.phase, ActionPhase::WaitingCondition { remaining: 2 });
    for remaining in [1, 0] {
        state = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput).new_state;
        assert_eq!(state.step_index, 0, "ticks alone never satisfy the wait");
        assert_eq!(state.terminal, None);
        assert_eq!(state.phase, ActionPhase::WaitingCondition { remaining });
    }
    let expired = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );

    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    let reached = scheduler_reduce(
        &waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );
    assert_eq!(reached.new_state.step_index, 1);
    assert_eq!(reached.new_state.terminal, None);
}

#[test]
fn phrase_selection_waits_for_fresh_choices_and_expires() {
    let actions = [
        Action::SelectResponse(crate::automation::script::SelectResponseStep {
            phrase: "we_will_transfer_now".into(),
            max_ticks: 2,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 1 }
    );
    let reached = scheduler_reduce(
        &waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );
    assert_eq!(reached.new_state.step_index, 1);
    let exhausted = scheduler_reduce(&waiting.new_state, &config, SchedulerEvent::AdmittedInput);
    let expired = scheduler_reduce(&exhausted.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

#[test]
fn semantic_response_selection_advances_on_condition() {
    let actions = [
        Action::SelectCommunicationResponse(
            crate::automation::script::SelectCommunicationResponseStep {
                index: 0,
                max_ticks: 3,
            },
        ),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 2 }
    );

    let reached = scheduler_reduce(
        &waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );
    assert_eq!(reached.new_state.step_index, 1);
    assert_eq!(reached.new_state.terminal, None);
}

#[test]
fn communication_replay_wait_expires_with_semantic_mismatch() {
    let actions = [Action::WaitForCommunicationReplay(
        WaitForCommunicationReplayStep { max_ticks: 1 },
    )];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 0 }
    );

    for event in [
        SchedulerEvent::AdmittedInput,
        SchedulerEvent::ConditionReached,
    ] {
        let expired = scheduler_reduce(&waiting.new_state, &config, event);
        assert_eq!(
            expired.new_state.terminal,
            Some(TerminalOutcome::SemanticMismatch)
        );
    }
}

#[test]
fn battle_frame_wait_advances_only_when_observation_reaches_its_floor() {
    let actions = [
        Action::WaitForBattleFrames(WaitForBattleFramesStep {
            minimum: 1,
            max_ticks: 3,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 2 }
    );

    let still_waiting =
        scheduler_reduce(&waiting.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        still_waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 1 }
    );

    let reached = scheduler_reduce(
        &still_waiting.new_state,
        &config,
        SchedulerEvent::ConditionReached,
    );
    assert_eq!(reached.new_state.step_index, 1);
    assert_eq!(reached.new_state.phase, ActionPhase::WaitingForInput);
    assert_eq!(reached.new_state.terminal, None);

    let last_callback = scheduler_reduce(
        &still_waiting.new_state,
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        last_callback.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 0 }
    );
    let expired = scheduler_reduce(
        &last_callback.new_state,
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

#[test]
fn dispatch_wait_expires_with_semantic_mismatch() {
    let actions = [Action::WaitForDispatch(WaitForDispatchStep {
        encounter: 2,
        dialogue: 2,
        max_ticks: 1,
    })];
    let config = cfg(&actions);
    let waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        waiting.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 0 }
    );
    let expired = scheduler_reduce(&waiting.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

#[test]
fn reached_events_cannot_bypass_exhausted_budgets() {
    let navigation = [Action::NavigateToMoon(NavigateToMoonStep {
        planet: 2,
        moon: 0,
        max_ticks: 1,
        encounter_response: None,
    })];
    let navigation_config = cfg(&navigation);
    let navigation_waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &navigation_config,
        SchedulerEvent::AdmittedInput,
    );
    let late_navigation = scheduler_reduce(
        &navigation_waiting.new_state,
        &navigation_config,
        SchedulerEvent::NavigationReached,
    );
    assert_eq!(
        late_navigation.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );

    let condition = [Action::WaitForDispatch(WaitForDispatchStep {
        encounter: 2,
        dialogue: 2,
        max_ticks: 1,
    })];
    let condition_config = cfg(&condition);
    let condition_waiting = scheduler_reduce(
        &SchedulerState::initial(),
        &condition_config,
        SchedulerEvent::AdmittedInput,
    );
    let late_condition = scheduler_reduce(
        &condition_waiting.new_state,
        &condition_config,
        SchedulerEvent::ConditionReached,
    );
    assert_eq!(
        late_condition.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}
