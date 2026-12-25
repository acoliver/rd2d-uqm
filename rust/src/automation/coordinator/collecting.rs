//! Lander trips that collect minerals and energy nodes.

use super::*;

impl AutomationObserver {
    /// Drive the planet-side lander toward the nearest deposit of the
    /// requested category until its hold carries the requested units.
    pub(super) fn service_planet_minerals(
        &self,
        inner: &mut CoordInner,
        collect: crate::automation::script::CollectPlanetMineralsStep,
        scheduler_event: SchedulerEvent,
    ) -> SchedulerEvent {
        use crate::automation::navigation::NavigationControl;

        let progress = inner
            .current
            .planet_minerals()
            .observe(&self.planet_snapshot(), &collect);
        match progress {
            Ok(CollectProgress::Steering(control)) => {
                if !self.set_navigation_controls(control) {
                    self.reject_input(inner, "collect_planet_minerals", -1, -1);
                }
                scheduler_event
            }
            Ok(CollectProgress::Complete(proof)) => {
                if !self.set_navigation_controls(NavigationControl::default()) {
                    self.reject_input(inner, "collect_planet_minerals", -1, -1);
                    return scheduler_event;
                }
                self.write_trace_labeled(inner, proof.trace_label());
                SchedulerEvent::NavigationReached
            }
            Err(error) => {
                if !self.set_navigation_controls(NavigationControl::default()) {
                    self.reject_input(inner, "collect_planet_minerals", -1, -1);
                    return scheduler_event;
                }
                self.write_trace_labeled(inner, error.trace_label(&collect));
                self.set_terminal(TerminalClass::SemanticMismatch);
                scheduler_event
            }
        }
    }

    pub(super) fn service_energy(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        step: crate::automation::story_actions::CollectEnergyNodeStep,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        use crate::automation::story_actions::{EnergyObservation, EnergyProgress, ARTIFACT_FLAGS};
        let trip = self.planet_side.lock().clone();
        let (nodes, retrieved) = (trip.energy_nodes, trip.energy_retrieved);
        let flags = ARTIFACT_FLAGS
            .iter()
            .map(|(key, _)| world.story_value(*key).map(u32::from))
            .collect::<Option<Vec<_>>>();
        let Some(flags) = flags else {
            self.set_terminal(TerminalClass::SemanticMismatch);
            return event;
        };
        let observation = EnergyObservation {
            report_active: *self.planet_side_report.lock(),
            lander: self.planet_snapshot(),
            nodes,
            retrieved,
            vault_unlocked: world.story_value(StoryKey::SHIP_VAULT_UNLOCKED) == Some(1),
            flags,
        };
        let progress = inner.current.energy().observe(step, &observation);
        let control = if let EnergyProgress::Steering(control) = &progress {
            *control
        } else {
            Default::default()
        };
        if !self.set_navigation_controls(control) {
            self.reject_input(inner, "collect_energy_node", -1, -1);
            return event;
        }
        match progress {
            EnergyProgress::DismissReport(pressed) => {
                if !self.inject_menu_key(
                    i32::from(crate::automation::script::MenuKey::Cancel.index()),
                    i32::from(pressed),
                ) {
                    self.reject_input(inner, "collect_energy_node", -1, -1);
                }
                event
            }
            EnergyProgress::Steering(_) => event,
            EnergyProgress::Complete(label) => {
                self.write_trace_labeled(inner, label);
                SchedulerEvent::NavigationReached
            }
            EnergyProgress::Failed(label) => {
                self.write_trace_labeled(inner, label);
                self.set_terminal(TerminalClass::SemanticMismatch);
                event
            }
        }
    }
}
