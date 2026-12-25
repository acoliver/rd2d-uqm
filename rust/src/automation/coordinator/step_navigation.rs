//! Player controls for whichever navigation the current step is running.

use super::*;
use crate::automation::{
    input_ffi::{contact_snapshot, navigation_snapshot, NavigationSnapshot},
    navigation::{
        contact_reached, steer_moon_navigation, steer_moon_route, steer_toward_target,
        NavigationControl, NavigationObservation,
    },
    script::{NavigateToContactStep, NavigateToMoonStep, NavigateToPlanetStep, PatrolPolicy},
};

fn observation(snapshot: &NavigationSnapshot, ship_facing: u8) -> NavigationObservation {
    NavigationObservation {
        active: snapshot.active != 0,
        inner_planet: u8::try_from(snapshot.inner_planet).ok(),
        in_orbit: snapshot.in_orbit != 0,
        ship_x: snapshot.ship_x,
        ship_y: snapshot.ship_y,
        ship_facing,
        target_x: snapshot.target_x,
        target_y: snapshot.target_y,
        velocity_x: snapshot.velocity_x,
        velocity_y: snapshot.velocity_y,
        view_center_x: snapshot.view_center_x,
        view_center_y: snapshot.view_center_y,
        target_guard_active: false,
    }
}

impl AutomationObserver {
    /// Derive real player controls for whichever navigation the current step
    /// is running, and report arrival.
    pub(super) fn service_navigation(
        &self,
        cx: &Cx<'_>,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        let action = self.actions.get(inner.sched_state.step_index);
        if self.service_transit_encounter(world, inner, action, event) {
            return event;
        }
        let patrol_phrase = Self::patrol_phrase(action);
        if patrol_phrase.is_some_and(|phrase| self.service_patrol_contact(world, inner, phrase)) {
            return event;
        }
        let Some(action) = action else {
            return event;
        };
        match action {
            Action::NavigateToContact(step) => self.navigate_to_contact(world, inner, step, event),
            Action::NavigateToPlanet(step) => self.navigate_to_planet(world, inner, step, event),
            Action::NavigateToMoon(step) => self.navigate_to_moon(world, inner, step, event),
            Action::NavigateToOrbit(step) => {
                self.service_orbit_navigation(world, inner, step, event)
            }
            Action::UseDevice(step) => self.service_device(world, inner, *step, event),
            Action::CollectEnergyNode(step) => self.service_energy(world, inner, *step, event),
            Action::FlyToStar(flight) => self.service_star_flight(world, inner, flight, event),
            Action::NavigateToHyperspace(_) => {
                self.service_hyperspace_departure(world, inner, event)
            }
            Action::TurnFlagship(turn) => self.service_flagship_turn(world, inner, *turn, event),
            Action::CollectPlanetMinerals(collect) => {
                self.service_planet_minerals(inner, *collect, event)
            }
            Action::FightSamatra(fight) => {
                let observed = crate::automation::samatra::observe(cx);
                self.service_samatra(observed, world, inner, *fight, event)
            }
            Action::FightEncounter(fight) => {
                self.service_fleet_fight(world, inner, fight.max_ticks, event)
            }
            Action::RetreatEncounter(retreat) => {
                self.service_fleet_retreat(world, inner, retreat.max_ticks, event)
            }
            Action::FightBattle(fight) => {
                self.service_battle_fight(cx, world, inner, *fight, event)
            }
            _ => event,
        }
    }

    /// Service an encounter met in transit. Returns true while it holds up the navigation.
    fn service_transit_encounter(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        action: Option<&Action>,
        event: SchedulerEvent,
    ) -> bool {
        let Some(max_ticks) = Self::transit_budget(world, action) else {
            return false;
        };
        if self.ui.encounter_menu_active() {
            *inner.current.encounter_active() = true;
        }
        if !*inner.current.encounter_active() {
            return false;
        }
        let result = if Self::patrol_policy(action) == PatrolPolicy::Retreat {
            self.service_fleet_retreat(world, inner, max_ticks, event)
        } else {
            self.service_fleet_fight(world, inner, max_ticks, event)
        };
        if result == SchedulerEvent::NavigationReached {
            *inner.current.encounter_active() = false;
        }
        true
    }

    fn navigate_to_contact(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        step: &NavigateToContactStep,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        let preview = self.ui.encounter_menu_active();
        let conversation = self.ui.conversation_snapshot().active;
        let contact = preview || conversation;
        let control = match contact_snapshot(world, self.ui.solar_snapshot(), step.race) {
            Some((snapshot, same_view)) if !contact => {
                let steer = if same_view {
                    steer_moon_navigation
                } else {
                    steer_toward_target
                };
                steer(observation(&snapshot, snapshot.ship_facing as u8))
            }
            _ => NavigationControl::default(),
        };
        if !self.set_navigation_controls(control) {
            self.reject_input(inner, "navigate_to_contact", -1, -1);
            return event;
        }
        if !contact {
            return event;
        }
        let race = input_ffi::contact_race(world);
        if contact_reached(step.race, race, preview, conversation) {
            self.write_trace_labeled(inner, format!("contact_reached:race={}", step.race));
            SchedulerEvent::NavigationReached
        } else {
            self.write_trace_labeled(
                inner,
                format!("contact_wrong_race:want={}:actual={race:?}", step.race),
            );
            inner.sched_state.terminal = Some(TerminalOutcome::SemanticMismatch);
            event
        }
    }

    fn navigate_to_planet(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        navigation: &NavigateToPlanetStep,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        let planet = i32::from(navigation.planet);
        let snapshot = navigation_snapshot(world, self.ui.solar_snapshot(), planet, None);
        let reached = snapshot.active != 0 && snapshot.inner_planet == planet;
        let ship_facing = u8::try_from(snapshot.ship_facing).unwrap_or(0);
        let control = steer_toward_target(observation(&snapshot, ship_facing));
        let arrival = reached.then(|| format!("navigation_reached:planet={}", navigation.planet));
        self.steer_or_arrive(inner, control, arrival, event)
    }

    fn navigate_to_moon(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        navigation: &NavigateToMoonStep,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        let planet = i32::from(navigation.planet);
        let moon = i32::from(navigation.moon);
        let snapshot = navigation_snapshot(world, self.ui.solar_snapshot(), planet, Some(moon));
        // `enterOrbital` is the single production commitment point for a
        // moon: it sets InOrbit and repoints pOrbitalDesc at the moon.
        // The automation hook runs at the top of the next DoInput
        // iteration, before DoIpFlight consumes InOrbit, so this state is
        // observed exactly once per commitment. WaitIntersect must not be
        // consulted here: CheckIntersect assigns it the target's own
        // MAKE_WORD immediately before returning the descriptor that
        // triggers enterOrbital, so it always equals the target at this
        // instant.
        let reached_orbit = snapshot.active != 0
            && snapshot.in_orbit != 0
            && snapshot.inner_planet == planet
            && snapshot.orbital_moon == moon
            && snapshot.orbital_data_index == snapshot.target_data_index;
        let control = steer_moon_route(
            snapshot.moon_observation(navigation.planet, navigation.moon),
            navigation.planet,
            &snapshot.moon_obstacles[..snapshot.moon_obstacle_count],
        );
        self.trace_moon_navigation(inner, &snapshot);
        let arrival = reached_orbit.then(|| {
            format!(
                "navigation_reached:planet={}:moon={}:orbital_data={}:target_data={}",
                navigation.planet,
                navigation.moon,
                snapshot.orbital_data_index,
                snapshot.target_data_index
            )
        });
        self.steer_or_arrive(inner, control, arrival, event)
    }

    fn trace_moon_navigation(&self, inner: &CoordInner, snapshot: &NavigationSnapshot) {
        let ActionPhase::Navigating { remaining } = inner.sched_state.phase else {
            return;
        };
        if remaining % 250 != 0 {
            return;
        }
        self.write_trace_labeled(
            inner,
            format!(
                "moon_navigation_state:remaining={remaining}:active={}:in_ip_flight={}:in_orbit={}:wait_intersect={}:inner={}:moon={}:ship={},{}:target={},{}:orbital_data={}:target_data={}",
                snapshot.active,
                snapshot.in_ip_flight,
                snapshot.in_orbit,
                snapshot.wait_intersect,
                snapshot.inner_planet,
                snapshot.orbital_moon,
                snapshot.ship_x,
                snapshot.ship_y,
                snapshot.target_x,
                snapshot.target_y,
                snapshot.orbital_data_index,
                snapshot.target_data_index
            ),
        );
    }

    /// Keep steering, or release the controls and record `arrival` once there.
    fn steer_or_arrive(
        &self,
        inner: &mut CoordInner,
        control: NavigationControl,
        arrival: Option<String>,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        let control = if arrival.is_some() {
            NavigationControl::default()
        } else {
            control
        };
        if !self.set_navigation_controls(control) {
            self.reject_input(inner, "navigation", -1, -1);
            return event;
        }
        let Some(label) = arrival else {
            return event;
        };
        self.write_trace_labeled(inner, label);
        SchedulerEvent::NavigationReached
    }
}
