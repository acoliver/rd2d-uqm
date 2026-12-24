use super::*;

#[test]
fn explore_selects_new_game_without_moving_menu_focus() {
    let script = explore_script();
    assert_eq!(script.start_scene(), None);
    let config = cfg(script.steps());
    let mut state = SchedulerState::initial();
    let mut observed = Vec::new();
    for tick in 1..=60 {
        if tick == 31 {
            state = scheduler_reduce(&state, &config, SchedulerEvent::MainMenuReady).new_state;
        }
        let transition = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
        if let Some(key) = transition.effects.write_key {
            observed.push((tick, key.0, key.1));
        }
        if let Some(key) = transition.effects.release_key {
            observed.push((tick, key, 0));
        }
        state = transition.new_state;
    }
    assert_eq!(
        observed,
        vec![
            (31, MenuKey::Select, 1),
            (32, MenuKey::Select, 1),
            (33, MenuKey::Select, 1),
            (34, MenuKey::Select, 0),
            (45, MenuKey::Cancel, 1),
            (46, MenuKey::Cancel, 1),
            (47, MenuKey::Cancel, 1),
            (48, MenuKey::Cancel, 0),
        ],
        "new-game selection and intro-skip input must follow restart readiness"
    );
}

/// The explore scenario claims navigation, orbit and scan, so it must fly
/// from the opening interplanetary state to Mars, enter orbit, run the
/// auto scan from the planet menu and assert orbit mode afterwards. It
/// never leaves the solar system, so it asserts no hyperspace.
#[test]
fn explore_flies_to_mars_orbit_and_scans_with_real_menu_input() {
    use crate::automation::mode::GameMode;
    use crate::automation::script::{
        ModeAssertion, NavigateToOrbitStep, NavigateToPlanetStep, PlanetMenuPhaseName,
        SelectPlanetMenuStep,
    };
    let script = explore_script();
    let steps = script.steps();
    let position = |predicate: &dyn Fn(&Action) -> bool| {
        steps.iter().position(predicate).expect("step present")
    };
    let phase = |wanted: PlanetMenuPhaseName| {
        position(&|step| {
            matches!(step, Action::SelectPlanetMenu(SelectPlanetMenuStep { phase, .. })
                    if *phase == wanted)
        })
    };
    let interplanetary = position(&|step| {
        matches!(
            step,
            Action::AssertActivity(ActivityAssertion {
                mask: 255,
                equals: 4
            })
        )
    });
    let to_mars = position(&|step| {
        matches!(
            step,
            Action::NavigateToPlanet(NavigateToPlanetStep { planet: 3, .. })
        )
    });
    let to_orbit = position(&|step| {
        matches!(
            step,
            Action::NavigateToOrbit(NavigateToOrbitStep { planet: 3, .. })
        )
    });
    let orbit_menu = phase(PlanetMenuPhaseName::Orbit);
    let auto_scan = phase(PlanetMenuPhaseName::AutoScan);
    let dispatch = phase(PlanetMenuPhaseName::Dispatch);
    let orbit_modes: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| {
            matches!(
                step,
                Action::AssertMode(ModeAssertion {
                    mode: GameMode::Orbit
                })
            )
            .then_some(index)
        })
        .collect();
    assert!(interplanetary < to_mars);
    assert!(to_mars < to_orbit);
    assert!(to_orbit < orbit_menu);
    assert!(orbit_menu < auto_scan);
    assert!(auto_scan < dispatch);
    assert_eq!(
        orbit_modes.len(),
        2,
        "orbit asserted at the menu and after the scan"
    );
    assert!(orbit_menu < orbit_modes[0] && orbit_modes[0] < auto_scan);
    assert!(dispatch < orbit_modes[1]);
    let captures: Vec<&str> = steps
        .iter()
        .filter_map(|step| match step {
            Action::Capture(capture) => Some(capture.label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        captures,
        ["mars-reached", "mars-orbit-menu", "mars-orbit-scanned"]
    );
    assert!(!steps.iter().any(|step| matches!(
        step,
        Action::NavigateToHyperspace(_)
            | Action::TapMenuKey(TapMenuKeyStep {
                key: MenuKey::Down,
                ..
            })
            | Action::SetMenuKey(SetMenuKeyStep {
                key: MenuKey::Down,
                ..
            })
    )));
}

#[test]
fn hyperspace_departure_counts_down_and_fails_when_exhausted() {
    let actions = [
        Action::NavigateToHyperspace(NavigateToHyperspaceStep {
            retreat_encounters: false,
            max_ticks: 2,
            encounter_response: None,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let started = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    )
    .new_state;
    assert_eq!(started.phase, ActionPhase::Navigating { remaining: 1 });
    let reached = scheduler_reduce(&started, &config, SchedulerEvent::NavigationReached);
    assert_eq!(reached.new_state.step_index, 1);
    let last = scheduler_reduce(&started, &config, SchedulerEvent::AdmittedInput).new_state;
    assert_eq!(last.phase, ActionPhase::Navigating { remaining: 0 });
    let exhausted = scheduler_reduce(&last, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        exhausted.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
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

// --- Zero-wait chaining ---

#[test]
fn wait_zero_advances_immediately() {
    let actions = [
        Action::WaitInputTicks(WaitInputTicksStep { count: 0 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1);
    assert!(t.effects.is_empty());
}

// --- wait_input_ticks(n>0) consumes exactly n callbacks ---

#[test]
fn wait_n_consumes_n_callbacks() {
    let actions = [
        Action::WaitInputTicks(WaitInputTicksStep { count: 2 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // First input: consume one, count becomes 1
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 0); // still on step 0
    state = t.new_state;

    // Second input: count reaches 0, advance
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1); // advanced
}
#[test]
fn wait_presentations_counts_only_committed_presents() {
    let actions = [
        Action::WaitPresentations(WaitPresentationsStep { count: 2 }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    let armed = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        armed.new_state.phase,
        ActionPhase::WaitingPresentations { remaining: 2 }
    );
    state = armed.new_state;

    let unrelated_input = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        unrelated_input.new_state.phase,
        ActionPhase::WaitingPresentations { remaining: 2 }
    );
    state = unrelated_input.new_state;

    let first = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent {
            generation: CaptureGeneration(0),
        },
    );
    assert_eq!(
        first.new_state.phase,
        ActionPhase::WaitingPresentations { remaining: 1 }
    );
    assert!(first.effects.is_empty());
    state = first.new_state;

    let second = scheduler_reduce(
        &state,
        &config,
        SchedulerEvent::CommittedPresent {
            generation: CaptureGeneration(0),
        },
    );
    assert_eq!(second.new_state.step_index, 1);
    assert_eq!(second.effects.complete_presentation_wait, Some(2));
}

#[test]
fn wait_presentations_honors_native_acceptance_boundaries() {
    for count in [1, 120, 300] {
        let actions = [
            Action::WaitPresentations(WaitPresentationsStep { count }),
            Action::Finish,
        ];
        let config = cfg(&actions);
        let mut state = scheduler_reduce(
            &SchedulerState::initial(),
            &config,
            SchedulerEvent::AdmittedInput,
        )
        .new_state;

        for presentation in 1..count {
            let transition = scheduler_reduce(
                &state,
                &config,
                SchedulerEvent::CommittedPresent {
                    generation: CaptureGeneration(presentation),
                },
            );
            assert_eq!(transition.new_state.step_index, 0);
            assert_eq!(
                transition.new_state.phase,
                ActionPhase::WaitingPresentations {
                    remaining: count - presentation,
                }
            );
            assert_eq!(transition.effects.complete_presentation_wait, None);
            state = transition.new_state;
        }

        let final_presentation = scheduler_reduce(
            &state,
            &config,
            SchedulerEvent::CommittedPresent {
                generation: CaptureGeneration(count),
            },
        );
        assert_eq!(final_presentation.new_state.step_index, 1);
        assert_eq!(
            final_presentation.effects.complete_presentation_wait,
            Some(count)
        );
    }
}

// --- set_menu_key ---

#[test]
fn set_menu_key_writes_and_advances() {
    let actions = [
        Action::SetMenuKey(SetMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1);
    assert_eq!(t.effects.write_key, Some((MenuKey::Down, 1)));
}

#[test]
fn set_menu_key_normalizes_nonzero() {
    let actions = [
        Action::SetMenuKey(SetMenuKeyStep {
            key: MenuKey::Up,
            value: 5,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.write_key, Some((MenuKey::Up, 1)));
}

// --- Tap edge: hold=1, settle=0 ---

#[test]
fn tap_hold1_settle0() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 1,

            settle: 0,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // Input 1: Hold(1) → plan held value, commit to ReleasePending
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.write_key, Some((MenuKey::Down, 1)));
    assert_eq!(t.new_state.phase, ActionPhase::TapReleasePending);
    state = t.new_state;

    // Input 2: ReleasePending → plan release, advance (settle=0)
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.release_key, Some(MenuKey::Down));
    assert_eq!(t.new_state.step_index, 1);
}

#[test]
fn tap_player_key_holds_and_releases_gameplay_control() {
    let actions = [
        Action::TapPlayerKey(TapPlayerKeyStep {
            key: PlayerKey::Thrust,
            value: 1,
            hold: 2,
            settle: 0,
            player: PlayerSlot::One,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    let first = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        first.effects.write_player_key,
        Some((PlayerKey::Thrust, PlayerSlot::One, 1))
    );
    assert_eq!(
        first.new_state.phase,
        ActionPhase::TapHolding { remaining: 1 }
    );
    state = first.new_state;

    let second = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        second.effects.write_player_key,
        Some((PlayerKey::Thrust, PlayerSlot::One, 1))
    );
    assert_eq!(second.new_state.phase, ActionPhase::TapReleasePending);
    state = second.new_state;

    let release = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        release.effects.release_player_key,
        Some((PlayerKey::Thrust, PlayerSlot::One))
    );
    assert_eq!(release.new_state.step_index, 1);
}

/// A tap that names player two plans every write and the release for that
/// player; nothing in the hold silently rebinds to player one.
#[test]
fn tap_player_key_carries_the_step_player_through_hold_and_release() {
    let actions = [
        Action::TapPlayerKey(TapPlayerKeyStep {
            key: PlayerKey::Weapon,
            value: 1,
            hold: 2,
            settle: 1,
            player: PlayerSlot::Two,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    let press = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        press.effects.write_player_key,
        Some((PlayerKey::Weapon, PlayerSlot::Two, 1))
    );
    state = press.new_state;

    let hold = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        hold.effects.write_player_key,
        Some((PlayerKey::Weapon, PlayerSlot::Two, 1))
    );
    state = hold.new_state;

    let release = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        release.effects.release_player_key,
        Some((PlayerKey::Weapon, PlayerSlot::Two))
    );
}

/// `set_player_key` for player two plans one write for that player.
#[test]
fn set_player_key_names_player_two() {
    let actions = [
        Action::SetPlayerKey(SetPlayerKeyStep {
            key: PlayerKey::Special,
            value: 1,
            player: PlayerSlot::Two,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let transition = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        transition.effects.write_player_key,
        Some((PlayerKey::Special, PlayerSlot::Two, 1))
    );
}
/// Issue #214: a menu tap reaches `menu[]` and a player tap reaches the
/// ship's `key[]`. Neither routes through the other's effect for the
/// whole hold, release and settle.
#[test]
fn menu_and_player_taps_never_cross_input_classes() {
    let drive = |action: Action| {
        let actions = [action, Action::Finish];
        let config = cfg(&actions);
        let mut state = SchedulerState::initial();
        let mut effects = Vec::new();
        while state.step_index == 0 {
            let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
            effects.push(t.effects);
            state = t.new_state;
        }
        effects
    };
    let menu = drive(Action::TapMenuKey(TapMenuKeyStep {
        key: MenuKey::Up,
        value: 1,
        hold: 3,
        settle: 2,
    }));
    assert!(menu.iter().any(|e| e.write_key == Some((MenuKey::Up, 1))));
    assert!(menu
        .iter()
        .all(|e| e.write_player_key.is_none() && e.release_player_key.is_none()));

    let player = drive(Action::TapPlayerKey(TapPlayerKeyStep {
        key: PlayerKey::Thrust,
        value: 1,
        hold: 3,
        settle: 2,
        player: PlayerSlot::One,
    }));
    let writes = player
        .iter()
        .filter(|e| e.write_player_key == Some((PlayerKey::Thrust, PlayerSlot::One, 1)))
        .count();
    assert_eq!(writes, 3, "thrust is written on every held update");
    assert!(player
        .iter()
        .any(|e| { e.release_player_key == Some((PlayerKey::Thrust, PlayerSlot::One)) }));
    assert!(player
        .iter()
        .all(|e| e.write_key.is_none() && e.release_key.is_none()));
}

#[test]
fn ship_resources_assertion_advances_without_input_effects() {
    use crate::automation::script::ShipResourcesAssertion;
    let actions = [
        Action::AssertShipResources(ShipResourcesAssertion {
            fuel_on_board: Some(1000),
            res_units: Some(0),
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1);
    assert_eq!(t.effects, EffectPlan::none());
}

fn state_predicate() -> crate::automation::campaign_state::StatePredicate {
    serde_json::from_str(r#"{"all":[{"key":"sis:fuel","op":"eq","value":896}]}"#).unwrap()
}

#[test]
fn state_assertion_advances_without_input_effects() {
    let actions = [Action::AssertState(state_predicate()), Action::Finish];
    let config = cfg(&actions);
    let t = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(t.new_state.step_index, 1);
    assert_eq!(t.effects, EffectPlan::none());
}

#[test]
fn state_wait_advances_when_reached_and_expires_at_its_bound() {
    use crate::automation::script::WaitForStateStep;
    let actions = [
        Action::WaitForState(WaitForStateStep {
            predicate: state_predicate(),
            max_ticks: 2,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let first = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(
        first.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 1 }
    );
    let reached = scheduler_reduce(&first.new_state, &config, SchedulerEvent::ConditionReached);
    assert_eq!(reached.new_state.step_index, 1);

    let second = scheduler_reduce(&first.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        second.new_state.phase,
        ActionPhase::WaitingCondition { remaining: 0 }
    );
    let expired = scheduler_reduce(&second.new_state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(
        expired.new_state.terminal,
        Some(TerminalOutcome::SemanticMismatch)
    );
}

#[test]
fn ship_element_assertion_advances_without_input_effects() {
    use crate::automation::script::ShipElementAssertion;
    use uqm_modes::planet_side::cargo::ElementCategory;
    let actions = [
        Action::AssertShipElement(ShipElementAssertion {
            category: ElementCategory::Radioactive,
            minimum: 1,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1);
    assert_eq!(t.effects, EffectPlan::none());
}

#[test]
fn position_record_and_displacement_assertion_advance_without_input_effects() {
    use crate::automation::script::{
        HyperspaceDisplacementAssertion, RecordHyperspacePositionStep,
    };
    let actions = [
        Action::RecordHyperspacePosition(RecordHyperspacePositionStep {}),
        Action::AssertHyperspaceDisplacement(HyperspaceDisplacementAssertion {
            minimum_logical_units: 16,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    for expected in [1, 2] {
        let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
        assert_eq!(t.new_state.step_index, expected);
        assert_eq!(t.effects, EffectPlan::none());
        state = t.new_state;
    }
}

#[test]
fn saved_position_steps_advance_without_input_effects() {
    use crate::automation::script::{
        HyperspacePositionRestoredAssertion, RecordSavedHyperspacePositionStep,
    };
    let actions = [
        Action::RecordSavedHyperspacePosition(RecordSavedHyperspacePositionStep {}),
        Action::AssertHyperspacePositionRestored(HyperspacePositionRestoredAssertion {}),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    for expected in [1, 2] {
        let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
        assert_eq!(t.new_state.step_index, expected);
        assert_eq!(t.effects, EffectPlan::none());
        state = t.new_state;
    }
}

/// The production input loop turns a key that stays down into a repeat
/// pulse once half a second of wall-clock time has passed. A scripted tap
/// is one press, so every update after the first one only holds the key
/// and must say so, otherwise a slow host turns one tap into several.
#[test]
fn tap_marks_only_the_updates_after_the_press_as_held() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 3,
            settle: 0,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();
    let mut held = Vec::new();
    for _ in 0..4 {
        let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
        held.push((t.effects.write_key.is_some(), t.effects.held_repeat_key));
        state = t.new_state;
    }
    assert_eq!(
        held,
        [
            (true, None),
            (true, Some(MenuKey::Down)),
            (true, Some(MenuKey::Down)),
            (false, None),
        ]
    );
}

#[test]
fn single_update_tap_never_marks_a_held_repeat() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Select,
            value: 1,
            hold: 1,
            settle: 0,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let press = scheduler_reduce(
        &SchedulerState::initial(),
        &config,
        SchedulerEvent::AdmittedInput,
    );
    assert_eq!(press.effects.held_repeat_key, None);
}

// --- Tap edge: hold=1, settle=1 (no infinite loop) ---

#[test]
fn tap_hold1_settle1() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 1,
            settle: 1,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // Input 1: Hold(1) → ReleasePending
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.phase, ActionPhase::TapReleasePending);
    state = t.new_state;

    // Input 2: ReleasePending → Settle(1), release
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.release_key, Some(MenuKey::Down));
    assert_eq!(t.new_state.phase, ActionPhase::TapSettling { remaining: 1 });
    state = t.new_state;

    // Input 3: Settle(1) → advance
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.new_state.step_index, 1);
}

// --- Tap settle consumes exactly M callbacks ---

#[test]
fn tap_settle_consumes_exactly_m_callbacks() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 1,
            settle: 3,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // Input 1: Hold(1) → ReleasePending
    state = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput).new_state;

    // Input 2: ReleasePending → Settle(3)
    state = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput).new_state;
    assert_eq!(state.phase, ActionPhase::TapSettling { remaining: 3 });

    // Inputs 3-5: Settle(3) → Settle(2) → Settle(1) → advance
    assert_eq!(state.step_index, 0);
    state = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput).new_state;
    assert_eq!(state.phase, ActionPhase::TapSettling { remaining: 2 });
    state = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput).new_state;
    assert_eq!(state.phase, ActionPhase::TapSettling { remaining: 1 });
    state = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput).new_state;
    // After consuming exactly 3 settle callbacks, advance
    assert_eq!(state.step_index, 1);
}

// --- Tap edge: hold=3, settle=2 ---

#[test]
fn tap_hold3_settle2() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 3,
            settle: 2,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let mut state = SchedulerState::initial();

    // Input 1: enter TapHolding(2), plan held
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.write_key, Some((MenuKey::Down, 1)));
    assert_eq!(t.new_state.phase, ActionPhase::TapHolding { remaining: 2 });
    state = t.new_state;

    // Input 2: Hold(2) → Hold(1), plan held
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.write_key, Some((MenuKey::Down, 1)));
    assert_eq!(t.new_state.phase, ActionPhase::TapHolding { remaining: 1 });
    state = t.new_state;

    // Input 3: Hold(1) → ReleasePending, plan held
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.write_key, Some((MenuKey::Down, 1)));
    assert_eq!(t.new_state.phase, ActionPhase::TapReleasePending);
    state = t.new_state;

    // Input 4: ReleasePending → Settle(2), plan release
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert_eq!(t.effects.release_key, Some(MenuKey::Down));
    assert_eq!(t.new_state.phase, ActionPhase::TapSettling { remaining: 2 });
    state = t.new_state;

    // Input 5: Settle(2) → Settle(1)
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert!(t.effects.is_empty());
    assert_eq!(t.new_state.phase, ActionPhase::TapSettling { remaining: 1 });
    state = t.new_state;

    // Input 6: Settle(1) → advance
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    assert!(t.effects.is_empty());
    assert_eq!(t.new_state.step_index, 1);
}

// --- Tap preserves unowned controls ---

#[test]
fn tap_only_writes_owned_key() {
    let actions = [
        Action::TapMenuKey(TapMenuKeyStep {
            key: MenuKey::Down,
            value: 1,
            hold: 1,
            settle: 0,
        }),
        Action::Finish,
    ];
    let config = cfg(&actions);
    let state = SchedulerState::initial();
    let t = scheduler_reduce(&state, &config, SchedulerEvent::AdmittedInput);
    // Only Down is written, not Up/Left/Right/etc.
    assert_eq!(t.effects.write_key, Some((MenuKey::Down, 1)));
    assert!(t.effects.write_key != Some((MenuKey::Up, 1)));
}

// --- Capture arm + completion ---
