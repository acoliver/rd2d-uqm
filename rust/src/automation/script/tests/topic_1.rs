    use super::*;

    const VALID_MINIMAL: &str = r#"{
        "version": 1,
        "name": "smoke",
        "budgets": {
            "max_input_ticks": 10,
            "max_presentations": 10,
            "max_wallclock_seconds": 60
        },
        "steps": [
            {"action": "wait_input_ticks", "count": 2},
            {"action": "capture", "label": "start"},
            {"action": "tap_menu_key", "key": "down", "value": 1, "hold": 1, "settle": 1},
            {"action": "assert_main_menu_transition", "from": "NewGame", "to": "LoadGame"},
            {"action": "assert_activity", "mask": 61440, "equals": 0},
            {"action": "finish"}
        ]
    }"#;

    fn p() -> &'static str {
        "test.json"
    }

    // --- REQ-SCRIPT-001: strict UTF-8/root parse ---

    #[test]
    fn contact_navigation_requires_a_real_species_and_positive_budget() {
        let script =
            validated_steps(r#"{"action":"navigate_to_contact","race":12,"max_ticks":100}"#)
                .unwrap();
        assert!(matches!(&script.steps()[0], Action::NavigateToContact(step) if step.race == 12));
        for bad in [
            r#"{"action":"navigate_to_contact","race":25,"max_ticks":100}"#,
            r#"{"action":"navigate_to_contact","race":12,"max_ticks":0}"#,
        ] {
            assert!(validated_steps(bad).is_err());
        }
    }

    #[test]
    fn departure_can_dismiss_patrols_with_an_explicit_offered_phrase() {
        let script = validated_steps(
            r#"{"action":"navigate_to_hyperspace","max_ticks":100,"encounter_response":"bye_before_space"}"#,
        ).unwrap();
        let encoded = serde_json::to_value(&script.steps()[0]).unwrap();
        assert_eq!(encoded["encounter_response"], "bye_before_space");
    }

    #[test]
    fn departure_retreat_is_opt_in_and_excludes_a_dialogue_response() {
        let source =
            r#"{"action":"navigate_to_hyperspace","max_ticks":100,"retreat_encounters":true}"#;
        let script = validated_steps(source).unwrap();
        assert_eq!(
            serde_json::to_value(&script.steps()[0]).unwrap()["retreat_encounters"],
            true
        );
        let default =
            validated_steps(r#"{"action":"navigate_to_hyperspace","max_ticks":100}"#).unwrap();
        assert_eq!(
            serde_json::to_value(&default.steps()[0]).unwrap()["retreat_encounters"],
            false
        );
        assert!(validated_steps(r#"{"action":"navigate_to_hyperspace","max_ticks":100,"retreat_encounters":true,"encounter_response":"bye"}"#).is_err());
    }

    #[test]
    fn body_patrol_policy_is_explicit_and_rejects_conflicting_responses() {
        for action in ["navigate_to_planet", "navigate_to_orbit"] {
            for (name, policy) in [
                ("stop", PatrolPolicy::Stop),
                ("fight", PatrolPolicy::Fight),
                ("retreat", PatrolPolicy::Retreat),
            ] {
                let source = format!(
                    r#"{{"action":"{action}","planet":0,"max_ticks":100,"patrol_policy":"{name}"}}"#
                );
                let script = validated_steps(&source).unwrap();
                let actual = match &script.steps()[0] {
                    Action::NavigateToPlanet(step) => step.patrol_policy,
                    Action::NavigateToOrbit(step) => step.patrol_policy,
                    _ => unreachable!(),
                };
                assert_eq!(actual, policy);
                if policy != PatrolPolicy::Stop {
                    let conflict = format!(
                        r#"{{"action":"{action}","planet":0,"max_ticks":100,"patrol_policy":"{name}","encounter_response":"bye"}}"#
                    );
                    assert!(validated_steps(&conflict).is_err());
                }
            }
            let source = format!(r#"{{"action":"{action}","planet":0,"max_ticks":100}}"#);
            let script = validated_steps(&source).unwrap();
            assert_eq!(
                serde_json::to_value(&script.steps()[0]).unwrap()["patrol_policy"],
                "stop"
            );
        }
    }

    #[test]
    fn navigation_patrol_phrases_are_explicit_and_opt_in() {
        let script = validated_steps(r#"{"action":"navigate_to_planet","planet":0,"max_ticks":100,"encounter_response":"neutral_bye_space"}"#).unwrap();
        assert!(
            matches!(&script.steps()[0], Action::NavigateToPlanet(step) if step.encounter_response.as_deref() == Some("neutral_bye_space"))
        );
        let script =
            validated_steps(r#"{"action":"navigate_to_orbit","planet":0,"max_ticks":100}"#)
                .unwrap();
        assert!(
            matches!(&script.steps()[0], Action::NavigateToOrbit(step) if step.encounter_response.is_none() && !step.stop_at_encounter)
        );
    }

    #[test]
    fn moon_navigation_accepts_an_encounter_response() {
        let script = validated_steps(r#"{"action":"navigate_to_moon","planet":1,"moon":2,"max_ticks":100,"encounter_response":"bye_ally"}"#).unwrap();
        assert!(
            matches!(&script.steps()[0], Action::NavigateToMoon(step) if step.encounter_response.as_deref() == Some("bye_ally"))
        );
        let script =
            validated_steps(r#"{"action":"navigate_to_moon","planet":1,"moon":2,"max_ticks":100}"#)
                .unwrap();
        assert!(
            matches!(&script.steps()[0], Action::NavigateToMoon(step) if step.encounter_response.is_none())
        );
    }

    #[test]
    fn rejects_non_utf8_bytes() {
        let bad = b"version\xFF";
        let err = parse_script(bad, p()).unwrap_err();
        assert!(matches!(err, AutomationError::NotUtf8 { .. }));
        assert_eq!(err.path(), Some("test.json"));
    }

    #[test]
    fn rejects_malformed_json() {
        let err = parse_script(b"{not json", p()).unwrap_err();
        assert!(matches!(err, AutomationError::InvalidJson { .. }));
    }

    #[test]
    fn rejects_unknown_root_field() {
        let txt = r#"{"version":1,"name":"x","extra":true,"budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;

        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnknownField { .. }));
        let msg = format!("{err}");
        assert!(msg.contains("extra"));
    }

    #[test]
    fn accepts_known_start_scene() {
        let txt = r#"{"version":1,"name":"probe","start_scene":"sol_probe_encounter","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        assert!(parse_script(txt.as_bytes(), p()).is_ok());
    }

    fn start_team_document(path: &str) -> String {
        format!(
            r#"{{"version":1,"name":"x","start_team":{{"path":"{path}"}},"budgets":{{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1}},"steps":[{{"action":"finish"}}]}}"#
        )
    }

    #[test]
    fn accepts_a_valid_start_team() {
        let txt = start_team_document("teams/Balanced Team 2.mle");
        let script = validate_script(parse_script(txt.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_eq!(
            script.start_team().map(|team| team.path.as_str()),
            Some("teams/Balanced Team 2.mle")
        );
        assert_eq!(
            script.start_team().map(|team| team.file_name()),
            Some("Balanced Team 2.mle".to_string())
        );
    }

    #[test]
    fn rejects_a_start_team_that_is_not_one_teams_mle_file() {
        for path in [
            "/tmp/Balanced.mle",
            "../teams/Balanced.mle",
            "teams/../teams/Balanced.mle",
            "teams/Balanced.sav",
            "saves/Balanced.mle",
            "teams/.hidden.mle",
            "teams/nested/Balanced.mle",
        ] {
            let txt = start_team_document(path);
            let err = validate_script(parse_script(txt.as_bytes(), p()).unwrap(), p()).unwrap_err();
            assert!(
                matches!(err, AutomationError::InvalidValue { field, .. } if field == "start_team"),
                "{path}: {err}"
            );
        }
    }

    #[test]
    fn rejects_unknown_fields_inside_start_team() {
        let txt = start_team_document("teams/Balanced.mle").replace(
            r#""start_team":{"path":"teams/Balanced.mle"}"#,
            r#""start_team":{"path":"teams/Balanced.mle","slot":1}"#,
        );
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnknownField { .. }), "{err}");
    }

    #[test]
    fn rejects_unknown_start_scene() {
        let txt = r#"{"version":1,"name":"probe","start_scene":"not_a_scene","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(format!("{err}").contains("not_a_scene"));
    }

    #[test]
    fn rejects_unknown_step_field() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"wait_input_ticks","count":0,"bogus":1},{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnknownField { .. }));
    }

    #[test]
    fn rejects_missing_required_field() {
        let txt = r#"{"version":1,"name":"x","steps":[{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(matches!(err, AutomationError::MissingField { .. }));
    }

    #[test]
    fn rejects_a_version_this_build_cannot_execute() {
        // A newer document may contain steps this build does not implement.
        // Accepting it would let a run claim to prove something it skipped.
        let txt = r#"{"version":3,"name":"x","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnsupportedVersion { .. }));
    }

    #[test]
    fn rejects_version_zero() {
        let txt = r#"{"version":0,"name":"x","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(matches!(err, AutomationError::UnsupportedVersion { .. }));
    }

    #[test]
    fn migrates_a_version_one_document_to_a_complete_identity() {
        // Version 1 declared no identity, so migration supplies it. The file
        // on disk is unchanged; what the run executes gains a seed and a
        // fixture so the bundle can record what was actually run.
        let txt = r#"{"version":1,"name":"legacy","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let script = validate_script(doc, p()).unwrap();
        assert_eq!(
            script.seed(),
            crate::automation::coordinator::AUTOMATION_SEED
        );
        assert_eq!(script.fixture(), "legacy");
        assert_eq!(script.resolved().scenario_version, CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn a_version_two_document_must_state_its_own_identity() {
        // Defaulting here would make an omission indistinguishable from a
        // deliberate zero, which is exactly what determinism must not blur.
        let missing_seed = r#"{"version":2,"name":"x","fixture":"f","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(missing_seed.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::MissingField { field: "seed", .. }
        ));

        let blank_fixture = r#"{"version":2,"name":"x","seed":7,"fixture":"  ","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(blank_fixture.as_bytes(), p()).unwrap();
        assert!(matches!(
            validate_script(doc, p()).unwrap_err(),
            AutomationError::MissingField {
                field: "fixture",
                ..
            }
        ));
    }

    #[test]
    fn accepts_a_version_two_document_and_keeps_its_identity() {
        let txt = r#"{"version":2,"name":"x","seed":42,"fixture":"iso","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let script = validate_script(doc, p()).unwrap();
        assert_eq!(script.seed(), 42);
        assert_eq!(script.fixture(), "iso");
    }

    #[test]
    fn replay_identity_binds_same_count_action_and_assertion_changes() {
        let base =
            validate_script(parse_script(VALID_MINIMAL.as_bytes(), p()).unwrap(), p()).unwrap();
        for (before, after) in [
            ("\"count\": 2", "\"count\": 1"),
            ("\"key\": \"down\"", "\"key\": \"up\""),
            ("\"equals\": 0", "\"equals\": 4096"),
        ] {
            let changed = VALID_MINIMAL.replace(before, after);
            assert_ne!(changed, VALID_MINIMAL);
            let other =
                validate_script(parse_script(changed.as_bytes(), p()).unwrap(), p()).unwrap();
            assert_eq!(base.steps().len(), other.steps().len());
            assert_ne!(
                base.resolved().replay_identity().unwrap(),
                other.resolved().replay_identity().unwrap()
            );
        }
    }

    #[test]
    fn replay_identity_binds_scene_and_effective_watchdog_budgets() {
        let mut doc = parse_script(VALID_MINIMAL.as_bytes(), p()).unwrap();
        let base = validate_script(doc.clone(), p()).unwrap().resolved();
        doc.start_scene = Some(AutomationScene::SolProbeEncounter);
        assert_ne!(
            base.replay_identity().unwrap(),
            validate_script(doc.clone(), p())
                .unwrap()
                .resolved()
                .replay_identity()
                .unwrap()
        );
        doc.start_scene = None;
        doc.budgets.max_startup_seconds = Some(1);
        assert_ne!(
            base.replay_identity().unwrap(),
            validate_script(doc.clone(), p())
                .unwrap()
                .resolved()
                .replay_identity()
                .unwrap()
        );
        doc.budgets.max_startup_seconds = None;
        doc.budgets.max_idle_seconds = Some(1);
        assert_ne!(
            base.replay_identity().unwrap(),
            validate_script(doc, p())
                .unwrap()
                .resolved()
                .replay_identity()
                .unwrap()
        );
    }

    #[test]
    fn replay_resolved_inconsistencies_fail_instead_of_hashing_placeholders() {
        let base = validate_script(parse_script(VALID_MINIMAL.as_bytes(), p()).unwrap(), p())
            .unwrap()
            .resolved();
        let mut wrong_count = base.clone();
        wrong_count.step_count += 1;
        assert!(wrong_count.replay_identity().is_err());
        let mut wrong_schema = base.clone();
        wrong_schema.schema = "uqm-resolved-scenario-v1".into();
        assert!(wrong_schema.replay_identity().is_err());
        let mut wrong_budget = base;
        wrong_budget.max_startup_seconds = 0;
        assert!(wrong_budget.replay_identity().is_err());
    }

    #[test]
    fn replay_serialization_roundtrips_repository_script_actions() {
        let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        let mut count = 0;
        for entry in std::fs::read_dir(scripts).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let doc = parse_script(&std::fs::read(&path).unwrap(), &path).unwrap();
            let roundtrip = parse_script(&serde_json::to_vec(&doc).unwrap(), &path).unwrap();
            assert_eq!(doc, roundtrip, "{}", path.display());
            let resolved = validate_script(doc, &path).unwrap().resolved();
            let decoded: ResolvedScenario =
                serde_json::from_slice(&serde_json::to_vec(&resolved).unwrap()).unwrap();
            assert_eq!(resolved, decoded);
            assert_eq!(
                resolved.replay_identity().unwrap(),
                decoded.replay_identity().unwrap()
            );
            count += 1;
        }
        assert!(count > 0);
    }

    #[test]
    fn replay_seed_rejects_values_the_rng_cannot_apply() {
        let mut doc = parse_script(VALID_MINIMAL.as_bytes(), p()).unwrap();
        doc.seed = Some(u64::from(u32::MAX) + 1);
        assert!(validate_script(doc, p()).is_err());
    }

    #[test]
    fn replay_legacy_seed_matches_the_existing_rng_default() {
        let script =
            validate_script(parse_script(VALID_MINIMAL.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_eq!(
            script.seed(),
            crate::automation::coordinator::AUTOMATION_SEED
        );
    }

    #[test]
    fn replay_identity_is_stable_and_separates_differing_runs() {
        let base = r#"{"version":2,"name":"x","seed":1,"fixture":"f","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let a = validate_script(parse_script(base.as_bytes(), p()).unwrap(), p()).unwrap();
        let b = validate_script(parse_script(base.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_eq!(
            a.resolved().replay_identity().unwrap(),
            b.resolved().replay_identity().unwrap(),
            "the same scenario must replay under the same identity"
        );

        let other_seed = base.replace(r#""seed":1"#, r#""seed":2"#);
        let c = validate_script(parse_script(other_seed.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_ne!(
            a.resolved().replay_identity().unwrap(),
            c.resolved().replay_identity().unwrap(),
            "a different seed is a different run"
        );

        let other_fixture = base.replace(r#""fixture":"f""#, r#""fixture":"g""#);
        let d = validate_script(parse_script(other_fixture.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_ne!(
            a.resolved().replay_identity().unwrap(),
            d.resolved().replay_identity().unwrap(),
            "a different fixture is a different run"
        );
    }

    #[test]
    fn a_migrated_document_replays_as_the_version_it_executes() {
        // The identity reflects what ran, not the bytes on disk, so a v1 file
        // and the equivalent v2 file describe the same run.
        let legacy = r#"{"version":1,"name":"same","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let explicit = r#"{"version":2,"name":"same","seed":1437213463,"fixture":"same","budgets":{"max_input_ticks":2,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"finish"}]}"#;
        let a = validate_script(parse_script(legacy.as_bytes(), p()).unwrap(), p()).unwrap();
        let b = validate_script(parse_script(explicit.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_eq!(
            a.resolved().replay_identity().unwrap(),
            b.resolved().replay_identity().unwrap()
        );
    }

    #[test]
    fn expect_quit_must_follow_a_select_tap_and_precede_finish() {
        let tap = |key: &str| {
            format!(r#"{{"action":"tap_menu_key","key":"{key}","value":1,"hold":1,"settle":1}}"#)
        };
        let script = |steps: String| {
            let txt = format!(
                r#"{{"version":1,"name":"q","budgets":{{"max_input_ticks":50,"max_presentations":10,"max_wallclock_seconds":1}},"steps":[{steps}]}}"#
            );
            validate_script(parse_script(txt.as_bytes(), "q.json").unwrap(), "q.json")
        };
        let quit = r#"{"action":"expect_quit"}"#;
        let finish = r#"{"action":"finish"}"#;
        assert!(script(format!("{},{quit},{finish}", tap("select"))).is_ok());
        for bad in [
            format!("{},{quit},{finish}", tap("down")),
            format!("{quit},{finish}"),
            format!("{},{quit},{},{finish}", tap("select"), tap("down")),
            format!("{},{quit},{quit},{finish}", tap("select")),
        ] {
            let error = script(bad.clone()).expect_err(&bad).to_string();
            assert!(
                error.contains("expect_quit must directly follow"),
                "{error}"
            );
        }
    }

    #[test]
    fn accepts_assert_mode_action() {
        let txt = r#"{"version":1,"name":"m","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_mode","mode":"battle"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let script = validate_script(doc, p()).unwrap();
        assert!(matches!(
            script.steps().first(),
            Some(Action::AssertMode(ModeAssertion {
                mode: crate::automation::mode::GameMode::Battle
            }))
        ));
    }

    #[test]
    fn rejects_an_unknown_mode_before_launch() {
        // An unknown mode must fail parsing, not at the moment the step runs.
        let txt = r#"{"version":1,"name":"m","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_mode","mode":"teleporting"},{"action":"finish"}]}"#;
        let error = parse_script(txt.as_bytes(), p()).unwrap_err();
        assert!(format!("{error}").contains("unknown mode"), "{error}");
    }

    #[test]
    fn accepts_assert_scene_action() {
        let txt = r#"{"version":1,"name":"probe","start_scene":"sol_probe_encounter","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"assert_scene","scene":"sol_probe_encounter"},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let script = validate_script(doc, p()).unwrap();
        assert!(matches!(
            script.steps().first(),
            Some(Action::AssertScene(SceneAssertion {
                scene: AutomationScene::SolProbeEncounter
            }))
        ));
    }

    #[test]
    fn accepts_valid_minimal_script() {
        let doc = parse_script(VALID_MINIMAL.as_bytes(), p()).unwrap();
        let v = validate_script(doc, p()).unwrap();
        assert_eq!(v.name(), "smoke");
        assert_eq!(v.steps().len(), 6);
        assert_eq!(v.transitions().len(), 1);
        assert_eq!(
            v.transitions()[0],
            MainMenuTransition::new(RestartMenuItem::NewGame, RestartMenuItem::LoadGame)
        );
    }

    #[test]
    fn accepts_real_gameplay_wait_and_moon_navigation_actions() {
        let txt = r#"{
            "version":1,
            "name":"real-path-actions",
            "budgets":{"max_input_ticks":95,"max_presentations":1,"max_wallclock_seconds":60},
            "steps":[
                {"action":"wait_for_communication_end","minimum_completions":1,"max_ticks":10},
                {"action":"wait_for_communication_replay","max_ticks":10},
                {"action":"select_communication_response","index":0,"max_ticks":10},
                {"action":"navigate_to_moon","planet":2,"moon":0,"max_ticks":10},
                {"action":"navigate_to_orbit","planet":3,"max_ticks":10},
                {"action":"wait_for_planet_side_start","max_ticks":10},
                {"action":"pick_battle_ship","max_ticks":10},
                {"action":"wait_for_battle_frames","minimum":1,"max_ticks":10},
                {"action":"wait_for_dispatch","encounter":2,"dialogue":2,"max_ticks":10},
                {"action":"finish"}
            ]
        }"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let script = validate_script(doc, p()).unwrap();
        assert!(matches!(
            script.steps(),
            [
                Action::WaitForCommunicationEnd(WaitForCommunicationEndStep {
                    minimum_completions: 1,
                    max_ticks: 10
                }),
                Action::WaitForCommunicationReplay(WaitForCommunicationReplayStep {
                    max_ticks: 10
                }),
                Action::SelectCommunicationResponse(SelectCommunicationResponseStep {
                    index: 0,
                    max_ticks: 10
                }),
                Action::NavigateToMoon(NavigateToMoonStep {
                    planet: 2,
                    moon: 0,
                    max_ticks: 10,
                    encounter_response: None,
                }),
                Action::NavigateToOrbit(NavigateToOrbitStep {
                    planet: 3,
                    max_ticks: 10,
                    stop_at_encounter: false,
                    encounter_response: None,
                    patrol_policy: PatrolPolicy::Stop,
                }),
                Action::WaitForPlanetSideStart(WaitForPlanetSideStartStep { max_ticks: 10 }),
                Action::PickBattleShip(PickBattleShipStep { max_ticks: 10 }),
                Action::WaitForBattleFrames(WaitForBattleFramesStep {
                    minimum: 1,
                    max_ticks: 10
                }),
                Action::WaitForDispatch(WaitForDispatchStep {
                    encounter: 2,
                    dialogue: 2,
                    max_ticks: 10
                }),
                Action::Finish
            ]
        ));
    }

    #[test]
    fn communication_response_wait_is_bounded_and_needs_a_positive_minimum() {
        let ok = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":9,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"wait_for_communication_responses","minimum":2,"max_ticks":6},{"action":"finish"}]}"#;
        let script = validate_script(parse_script(ok.as_bytes(), p()).unwrap(), p()).unwrap();
        assert_eq!(
            script.steps()[0],
            Action::WaitForCommunicationResponses(WaitForCommunicationResponsesStep {
                minimum: 2,
                max_ticks: 6
            })
        );
        // 6 ticks for the wait plus the finish callback need a max of 8; 7 is too small.
        let tight = ok.replace("\"max_input_ticks\":9", "\"max_input_ticks\":7");
        assert!(validate_script(parse_script(tight.as_bytes(), p()).unwrap(), p()).is_err());
        for (field, message) in [
            ("\"minimum\":0,\"max_ticks\":6", "minimum must be positive"),
            (
                "\"minimum\":2,\"max_ticks\":0",
                "max_ticks must be positive",
            ),
        ] {
            let bad = ok.replace("\"minimum\":2,\"max_ticks\":6", field);
            let err = validate_script(parse_script(bad.as_bytes(), p()).unwrap(), p()).unwrap_err();
            assert!(format!("{err}").contains(message), "{err}");
        }
        let unknown = ok.replace("\"minimum\":2", "\"minimum\":2,\"bogus\":1");
        assert!(parse_script(unknown.as_bytes(), p()).is_err());
    }

    #[test]
    fn rejects_zero_budgets_for_real_gameplay_waits() {
        for action in [
            r#"{"action":"wait_for_communication_end","minimum_completions":1,"max_ticks":0}"#,
            r#"{"action":"wait_for_communication_replay","max_ticks":0}"#,
            r#"{"action":"wait_for_communication_responses","minimum":1,"max_ticks":0}"#,
            r#"{"action":"select_communication_response","index":0,"max_ticks":0}"#,
            r#"{"action":"navigate_to_moon","planet":2,"moon":0,"max_ticks":0}"#,
            r#"{"action":"wait_for_dispatch","encounter":2,"dialogue":2,"max_ticks":0}"#,
            r#"{"action":"wait_for_battle_frames","minimum":1,"max_ticks":0}"#,
            r#"{"action":"pick_battle_ship","max_ticks":0}"#,
        ] {
            let txt = format!(
                "{{\"version\":1,\"name\":\"invalid\",\"budgets\":{{\"max_input_ticks\":2,\"max_presentations\":1,\"max_wallclock_seconds\":1}},\"steps\":[{action},{{\"action\":\"finish\"}}]}}"
            );
            let doc = parse_script(txt.as_bytes(), p()).unwrap();
            let err = validate_script(doc, p()).unwrap_err();
            assert!(format!("{err}").contains("max_ticks must be positive"));
        }
    }

    #[test]
    fn rejects_zero_battle_frame_wait_minimum() {
        let txt = r#"{"version":1,"name":"invalid","budgets":{"max_input_ticks":3,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"wait_for_battle_frames","minimum":0,"max_ticks":1},{"action":"finish"}]}"#;
        let doc = parse_script(txt.as_bytes(), p()).unwrap();
        let err = validate_script(doc, p()).unwrap_err();
        assert!(format!("{err}").contains("minimum must be positive"));
    }

    #[test]
    fn rejects_invalid_moon_navigation_indices() {
        for action in [
            r#"{"action":"navigate_to_moon","planet":9,"moon":0,"max_ticks":1}"#,
            r#"{"action":"navigate_to_moon","planet":2,"moon":4,"max_ticks":1}"#,
        ] {
            let txt = format!(
                "{{\"version\":1,\"name\":\"invalid\",\"budgets\":{{\"max_input_ticks\":3,\"max_presentations\":1,\"max_wallclock_seconds\":1}},\"steps\":[{action},{{\"action\":\"finish\"}}]}}"
            );
            let doc = parse_script(txt.as_bytes(), p()).unwrap();
            assert!(validate_script(doc, p()).is_err());
        }
    }
    // --- REQ-SCRIPT-005: typed six-key mappings ---

    #[test]
    fn ship_spin_script_uses_the_special_menu_control() {
        let native = include_bytes!("../../../../tests/fixtures/native/ship-spin-3do-v1.json");
        validate_script(parse_script(native, p()).unwrap(), p()).unwrap();
        let key = MenuKey::from_name("special").unwrap();
        assert_eq!(
            key.index(),
            uqm_engine::input::frames::KEY_MENU_SPECIAL as u8
        );
        assert_eq!(crate::automation::input::menu_key_to_index(key), 11);
        assert_eq!(MenuKey::from_index(11), Some(key));
    }

    #[test]
    fn ship_spin_fixture_selects_arilou_melee_index_and_video_resource() {
        use uqm_modes::supermelee::types::MeleeShip;
        let bytes = include_bytes!("../../../../tests/fixtures/native/ship-spin-3do-v1.json");
        let script = validate_script(parse_script(bytes, p()).unwrap(), p()).unwrap();
        let picker = script.steps().iter().position(|action| {
            matches!(action, Action::Capture(CaptureStep { label, .. }) if label == "arilou-picker-before-video")
        }).unwrap();
        let keys: Vec<_> = script.steps()[..picker]
            .iter()
            .filter_map(|action| match action {
                Action::TapMenuKey(tap) => Some(tap.key),
                _ => None,
            })
            .collect();
        assert!(keys.ends_with(&[
            MenuKey::Delete,
            MenuKey::Left,
            MenuKey::Select,
            MenuKey::Right
        ]));
        assert_eq!(MeleeShip::Androsynth as u8, 0);
        assert_eq!(MeleeShip::Arilou as u8, 1);
        let index = MeleeShip::Arilou as u8;
        let resource =
            format!("slides.spins.{index:02} = 3DOVID:addons/3dovideo/ships/ship{index:02}.duk:");
        let map = include_str!("../../../../../sc2/content/addons/3dovideo/3dovideo.rmp");
        assert!(map.lines().any(|line| line.starts_with(&resource)));
    }

    #[test]
    fn debug_key_script_reaches_the_real_controls_index() {
        let text = r#"{"version":1,"name":"debug-key","budgets":{"max_input_ticks":10,"max_presentations":10,"max_wallclock_seconds":10},"steps":[{"action":"tap_menu_key","key":"debug","value":1,"hold":1,"settle":1},{"action":"finish"}]}"#;
        let doc = parse_script(text.as_bytes(), p()).unwrap();
        validate_script(doc, p()).unwrap();
        let key = MenuKey::from_name("debug").unwrap();
        assert_eq!(key.index(), 3);
        assert_eq!(crate::automation::input::menu_key_to_index(key), 3);
        assert_eq!(MenuKey::from_index(3), Some(key));
        let native = include_bytes!("../../../../tests/fixtures/native/debug-key-owned-v1.json");
        validate_script(parse_script(native, p()).unwrap(), p()).unwrap();
    }

    #[test]
    fn menu_key_variants_indices_match_controls_h() {
        assert_eq!(MenuKey::Exit.index(), 1);
        assert_eq!(MenuKey::Up.index(), 5);
        assert_eq!(MenuKey::Down.index(), 6);
        assert_eq!(MenuKey::Left.index(), 7);
        assert_eq!(MenuKey::Right.index(), 8);
        assert_eq!(MenuKey::Select.index(), 9);
        assert_eq!(MenuKey::Cancel.index(), 10);
        assert_eq!(MenuKey::Delete.index(), 18);
    }

    #[test]
    fn menu_key_exhaustive_name_roundtrip() {
        for k in MenuKey::ALL {
            let name = k.name();
            assert_eq!(MenuKey::from_name(name), Some(k));
            assert_eq!(MenuKey::from_index(k.index()), Some(k));
        }
    }

    #[test]
    fn menu_key_rejects_unknown_names() {
        assert_eq!(MenuKey::from_name("up"), Some(MenuKey::Up));
        assert_eq!(MenuKey::from_name("UP"), None);
        assert_eq!(MenuKey::from_name("5"), None);
        assert_eq!(MenuKey::from_name("middle"), None);
        assert_eq!(MenuKey::from_name(""), None);
    }

    #[test]
    fn menu_key_rejects_numeric_or_out_of_range_indices() {
        assert_eq!(MenuKey::from_index(0), None);
        assert_eq!(MenuKey::from_index(2), None);
        assert_eq!(MenuKey::from_index(4), None);
        assert_eq!(MenuKey::from_index(12), None);
        assert_eq!(MenuKey::from_index(17), None);
        assert_eq!(MenuKey::from_index(19), None);
        assert_eq!(MenuKey::from_index(255), None);
        for i in 5..=10u8 {
            assert!(MenuKey::from_index(i).is_some());
        }
    }

    #[test]
    fn script_rejects_unknown_menu_key_string() {
        let txt = r#"{"version":1,"name":"x","budgets":{"max_input_ticks":1,"max_presentations":1,"max_wallclock_seconds":1},"steps":[{"action":"set_menu_key","key":"middle","value":1},{"action":"finish"}]}"#;
        let err = parse_script(txt.as_bytes(), p()).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("middle"), "should name the bad key: {msg}");
    }

    // --- REQ-SCRIPT-002: closed versioned root, positive budgets ---

    #[test]
    fn accepts_wait_for_planet_side_end_with_each_outcome() {
        for (name, expected) in [
            ("returned", PlanetSideOutcomeName::Returned),
            ("destroyed", PlanetSideOutcomeName::Destroyed),
            ("aborted", PlanetSideOutcomeName::Aborted),
        ] {
            let txt = format!(
                r#"{{"version":1,"name":"x","budgets":{{"max_input_ticks":50,"max_presentations":10,"max_wallclock_seconds":10}},"steps":[{{"action":"wait_for_planet_side_end","outcome":"{name}","max_ticks":10}},{{"action":"finish"}}]}}"#
            );
            let doc = parse_script(txt.as_bytes(), p()).unwrap();
            let script = validate_script(doc, p()).unwrap();
            assert_eq!(
                script.steps()[0],
                Action::WaitForPlanetSideEnd(WaitForPlanetSideEndStep {
                    outcome: expected,
                    max_ticks: 10
                })
            );
        }
    }

