    #[test]
    fn rejects_unknown_planet_side_outcome() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":50,"max_presentations":10,"max_wallclock_seconds":10},"steps":[{"action":"wait_for_planet_side_end","outcome":"exploded","max_ticks":10},{"action":"finish"}]}"#;
        assert!(parse_script(txt.as_bytes(), p()).is_err());
    }

    #[test]
    fn rejects_zero_max_ticks_for_planet_side_end() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":50,"max_presentations":10,"max_wallclock_seconds":10},"steps":[{"action":"wait_for_planet_side_end","outcome":"returned","max_ticks":0},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(validate_script(doc, p()).is_err());
    }

    #[test]
    fn planet_side_outcome_terminal_codes_are_distinct_and_never_running() {
        use uqm_engine::observe_port::planet_side::terminal;
        let codes = [
            PlanetSideOutcomeName::Returned.terminal_code(),
            PlanetSideOutcomeName::Destroyed.terminal_code(),
            PlanetSideOutcomeName::Aborted.terminal_code(),
        ];
        for (i, code) in codes.iter().enumerate() {
            assert_ne!(
                *code,
                terminal::RUNNING,
                "a waitable outcome must never match a running session"
            );
            for other in &codes[i + 1..] {
                assert_ne!(code, other, "outcome codes must be distinct");
            }
        }
    }

    #[test]
    fn rejects_zero_input_budget() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":0,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::InvalidValue { .. }));
    }

    #[test]
    fn rejects_zero_presentation_budget() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":0,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::InvalidValue { .. }
        ));
    }

    #[test]
    fn rejects_zero_wallclock_budget() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":0},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::InvalidValue { .. }
        ));
    }

    #[test]
    fn rejects_empty_steps() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::EmptySteps { .. }
        ));
    }

    #[test]
    fn melee_mutual_loss_fixture_has_no_state_grant_parameters() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"setup_melee_mutual_loss_fixture"},{"action":"finish"}]}"#;
        let doc = validate_script(parse_script(txt.as_bytes(), p()).unwrap(), p()).unwrap();
        assert!(matches!(
            doc.steps()[0],
            Action::SetupMeleeMutualLossFixture(_)
        ));
        let with_payload = txt.replace(
            "\"setup_melee_mutual_loss_fixture\"",
            "\"setup_melee_mutual_loss_fixture\",\"crew\":0",
        );
        assert!(matches!(
            parse_script(with_payload.as_bytes(), p()).unwrap_err(),
            AutomationError::UnknownField { .. }
        ));
    }

    // --- REQ-SCRIPT-003: closed action enum ---

    #[test]
    fn accepts_setup_planet_side_collision_fixture_action() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"setup_planet_side_collision_fixture"},{"action":"finish"}]}"#;
        let parsed = parse_script(txt.as_bytes(), p()).unwrap();
        let doc = validate_script(parsed, p()).unwrap();
        assert!(matches!(
            doc.steps()[0],
            Action::SetupPlanetSideCollisionFixture(_)
        ));
    }

    #[test]
    fn setup_planet_side_collision_fixture_denies_unknown_fields() {
        // The action is a unit: no payload fields are allowed.
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"setup_planet_side_collision_fixture","duplicate":1},{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(
            matches!(err, AutomationError::UnknownField { .. }),
            "a payload field on the unit fixture action must be an unknown field: {err}"
        );
    }

    #[test]
    fn rejects_unknown_action_tag() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"teleport"},{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("teleport"));
    }

    // --- REQ-SCRIPT-004: bounds, budget relationship, ordering ---

    #[test]
    fn rejects_tap_with_zero_hold() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":10,"max_presentations":10,"max_wallclock_seconds":60},"steps":[{"action":"tap_menu_key","key":"down","value":1,"hold":0,"settle":1},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::Step { step: 0, .. }));
        let msg = format!("{err}");
        assert!(msg.contains("hold must be positive"));
        assert_eq!(err.step_index(), Some(0));
    }

    #[test]
    fn rejects_set_menu_key_value_out_of_range() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"set_menu_key","key":"up","value":5},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::Step { step: 0, .. }));
        let msg = format!("{err}");
        assert!(msg.contains("0 or 1"));
    }

    #[test]
    fn player_key_step_accepts_only_players_one_and_two() {
        let legacy = serde_json::json!({"key": "weapon", "value": 1});
        let action: SetPlayerKeyStep = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(action.player, PlayerSlot::One);
        assert_eq!(serde_json::to_value(action).unwrap(), legacy);

        for (player, expected) in [(1, PlayerSlot::One), (2, PlayerSlot::Two)] {
            let action: TapPlayerKeyStep = serde_json::from_value(serde_json::json!({
                "key": "weapon", "value": 1, "hold": 3, "settle": 6, "player": player,
            }))
            .unwrap();
            assert_eq!(action.player, expected);
        }

        for player in [0, 3] {
            let invalid = serde_json::json!({"key": "weapon", "value": 1, "player": player});
            assert!(serde_json::from_value::<SetPlayerKeyStep>(invalid).is_err());
        }
    }

    #[test]
    fn accepts_sustained_player_control_input() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":20,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"tap_player_key","key":"thrust","value":1,"hold":10,"settle":1},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let validated = validate_script(doc, p()).unwrap();
        assert!(matches!(
            validated.steps()[0],
            Action::TapPlayerKey(TapPlayerKeyStep {
                key: PlayerKey::Thrust,
                value: 1,
                hold: 10,
                settle: 1,
                player: PlayerSlot::One
            })
        ));
    }

    #[test]
    fn rejects_unknown_player_control_key() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"set_player_key","key":"teleport","value":1},{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(err.to_string().contains("unknown player key 'teleport'"));
    }

    #[test]
    fn rejects_activity_equals_outside_mask() {
        // mask = 0x00FF, equals = 0x0100 -> equals & !mask = 0x0100 != 0
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_activity","mask":255,"equals":256},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::Step { step: 0, .. }));
        let msg = format!("{err}");
        assert!(msg.contains("outside mask"));
    }

    #[test]
    fn accepts_activity_equals_within_mask() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_activity","mask":61440,"equals":0},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(validate_script(doc, p()).is_ok());
    }

    #[test]
    fn rejects_planet_side_collision_assertion_all_zero() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_planet_side_collisions","mineral_pickups":0,"creature_hits":0,"seam_hits":0},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::Step { step: 0, .. }));
        let msg = format!("{err}");
        assert!(msg.contains("at least one"));
        assert!(msg.contains("mineral_pickups"));
        assert_eq!(err.step_index(), Some(0));
    }

    #[test]
    fn accepts_planet_side_collision_assertion_with_one_positive() {
        for action in [
            r#"{"action":"assert_planet_side_collisions","mineral_pickups":1}"#,
            r#"{"action":"assert_planet_side_collisions","creature_hits":1}"#,
            r#"{"action":"assert_planet_side_collisions","seam_hits":1}"#,
        ] {
            let txt = format!(
                "{{\"version\":1,\"name\":\"x\",\"budgets\":{{\"max_input_ticks\":3,\"max_presentations\":1,\"max_wallclock_seconds\":1}},\"steps\":[{action},{{\"action\":\"finish\"}}]}}"
            );
            let doc = parse_script(txt.as_bytes(), p()).unwrap();
            assert!(
                validate_script(doc, p()).is_ok(),
                "a single positive collision counter must be accepted: {action}"
            );
        }
    }

    #[test]
    fn rejects_early_or_non_last_finish() {
        // finish not last
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"},{"action":"wait_input_ticks","count":0}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::FinishSemantics { .. }));
        let msg = format!("{err}");
        assert!(msg.contains("last"));
    }

    #[test]
    fn rejects_no_finish() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"wait_input_ticks","count":0}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::FinishSemantics { .. }));
    }

    #[test]
    fn rejects_duplicate_finish() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::FinishSemantics { .. }));
        let msg = format!("{err}");
        assert!(msg.contains("2"));
    }

    // --- Inclusive-limit static lower bound ---

    #[test]
    fn rejects_required_callbacks_exceeding_inclusive_max() {
        // wait_input_ticks count=5 needs max_input_ticks >= 6 (5+1).
        // Set max_input_ticks = 5 -> admits only 4 callbacks -> reject.
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":5,"max_presentations":1,"max_wallclock_seconds":60},"steps":[{"action":"wait_input_ticks","count":5},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::InsufficientBudget { .. }));
        let msg = format!("{err}");
        assert!(msg.contains("max_input_ticks"));
    }

    #[test]
    fn accepts_required_callbacks_at_inclusive_boundary() {
        // wait count=5 plus Finish needs six admitted callbacks, so max=7.
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":7,"max_presentations":1,"max_wallclock_seconds":60},"steps":[{"action":"wait_input_ticks","count":5},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(validate_script(doc, p()).is_ok());
    }

    #[test]
    fn main_menu_readiness_is_event_driven_and_rejects_payload_fields() {
        let valid = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":123,"max_presentations":1,"max_wallclock_seconds":60},"steps":[{"action":"wait_for_main_menu_ready"},{"action":"finish"}]}"#;
        let document = parse_script(valid.as_bytes(), p()).unwrap();
        assert!(validate_script(document, p()).is_ok());

        let payload = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":60},"steps":[{"action":"wait_for_main_menu_ready","ticks":1},{"action":"finish"}]}"#;
        assert!(parse_script(payload.as_bytes(), p()).is_err());
    }

    #[test]
    fn wait_presentations_requires_positive_count_and_inclusive_budget() {
        let zero = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":3,"max_wallclock_seconds":60},"steps":[{"action":"wait_presentations","count":0},{"action":"finish"}]}"#;
        let doc = parse_script(zero.as_bytes(), p()).unwrap();
        assert!(format!("{}", validate_script(doc, p()).unwrap_err())
            .contains("wait_presentations count must be positive"));

        let too_tight = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":2,"max_wallclock_seconds":60},"steps":[{"action":"wait_presentations","count":2},{"action":"finish"}]}"#;
        let doc = parse_script(too_tight.as_bytes(), p()).unwrap();
        let error = validate_script(doc, p()).unwrap_err();
        assert!(matches!(error, AutomationError::InsufficientBudget { .. }));
        assert!(format!("{error}").contains("max_presentations"));

        let boundary = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":3,"max_wallclock_seconds":60},"steps":[{"action":"wait_presentations","count":2},{"action":"finish"}]}"#;
        let doc = parse_script(boundary.as_bytes(), p()).unwrap();
        assert!(validate_script(doc, p()).is_ok());
    }

    #[test]
    fn rejects_tap_total_exceeding_inclusive_max() {
        // tap hold=3 settle=2 needs max >= 6 (5+1). Set max=5 -> reject.
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":5,"max_presentations":1,"max_wallclock_seconds":60},"steps":[{"action":"tap_menu_key","key":"down","value":1,"hold":3,"settle":2},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::InsufficientBudget { .. }
        ));
    }

    #[test]
    fn linked_playable_script_uses_exact_menu_navigation_and_sustained_battle_input() {
        let bytes = include_bytes!("../../../../scripts/linked-playable-v1.json");
        let document = parse_script(bytes, "rust/scripts/linked-playable-v1.json").unwrap();
        let script = validate_script(document, "rust/scripts/linked-playable-v1.json").unwrap();

        assert!(matches!(
            script.steps().first(),
            Some(Action::WaitForMainMenuReady(_))
        ));
        assert_eq!(
            script.transitions(),
            &[
                MainMenuTransition::new(RestartMenuItem::NewGame, RestartMenuItem::LoadGame),
                MainMenuTransition::new(RestartMenuItem::LoadGame, RestartMenuItem::SuperMelee),
            ]
        );
        let menu_taps: Vec<&TapMenuKeyStep> = script
            .steps()
            .iter()
            .filter_map(|action| match action {
                Action::TapMenuKey(tap) => Some(tap),
                _ => None,
            })
            .collect();
        assert_eq!(menu_taps.len(), 4);
        assert!(menu_taps.iter().all(|tap| tap.hold == 1));

        let weapon = script
            .steps()
            .iter()
            .position(|action| {
                matches!(
                    action,
                    Action::TapPlayerKey(TapPlayerKeyStep {
                        key: PlayerKey::Weapon,
                        ..
                    })
                )
            })
            .unwrap();
        let battle_ready = script
            .steps()
            .iter()
            .position(|action| {
                matches!(
                    action,
                    Action::WaitForBattleFrames(WaitForBattleFramesStep { minimum: 1, .. })
                )
            })
            .unwrap();
        let battle_capture = script
            .steps()
            .iter()
            .position(|action| {
                matches!(
                    action,
                    Action::Capture(CaptureStep { label, .. }) if label == "linked-battle-start"
                )
            })
            .unwrap();
        assert!(weapon < battle_ready && battle_ready < battle_capture);

        assert!(script.budgets.max_presentations >= 301);
        assert!(script.steps.iter().any(|action| {
            matches!(
                action,
                Action::TapPlayerKey(TapPlayerKeyStep {
                    key: PlayerKey::Right,
                    hold: 300,
                    ..
                })
            )
        }));
        assert!(script.steps.iter().any(|action| {
            matches!(
                action,
                Action::AssertBattleFrames(BattleFramesAssertion { minimum: 300 })
            )
        }));
    }

    fn position_of(script: &ValidatedScript, matches: impl Fn(&Action) -> bool) -> usize {
        script.steps().iter().position(matches).unwrap()
    }

    fn count_steps(script: &ValidatedScript, matches: impl Fn(&Action) -> bool) -> usize {
        script.steps().iter().filter(|a| matches(a)).count()
    }

    fn load_save_script() -> ValidatedScript {
        let bytes = include_bytes!("../../../../scripts/load-save-v1.json");
        let document = parse_script(bytes, "rust/scripts/load-save-v1.json").unwrap();
        validate_script(document, "rust/scripts/load-save-v1.json").unwrap()
    }

    #[test]
    fn load_save_asserts_the_restored_position_only_after_choosing_load() {
        let script = load_save_script();

        let saved = position_of(&script, |a| {
            matches!(a, Action::RecordSavedHyperspacePosition(_))
        });
        let moved = position_of(&script, |a| {
            matches!(a, Action::AssertHyperspaceDisplacement(_))
        });
        let load_menu = position_of(
            &script,
            |a| matches!(a, Action::Capture(CaptureStep { label, .. }) if label == "menu-load-game"),
        );
        let restored = position_of(&script, |a| {
            matches!(a, Action::AssertHyperspacePositionRestored(_))
        });
        let resources = position_of(&script, |a| matches!(a, Action::AssertShipResources(_)));
        // The position is kept before the first save, the ship then moves by a
        // verified leg, and only after choosing Load does equality get asserted.
        assert!(saved < moved && moved < load_menu && load_menu < restored);
        assert!(restored < resources);
    }

    #[test]
    fn load_save_keeps_exactly_one_position_and_one_restore_assertion() {
        let script = load_save_script();

        // A restore can never be satisfied by a different record.
        assert_eq!(
            count_steps(&script, |a| matches!(
                a,
                Action::RecordSavedHyperspacePosition(_)
            )),
            1
        );
        assert_eq!(
            count_steps(&script, |a| matches!(
                a,
                Action::AssertHyperspacePositionRestored(_)
            )),
            1
        );
    }

    #[test]
    fn load_save_records_the_displacement_baseline_right_before_the_thrust_leg() {
        let script = load_save_script();

        let saved = position_of(&script, |a| {
            matches!(a, Action::RecordSavedHyperspacePosition(_))
        });
        let moved = position_of(&script, |a| {
            matches!(a, Action::AssertHyperspaceDisplacement(_))
        });
        // The displacement baseline is recorded after the save screens and
        // immediately before the thrust leg it measures.
        assert!(matches!(
            script.steps()[moved - 2],
            Action::RecordHyperspacePosition(_)
        ));
        assert!(matches!(script.steps()[moved - 1], Action::TapPlayerKey(_)));
        assert!(saved < moved - 2);
    }

    fn menu_key_run(script: &ValidatedScript, from: usize, keys: &[MenuKey]) -> bool {
        keys.iter().enumerate().all(|(offset, wanted)| {
            matches!(
                script.steps().get(from + offset),
                Some(Action::TapMenuKey(TapMenuKeyStep { key, .. })) if key == wanted
            )
        })
    }

    #[test]
    fn load_save_navigates_the_flagship_menu_the_way_the_game_does() {
        let bytes = include_bytes!("../../../../scripts/load-save-v1.json");
        let document = parse_script(bytes, "rust/scripts/load-save-v1.json").unwrap();
        let script = validate_script(document, "rust/scripts/load-save-v1.json").unwrap();
        let steps = script.steps();

        // Every Game-options visit from flight opens the flagship menu with
        // Cancel (cursor on STARMAP), reaches GAME with Up twice (PC menu wraps
        // through NAVIGATION), selects it with a one-tick tap and asserts it.
        let opens: Vec<usize> = (0..steps.len())
            .filter(|&at| {
                menu_key_run(
                    &script,
                    at,
                    &[MenuKey::Cancel, MenuKey::Up, MenuKey::Up, MenuKey::Select],
                )
            })
            .collect();
        assert_eq!(opens.len(), 2, "one visit before the saves, one for Load");
        for &open in &opens {
            assert!(matches!(steps[open + 4], Action::AssertGameOptions(_)));
        }
        // No visit uses Down to reach GAME, which would land on CARGO or later.
        assert!(!(0..steps.len()).any(|at| menu_key_run(
            &script,
            at,
            &[MenuKey::Cancel, MenuKey::Down, MenuKey::Down]
        )));

        // A completed save closes Game options back to the flagship menu with
        // GAME highlighted, so each save is followed by Select to reopen it and
        // an assertion that it is open. Leaving after the second save is
        // Cancel (to the flagship menu), Down (NAVIGATION), Select (flight),
        // and only then the displacement baseline and thrust leg.
        let moved = position_of(&script, |a| {
            matches!(a, Action::AssertHyperspaceDisplacement(_))
        });
        let leave = (0..moved)
            .rev()
            .find(|&at| {
                menu_key_run(
                    &script,
                    at,
                    &[MenuKey::Cancel, MenuKey::Down, MenuKey::Select],
                )
            })
            .expect("a Cancel, Down, Select return to flight before the thrust leg");
        assert!(opens[0] < leave);
        assert!(matches!(steps[leave - 1], Action::AssertGameOptions(_)));
        assert!(steps[leave + 3..moved]
            .iter()
            .any(|a| matches!(a, Action::AssertActivity(_))));
        assert!(!steps[leave + 3..moved]
            .iter()
            .any(|a| matches!(a, Action::TapMenuKey(_) | Action::AssertGameOptions(_))));

        // Load picks slot 0: the picker opens on the last used slot (1, the
        // second save), Up moves to slot 0 and Select loads it.
        let load_menu = position_of(
            &script,
            |a| matches!(a, Action::Capture(CaptureStep { label, .. }) if label == "menu-load-game"),
        );
        assert!(matches!(steps[opens[1] + 4], Action::AssertGameOptions(_)));
        assert!(menu_key_run(&script, opens[1] + 5, &[MenuKey::Down]));
        assert!(opens[1] + 6 == load_menu);
        let slot_zero = position_of(
            &script,
            |a| matches!(a, Action::Capture(CaptureStep { label, .. }) if label == "save-slot-0"),
        );
        assert!(menu_key_run(&script, slot_zero - 1, &[MenuKey::Up]));
        assert!(menu_key_run(&script, slot_zero + 1, &[MenuKey::Select]));
    }

    #[test]
    fn battle_proves_a_ship_was_destroyed_after_the_battle_started() {
        let bytes = include_bytes!("../../../../scripts/battle-v1.json");
        let document = parse_script(bytes, "rust/scripts/battle-v1.json").unwrap();
        let script = validate_script(document, "rust/scripts/battle-v1.json").unwrap();

        let frames = position_of(&script, |a| matches!(a, Action::AssertBattleFrames(_)));
        let loss = position_of(&script, |a| matches!(a, Action::WaitForBattleShipLoss(_)));
        let last_capture = position_of(
            &script,
            |a| matches!(a, Action::Capture(CaptureStep { label, .. }) if label == "battle-final"),
        );
        assert!(frames < loss && loss < last_capture);
        // The arena capture is taken once the frames prove a battle is being
        // drawn, not a fixed delay after Select, which can still show the
        // team selection screen.
        assert!(matches!(
            &script.steps()[frames + 1],
            Action::Capture(CaptureStep { label, .. }) if label == "super-melee-battle-start"
        ));
        let Action::WaitForBattleShipLoss(wait) = &script.steps()[loss] else {
            unreachable!()
        };
        assert_eq!(wait.minimum_ships, 1);
        assert!(wait.max_ticks <= script.budgets.max_input_ticks);
        // The player fights while it waits: weapon held down, released after.
        let fires = |value: u8| {
            script.steps().iter().position(|a| {
                matches!(a, Action::SetPlayerKey(SetPlayerKeyStep { key: PlayerKey::Weapon, value: v, .. }) if *v == value)
            })
        };
        assert!(fires(1).unwrap() < loss && loss < fires(0).unwrap());
    }

    #[test]
    fn rejects_a_ship_loss_wait_that_asks_for_no_loss_or_no_time() {
        for (minimum_ships, max_ticks) in [(0u32, 100u64), (1, 0)] {
            let txt = format!(
                r#"{{"version":1,"name":"x","budgets":{{"max_input_ticks":1000,"max_presentations":1000,"max_wallclock_seconds":10}},"steps":[{{"action":"wait_for_battle_ship_loss","minimum_ships":{minimum_ships},"max_ticks":{max_ticks}}},{{"action":"finish"}}]}}"#
            );
            let doc = parse_script(txt.as_bytes(), p()).unwrap();
            assert!(
                validate_script(doc, p()).is_err(),
                "{minimum_ships} {max_ticks}"
            );
        }
    }

    #[test]
    fn the_new_position_steps_take_no_payload() {
        for name in [
            "record_saved_hyperspace_position",
            "assert_hyperspace_position_restored",
        ] {
            let ok = format!(
                r#"{{"version":1,"name":"x","budgets":{{"max_input_ticks":1000,"max_presentations":1000,"max_wallclock_seconds":10}},"steps":[{{"action":"{name}"}},{{"action":"finish"}}]}}"#
            );
            let doc = parse_script(ok.as_bytes(), p()).unwrap();
            assert!(validate_script(doc, p()).is_ok(), "{name}");
            let extra = format!(
                r#"{{"version":1,"name":"x","budgets":{{"max_input_ticks":1000,"max_presentations":1000,"max_wallclock_seconds":10}},"steps":[{{"action":"{name}","tolerance":5}},{{"action":"finish"}}]}}"#
            );
            assert!(parse_script(extra.as_bytes(), p()).is_err(), "{name}");
        }
    }

    #[test]
    fn rejects_overflow_in_required_callback_sum() {
        // Two wait_input_ticks whose sum overflows u64.
        let txt = format!(
            r#"{{"version":1,"name":"x","budgets":{{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1}},"steps":[{{"action":"wait_input_ticks","count":{}}},{{"action":"wait_input_ticks","count":{}}},{{"action":"finish"}}]}}"#,
            u64::MAX,
            1u64
        );
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::ArithmeticOverflow { .. }));
    }

    // --- Labels ---

    #[test]
    fn rejects_empty_capture_label() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"capture","label":""},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::Step { step: 0, .. }));
    }

    #[test]
    fn rejects_label_with_path_separator() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"capture","label":"a/b"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::Step { step: 0, .. }
        ));
    }

    #[test]
    fn rejects_label_with_dotdot_traversal() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"capture","label":".."},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::Step { step: 0, .. }
        ));
    }

    #[test]
    fn rejects_label_with_dotdot_substring() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"capture","label":"a..b"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::Step { step: 0, .. }
        ));
    }

    #[test]
    fn rejects_label_with_control_char() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"capture","label":"a\nb"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::Step { step: 0, .. }
        ));
    }

    // --- REQ-SCRIPT-006: typed main-menu transition ---

    #[test]
    fn rejects_unknown_menu_item_in_transition() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_main_menu_transition","from":"NewGame","to":"Bogus"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::Step { step: 0, .. }));
        let msg = format!("{err}");
        assert!(msg.contains("Bogus"));
    }

    #[test]
    fn accepts_all_five_menu_items_in_transition() {
        for (name, item) in [
            ("NewGame", RestartMenuItem::NewGame),
            ("LoadGame", RestartMenuItem::LoadGame),
            ("SuperMelee", RestartMenuItem::SuperMelee),
            ("Setup", RestartMenuItem::Setup),
            ("Quit", RestartMenuItem::Quit),
        ] {
            let txt = format!(
                r#"{{"version":1,"name":"x","budgets":{{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1}},"steps":[{{"action":"assert_main_menu_transition","from":"NewGame","to":"{name}"}},{{"action":"finish"}}]}}"#
            );
            let doc = parse_script(txt.as_bytes(), p()).unwrap();
            let v = validate_script(doc, p()).unwrap();
            assert_eq!(v.transitions()[0].to, item);
        }
    }

    #[test]
    fn capture_step_does_not_emit_assertion_pass() {
        // REQ-SCRIPT-006: a capture/checkpoint cannot emit assertion pass.
        // We verify by confirming a script with only capture+finish has no
        // transitions (no assertion pass path).
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"capture","label":"ok"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let v = validate_script(doc, p()).unwrap();
        assert!(v.transitions().is_empty());
    }

    // --- duplicate keys ---

    #[test]
    fn rejects_duplicate_root_keys() {
        let txt = r#"{"version":1,"version":2,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnknownField { .. }));
    }

    #[test]
    fn rejects_duplicate_budget_keys() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnknownField { .. }));
    }

    // --- error path/step retention ---

    #[test]
    fn step_errors_retain_path_and_step_index() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"wait_input_ticks","count":0},{"action":"tap_menu_key","key":"down","value":1,"hold":0,"settle":1},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert_eq!(err.path(), Some("test.json"));
        assert_eq!(err.step_index(), Some(1));
        let msg = format!("{err}");
        assert!(msg.contains("test.json"));
        assert!(msg.contains("step 1"));
    }

    // --- label validation unit ---

    #[test]
    fn label_validation_table() {
        assert!(is_valid_label("start"));
        assert!(is_valid_label("before-down"));
        assert!(is_valid_label("frame_001"));
        assert!(!is_valid_label(""));
        assert!(!is_valid_label(".."));
        assert!(!is_valid_label("a/b"));
        assert!(!is_valid_label("a\\b"));
        assert!(!is_valid_label("a..b"));
        assert!(!is_valid_label("a\0b"));
    }

