//! Inputs the scheduler plans, and the check that the game saw them.

use super::*;

impl AutomationObserver {
    /// Inject a scripted player input for one local player (0-based) and
    /// record what production state must show at the next observation.
    pub(super) fn prepare_player_input(
        &self,
        player: usize,
        index: i32,
        value: i32,
    ) -> Option<PendingPlayerInput> {
        self.inject_player_key(player, index, value)
            .then_some(PendingPlayerInput {
                player,
                index,
                value: i32::from(value != 0),
            })
    }

    /// Read the current/pulsed pair for one player's key through that
    /// player's bound control template.
    pub(super) fn read_player_input_state(&self, player: usize, index: i32) -> Option<(i32, i32)> {
        let index = usize::try_from(index)
            .ok()
            .filter(|index| *index < uqm_engine::input::frames::FLIGHT_KEYS)?;
        let template = self.input.player_controls()[player] as usize;
        Some((
            self.input.current().key[template][index],
            self.input.pulsed().key[template][index],
        ))
    }

    /// Observe a scripted player input after production updates current and pulsed state.
    pub fn process_player_input_observation(&self) -> bool {
        let coord = self;
        coord.process_player_input_observation_inner()
    }

    pub(super) fn process_player_input_observation_inner(&self) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        let Some(mut inner) = self.transaction() else {
            return true;
        };
        let held = inner.held_repeat_key.take();
        if self.terminal_class().is_some() {
            return true;
        }
        if !discard_held_repeat(held, |index| {
            input_ffi::discard_menu_pulse(&self.input, index)
        }) {
            self.write_trace_labeled(&inner, "held_menu_repeat_discard_rejected".to_string());
            self.set_terminal(TerminalClass::SemanticMismatch);
            return true;
        }
        let Some(pending) = inner.pending_player_input.take() else {
            return false;
        };

        match observe_player_input_with(pending.injection, |index| {
            self.read_player_input_state(pending.injection.player, index)
        }) {
            PlayerInputObservation::Matched { current, pulsed } => {
                self.write_semantic(
                    &inner,
                    Semantic::PlayerObserved {
                        key: pending.key,
                        intended: pending.injection.value,
                        current,
                        pulsed,
                    },
                );
                let Some(next) = accepted_player_input_count(inner.accepted_player_inputs, pulsed)
                else {
                    self.write_trace_labeled(&inner, "accepted_player_inputs_overflow".to_string());
                    self.set_terminal(TerminalClass::CounterOverflow);
                    return true;
                };
                inner.accepted_player_inputs = next;
                self.write_semantic(
                    &inner,
                    Semantic::PlayerApplied {
                        key: pending.key,
                        intended: pending.injection.value,
                    },
                );
                if inner.sched_state.is_terminal() {
                    let class = map_scheduler_terminal(inner.sched_state.terminal);
                    self.set_terminal(class);
                    return true;
                }
                false
            }
            PlayerInputObservation::Missing => {
                self.reject_player_input_observation(&mut inner, pending, None);
                true
            }
            PlayerInputObservation::Contradictory { current, pulsed } => {
                self.reject_player_input_observation(&mut inner, pending, Some((current, pulsed)));
                true
            }
        }
    }

    /// Apply planned effects from the scheduler reducer.
    pub(super) fn apply_effects(
        &self,
        inner: &mut CoordInner,
        effects: &EffectPlan,
        frame: Option<&PresentedFrame>,
    ) -> bool {
        if let Some((key, value)) = effects.write_key {
            let index = crate::automation::input::menu_key_to_index(key);
            if !self.inject_menu_key(i32::from(index), i32::from(value)) {
                self.reject_input(inner, "menu", i32::from(index), i32::from(value));
                return false;
            }
        }
        inner.held_repeat_key = effects.held_repeat_key;
        if let Some(key) = effects.release_key {
            let index = crate::automation::input::menu_key_to_index(key);
            if !self.inject_menu_key(i32::from(index), 0) {
                self.reject_input(inner, "menu", i32::from(index), 0);
                return false;
            }
        }
        if let Some((key, player, value)) = effects.write_player_key {
            if !self.queue_player_input_observation(inner, key, player, i32::from(value)) {
                return false;
            }
        }
        if let Some((key, player)) = effects.release_player_key {
            if !self.queue_player_input_observation(inner, key, player, 0) {
                return false;
            }
        }
        if effects.arm_capture.is_some() {
            // Store the capture label from the current action so we can
            // write the PNG when the capture completes.
            if let Some(Action::Capture(step)) = self.actions.get(inner.sched_state.step_index) {
                inner.armed_capture_label = Some(step.label.clone());
            }
        }
        if let Some(gen) = effects.complete_capture {
            let label = inner
                .armed_capture_label
                .take()
                .unwrap_or_else(|| format!("capture_gen{}", gen.0));
            match frame {
                Some(frame) => self.capture_presented_frame(inner, &label, gen, frame),
                None => self.capture_failure("capture completed without a presented frame"),
            }
        }
        if let Some(count) = effects.complete_presentation_wait {
            self.write_semantic(inner, Semantic::Presentations(count));
        }
        true
    }

    pub(super) fn queue_player_input_observation(
        &self,
        inner: &mut CoordInner,
        key: crate::automation::script::PlayerKey,
        player: PlayerSlot,
        value: i32,
    ) -> bool {
        if self.reject_unobserved_player_input(inner) {
            return false;
        }
        let Some(injection) =
            self.prepare_player_input(player.index(), i32::from(key.index()), value)
        else {
            self.reject_input(inner, "player", i32::from(key.index()), value);
            return false;
        };
        inner.pending_player_input = Some(PendingAcceptedPlayerInput { key, injection });
        true
    }

    pub(super) fn reject_player_input_observation(
        &self,
        inner: &mut CoordInner,
        pending: PendingAcceptedPlayerInput,
        observed: Option<(i32, i32)>,
    ) {
        let label = match observed {
            Some((current, pulsed)) => format!(
                "player_input_observation_contradictory:key={:?}:intended={}:current={current}:pulsed={pulsed}",
                pending.key, pending.injection.value
            ),
            None => format!(
                "player_input_observation_missing:key={:?}:intended={}",
                pending.key, pending.injection.value
            ),
        };
        self.write_trace_labeled(inner, label);
        self.set_terminal(TerminalClass::SemanticMismatch);
    }

    pub(super) fn reject_unobserved_player_input(&self, inner: &mut CoordInner) -> bool {
        let Some(pending) = inner.pending_player_input.take() else {
            return false;
        };
        self.write_trace_labeled(
            inner,
            format!(
                "player_input_observation_missing:key={:?}:intended={}:reason=next_callback",
                pending.key, pending.injection.value
            ),
        );
        self.set_terminal(TerminalClass::SemanticMismatch);
        true
    }

    pub(super) fn reject_input(
        &self,
        inner: &mut CoordInner,
        domain: &str,
        index: i32,
        value: i32,
    ) {
        self.write_trace_labeled(
            inner,
            format!("input_rejected:domain={domain}:index={index}:value={value}"),
        );
        self.set_terminal(TerminalClass::SemanticMismatch);
    }

    pub(super) fn set_navigation_controls(
        &self,
        control: crate::automation::navigation::NavigationControl,
    ) -> bool {
        use crate::automation::script::{MenuKey, PlayerKey};

        for (key, active) in [
            (PlayerKey::Thrust, control.thrust),
            (PlayerKey::Left, control.left),
            (PlayerKey::Right, control.right),
        ] {
            if !self.inject_player_key(
                PlayerSlot::One.index(),
                i32::from(key.index()),
                i32::from(active),
            ) {
                return false;
            }
        }

        let (cancel, up, select) =
            next_orbit_exit_keys(&self.orbit_exit_phase, control.leave_orbit);
        for (key, active) in [
            (MenuKey::Cancel, cancel),
            (MenuKey::Up, up),
            (MenuKey::Select, select),
        ] {
            if !self.inject_menu_key(i32::from(key.index()), i32::from(active)) {
                return false;
            }
        }
        true
    }
}
