//! Flights to a star, including the encounters that interrupt them.

use super::*;
use crate::automation::{
    script::{MenuKey, PlayerKey},
    star_flight::{FlyToStarStep, Progress},
};

impl AutomationObserver {
    pub(super) fn service_star_flight(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        flight: &FlyToStarStep,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        if self.service_flight_encounter(world, inner, flight, event) {
            return event;
        }
        let progress =
            input_ffi::star_flight_progress(world, flight, &self.ui, inner.current.star_flight());
        let input = match &progress {
            Progress::Input(key) => *key,
            _ => None,
        };
        if !self.set_flight_keys(input) {
            self.reject_input(inner, "fly_to_star", -1, -1);
            return event;
        }
        match progress {
            Progress::Input(_) => event,
            Progress::Selected(label) => {
                self.write_trace_labeled(inner, label);
                event
            }
            Progress::Arrived(label) => {
                self.write_trace_labeled(inner, label);
                SchedulerEvent::NavigationReached
            }
            Progress::Failed(label) => {
                self.write_trace_labeled(inner, label);
                self.set_terminal(TerminalClass::SemanticMismatch);
                event
            }
        }
    }

    /// Service an encounter met on the way. Returns true while it holds up the flight.
    fn service_flight_encounter(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        flight: &FlyToStarStep,
        event: SchedulerEvent,
    ) -> bool {
        if let Some(phrase) = flight.encounter_response.as_deref() {
            if self.service_patrol_contact(world, inner, phrase) {
                inner.current.star_flight().resume_after_encounter();
                return true;
            }
        }
        if self.ui.encounter_menu_active() && !flight.target.is_arilou_home() {
            if !*inner.current.encounter_active() {
                let observation = input_ffi::fleet_fight_observation(world, &self.ui);
                self.write_trace_labeled(
                    inner,
                    format!(
                        "flight_encounter_started:crew={:?}:activity={}:escape_generation={}:position={:?}",
                        observation.flagship_crew,
                        observation.activity,
                        observation.escape_generation,
                        input_ffi::hyperspace_position(world)
                    ),
                );
            }
            *inner.current.encounter_active() = true;
        }
        if !*inner.current.encounter_active() {
            return false;
        }
        let result = if flight.retreat_encounters {
            self.service_fleet_retreat(world, inner, flight.max_ticks, event)
        } else {
            self.service_fleet_fight(world, inner, flight.max_ticks, event)
        };
        if result == SchedulerEvent::NavigationReached {
            *inner.current.encounter_active() = false;
            inner.current.star_flight().resume_after_encounter();
        }
        // A fleet win resumes the interrupted flight, not the next action.
        true
    }

    /// Release the ship controls and hold only `input` among the menu keys.
    fn set_flight_keys(&self, input: Option<MenuKey>) -> bool {
        [
            PlayerKey::Thrust,
            PlayerKey::Down,
            PlayerKey::Left,
            PlayerKey::Right,
            PlayerKey::Weapon,
            PlayerKey::Special,
            PlayerKey::Escape,
        ]
        .into_iter()
        .all(|key| self.inject_player_key(PlayerSlot::One.index(), i32::from(key.index()), 0))
            && MenuKey::ALL.into_iter().all(|key| {
                self.inject_menu_key(i32::from(key.index()), i32::from(input == Some(key)))
            })
    }
}
