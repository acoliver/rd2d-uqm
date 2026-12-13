//! Offline contract cover for the Metal S03a Beta Centauri transit-only
//! diagnostic (`tmp/rd2d/m3-s03a-beta-centauri-transit-01`).
//!
//! The diagnostic route is a derivation of the accepted fresh S02 route: the
//! same normal Load, the same entry predicates and seed, the same 3449 raw
//! entry fuel, an ordinary initial `navigate_to_hyperspace`, then the dogleg
//! Gamma Krueger 42 -> Beta Centauri 61 -> Sol 82 with the production
//! `retreat_encounters` policy on both flight legs. These tests pin that
//! derivation and the catalog facts it depends on without launching the game.
//!
//! They read the route JSON, the pinned S02 save and the shipped catalog.
//! Nothing here touches stock production scripts, sealed files or the
//! launcher harness, and no test writes anything.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use uqm_rust::automation::script::{parse_script, validate_script, Action};
use uqm_rust::automation::star_flight::StarTarget;

/// Repository root, derived from the manifest directory (`rust/`).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rust/ has a parent")
        .to_path_buf()
}

fn scratch_dir() -> PathBuf {
    repo_root()
        .join("tmp/rd2d/m3-s03a-beta-centauri-transit-01")
}

fn route_path() -> PathBuf {
    scratch_dir().join("campaign-s03a-beta-centauri-transit.json")
}

fn s02_save_path() -> PathBuf {
    repo_root()
        .join("tmp/rd2d/proof/run-20261206-192215-Clnxgq/config/save/uqmsave.01")
}

fn route_text() -> String {
    std::fs::read_to_string(route_path())
        .unwrap_or_else(|error| panic!("read transit route: {error}"))
}

#[test]
fn route_parses_and_validates_as_a_normal_load_transit_script() {
    let text = route_text();
    let document = parse_script(text.as_bytes(), route_path())
        .expect("the transit route must parse");
    let script = validate_script(document, route_path())
        .expect("the transit route must validate");
    assert_eq!(script.name(), "campaign-s03a-beta-centauri-transit");
    // The historical save lacked encounters and must never be used: the
    // route carries no embedded start_save; the harness stages the pinned
    // fresh S02 save via --save-file.
    assert!(
        script.start_save().is_none(),
        "the transit route must not embed a start_save"
    );
    assert_eq!(u32::from(script.seed()), 1437213464);
}

#[test]
fn route_keeps_the_accepted_entry_predicates_and_normal_departure() {
    let text = route_text();
    let document = parse_script(text.as_bytes(), route_path()).expect("parse");
    let script = validate_script(document, route_path()).expect("validate");
    let steps = script.steps();

    // The first assert_state must be the accepted S02 entry predicate, with
    // the verified 3449 raw entry fuel (not the stock 3457).
    let Action::AssertState(entry) = &steps[5] else {
        panic!("step 5 must be the entry assert_state, got {:?}", steps[5]);
    };
    let entry_fields: Vec<(&str, u32)> = entry
        .all
        .iter()
        .map(|predicate| (predicate.key(), predicate.value))
        .collect();
    for (key, value) in [
        ("story:CLEAR_SPINDLE_ON_SHIP", 1),
        ("story:PKUNK_MANNER", 3),
        ("escorts:count", 5),
        ("escorts:species:4", 4),
        ("escorts:species:2", 1),
        ("sis:crew", 46),
        ("sis:ru", 1464),
        ("sis:fuel", 3449),
        ("star:current", 42),
        ("activity", 4),
    ] {
        assert!(
            entry_fields.contains(&(key, value)),
            "entry predicate must keep {key}={value}; got {entry_fields:?}"
        );
    }

    // The initial departure is the ordinary plain navigate_to_hyperspace
    // (no retreat policy), exactly as the accepted retry ran it.
    let Action::NavigateToHyperspace(departure) = &steps[7] else {
        panic!("step 7 must be the initial navigate_to_hyperspace");
    };
    assert_eq!(departure.max_ticks, 6000);
    assert!(!departure.retreat_encounters);
    assert!(departure.encounter_response.is_none());
}

#[test]
fn route_dogleg_targets_beta_centauri_then_sol_with_retreat_policy() {
    let text = route_text();
    let document = parse_script(text.as_bytes(), route_path()).expect("parse");
    let script = validate_script(document, route_path()).expect("validate");
    let steps = script.steps();

    let flights: Vec<_> = steps
        .iter()
        .filter_map(|step| match step {
            Action::FlyToStar(flight) => Some(flight),
            _ => None,
        })
        .collect();
    assert_eq!(flights.len(), 2, "the dogleg has exactly two flight legs");

    let leg1 = &flights[0];
    assert_eq!(leg1.target.index(), 61);
    assert_eq!(leg1.max_ticks, 4000);
    assert!(leg1.retreat_encounters);
    assert!(leg1.encounter_response.is_none());

    let leg2 = &flights[1];
    assert_eq!(leg2.target.index(), 82);
    assert_eq!(leg2.max_ticks, 2500);
    assert!(leg2.retreat_encounters);
    assert!(leg2.encounter_response.is_none());

    // Between the legs sits one ordinary departure navigate_to_hyperspace.
    let departures: Vec<_> = steps
        .iter()
        .filter_map(|step| match step {
            Action::NavigateToHyperspace(step) => Some(step),
            _ => None,
        })
        .collect();
    assert_eq!(departures.len(), 2, "one departure per hyperspace entry");
    assert_eq!(departures[1].max_ticks, 6000);
    assert!(!departures[1].retreat_encounters);
}

#[test]
fn catalog_sixty_one_is_beta_centauri_and_eighty_two_is_sol() {
    // The dogleg's identity contract: catalog 61 resolves to Beta Centauri at
    // (1412, 905) and catalog 82 to Sol at (1752, 1450), through the same
    // name resolution the runtime uses.
    let beta = StarTarget::resolve("Beta Centauri").expect("Beta Centauri exists");
    assert_eq!(beta.index(), 61);
    assert_eq!(beta.coordinates(), (1412, 905));
    let sol = StarTarget::resolve("Sol").expect("Sol exists");
    assert_eq!(sol.index(), 82);
    assert_eq!(sol.coordinates(), (1752, 1450));
    // Numeric targets in the route resolve to the same catalog entries.
    assert_eq!(
        serde_json::from_str::<StarTarget>("61").unwrap(),
        beta
    );
    assert_eq!(serde_json::from_str::<StarTarget>("82").unwrap(), sol);
}

#[test]
fn pinned_s02_save_carries_the_verified_entry_state_and_encounters() {
    // The fresh S02 save is the only permitted source: it must decode, carry
    // 3449 raw fuel / 1464 RU / 46 crew, and contain the nine Ilwrath plus
    // one Pkunk encounter records that motivated the crowding hypothesis.
    // The historical save (no Enct chunk) is never referenced here.
    let bytes = std::fs::read(s02_save_path())
        .expect("read the pinned fresh S02 save");
    let save = uqm_save::decode::decode_save(&bytes)
        .expect("the pinned S02 save must decode as UMS v1");
    assert_eq!(save.summary.sis.fuel_on_board, 3449);
    assert_eq!(save.summary.sis.res_units, 1464);
    assert_eq!(save.summary.sis.crew_enlisted, 46);
    // Nine Ilwrath and one Pkunk encounter records. The saved `race_id` is
    // the ship-type id from races.h (ILWRATH_SHIP = 14, PKUNK_SHIP = 4),
    // the same encoding the entry predicate's escorts:species:N keys use.
    let ilwrath = save
        .encounters
        .iter()
        .filter(|entry| entry.race_id == uqm_engine::species::ship::ILWRATH_SHIP)
        .count();
    let pkunk = save
        .encounters
        .iter()
        .filter(|entry| entry.race_id == uqm_engine::species::ship::PKUNK_SHIP)
        .count();
    assert_eq!(ilwrath, 9, "fresh S02 carries nine Ilwrath encounter records");
    assert_eq!(pkunk, 1, "fresh S02 carries one Pkunk encounter record");
}