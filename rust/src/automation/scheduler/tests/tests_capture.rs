use super::*;

#[test]
fn capture_arms_then_completes_on_matching_present() {
    let actions = [
        Action::Capture(CaptureStep {
            when: None,
            label: "shot".into(),
            expect_change: false,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // Input: arm capture, enter WaitingCapture
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert!(t.effects.arm_capture.is_some());
    let gen = t.effects.arm_capture.unwrap();
    assert!(gen.is_armed());
    assert_eq!(
        t.new_state.phase,
        ActionPhase::WaitingCapture { generation: gen }
    );
    state = t.new_state;

    // Present with matching generation: complete and advance
    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent { generation: gen },
    );
    assert_eq!(t.effects.complete_capture, Some(gen));
    assert_eq!(t.new_state.step_index, 1);
}

#[test]
fn capture_rejects_stale_generation() {
    // Arm two captures to get generation 2, then try to complete with
    // a nonzero stale generation (1 < 2) — exercises the Stale branch.
    let actions = [
        Action::Capture(CaptureStep {
            when: None,
            label: "shot1".into(),
            expect_change: false,
        }),
        Action::Capture(CaptureStep {
            when: None,
            label: "shot2".into(),
            expect_change: false,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // First capture arms gen=1, then complete it.
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    let gen1 = t.effects.arm_capture.unwrap();
    state = t.new_state;

    // Complete first capture.
    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent { generation: gen1 },
    );
    state = t.new_state;

    // Second capture arms gen=2.
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    let gen2 = t.effects.arm_capture.unwrap();
    assert_eq!(gen2.0, 2);
    state = t.new_state;

    // Present with nonzero stale generation (1 < 2): terminal mismatch.
    let stale = CaptureGeneration(1);
    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent { generation: stale },
    );
    assert_eq!(t.new_state.terminal, Some(TerminalOutcome::CaptureMismatch));
}

#[test]
fn capture_rejects_duplicate_generation() {
    // validate_capture_completion: already_completed=true → Duplicate.
    assert_eq!(
        validate_capture_completion(CaptureGeneration(5), CaptureGeneration(5), true),
        CaptureValidation::Duplicate
    );
    // Match when not already completed.
    assert_eq!(
        validate_capture_completion(CaptureGeneration(5), CaptureGeneration(5), false),
        CaptureValidation::Match
    );
}

#[test]
fn capture_rejects_zero_generation() {
    let actions = [
        Action::Capture(CaptureStep {
            when: None,
            label: "shot".into(),
            expect_change: false,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    state = t.new_state;

    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent {
            generation: CaptureGeneration(0),
        },
    );
    assert_eq!(t.new_state.terminal, Some(TerminalOutcome::CaptureMismatch));
}

#[test]
fn capture_rejects_future_generation() {
    let actions = [
        Action::Capture(CaptureStep {
            when: None,
            label: "shot".into(),
            expect_change: false,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    let gen = t.effects.arm_capture.unwrap();
    state = t.new_state;

    let future = CaptureGeneration(gen.0 + 1);
    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent { generation: future },
    );
    assert_eq!(t.new_state.terminal, Some(TerminalOutcome::CaptureMismatch));
}

#[test]
fn waiting_capture_input_does_not_advance() {
    let actions = [
        Action::Capture(CaptureStep {
            when: None,
            label: "shot".into(),
            expect_change: false,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    state = t.new_state;

    // Extra input while waiting: no advance
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 0);
    assert!(t.effects.is_empty());
}

#[test]
fn main_menu_readiness_ignores_input_until_production_ready_event() {
    let actions = [
        Action::WaitForMainMenuReady(WaitForMainMenuReadyStep {}),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();

    let input = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(input.new_state.step_index, 0);
    assert_eq!(input.new_state.phase, ActionPhase::WaitingForInput);
    assert_eq!(input.new_state.terminal, None);

    let ready = scheduler_reduce(&input.new_state, &config, SchedulerEvent::MainMenuReady);
    assert_eq!(ready.new_state.step_index, 1);
    assert_eq!(ready.new_state.terminal, None);
}

// --- Semantic transition ---

#[test]
fn semantic_match_advances() {
    let trans = MainMenuTransition::new(RestartMenuItem::NewGame, RestartMenuItem::LoadGame);
    let actions = [
        Action::AssertMainMenuTransition(MainMenuTransitionDto {
            from: "NewGame".into(),
            to: "LoadGame".into(),
        }),
        Action::Finish,
    ];
    let config = cfg_with_trans(&actions, std::slice::from_ref(&trans));

    // Enter WaitingSemantic
    let mut state = SchedulerState::initial();
    state.phase = ActionPhase::WaitingSemantic;

    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::MenuTransition {
            from: RestartMenuItem::NewGame.as_u8(),
            to: RestartMenuItem::LoadGame.as_u8(),
        },
    );
    assert_eq!(t.new_state.step_index, 1);
}

#[test]
fn semantic_same_destination_wrong_source_is_terminal() {
    let trans = MainMenuTransition::new(RestartMenuItem::NewGame, RestartMenuItem::LoadGame);
    let actions = [
        Action::AssertMainMenuTransition(MainMenuTransitionDto {
            from: "NewGame".into(),
            to: "LoadGame".into(),
        }),
        Action::Finish,
    ];
    let config = cfg_with_trans(&actions, std::slice::from_ref(&trans));
    let mut state = SchedulerState::initial();
    state.phase = ActionPhase::WaitingSemantic;

    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::MenuTransition {
            from: RestartMenuItem::SuperMelee.as_u8(),
            to: RestartMenuItem::LoadGame.as_u8(),
        },
    );
    assert_eq!(
        t.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

#[test]
fn semantic_mismatch_is_terminal() {
    let trans = MainMenuTransition::new(RestartMenuItem::NewGame, RestartMenuItem::LoadGame);
    let actions = [
        Action::AssertMainMenuTransition(MainMenuTransitionDto {
            from: "NewGame".into(),
            to: "LoadGame".into(),
        }),
        Action::Finish,
    ];
    let config = cfg_with_trans(&actions, std::slice::from_ref(&trans));

    let mut state = SchedulerState::initial();
    state.phase = ActionPhase::WaitingSemantic;

    let t = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::MenuTransition {
            from: RestartMenuItem::NewGame.as_u8(),
            to: RestartMenuItem::Quit.as_u8(),
        },
    );
    assert_eq!(
        t.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

// --- Terminal absorbing ---

#[test]
fn terminal_is_absorbing() {
    let actions = [Action::Finish];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    state.terminal = Some(TerminalOutcome::FinishComplete);

    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state, state);
    assert!(t.effects.is_empty());
}

// --- Finish is terminal success ---

#[test]
fn finish_is_terminal_success() {
    let actions = [Action::Finish];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.terminal, Some(TerminalOutcome::FinishComplete));
}

#[test]
fn out_of_range_step_is_invalid_state() {
    let actions = [Action::Finish];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    state.step_index = actions.len();
    let transition = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        transition.new_state.terminal,
        Some(TerminalOutcome::InvalidState)
    );
    assert!(transition.effects.is_empty());
}

#[test]
fn finish_outside_waiting_for_input_is_invalid_state() {
    let actions = [Action::Finish];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    state.phase = ActionPhase::TapHolding { remaining: 1 };
    let transition = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        transition.new_state.terminal,
        Some(TerminalOutcome::InvalidState)
    );
}

#[test]
fn action_phase_mismatch_is_invalid_and_absorbing() {
    let actions = [Action::WaitInputTicks(WaitInputTicksStep { count: 1 })];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    state.phase = ActionPhase::WaitingCapture {
        generation: CaptureGeneration(1),
    };
    let transition = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        transition.new_state.terminal,
        Some(TerminalOutcome::InvalidState)
    );
    let absorbed = scheduler_reduce(
        &transition.new_state,
        &config,
        SchedulerEvent::CommittedPresent {
            generation: CaptureGeneration(0),
        },
    );
    assert_eq!(absorbed.new_state, transition.new_state);
    assert!(absorbed.effects.is_empty());
}
// --- Multiple inputs without presents ---

#[test]
fn multiple_inputs_without_presents() {
    let actions = [
        Action::WaitInputTicks(WaitInputTicksStep { count: 3 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    for i in 0..3 {
        let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
        state = t.new_state;
        if i < 2 {
            assert_eq!(state.step_index, 0, "should stay on step 0 for input {i}");
        } else {
            assert_eq!(state.step_index, 1, "should advance on input {i}");
        }
    }
}

// --- assert_activity advances immediately ---

#[test]
fn capture_completion_leaves_activity_assertion_for_runtime_verification() {
    let actions = [
        Action::Capture(crate::automation::script::CaptureStep {
            when: None,
            label: "before-activity".into(),
            expect_change: false,
        }),
        Action::AssertActivity(ActivityAssertion { mask: 1, equals: 0 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let armed = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    let completed = scheduler_reduce(
        &armed.new_state,
        &config,
        SchedulerEvent::CommittedPresent {
            generation: armed.new_state.capture_generation,
        },
    );
    assert_eq!(completed.new_state.step_index, 1);
    assert_eq!(completed.new_state.phase, ActionPhase::WaitingForInput);
    assert_eq!(
        completed.effects.complete_capture,
        Some(CaptureGeneration(1))
    );
}

#[test]
fn assert_activity_advances() {
    let actions = [
        Action::AssertActivity(ActivityAssertion { mask: 1, equals: 0 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1);
}

// --- setup_planet_side_collision_fixture: one callback, one step ---

#[test]
fn setup_planet_side_collision_fixture_advances_exactly_one_step_from_waiting_for_input() {
    // The fixture action is callback-bound and one-shot: a single admitted
    // input moves it to the next action; a second input naturally falls
    // through to the following action, never re-queues the fixture.
    let actions = [
        Action::SetupPlanetSideCollisionFixture(
            crate::automation::script::SetupPlanetSideCollisionFixtureStep {},
        ),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    assert_eq!(state.phase, ActionPhase::WaitingForInput);
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        t.new_state.step_index, 1,
        "exactly one callback advances the fixture step"
    );
    assert_eq!(t.new_state.phase, ActionPhase::WaitingForInput);
    assert_eq!(t.new_state.terminal, None);
    assert!(t.effects.is_empty());
}

// --- State version increments ---

#[test]
fn state_version_increments() {
    let actions = [Action::Finish];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    assert_eq!(state.state_version, 0);
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.state_version, 1);
}

#[test]
fn state_version_overflow_is_terminal() {
    let actions = [Action::Finish];
    let config = cfg(&actions);
    let state = SchedulerState {
        state_version: u64::MAX,
        ..SchedulerState::initial()
    };
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        t.new_state.terminal,
        Some(TerminalOutcome::StateVersionOverflow)
    );
    assert!(t.effects.is_empty());
}

#[test]
fn capture_generation_overflow_is_terminal() {
    let actions = [
        Action::Capture(CaptureStep {
            when: None,
            label: "shot".into(),
            expect_change: false,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState {
        capture_generation: CaptureGeneration(u64::MAX),
        ..SchedulerState::initial()
    };
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        t.new_state.terminal,
        Some(TerminalOutcome::CaptureGenerationOverflow)
    );
    assert!(t.effects.is_empty());
}

// --- Capture generation model ---

#[test]
fn capture_generation_next() {
    assert_eq!(CaptureGeneration(0).next(), Some(CaptureGeneration(1)));
    assert_eq!(CaptureGeneration(5).next(), Some(CaptureGeneration(6)));
    assert_eq!(CaptureGeneration(u64::MAX).next(), None);
}

#[test]
fn capture_generation_is_armed() {
    assert!(!CaptureGeneration(0).is_armed());
    assert!(CaptureGeneration(1).is_armed());
}

// --- Deterministic replay (REQ-DET-001) ---

#[test]
fn deterministic_replay_same_events_same_states() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 2,
            settle: 1,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);

    let run1: Vec<_> = {
        let mut s = SchedulerState::initial();
        let mut results = vec![s];
        for _ in 0..4 {
            let t = scheduler_reduce(&s, &config, SchedulerEvent::AdmittedInput);
            s = t.new_state;
            results.push(s);
        }
        results
    };

    let run2: Vec<_> = {
        let mut s = SchedulerState::initial();
        let mut results = vec![s];
        for _ in 0..4 {
            let t = scheduler_reduce(&s, &config, SchedulerEvent::AdmittedInput);
            s = t.new_state;
            results.push(s);
        }
        results
    };

    assert_eq!(run1, run2);
}
