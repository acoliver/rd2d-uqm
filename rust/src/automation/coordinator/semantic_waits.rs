//! Waits on conversations, menus, dispatches and campaign state.

use super::*;
use crate::automation::{
    script::{
        MenuKey, PlanetMenuPhaseName, SelectCommunicationResponseStep, SelectPlanetMenuStep,
        SelectResponseStep, WaitForCommunicationEndStep, WaitForCommunicationResponsesStep,
        WaitForDispatchStep, WaitForStateStep,
    },
    ui_observation::PlanetMenuPhase,
};

impl AutomationObserver {
    /// Service whichever semantic wait the current step is blocked on.
    ///
    /// Each wait observes real production state and only then reports that its
    /// condition was reached; injected input never satisfies a wait.
    pub(super) fn service_semantic_waits(
        &self,
        cx: &Cx<'_>,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        released_semantic_select: bool,
        orbit_transition_pending: bool,
    ) -> SchedulerEvent {
        match self.actions.get(inner.sched_state.step_index) {
            Some(Action::WaitForCommunicationEnd(wait)) => {
                self.wait_for_communication_end(inner, wait)
            }
            Some(Action::WaitForCommunicationReplay(_)) => {
                self.wait_for_communication_replay(inner)
            }
            Some(Action::WaitForCommunicationResponses(wait)) => {
                self.wait_for_communication_responses(inner, wait)
            }
            Some(Action::SelectResponse(select)) => {
                self.select_response(inner, select, released_semantic_select)
            }
            Some(Action::SelectCommunicationResponse(select)) => {
                self.select_communication_response(inner, select, released_semantic_select)
            }
            Some(Action::SelectPlanetMenu(select)) => {
                let blocked = released_semantic_select || orbit_transition_pending;
                self.select_planet_menu(inner, select, blocked)
            }
            Some(Action::PickBattleShip(_)) => {
                self.pick_battle_ship(inner, released_semantic_select)
            }
            action => self.service_world_wait(cx, world, inner, action),
        }
    }

    fn service_world_wait(
        &self,
        cx: &Cx<'_>,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        action: Option<&Action>,
    ) -> SchedulerEvent {
        let event = SchedulerEvent::AdmittedInput;
        if let Some(result) = self.service_planet_side_wait(inner) {
            return self.record_planet_side_result(inner, result, event);
        }
        if let Some(result) = self.service_battle_wait(inner, world, event) {
            return result;
        }
        match action {
            Some(Action::WaitForState(wait)) => self.wait_for_state(cx, world, inner, wait),
            Some(Action::WaitForDispatch(wait)) => self.wait_for_dispatch(inner, wait),
            _ => event,
        }
    }

    fn wait_for_communication_end(
        &self,
        inner: &mut CoordInner,
        wait: &WaitForCommunicationEndStep,
    ) -> SchedulerEvent {
        let (active, completions) = self.ui.communication_lifecycle();
        let target = inner
            .consumed_communication_completions
            .saturating_add(wait.minimum_completions);
        if active || completions < target {
            return SchedulerEvent::AdmittedInput;
        }
        inner.consumed_communication_completions = completions;
        self.write_trace_labeled(
            inner,
            format!(
                "communication_completed:count={completions}:minimum={}",
                wait.minimum_completions
            ),
        );
        SchedulerEvent::ConditionReached
    }

    fn wait_for_communication_replay(&self, inner: &mut CoordInner) -> SchedulerEvent {
        let (generation, _) = self.ui.communication_replay_observation();
        if !consume_new_generation(&mut inner.consumed_replay_generation, generation) {
            return SchedulerEvent::AdmittedInput;
        }
        self.write_trace_labeled(
            inner,
            format!("communication_replay_active:generation={generation}"),
        );
        SchedulerEvent::ConditionReached
    }

    fn wait_for_communication_responses(
        &self,
        inner: &mut CoordInner,
        wait: &WaitForCommunicationResponsesStep,
    ) -> SchedulerEvent {
        // Hail through the encounter preview when waiting for dialogue.
        // The first preview callback initializes its menu and ignores input.
        let select = MenuKey::Select.index();
        let hail = self.ui.encounter_menu_active() && inner.input_seen % 4 == 3;
        if !self.inject_menu_key(i32::from(select), i32::from(hail)) {
            self.reject_input(inner, "menu", i32::from(select), i32::from(hail));
            return SchedulerEvent::AdmittedInput;
        }
        let snapshot = self.ui.conversation_snapshot();
        if snapshot.has_fresh_responses(
            wait.minimum,
            inner.consumed_communication_completions,
            inner.consumed_response_generation,
        ) {
            self.write_trace_labeled(
                inner,
                format!(
                    "communication_responses_reached:generation={}:count={}:minimum={}",
                    snapshot.response_generation, snapshot.response_count, wait.minimum
                ),
            );
            return SchedulerEvent::ConditionReached;
        }
        if inner.sched_state.phase == (ActionPhase::WaitingCondition { remaining: 0 }) {
            // The scheduler ends the proof on this tick; say what the
            // production state was instead of leaving a bare mismatch.
            self.write_trace_labeled(
                inner,
                format!(
                    "communication_responses_wait_expired:minimum={}:active={}:completions={}:consumed_completions={}:response_generation={}:consumed_generation={}:count={}",
                    wait.minimum,
                    snapshot.active,
                    snapshot.completions,
                    inner.consumed_communication_completions,
                    snapshot.response_generation,
                    inner.consumed_response_generation,
                    snapshot.response_count
                ),
            );
        }
        SchedulerEvent::AdmittedInput
    }

    /// Press Select and mark it for release. Returns false when the press was rejected.
    fn press_semantic_select(&self, inner: &mut CoordInner) -> bool {
        let key_index = i32::from(MenuKey::Select.index());
        if !self.inject_menu_key(key_index, 1) {
            self.reject_input(inner, "menu", key_index, 1);
            return false;
        }
        inner.release_semantic_select = true;
        true
    }

    fn select_response(
        &self,
        inner: &mut CoordInner,
        select: &SelectResponseStep,
        released_semantic_select: bool,
    ) -> SchedulerEvent {
        let (generation, count, ready) = self.ui.communication_responses();
        if released_semantic_select
            || generation <= inner.consumed_response_generation
            || count == 0
        {
            return SchedulerEvent::AdmittedInput;
        }
        match self.ui.offered_response_index(&select.phrase) {
            Ok(index) if ready => {
                assert_eq!(self.ui.request_response(index), 1);
                if !self.press_semantic_select(inner) {
                    return SchedulerEvent::AdmittedInput;
                }
                inner.consumed_response_generation = generation;
                self.write_trace_labeled(
                    inner,
                    format!(
                        "response_selected:generation={generation}:count={count}:index={index}:phrase={}",
                        select.phrase
                    ),
                );
                return SchedulerEvent::ConditionReached;
            }
            Ok(_) => {
                let _ = uqm_engine::sound::trackplayer::jump_track(0);
            }
            Err(error) => {
                self.write_trace_labeled(inner, error);
                self.set_terminal(TerminalClass::SemanticMismatch);
            }
        }
        SchedulerEvent::AdmittedInput
    }

    fn select_communication_response(
        &self,
        inner: &mut CoordInner,
        select: &SelectCommunicationResponseStep,
        released_semantic_select: bool,
    ) -> SchedulerEvent {
        let (generation, count, ready) = self.ui.communication_responses();
        if released_semantic_select
            || generation <= inner.consumed_response_generation
            || count <= select.index
        {
            return SchedulerEvent::AdmittedInput;
        }
        if !ready {
            let _ = uqm_engine::sound::trackplayer::jump_track(0);
            return SchedulerEvent::AdmittedInput;
        }
        self.ui.request_response(select.index);
        if !self.press_semantic_select(inner) {
            return SchedulerEvent::AdmittedInput;
        }
        inner.consumed_response_generation = generation;
        self.write_trace_labeled(
            inner,
            format!(
                "communication_response_selected:generation={generation}:count={count}:index={}",
                select.index
            ),
        );
        SchedulerEvent::ConditionReached
    }

    fn select_planet_menu(
        &self,
        inner: &mut CoordInner,
        select: &SelectPlanetMenuStep,
        blocked: bool,
    ) -> SchedulerEvent {
        let expected = match select.phase {
            PlanetMenuPhaseName::Orbit => PlanetMenuPhase::Orbit,
            PlanetMenuPhaseName::AutoScan => PlanetMenuPhase::AutoScan,
            PlanetMenuPhaseName::Dispatch => PlanetMenuPhase::Dispatch,
            PlanetMenuPhaseName::LandingSite => PlanetMenuPhase::LandingSite,
        };
        let (generation, phase) = self.ui.planet_menu_observation();
        if blocked || generation <= inner.consumed_planet_menu_generation || phase != expected {
            return SchedulerEvent::AdmittedInput;
        }
        if !self.press_semantic_select(inner) {
            return SchedulerEvent::AdmittedInput;
        }
        inner.consumed_planet_menu_generation = generation;
        self.write_trace_labeled(
            inner,
            format!(
                "planet_menu_selected:generation={generation}:phase={:?}",
                select.phase
            ),
        );
        SchedulerEvent::ConditionReached
    }

    fn pick_battle_ship(
        &self,
        inner: &mut CoordInner,
        released_semantic_select: bool,
    ) -> SchedulerEvent {
        let (generation, active) = self.ui.ship_picker_observation();
        if released_semantic_select
            || !active
            || generation <= inner.consumed_ship_picker_generation
        {
            return SchedulerEvent::AdmittedInput;
        }
        if !self.press_semantic_select(inner) {
            return SchedulerEvent::AdmittedInput;
        }
        inner.consumed_ship_picker_generation = generation;
        self.write_trace_labeled(inner, format!("battle_ship_picked:generation={generation}"));
        SchedulerEvent::ConditionReached
    }

    fn wait_for_state(
        &self,
        cx: &Cx<'_>,
        world: &campaign_state::CampaignView,
        inner: &CoordInner,
        wait: &WaitForStateStep,
    ) -> SchedulerEvent {
        let expired = inner.sched_state.phase == (ActionPhase::WaitingCondition { remaining: 0 });
        let evaluation = self.evaluate_state(cx, &wait.predicate, world);
        if expired {
            // The scheduler ends the proof on this tick; say what the
            // game state was instead of leaving a bare mismatch.
            self.write_trace_labeled(
                inner,
                evaluation.failure_label("state_wait_expired", &wait.predicate),
            );
            return SchedulerEvent::AdmittedInput;
        }
        if !evaluation.held {
            return SchedulerEvent::AdmittedInput;
        }
        self.write_trace_labeled(inner, evaluation.label("state_reached"));
        SchedulerEvent::ConditionReached
    }

    fn wait_for_dispatch(
        &self,
        inner: &mut CoordInner,
        wait: &WaitForDispatchStep,
    ) -> SchedulerEvent {
        let (generation, encounter, dialogue) = self.scene.lock().dispatch_observation();
        if generation <= inner.consumed_dispatch_generation
            || encounter != Some(wait.encounter)
            || dialogue != Some(wait.dialogue)
        {
            return SchedulerEvent::AdmittedInput;
        }
        inner.consumed_dispatch_generation = generation;
        self.write_trace_labeled(
            inner,
            format!(
                "dispatch_observed:generation={generation}:encounter={}:dialogue={}",
                wait.encounter, wait.dialogue
            ),
        );
        SchedulerEvent::ConditionReached
    }
}
