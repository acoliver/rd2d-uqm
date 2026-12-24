//! Validation of navigation, flight, collection and fight steps.

use super::validate::StepRequirements;
use super::{Action, NavigateToMoonStep, NavigateToOrbitStep, NavigateToPlanetStep, PatrolPolicy};
use crate::automation::error::AutomationError;

/// Validate a navigation or fight step and charge its bounded wait. Returns
/// `None` for other steps.
pub(super) fn validate_navigation_step(
    step: &Action,
    index: usize,
    path: &str,
    requirements: &mut StepRequirements,
) -> Option<Result<(), AutomationError>> {
    let checked = check_travel(step).or_else(|| check_activity(step))?;
    Some(match checked {
        Ok(max_ticks) => requirements.add_bounded_wait(max_ticks, index, path),
        Err(reason) => Err(AutomationError::step(path, index, reason)),
    })
}

fn require(met: bool, reason: &str) -> Result<(), String> {
    if met {
        Ok(())
    } else {
        Err(reason.to_string())
    }
}

/// The tick budget of a step that moves the flagship to a place.
fn check_travel(step: &Action) -> Option<Result<u64, String>> {
    Some(match step {
        Action::NavigateToMoon(navigation) => check_moon(navigation),
        Action::NavigateToOrbit(navigation) => check_orbit(navigation),
        Action::NavigateToPlanet(navigation) => check_planet(navigation),
        Action::NavigateToContact(step) => require(
            step.race < 25 && step.max_ticks != 0,
            "navigate_to_contact requires race 0..24 and positive max_ticks",
        )
        .map(|()| step.max_ticks),
        Action::FlyToStar(flight) => require(
            !flight.retreat_encounters || flight.encounter_response.is_none(),
            "flight retreat and encounter_response are mutually exclusive",
        )
        .and_then(|()| {
            require(
                flight.max_ticks != 0,
                "fly_to_star max_ticks must be positive",
            )
        })
        .map(|()| flight.max_ticks),
        Action::NavigateToHyperspace(navigation) => require(
            !navigation.retreat_encounters || navigation.encounter_response.is_none(),
            "departure retreat and encounter_response are mutually exclusive",
        )
        .and_then(|()| {
            require(
                navigation.max_ticks != 0,
                "navigate_to_hyperspace max_ticks must be positive",
            )
        })
        .map(|()| navigation.max_ticks),
        _ => return None,
    })
}

fn check_moon(navigation: &NavigateToMoonStep) -> Result<u64, String> {
    if navigation.planet > 8 || navigation.moon > 3 {
        return Err(format!(
            "navigate_to_moon target must be planet 0..=8 and moon 0..=3, got planet={} moon={}",
            navigation.planet, navigation.moon
        ));
    }
    require(
        navigation.max_ticks != 0,
        "navigate_to_moon max_ticks must be positive",
    )?;
    Ok(navigation.max_ticks)
}

fn check_orbit(navigation: &NavigateToOrbitStep) -> Result<u64, String> {
    require(
        navigation.planet <= 8 && navigation.max_ticks != 0,
        "navigate_to_orbit requires planet 0..=8 and positive max_ticks",
    )?;
    require(
        navigation.patrol_policy == PatrolPolicy::Stop || navigation.encounter_response.is_none(),
        "navigate_to_orbit must choose patrol_policy or encounter_response",
    )?;
    Ok(navigation.max_ticks)
}

fn check_planet(navigation: &NavigateToPlanetStep) -> Result<u64, String> {
    if navigation.planet > 8 {
        return Err(format!(
            "navigate_to_planet planet must be 0..=8, got {}",
            navigation.planet
        ));
    }
    require(
        navigation.max_ticks != 0,
        "navigate_to_planet max_ticks must be positive",
    )?;
    require(
        navigation.patrol_policy == PatrolPolicy::Stop || navigation.encounter_response.is_none(),
        "navigate_to_planet must choose patrol_policy or encounter_response",
    )?;
    Ok(navigation.max_ticks)
}

/// The tick budget of a step that acts where the flagship already is.
fn check_activity(step: &Action) -> Option<Result<u64, String>> {
    let (max_ticks, met, reason) = match step {
        Action::UseDevice(step) => (
            step.max_ticks,
            true,
            "use_device requires positive max_ticks",
        ),
        Action::CollectEnergyNode(step) => (
            step.max_ticks,
            true,
            "collect_energy_node requires positive max_ticks",
        ),
        Action::TurnFlagship(turn) => (
            turn.max_ticks,
            (1..=15).contains(&turn.facings),
            "turn_flagship requires facings 1..=15 and positive max_ticks",
        ),
        Action::CollectPlanetMinerals(collect) => (
            collect.max_ticks,
            collect.minimum_units != 0,
            "collect_planet_minerals requires positive minimum_units and max_ticks",
        ),
        Action::FightSamatra(fight) => (
            fight.max_ticks,
            true,
            "fight_samatra requires positive max_ticks",
        ),
        Action::FightBattle(fight)
        | Action::FightEncounter(fight)
        | Action::RetreatEncounter(fight) => (
            fight.max_ticks,
            true,
            "fight actions require positive max_ticks",
        ),
        _ => return None,
    };
    Some(require(met && max_ticks != 0, reason).map(|()| max_ticks))
}
