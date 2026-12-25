//! Battles, encounters and retreats the script asks for.

use super::*;

impl AutomationObserver {
    /// Aim the flagship at the opposing ship and fire until the battle ends
    /// with the opposing side a ship down, holding only the keys a player
    /// would press.
    pub(super) fn service_battle_fight(
        &self,
        cx: &uqm_engine::battle::Cx<'_>,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        fight: crate::automation::script::FightBattleStep,
        scheduler_event: SchedulerEvent,
    ) -> SchedulerEvent {
        let progress = inner
            .current
            .battle_fight()
            .observe(&BattleSnapshot::live(cx, world), &fight);
        match progress {
            Ok(FightProgress::Fighting { control, report }) => {
                if !self.set_fight_controls(control) {
                    self.reject_input(inner, "fight_battle", -1, -1);
                }
                if let Some(report) = report {
                    self.write_trace_labeled(inner, report.trace_label());
                }
                scheduler_event
            }
            Ok(FightProgress::Won(proof)) => {
                if !self.set_fight_controls(FightControl::default()) {
                    self.reject_input(inner, "fight_battle", -1, -1);
                    return scheduler_event;
                }
                self.write_trace_labeled(inner, proof.trace_label());
                SchedulerEvent::NavigationReached
            }
            Err(error) => {
                if !self.set_fight_controls(FightControl::default()) {
                    self.reject_input(inner, "fight_battle", -1, -1);
                    return scheduler_event;
                }
                self.write_trace_labeled(inner, error.trace_label());
                self.set_terminal(TerminalClass::SemanticMismatch);
                scheduler_event
            }
        }
    }

    pub(super) fn service_samatra(
        &self,
        (events, snapshot): (SamatraEvents, Option<SamatraSnapshot>),
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        step: crate::automation::samatra::FightSamatraStep,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        use crate::automation::samatra::{Controls, Progress};
        use crate::automation::script::{MenuKey, PlayerKey};
        let observation = crate::automation::input_ffi::fleet_fight_observation(world, &self.ui);
        if inner.input_seen % 60 == 1 || inner.sched_state.phase == ActionPhase::WaitingForInput {
            self.write_trace_labeled(
                inner,
                format!("samatra_state:events={events:?}:snapshot={snapshot:?}:selection={observation:?}"),
            );
        }
        let progress = inner.samatra.observe(
            step.max_ticks,
            step.until,
            observation.activity,
            events,
            snapshot.as_ref(),
            observation.picker.as_ref(),
        );
        let empty = Controls::default();
        let controls = if let Progress::Running(controls) = &progress {
            controls
        } else {
            &empty
        };
        for key in MenuKey::ALL {
            if !self.inject_menu_key(
                i32::from(key.index()),
                i32::from(controls.menu == Some(key)),
            ) {
                self.reject_input(inner, "fight_samatra", -1, -1);
                return event;
            }
        }
        for key in [
            PlayerKey::Thrust,
            PlayerKey::Down,
            PlayerKey::Left,
            PlayerKey::Right,
            PlayerKey::Weapon,
            PlayerKey::Special,
            PlayerKey::Escape,
        ] {
            let pressed = match key {
                PlayerKey::Thrust => controls.flight.thrust,
                PlayerKey::Left => controls.flight.left,
                PlayerKey::Right => controls.flight.right,
                PlayerKey::Weapon => controls.flight.weapon,
                PlayerKey::Special => controls.special,
                PlayerKey::Escape => controls.escape,
                _ => false,
            };
            if !self.inject_player_key(
                PlayerSlot::One.index(),
                i32::from(key.index()),
                i32::from(pressed),
            ) {
                self.reject_input(inner, "fight_samatra", -1, -1);
                return event;
            }
        }
        match progress {
            Progress::Running(_) => event,
            Progress::Complete(label) => {
                self.write_trace_labeled(inner, label);
                SchedulerEvent::NavigationReached
            }
            Progress::Failed(label) => {
                self.write_trace_labeled(inner, label.to_string());
                self.set_terminal(TerminalClass::SemanticMismatch);
                event
            }
        }
    }

    pub(super) fn service_fleet_fight(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        max_ticks: u64,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        use crate::automation::fleet_fight::Progress;
        let progress = inner.current.fleet_fight().observe(
            max_ticks,
            crate::automation::input_ffi::fleet_fight_observation(world, &self.ui),
        );
        let key = match &progress {
            Progress::Input(key) => *key,
            _ => None,
        };
        for menu in crate::automation::script::MenuKey::ALL {
            if !self.inject_menu_key(i32::from(menu.index()), i32::from(key == Some(menu))) {
                self.reject_input(inner, "fight_encounter", -1, -1);
                return event;
            }
        }
        for index in 0..7 {
            if !self.inject_player_key(PlayerSlot::One.index(), index, 0) {
                self.reject_input(inner, "fight_encounter", index, 0);
                return event;
            }
        }
        match progress {
            Progress::Input(_) => {}
            Progress::Won(label) => {
                self.write_trace_labeled(inner, label);
                *inner.current.fleet_fight() =
                    crate::automation::fleet_fight::FleetFight::default();
                return SchedulerEvent::NavigationReached;
            }
            Progress::Failed(label) => {
                self.write_trace_labeled(inner, label);
                self.set_terminal(TerminalClass::SemanticMismatch);
            }
        }
        event
    }

    pub(super) fn service_fleet_retreat(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        max_ticks: u64,
        event: SchedulerEvent,
    ) -> SchedulerEvent {
        use crate::automation::fleet_fight::RetreatProgress;
        let progress = inner.current.fleet_retreat().observe(
            max_ticks,
            input_ffi::fleet_fight_observation(world, &self.ui),
        );
        let (talking, _) = self.ui.communication_lifecycle();
        if talking && matches!(progress, RetreatProgress::Input { .. }) {
            for phrase in ["like_to_leave", "bye"] {
                if self.ui.offered_response_index(phrase).is_ok() {
                    self.service_patrol_contact(world, inner, phrase);
                    return event;
                }
            }
            let _ = uqm_engine::sound::trackplayer::jump_track(0);
            return event;
        }
        let (key, escape) = match &progress {
            RetreatProgress::Input { menu, escape } => (*menu, *escape),
            _ => (None, false),
        };
        for menu in crate::automation::script::MenuKey::ALL {
            if !self.inject_menu_key(i32::from(menu.index()), i32::from(key == Some(menu))) {
                self.reject_input(inner, "retreat_encounter", -1, -1);
                return event;
            }
        }
        for index in 0..7 {
            if !self.inject_player_key(
                PlayerSlot::One.index(),
                index,
                i32::from(
                    escape
                        && index == i32::from(crate::automation::script::PlayerKey::Escape.index()),
                ),
            ) {
                self.reject_input(inner, "retreat_encounter", index, 0);
                return event;
            }
        }
        match progress {
            RetreatProgress::Escaped(label) => {
                self.write_trace_labeled(inner, label);
                *inner.current.fleet_retreat() = Default::default();
                SchedulerEvent::NavigationReached
            }
            RetreatProgress::Failed(label) => {
                self.write_trace_labeled(inner, label);
                self.set_terminal(TerminalClass::SemanticMismatch);
                event
            }
            RetreatProgress::Input { .. } => event,
        }
    }

    pub(super) fn service_patrol_contact(
        &self,
        world: &campaign_state::CampaignView,
        inner: &mut CoordInner,
        phrase: &str,
    ) -> bool {
        use crate::automation::script::MenuKey;
        let (active, completions) = self.ui.communication_lifecycle();
        if inner.patrol_response_pending && !active {
            inner.consumed_communication_completions = completions;
            inner.patrol_response_pending = false;
            self.write_trace_labeled(
                inner,
                format!("patrol_communication_completed:count={completions}"),
            );
        }
        // A homeworld is the destination, not a patrol to dismiss.
        if world.story_value(StoryKey::GLOBAL_FLAGS_AND_DATA) == Some(128) {
            return false;
        }
        let preview = self.ui.encounter_menu_active();
        if !preview && !active {
            return false;
        }
        if !self.set_navigation_controls(Default::default()) {
            self.reject_input(inner, "patrol_navigation", -1, -1);
            return true;
        }
        let (generation, count, ready) = self.ui.communication_responses();
        let mut select = preview && inner.input_seen % 4 == 3;
        if active && count > 0 && generation > inner.consumed_response_generation {
            match self.ui.offered_response_index(phrase) {
                Ok(index) if ready => {
                    assert_eq!(self.ui.request_response(index), 1);
                    select = true;
                    inner.consumed_response_generation = generation;
                    inner.patrol_response_pending = true;
                    self.write_trace_labeled(
                        inner,
                        format!("patrol_response_selected:generation={generation}:phrase={phrase}"),
                    );
                }
                Ok(_) => {
                    let _ = uqm_engine::sound::trackplayer::jump_track(0);
                }
                Err(error) => {
                    self.write_trace_labeled(inner, error);
                    self.set_terminal(TerminalClass::SemanticMismatch);
                }
            }
        } else if active {
            let _ = uqm_engine::sound::trackplayer::jump_track(0);
        }
        if !self.inject_menu_key(i32::from(MenuKey::Select.index()), i32::from(select)) {
            self.reject_input(inner, "patrol_hail", -1, -1);
        }
        true
    }

    /// Hold exactly the thrust, turn and fire keys of `control`.
    fn set_fight_controls(&self, control: FightControl) -> bool {
        use crate::automation::script::PlayerKey;

        [
            (PlayerKey::Thrust, control.thrust),
            (PlayerKey::Left, control.left),
            (PlayerKey::Right, control.right),
            (PlayerKey::Weapon, control.weapon),
        ]
        .into_iter()
        .all(|(key, active)| {
            self.inject_player_key(
                PlayerSlot::One.index(),
                i32::from(key.index()),
                i32::from(active),
            )
        })
    }
}
