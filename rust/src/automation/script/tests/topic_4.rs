    #[test]
    fn wait_for_state_charges_its_bound_to_the_input_budget() {
        let step = r#"{"action":"wait_for_state","predicate":{"all":[{"key":"activity","op":"eq","value":4}]},"max_ticks":50}"#;
        let text = format!(
            r#"{{"version":1,"name":"r","budgets":{{"max_input_ticks":10,"max_presentations":4,"max_wallclock_seconds":1}},"steps":[{step},{{"action":"finish"}}]}}"#
        );
        assert!(validate_script(parse_script(text.as_bytes(), p()).unwrap(), p()).is_err());
    }

    #[test]
    fn assert_ship_resources_costs_one_input_callback_like_every_assertion() {
        // The assertion and `finish` are two callbacks, so a cap of 3 admits
        // exactly two and a cap of 2 admits one.
        let tight = r#"{"version":1,"name":"r","budgets":{"max_input_ticks":2,"max_presentations":4,"max_wallclock_seconds":1},"steps":[{"action":"assert_ship_resources","res_units":0},{"action":"finish"}]}"#;
        assert!(validate_script(parse_script(tight.as_bytes(), p()).unwrap(), p()).is_err());
        let roomy = tight.replace("\"max_input_ticks\":2", "\"max_input_ticks\":3");
        assert!(validate_script(parse_script(roomy.as_bytes(), p()).unwrap(), p()).is_ok());
    }

    // --- collect_planet_minerals / assert_ship_element ---

    fn validated_steps(steps: &str) -> Result<ValidatedScript, AutomationError> {
        let text = turn_script(steps);
        validate_script(parse_script(text.as_bytes(), "m.json").unwrap(), "m.json")
    }

    #[test]
    fn collect_planet_minerals_parses_the_category_by_name() {
        let script = validated_steps(
            r#"{"action":"collect_planet_minerals","category":"radioactive","minimum_units":1,"max_ticks":2400}"#,
        )
        .unwrap();
        assert_eq!(
            script.steps()[0],
            Action::CollectPlanetMinerals(CollectPlanetMineralsStep {
                category: ElementCategory::Radioactive,
                minimum_units: 1,
                max_ticks: 2400,
            })
        );
    }

    #[test]
    fn collect_planet_minerals_rejects_zero_bounds_unknown_categories_and_fields() {
        for bad in [
            r#"{"action":"collect_planet_minerals","category":"radioactive","minimum_units":0,"max_ticks":10}"#,
            r#"{"action":"collect_planet_minerals","category":"radioactive","minimum_units":1,"max_ticks":0}"#,
        ] {
            assert!(validated_steps(bad).is_err(), "{bad} must be rejected");
        }
        for bad in [
            r#"{"action":"collect_planet_minerals","category":"uranium","minimum_units":1,"max_ticks":10}"#,
            r#"{"action":"collect_planet_minerals","category":"Radioactive","minimum_units":1,"max_ticks":10}"#,
            r#"{"action":"collect_planet_minerals","category":6,"minimum_units":1,"max_ticks":10}"#,
            r#"{"action":"collect_planet_minerals","category":"radioactive","minimum_units":-1,"max_ticks":10}"#,
            r#"{"action":"collect_planet_minerals","category":"radioactive","minimum_units":1}"#,
            r#"{"action":"collect_planet_minerals","category":"radioactive","minimum_units":1,"max_ticks":10,"grant":5}"#,
        ] {
            let text = turn_script(bad);
            assert!(parse_script(text.as_bytes(), "m.json").is_err(), "{bad}");
        }
    }

    #[test]
    fn collect_planet_minerals_counts_against_the_input_budget() {
        let tight = r#"{"version":1,"name":"m","budgets":{"max_input_ticks":100,"max_presentations":4,"max_wallclock_seconds":1},"steps":[{"action":"collect_planet_minerals","category":"radioactive","minimum_units":1,"max_ticks":2400},{"action":"finish"}]}"#;
        assert!(validate_script(parse_script(tight.as_bytes(), p()).unwrap(), p()).is_err());
    }

    #[test]
    fn samatra_contract_rejects_missing_bound_unknown_phase_and_gameplay_writes() {
        for step in [
            r#"{"action":"fight_samatra","max_ticks":100,"until":"ready"}"#,
            r#"{"action":"fight_samatra","max_ticks":100,"until":"gate_open"}"#,
            r#"{"action":"fight_samatra","max_ticks":100}"#,
        ] {
            assert!(validated_steps(step).is_ok(), "{step}");
        }
        for step in [
            r#"{"action":"fight_samatra"}"#,
            r#"{"action":"fight_samatra","max_ticks":100,"until":"win"}"#,
            r#"{"action":"fight_samatra","max_ticks":100,"generators":0}"#,
        ] {
            let text = turn_script(step);
            assert!(parse_script(text.as_bytes(), "m.json").is_err(), "{step}");
        }
        assert!(validated_steps(r#"{"action":"fight_samatra","max_ticks":0}"#).is_err());
    }

    #[test]
    fn retreat_encounter_validates_its_closed_input_contract() {
        assert!(validated_steps(r#"{"action":"retreat_encounter","max_ticks":3000}"#).is_ok());
        assert!(validated_steps(r#"{"action":"retreat_encounter","max_ticks":0}"#).is_err());
        for bad in [
            r#"{"action":"retreat_encounter"}"#,
            r#"{"action":"retreat_encounter","max_ticks":10,"speed":3}"#,
        ] {
            let text = turn_script(bad);
            assert!(parse_script(text.as_bytes(), "m.json").is_err(), "{bad}");
        }
    }

    #[test]
    fn fight_encounter_validates_its_closed_input_contract() {
        assert!(validated_steps(r#"{"action":"fight_encounter","max_ticks":3000}"#).is_ok());
        assert!(validated_steps(r#"{"action":"fight_encounter","max_ticks":0}"#).is_err());
        for bad in [
            r#"{"action":"fight_encounter"}"#,
            r#"{"action":"fight_encounter","max_ticks":10,"speed":3}"#,
        ] {
            let text = turn_script(bad);
            assert!(parse_script(text.as_bytes(), "m.json").is_err(), "{bad}");
        }
    }

    #[test]
    fn fight_battle_parses_requires_positive_ticks_and_rejects_unknown_fields() {
        let script = validated_steps(r#"{"action":"fight_battle","max_ticks":3000}"#).unwrap();
        assert_eq!(
            script.steps()[0],
            Action::FightBattle(FightBattleStep { max_ticks: 3000 })
        );
        assert!(validated_steps(r#"{"action":"fight_battle","max_ticks":0}"#).is_err());
        for bad in [
            r#"{"action":"fight_battle"}"#,
            r#"{"action":"fight_battle","max_ticks":-1}"#,
            r#"{"action":"fight_battle","max_ticks":10,"ship":"avenger"}"#,
        ] {
            let text = turn_script(bad);
            assert!(parse_script(text.as_bytes(), "m.json").is_err(), "{bad}");
        }
    }

    #[test]
    fn fight_battle_counts_against_the_input_budget() {
        let tight = r#"{"version":1,"name":"m","budgets":{"max_input_ticks":100,"max_presentations":4,"max_wallclock_seconds":1},"steps":[{"action":"fight_battle","max_ticks":3000},{"action":"finish"}]}"#;
        assert!(validate_script(parse_script(tight.as_bytes(), p()).unwrap(), p()).is_err());
    }

    #[test]
    fn assert_ship_element_parses_and_requires_a_positive_minimum() {
        let script = validated_steps(
            r#"{"action":"assert_ship_element","category":"radioactive","minimum":1}"#,
        )
        .unwrap();
        assert_eq!(
            script.steps()[0],
            Action::AssertShipElement(ShipElementAssertion {
                category: ElementCategory::Radioactive,
                minimum: 1,
            })
        );
        assert!(validated_steps(
            r#"{"action":"assert_ship_element","category":"radioactive","minimum":0}"#
        )
        .is_err());
        for bad in [
            r#"{"action":"assert_ship_element","category":"plutonium","minimum":1}"#,
            r#"{"action":"assert_ship_element","minimum":1}"#,
            r#"{"action":"assert_ship_element","category":"exotic","minimum":1,"grant":1}"#,
        ] {
            let text = turn_script(bad);
            assert!(parse_script(text.as_bytes(), "m.json").is_err(), "{bad}");
        }
    }

    // --- capability contract ---

    #[test]
    fn capability_flags_match_build_contract() {
        assert_eq!(
            CAPABILITY_REQUIRED_FLAGS,
            &[
                "RUST_OWNS_MAIN",
                "USE_RUST_THREADS",
                "USE_RUST_GFX",
                "USE_RUST_COMM",
                "USE_RUST_RESTART",
            ]
        );
    }
