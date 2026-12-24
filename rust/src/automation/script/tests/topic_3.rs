    #[test]
    fn every_checked_in_script_parses_and_validates() {
        let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        let mut paths: Vec<_> = std::fs::read_dir(&scripts)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        paths.sort();
        assert!(!paths.is_empty());
        for path in paths {
            let bytes = std::fs::read(&path).unwrap();
            let parsed = parse_script(&bytes, path.to_string_lossy().into_owned()).unwrap();
            validate_script(parsed, path.to_string_lossy().into_owned()).unwrap();
        }
    }

    /// #213: a fresh profile starts on the main menu with no save, so no
    /// checked-in script may assert hyperspace without first flying there.
    #[test]
    fn every_hyperspace_assertion_follows_a_real_departure() {
        let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        for entry in std::fs::read_dir(&scripts).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let label = path.to_string_lossy().into_owned();
            let script = validate_script(
                parse_script(&std::fs::read(&path).unwrap(), &label).unwrap(),
                &label,
            )
            .unwrap();
            if script.start_scene().is_some() {
                continue;
            }
            let steps = script.steps();
            let Some(first_hyperspace) = steps.iter().position(|step| {
                matches!(step, Action::AssertActivity(ActivityAssertion { mask, equals })
                    if mask & 0x00ff == 0x00ff && equals & 0x00ff == 3)
            }) else {
                continue;
            };
            assert!(
                steps[..first_hyperspace]
                    .iter()
                    .any(|step| matches!(step, Action::NavigateToHyperspace(_))),
                "{label} asserts hyperspace at step {first_hyperspace} without flying there"
            );
        }
    }

    fn checked_in_steps(name: &str) -> Vec<Action> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scripts")
            .join(format!("{name}.json"));
        let label = path.to_string_lossy().into_owned();
        validate_script(
            parse_script(&std::fs::read(&path).unwrap(), &label).unwrap(),
            &label,
        )
        .unwrap()
        .steps()
        .to_vec()
    }

    fn step_index(steps: &[Action], from: usize, predicate: impl Fn(&Action) -> bool) -> usize {
        from + steps[from..]
            .iter()
            .position(predicate)
            .expect("step present after the previous one")
    }

    /// With escorts aboard the full game shows the ship picker after the
    /// Ilwrath hail, and the battle frames only start once Select confirms it.
    #[test]
    fn alliance_scenario_picks_the_flagship_before_waiting_for_battle_frames() {
        let steps = checked_in_steps("real-sol-starbase-alliance");
        let battle_wait = step_index(&steps, 0, |step| {
            matches!(step, Action::WaitForBattleFrames(_))
        });
        let pick = step_index(&steps, 0, |step| matches!(step, Action::PickBattleShip(_)));
        assert_eq!(pick + 1, battle_wait);
        // The Ilwrath conversation ends into the battle; its completion must be
        // consumed before the post-battle conversation's response waits.
        assert!(matches!(
            steps[pick - 1],
            Action::WaitForCommunicationEnd(_)
        ));
        assert!(matches!(
            steps[pick - 2],
            Action::SelectCommunicationResponse(_)
        ));
    }

    /// The allied Commander talk (`starbas.c` `NormalStarbase` with
    /// `MOONBASE_ON_SHIP`) offers `have_minerals`, `need_info` and
    /// `goodbye_commander`; only the last one (`ByeBye`) ends the conversation.
    #[test]
    fn alliance_scenario_ends_the_allied_talk_with_goodbye() {
        let steps = checked_in_steps("real-sol-starbase-alliance");
        let menu = step_index(&steps, 0, |step| {
            matches!(
                step,
                Action::AssertMode(ModeAssertion {
                    mode: crate::automation::mode::GameMode::Starbase
                })
            )
        });
        assert!(matches!(
            steps[menu - 1],
            Action::WaitInputTicks(WaitInputTicksStep { count: 60 })
        ));
        assert!(matches!(
            steps[menu - 2],
            Action::WaitForCommunicationEnd(_)
        ));
        assert!(matches!(
            steps[menu - 3],
            Action::SelectCommunicationResponse(SelectCommunicationResponseStep { index: 2, .. })
        ));
        assert!(matches!(
            steps[menu - 4],
            Action::WaitForCommunicationResponses(WaitForCommunicationResponsesStep {
                minimum: 3,
                ..
            })
        ));
    }

    #[test]
    fn u14_commander_fixture_keeps_the_live_route_and_observed_nested_boundaries() {
        let steps = checked_in_steps("u14-commander-replay-summary");
        let route = checked_in_steps("comm-encounter-v1");
        assert_eq!(steps[..16], route[..16]);
        let boundary = |index: usize, key: &str, value| {
            let Action::WaitForState(wait) = &steps[index] else {
                panic!("expected observed boundary at {index}");
            };
            assert!(wait
                .predicate
                .all
                .iter()
                .any(|c| c.key() == key && c.value == value));
        };
        boundary(19, "comm:responses_ready", 1);
        assert!(matches!(&steps[20], Action::TapMenuKey(tap) if tap.key == MenuKey::Down));
        assert!(matches!(&steps[21], Action::TapMenuKey(tap) if tap.key == MenuKey::Left));
        assert!(matches!(&steps[22], Action::WaitForCommunicationReplay(_)));
        assert!(matches!(&steps[23], Action::TapMenuKey(tap) if tap.key == MenuKey::Cancel));
        boundary(24, "comm:replay_active", 0);
        boundary(25, "comm:responses_ready", 1);
        assert!(matches!(&steps[26], Action::TapMenuKey(tap) if tap.key == MenuKey::Cancel));
        boundary(27, "comm:summary_page_ready", 1);
        assert!(matches!(&steps[28], Action::TapMenuKey(tap) if tap.key == MenuKey::Right));
        boundary(29, "comm:summary_page_ready", 0);
        boundary(29, "comm:responses_ready", 1);
        assert_eq!(steps[30], Action::Finish);
        assert!(!steps[16..].iter().any(|action| matches!(
            action,
            Action::WaitInputTicks(_) | Action::WaitPresentations(_)
        )));
    }

    /// The scenario audit: a scenario whose name or domain claims a Starbase
    /// visit, a moon base pickup or a response choice must assert it.
    #[test]
    fn audited_scenarios_assert_what_they_claim() {
        use crate::automation::mode::GameMode;
        let starbase = |step: &Action| {
            matches!(
                step,
                Action::AssertMode(ModeAssertion {
                    mode: GameMode::Starbase
                })
            )
        };
        let orbit = |step: &Action| {
            matches!(
                step,
                Action::AssertMode(ModeAssertion {
                    mode: GameMode::Orbit
                })
            )
        };
        let resources = |step: &Action| {
            matches!(
                step,
                Action::AssertShipResources(ShipResourcesAssertion {
                    fuel_on_board: Some(896),
                    res_units: Some(2500),
                })
            )
        };
        let wait_responses =
            |step: &Action| matches!(step, Action::WaitForCommunicationResponses(_));
        let assert_responses =
            |step: &Action| matches!(step, Action::AssertCommunicationResponses(_));
        let returned = |step: &Action| {
            matches!(
                step,
                Action::WaitForPlanetSideEnd(WaitForPlanetSideEndStep {
                    outcome: PlanetSideOutcomeName::Returned,
                    ..
                })
            )
        };

        for name in ["comm-encounter-v1", "sol-probe-scene-v1"] {
            let steps = checked_in_steps(name);
            let wait = step_index(&steps, 0, wait_responses);
            step_index(&steps, wait, assert_responses);
        }
        {
            let steps = checked_in_steps("real-sol-starbase-alliance");
            let landing = step_index(&steps, 0, returned);
            let menu = step_index(&steps, landing, starbase);
            step_index(&steps, menu, resources);
        }
        // The downstream Starbase scenarios start from the alliance save, so
        // the Starbase menu is reached by loading it, not by a planet return.
        for name in [
            "real-sol-starbase-to-mars",
            "starbase-visit-v1",
            "probe-encounter-v3",
            "probe-encounter-v4",
        ] {
            let steps = checked_in_steps(name);
            let load = step_index(&steps, 0, |step| matches!(step, Action::AssertActivity(_)));
            let menu = step_index(&steps, load, starbase);
            step_index(&steps, menu, resources);
        }
        // The pickup is proved by the Commander paying for it: the moon base
        // scenario plays the allied chain, so the Luna return (the second
        // planet-side return, after Mercury) must be followed by the
        // interplanetary activity of the solar view (a live run observed the
        // solar view, not orbit, after the moon base pickup) and only then by
        // the Starbase menu.
        let moon = checked_in_steps("real-sol-starbase-alliance");
        let mercury_return = step_index(&moon, 0, returned);
        let luna_return = step_index(&moon, mercury_return + 1, returned);
        let back_in_solar = step_index(&moon, luna_return, |step| {
            matches!(step, Action::AssertActivity(_))
        });
        step_index(&moon, back_in_solar, starbase);
        // The Luna landing site is chosen by the cursor: with Up held for 19
        // ticks the lander lands at 728,68 where the Cancel presses launch it
        // (probe-encounter-v3, real-sol-starbase-to-mars). Without Up it lands
        // at 728,148 and never leaves.
        let site_up = step_index(&moon, 0, |step| {
            matches!(
                step,
                Action::SetMenuKey(SetMenuKeyStep {
                    key: MenuKey::Up,
                    value: 1,
                })
            )
        });
        let site_up_released = step_index(&moon, site_up, |step| {
            matches!(
                step,
                Action::SetMenuKey(SetMenuKeyStep {
                    key: MenuKey::Up,
                    value: 0,
                })
            )
        });
        let landing_site = step_index(&moon, site_up_released, |step| {
            matches!(
                step,
                Action::SelectPlanetMenu(SelectPlanetMenuStep {
                    phase: PlanetMenuPhaseName::LandingSite,
                    ..
                })
            )
        });
        assert!(landing_site > site_up_released);
        let mars = checked_in_steps("real-sol-starbase-to-mars");
        let docked = step_index(&mars, 0, starbase);
        // Orbit mode can already read true while the lander is on the ground,
        // so the departure must end the planet-side session before the assert.
        let takeoff_key = step_index(&mars, docked, |step| {
            matches!(
                step,
                Action::TapPlayerKey(TapPlayerKeyStep {
                    key: PlayerKey::Special,
                    ..
                })
            )
        });
        let landed_back = step_index(&mars, takeoff_key, returned);
        step_index(&mars, landed_back, orbit);

        // A response choice needs a conversation that offers a list, which
        // the one-way probe broadcast does not.
        let comm = checked_in_steps("comm-encounter-v1");
        let list = step_index(&comm, 0, assert_responses);
        let choice = step_index(&comm, list, |step| {
            matches!(step, Action::SelectCommunicationResponse(_))
        });
        step_index(&comm, choice, |step| {
            matches!(step, Action::WaitForCommunicationEnd(_))
        });

        // The opening presentation is skipped before gameplay. Once in flight,
        // Cancel opens the flagship menu, so the probe broadcast must end itself.
        let explore = checked_in_steps("explore-planet-v1");
        assert!(matches!(
            explore[2],
            Action::TapMenuKey(TapMenuKeyStep {
                key: MenuKey::Cancel,
                ..
            })
        ));
        let flight_started = step_index(&explore, 3, |step| {
            matches!(
                step,
                Action::AssertActivity(ActivityAssertion {
                    mask: 255,
                    equals: 4
                })
            )
        });
        let orbit_flight = step_index(&explore, flight_started, |step| {
            matches!(step, Action::NavigateToOrbit(_))
        });
        assert!(
            !explore[flight_started..orbit_flight]
                .iter()
                .any(|step| matches!(
                    step,
                    Action::TapMenuKey(TapMenuKeyStep {
                        key: MenuKey::Cancel,
                        ..
                    })
                )),
            "explore-planet-v1 must not pulse Cancel before the orbit flight"
        );
    }

    fn turn_script(steps: &str) -> String {
        format!(
            r#"{{"version":1,"name":"turn","budgets":{{"max_input_ticks":9000,"max_presentations":18000,"max_wallclock_seconds":60}},"steps":[{steps},{{"action":"finish"}}]}}"#
        )
    }

    fn validated_turn(steps: &str) -> Result<ValidatedScript, AutomationError> {
        let text = turn_script(steps);
        validate_script(
            parse_script(text.as_bytes(), "turn.json").unwrap(),
            "turn.json",
        )
    }

    #[test]
    fn turn_flagship_parses_both_directions_and_rejects_out_of_range_facings() {
        let script = validated_turn(
            r#"{"action":"turn_flagship","direction":"right","facings":4,"max_ticks":600},
               {"action":"turn_flagship","direction":"left","facings":15,"max_ticks":600}"#,
        )
        .unwrap();
        assert_eq!(
            script.steps()[0],
            Action::TurnFlagship(TurnFlagshipStep {
                direction: TurnDirection::Right,
                facings: 4,
                max_ticks: 600
            })
        );
        for bad in [
            r#"{"action":"turn_flagship","direction":"right","facings":0,"max_ticks":600}"#,
            r#"{"action":"turn_flagship","direction":"right","facings":16,"max_ticks":600}"#,
            r#"{"action":"turn_flagship","direction":"right","facings":4,"max_ticks":0}"#,
        ] {
            assert!(validated_turn(bad).is_err(), "{bad} must be rejected");
        }
        let unknown = turn_script(
            r#"{"action":"turn_flagship","direction":"up","facings":4,"max_ticks":600}"#,
        );
        assert!(parse_script(unknown.as_bytes(), "turn.json").is_err());
    }

    /// #213: the restart menu only reads input after its first frame is
    /// initialized. A fixed tick count races that startup, and a Select sent
    /// too early was only ever rescued by the production key-repeat clock.
    /// Every script that starts at the restart menu must wait for readiness
    /// before its first key. Start-scene scripts begin there too: a scene
    /// activates only after New Game is chosen (#213 amendment 7).
    #[test]
    fn every_restart_menu_script_waits_for_readiness_before_its_first_key() {
        let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        for entry in std::fs::read_dir(&scripts).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let label = path.to_string_lossy().into_owned();
            let script = validate_script(
                parse_script(&std::fs::read(&path).unwrap(), &label).unwrap(),
                &label,
            )
            .unwrap();
            let steps = script.steps();
            let Some(first_key) = steps
                .iter()
                .position(|step| matches!(step, Action::TapMenuKey(_) | Action::SetMenuKey(_)))
            else {
                continue;
            };
            assert!(
                steps[..first_key]
                    .iter()
                    .any(|step| matches!(step, Action::WaitForMainMenuReady(_))),
                "{label} presses a menu key at step {first_key} before the restart menu is ready"
            );
        }
    }

    /// #213 amendment 5: Rust-owned `main` presents twice per input callback
    /// (once when the frame wakes, once after the callback), measured at 2.00
    /// across the native suite. A scenario whose scripted waits and holds alone
    /// need more presentations than its cap would end in `presentation_timeout`
    /// before finishing.
    #[test]
    fn required_scenarios_budget_two_presentations_per_scripted_tick() {
        let scripts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        let required = crate::automation::suite::required_suite();
        assert!(!required.is_empty(), "no required scenarios");
        for name in required {
            let label = scripts
                .join(format!("{name}.json"))
                .to_string_lossy()
                .into_owned();
            let script = validate_script(
                parse_script(&std::fs::read(&label).unwrap(), &label).unwrap(),
                &label,
            )
            .unwrap();
            let scripted_ticks: u64 = script
                .steps()
                .iter()
                .map(|step| match step {
                    Action::WaitInputTicks(wait) => wait.count,
                    Action::TapMenuKey(tap) => tap.hold + tap.settle,
                    Action::TapPlayerKey(tap) => tap.hold + tap.settle,
                    _ => 0,
                })
                .sum();
            assert!(
                script.budgets().max_presentations >= 2 * scripted_ticks,
                "{name} caps presentations at {} but its scripted ticks ({scripted_ticks}) present about {}",
                script.budgets().max_presentations,
                2 * scripted_ticks
            );
        }
    }

    /// #213 amendment 8: with no key pressed the title splash waits its full
    /// three seconds before the restart menu is ready, servicing automation
    /// once per `ONE_SECOND / 40` pass, so the readiness wait must be charged
    /// those input callbacks plus the menu's first `DoInput` pass.
    #[test]
    fn main_menu_ready_wait_is_charged_the_splash_callbacks() {
        assert_eq!(SPLASH_WAIT_TICKS, 2520);
        assert_eq!(SPLASH_POLL_TICKS, 21);
        assert_eq!(SPLASH_SERVICED_CALLBACKS, 120);
        assert_eq!(MAIN_MENU_READY_MAX_INPUT_CALLBACKS, 121);
        // Readiness was observed at input tick 112 locally and 93 hosted.
        const { assert!(MAIN_MENU_READY_MAX_INPUT_CALLBACKS >= 112) };

        // The wait plus `finish` statically require 121 + 1 admitted
        // callbacks, so the inclusive limit must be at least 123.
        let script = |max_input_ticks: u64| {
            format!(
                r#"{{"version":1,"name":"splash-charge","budgets":{{"max_input_ticks":{max_input_ticks},"max_presentations":1000,"max_wallclock_seconds":60}},"steps":[{{"action":"wait_for_main_menu_ready"}},{{"action":"finish"}}]}}"#
            )
        };
        let validate = |max_input_ticks: u64| {
            validate_script(
                parse_script(script(max_input_ticks).as_bytes(), p()).unwrap(),
                p(),
            )
        };
        assert!(matches!(
            validate(122),
            Err(AutomationError::InsufficientBudget { .. })
        ));
        assert!(validate(123).is_ok());
    }

    #[test]
    fn setup_planet_side_collision_fixture_parses_and_validates_explicitly() {
        let txt = r#"{"version":1,"name":"fixture-162","budgets":{"max_input_ticks":36000,"max_presentations":36000,"max_wallclock_seconds":900},"steps":[{"action":"setup_planet_side_collision_fixture"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let validated = validate_script(doc, p()).unwrap();
        assert!(matches!(
            validated.steps()[0],
            Action::SetupPlanetSideCollisionFixture(_)
        ));
    }

    #[test]
    fn setup_planet_side_collision_fixture_still_needs_exactly_one_input_callback() {
        // Every action already counts one input callback, so the one-shot
        // fixture action counts exactly one on top of the base `finish`.
        // With this fixture action and the final finish, required admitted
        // input callbacks are 1 (fixture) + 1 (finish) and the
        // inclusive max_input_ticks must be at least 3.
        let too_tight = r#"{"version":1,"name":"fixture-162","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"setup_planet_side_collision_fixture"},{"action":"finish"}]}"#;
        let too_tight = parse_script(too_tight.as_bytes(), p()).unwrap();
        assert!(validate_script(too_tight, p()).is_err());

        // max_input_ticks=3 admits two callbacks, exactly enough.
        let roomy = r#"{"version":1,"name":"fixture-162","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"setup_planet_side_collision_fixture"},{"action":"finish"}]}"#;
        let roomy = validate_script(parse_script(roomy.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_eq!(roomy.steps().len(), 2);
    }

    // --- assert_ship_resources ---

    fn resource_script(step: &str) -> String {
        format!(
            r#"{{"version":1,"name":"r","budgets":{{"max_input_ticks":4,"max_presentations":4,"max_wallclock_seconds":1}},"steps":[{step},{{"action":"finish"}}]}}"#
        )
    }

    #[test]
    fn assert_ship_resources_parses_either_or_both_fields() {
        for (step, fuel, ru) in [
            (
                r#"{"action":"assert_ship_resources","fuel_on_board":6000,"res_units":1500}"#,
                Some(6000),
                Some(1500),
            ),
            (
                r#"{"action":"assert_ship_resources","fuel_on_board":1000}"#,
                Some(1000),
                None,
            ),
            (
                r#"{"action":"assert_ship_resources","res_units":0}"#,
                None,
                Some(0),
            ),
        ] {
            let text = resource_script(step);
            let validated =
                validate_script(parse_script(text.as_bytes(), p()).unwrap(), p()).unwrap();
            assert_eq!(
                validated.steps()[0],
                Action::AssertShipResources(ShipResourcesAssertion {
                    fuel_on_board: fuel,
                    res_units: ru,
                })
            );
        }
    }

    #[test]
    fn assert_ship_resources_with_nothing_to_check_is_rejected() {
        let text = resource_script(r#"{"action":"assert_ship_resources"}"#);
        let error = validate_script(parse_script(text.as_bytes(), p()).unwrap(), p()).unwrap_err();
        assert!(
            error.to_string().contains("assert_ship_resources"),
            "{error}"
        );
    }

    #[test]
    fn assert_ship_resources_rejects_unknown_negative_and_oversized_values() {
        for step in [
            r#"{"action":"assert_ship_resources","fuel_on_board":1,"grant":5}"#,
            r#"{"action":"assert_ship_resources","fuel_on_board":-1}"#,
            r#"{"action":"assert_ship_resources","res_units":4294967296}"#,
            r#"{"action":"assert_ship_resources","res_units":"2500"}"#,
        ] {
            let text = resource_script(step);
            assert!(parse_script(text.as_bytes(), p()).is_err(), "{step}");
        }
    }

    fn validated(step: &str) -> Result<ValidatedScript, AutomationError> {
        let text = resource_script(step);
        validate_script(parse_script(text.as_bytes(), p())?, p())
    }

    #[test]
    fn phrase_selection_requires_a_name_and_a_finite_positive_budget() {
        let script = validated(
            r#"{"action":"select_response","phrase":"we_will_transfer_now","max_ticks":2}"#,
        )
        .unwrap();
        assert!(
            matches!(&script.steps()[0], Action::SelectResponse(step) if step.phrase == "we_will_transfer_now")
        );
        for step in [
            r#"{"action":"select_response","phrase":"","max_ticks":2}"#,
            r#"{"action":"select_response","phrase":55,"max_ticks":2}"#,
            r#"{"action":"select_response","phrase":"x:y","max_ticks":2}"#,
            r#"{"action":"select_response","phrase":"x","max_ticks":0}"#,
            r#"{"action":"select_response","phrase":"x","max_ticks":2,"index":0}"#,
        ] {
            assert!(validated(step).is_err(), "{step}");
        }
    }

    #[test]
    fn star_flight_accepts_a_patrol_response_but_not_a_retreat_with_it() {
        assert!(validated(r#"{"action":"fly_to_star","target":"Delta Vulpeculae","max_ticks":2,"encounter_response":"bye_ally"}"#).is_ok());
        assert!(validated(r#"{"action":"fly_to_star","target":"Delta Vulpeculae","max_ticks":2,"encounter_response":"bye_ally","retreat_encounters":true}"#).is_err());
    }

    #[test]
    fn fly_to_star_parses_and_rejects_unknown_or_unbounded_targets() {
        let script =
            validated(r#"{"action":"fly_to_star","target":"Alpha Centauri","max_ticks":2}"#)
                .unwrap();
        assert!(matches!(script.steps()[0], Action::FlyToStar(_)));
        for step in [
            r#"{"action":"fly_to_star","target":"Alpha Nope","max_ticks":2}"#,
            r#"{"action":"fly_to_star","target":502,"max_ticks":2}"#,
            r#"{"action":"fly_to_star","target":"Sol","max_ticks":0}"#,
            r#"{"action":"fly_to_star","target":"Sol","max_ticks":2,"instant_move":true}"#,
        ] {
            assert!(validated(step).is_err(), "{step}");
        }
    }

    #[test]
    fn story_actions_validate_names_bounds_and_closed_shapes() {
        for step in [
            r#"{"action":"use_device","device":"clear_spindle","max_ticks":2}"#,
            r#"{"action":"collect_energy_node","max_ticks":2}"#,
        ] {
            assert!(validated(step).is_ok(), "{step}");
        }
        for step in [
            r#"{"action":"use_device","device":"utwig_bomb","max_ticks":2}"#,
            r#"{"action":"use_device","device":"clear_spindle","max_ticks":0}"#,
            r#"{"action":"use_device","device":"fake","max_ticks":2}"#,
            r#"{"action":"collect_energy_node","max_ticks":0}"#,
            r#"{"action":"collect_energy_node","max_ticks":10,"grant":true}"#,
        ] {
            assert!(validated(step).is_err(), "{step}");
        }
        let tight = r#"{"version":1,"name":"story","budgets":{"max_input_ticks":10,"max_presentations":100,"max_wallclock_seconds":1},"steps":[{"action":"collect_energy_node","max_ticks":100},{"action":"finish"}]}"#;
        assert!(validate_script(parse_script(tight.as_bytes(), p()).unwrap(), p()).is_err());
    }

    #[test]
    fn assert_state_parses_a_predicate_over_named_keys() {
        let script = validated(
            r#"{"action":"assert_state","all":[{"key":"story:STARBASE_AVAILABLE","op":"eq","value":1},{"key":"sis:fuel","op":"ge","value":896}]}"#,
        )
        .unwrap();
        let Action::AssertState(predicate) = &script.steps()[0] else {
            panic!("expected assert_state");
        };
        assert_eq!(predicate.all.len(), 2);
        assert_eq!(predicate.all[1].key(), "sis:fuel");
    }

    #[test]
    fn assert_state_rejects_unknown_keys_values_and_shapes_at_parse_time() {
        for step in [
            r#"{"action":"assert_state","all":[{"key":"story:NOT_A_BIT","op":"eq","value":1}]}"#,
            r#"{"action":"assert_state","all":[{"key":"sis:gold","op":"eq","value":1}]}"#,
            r#"{"action":"assert_state","all":[{"key":"story:MOONBASE_DESTROYED","op":"eq","value":2}]}"#,
            r#"{"action":"assert_state","all":[]}"#,
            r#"{"action":"assert_state","all":[{"key":"sis:fuel","op":"gt","value":1}]}"#,
            r#"{"action":"assert_state","all":[{"key":"sis:fuel","op":"eq","value":-1}]}"#,
            r#"{"action":"assert_state","all":[{"key":"sis:fuel","op":"eq","value":1}],"grant":1}"#,
            r#"{"action":"assert_state"}"#,
        ] {
            assert!(validated(step).is_err(), "{step}");
        }
    }

    #[test]
    fn wait_for_state_needs_a_valid_predicate_and_a_positive_bound() {
        let script = validated(
            r#"{"action":"wait_for_state","predicate":{"all":[{"key":"activity","op":"eq","value":4}]},"max_ticks":2}"#,
        )
        .unwrap();
        assert!(matches!(&script.steps()[0], Action::WaitForState(wait) if wait.max_ticks == 2));
        for step in [
            r#"{"action":"wait_for_state","predicate":{"all":[{"key":"activity","op":"eq","value":4}]},"max_ticks":0}"#,
            r#"{"action":"wait_for_state","predicate":{"all":[{"key":"nope","op":"eq","value":4}]},"max_ticks":5}"#,
            r#"{"action":"wait_for_state","predicate":{"all":[{"key":"activity","op":"eq","value":4}]}}"#,
        ] {
            assert!(validated(step).is_err(), "{step}");
        }
    }

    #[test]
    fn pkunk_waits_are_closed_read_only_and_budgeted() {
        for phase in ["dead", "restored"] {
            let step = format!(
                r#"{{"action":"wait_for_pkunk_rebirth","side":0,"phase":"{phase}","max_ticks":2}}"#
            );
            assert!(validated(&step).is_ok());
        }
        for step in [
            r#"{"action":"wait_for_pkunk_rebirth","side":0,"phase":"dead","max_ticks":50000}"#,
            r#"{"action":"wait_for_pkunk_rebirth","side":2,"phase":"dead","max_ticks":2}"#,
            r#"{"action":"wait_for_pkunk_rebirth","side":0,"phase":"spawned","max_ticks":2}"#,
            r#"{"action":"wait_for_pkunk_rebirth","side":0,"phase":"dead","max_ticks":0}"#,
            r#"{"action":"wait_for_pkunk_rebirth","side":0,"phase":"dead","max_ticks":2,"damage":8}"#,
        ] {
            assert!(validated(step).is_err(), "{step}");
        }
    }

    #[test]
    fn native_sis_plans_wait_for_flight_readiness_before_menu_input() {
        for source in [
            include_bytes!("../../../../native-scripts/sis-weapon-menu-cancel-v1.json").as_slice(),
            include_bytes!("../../../../native-scripts/sis-cancel-starmap-cancel-v1.json").as_slice(),
        ] {
            let script = validate_script(parse_script(source, p()).unwrap(), p()).unwrap();
            let stationary = script
                .steps()
                .iter()
                .position(|action| matches!(action, Action::AssertHyperspaceStationary(_)))
                .unwrap();
            assert!(matches!(
                script.steps()[stationary + 1],
                Action::RecordHyperspacePosition(_)
            ));
            let departed = script
                .steps()
                .iter()
                .position(|action| matches!(action, Action::NavigateToHyperspace(_)))
                .unwrap();
            let entry = script
                .steps()
                .iter()
                .enumerate()
                .skip(departed + 1)
                .find(|(_, action)| {
                    matches!(action, Action::TapMenuKey(_) | Action::TapPlayerKey(_))
                })
                .unwrap()
                .0;
            let wanted: crate::automation::campaign_state::StatePredicate = serde_json::from_str(
                r#"{"all":[{"key":"hyper:stopped","op":"eq","value":1},{"key":"hyper:ready","op":"eq","value":1}]}"#
            ).unwrap();
            assert!(script.steps()[departed + 1..entry].iter().any(|action| {
                matches!(action, Action::WaitForState(wait) if wait.predicate == wanted)
            }));
            assert!(
                crate::automation::native_checkpoint::NativeCheckpointPlan::derive(source, &script)
                    .is_ok()
            );
        }
    }

    #[test]
    fn native_pkunk_plan_never_runs_a_lifecycle_fixture() {
        let source = include_bytes!("../../../../native-scripts/native-pkunk-rebirth-v1.json");
        let script = validate_script(parse_script(source, p()).unwrap(), p()).unwrap();
        assert_eq!(script.seed(), 2);
        assert!(!script.steps().iter().any(|action| matches!(
            action,
            Action::RunParityFixture(_) | Action::RunParityCorpus(_) | Action::AssertParityFixture
        )));
        let phases: Vec<_> = script
            .steps()
            .iter()
            .filter_map(|action| match action {
                Action::WaitForPkunkRebirth(wait) => Some((wait.side, wait.phase)),
                _ => None,
            })
            .collect();
        assert_eq!(
            phases,
            [
                (0, super::super::pkunk_rebirth::Phase::Dead),
                (0, super::super::pkunk_rebirth::Phase::Restored)
            ]
        );
        assert!(
            crate::automation::native_checkpoint::NativeCheckpointPlan::derive(source, &script)
                .is_ok()
        );
    }

