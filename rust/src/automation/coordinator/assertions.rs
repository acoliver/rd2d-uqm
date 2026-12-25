//! Runtime semantic assertions, checked against live production state.

use super::*;
use crate::automation::{
    flight_position,
    script::{ModeAssertion, PlanetSideCollisionAssertion},
    ship_element, ship_resources,
};

/// The trace label of an assertion: `Ok` when it held, `Err` when it did not.
type AssertionOutcome = Result<String, String>;

impl AutomationObserver {
    /// Check whatever the current step asserts. Returns true when the run ends here.
    pub(super) fn verify_runtime_assertions(
        &self,
        cx: &Cx<'_>,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
    ) -> bool {
        // Runtime semantic assertions are checked before allowing the pure
        // scheduler to advance their action.
        if self.verify_scene_assertion(inner) {
            return true;
        }
        let Some(action) = self.actions.get(inner.sched_state.step_index) else {
            return false;
        };
        let outcome = self
            .interface_assertion(world, inner, action)
            .or_else(|| self.flight_assertion(world, inner, action))
            .or_else(|| self.campaign_assertion(cx, world, action));
        match outcome {
            Some(Ok(label)) => {
                self.write_trace_labeled(inner, label);
                false
            }
            Some(Err(label)) => {
                self.write_trace_labeled(inner, label);
                self.set_terminal(TerminalClass::SemanticMismatch);
                true
            }
            None => false,
        }
    }

    fn live_mode(&self, world: &campaign_state::CampaignView) -> Result<mode::GameMode, String> {
        mode::require_live(world, &self.ui, self.scene.lock().active_scene())
    }

    fn interface_assertion(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        action: &Action,
    ) -> Option<AssertionOutcome> {
        let outcome = match action {
            Action::AssertMode(assertion) => self.mode_assertion(world, assertion),
            Action::AssertDispatch(assertion) => self
                .scene
                .lock()
                .verify_dispatch(assertion.encounter, assertion.dialogue)
                .map(|()| {
                    format!(
                        "dispatch_verified:encounter={}:dialogue={}",
                        assertion.encounter, assertion.dialogue
                    )
                })
                .map_err(|error| error.to_string()),
            Action::AssertGameOptions(_) => self
                .ui
                .verify_game_options_active()
                .map(|()| "game_options_active".to_string())
                .map_err(|error| error.to_string()),
            Action::AssertCommunicationResponses(assertion) => self
                .ui
                .verify_communication_responses(assertion.minimum)
                .map(|actual| format!("communication_responses_active:count={actual}")),
            Action::AssertBattleFrames(assertion) => self
                .battle
                .frames
                .assert_progress(assertion.minimum)
                .map(|actual| {
                    inner.verified_battle_frames = inner.verified_battle_frames.max(actual);
                    format!("battle_frames_verified:count={actual}")
                }),
            _ => return None,
        };
        Some(outcome)
    }

    fn mode_assertion(
        &self,
        world: &campaign_state::CampaignView,
        assertion: &ModeAssertion,
    ) -> AssertionOutcome {
        match self.live_mode(world) {
            Ok(observed) if observed == assertion.mode => {
                Ok(format!("mode_verified:{}", observed.name()))
            }
            Ok(observed) => Err(format!(
                "mode_mismatch:expected={}:observed={}",
                assertion.mode.name(),
                observed.name()
            )),
            // An observation that names no mode, or more than one, is
            // never resolved by picking a nearest match.
            Err(error) => Err(format!("mode_ambiguous:{error}")),
        }
    }

    fn flight_assertion(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        action: &Action,
    ) -> Option<AssertionOutcome> {
        let tracker = &mut inner.flight_position;
        let outcome = match action {
            Action::RecordHyperspacePosition(_) => tracker
                .record(self.live_mode(world), flight_position::live_position(world))
                .map(flight_position::recorded_trace_label),
            Action::AssertHyperspaceDisplacement(assertion) => tracker
                .assert_displacement(
                    self.live_mode(world),
                    flight_position::live_position(world),
                    assertion.minimum_logical_units,
                )
                .map(|proof| proof.trace_label()),
            Action::AssertHyperspaceStationary(assertion) => tracker
                .assert_stationary(
                    self.live_mode(world),
                    flight_position::live_position(world),
                    assertion.maximum_logical_units,
                )
                .map(|proof| proof.trace_label()),
            Action::RecordSavedHyperspacePosition(_) => tracker
                .record_saved(self.live_mode(world), flight_position::live_position(world))
                .map(flight_position::saved_trace_label),
            Action::AssertHyperspacePositionRestored(_) => tracker
                .assert_restored(self.live_mode(world), flight_position::live_position(world))
                .map(|(saved, observed)| flight_position::restored_trace_label(saved, observed)),
            _ => return None,
        };
        Some(outcome.map_err(|error| error.trace_label()))
    }

    fn campaign_assertion(
        &self,
        cx: &Cx<'_>,
        world: &campaign_state::CampaignView,
        action: &Action,
    ) -> Option<AssertionOutcome> {
        let outcome = match action {
            Action::AssertShipResources(assertion) => ship_resources::assert_ship_resources(
                self.live_mode(world),
                ship_resources::live_resources(world),
                *assertion,
            )
            .map(|proof| proof.trace_label())
            .map_err(|error| error.trace_label()),
            Action::AssertState(predicate) => {
                let evaluation = self.evaluate_state(cx, predicate, world);
                if evaluation.held {
                    Ok(evaluation.label("state_verified"))
                } else {
                    Err(evaluation.failure_label("state_mismatch", predicate))
                }
            }
            Action::AssertShipElement(assertion) => ship_element::assert_ship_element(
                self.live_mode(world),
                ship_element::live_amounts(world),
                *assertion,
            )
            .map(|proof| proof.trace_label())
            .map_err(|error| error.trace_label()),
            Action::AssertPlanetSideCollisions(assertion) => self.collision_assertion(assertion),
            _ => return None,
        };
        Some(outcome)
    }

    fn collision_assertion(&self, assertion: &PlanetSideCollisionAssertion) -> AssertionOutcome {
        let observation = self.planet_side.lock().observation;
        let actual = (
            observation.mineral_pickups,
            observation.creature_hits,
            observation.seam_hits,
        );
        if actual.0 >= assertion.mineral_pickups
            && actual.1 >= assertion.creature_hits
            && actual.2 >= assertion.seam_hits
        {
            Ok(format!(
                "planet_side_collisions_verified:mineral={}:creature_hits={}:seam={}",
                actual.0, actual.1, actual.2
            ))
        } else {
            Err(format!(
                "planet_side_collisions_failed:mineral={}≥{}:creature_hits={}≥{}:seam={}≥{}",
                actual.0,
                assertion.mineral_pickups,
                actual.1,
                assertion.creature_hits,
                actual.2,
                assertion.seam_hits
            ))
        }
    }
}
