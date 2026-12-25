//! Main-menu readiness, transitions and the scripted quit.

use super::*;

impl AutomationObserver {
    /// Advance a script waiting for the initialized production restart menu.
    pub fn process_main_menu_ready(&self) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        let Some(mut inner) = self.transaction() else {
            return true;
        };
        if self.terminal_class().is_some() {
            return true;
        }
        if self.native_checkpoint_pending(&inner) {
            inner.pending_main_menu_ready = true;
            inner.ready = true;
            inner.last_progress = Instant::now();
            return false;
        }
        self.apply_main_menu_ready(&mut inner)
    }

    pub(super) fn apply_main_menu_ready(&self, inner: &mut CoordInner) -> bool {
        let config = SchedulerConfig {
            actions: &self.actions,
            transitions: &self.transitions,
        };
        let transition =
            scheduler_reduce(&inner.sched_state, &config, SchedulerEvent::MainMenuReady);
        self.accept_state(inner, transition.new_state);
        // Readiness ends the startup budget and starts the idle one.
        inner.ready = true;
        inner.last_progress = Instant::now();
        self.write_readiness_trace(
            inner,
            MAIN_MENU_READINESS_SUBJECT,
            MAIN_MENU_READINESS_OBSERVATION,
        );
        if inner.sched_state.is_terminal() {
            let class = map_scheduler_terminal(inner.sched_state.terminal);
            self.set_terminal(class);
            return true;
        }
        false
    }

    /// The restart menu set `CHECK_ABORT` for the Quit entry. Records the
    /// observation; whether the script declared it is decided at finalization.
    pub fn observe_quit_selected(&self) {
        let coord = self;
        let Some(_callback) = self.enter_callback() else {
            return;
        };
        let Some(mut inner) = self.transaction() else {
            return;
        };
        if self.terminal_class().is_some() {
            return;
        }
        inner.quit_selected = true;
        coord.write_trace_labeled(&inner, "quit_selected:activity=0x4000".to_string());
    }

    /// Settle a run that ended with no terminal outcome. A quit is a success
    /// only when the restart menu reported it and the script declares
    /// `expect_quit` at the step the run stopped on (the select tap or the
    /// expectation itself). Any other early exit is a semantic mismatch.
    pub(super) fn settle_exit_without_terminal(&self, inner: &mut CoordInner) {
        let step = inner.sched_state.step_index;
        let declared = match self.actions.get(step) {
            Some(Action::ExpectQuit(_)) => true,
            Some(Action::TapMenuKey(_)) => {
                matches!(self.actions.get(step + 1), Some(Action::ExpectQuit(_)))
            }
            _ => false,
        };
        let label = match (inner.quit_selected, declared) {
            (true, true) => {
                self.write_trace_labeled(inner, QUIT_VERIFIED_LABEL.to_string());
                self.set_terminal(TerminalClass::Success);
                return;
            }
            (true, false) => "quit_unexpected:script_did_not_declare_expect_quit",
            (false, true) => "quit_expected:game_exited_without_quit_selection",
            (false, false) => {
                self.set_terminal(TerminalClass::SemanticMismatch);
                return;
            }
        };
        self.write_trace_labeled(inner, label.to_string());
        self.set_terminal(TerminalClass::SemanticMismatch);
    }

    /// Process an observed main-menu transition. Returns true if the game
    /// loop should stop (e.g., semantic assertion mismatch).
    pub fn process_menu_transition(&self, from_index: u8, to_index: u8) -> bool {
        let coord = self;
        coord.process_menu_transition_inner(from_index, to_index)
    }

    pub(super) fn process_menu_transition_inner(&self, from_index: u8, to_index: u8) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        let Some(mut inner) = self.transaction() else {
            return true;
        };
        if self.terminal_class().is_some() {
            return true;
        }
        inner.pending_transitions.push((from_index, to_index));
        self.replay_pending_transitions(&mut inner);
        if inner.sched_state.is_terminal() {
            let class = map_scheduler_terminal(inner.sched_state.terminal);
            self.set_terminal(class);
            return true;
        }
        false
    }

    /// Replay menu transitions that arrived before the scheduler was ready.
    pub(super) fn replay_pending_transitions(&self, inner: &mut CoordInner) {
        while inner.sched_state.phase == ActionPhase::WaitingSemantic
            && !inner.pending_transitions.is_empty()
            && !inner.sched_state.is_terminal()
            && !self.native_checkpoint_pending(inner)
        {
            let (from, to) = inner.pending_transitions.remove(0);
            let config = SchedulerConfig {
                actions: &self.actions,
                transitions: &self.transitions,
            };
            let transition = scheduler_reduce(
                &inner.sched_state,
                &config,
                SchedulerEvent::MenuTransition { from, to },
            );
            self.accept_state(inner, transition.new_state);
            let label = if inner.sched_state.terminal == Some(TerminalOutcome::SemanticMismatch) {
                format!("menu_transition_failed:from={from}:to={to}")
            } else {
                format!("menu_transition_passed:from={from}:to={to}")
            };
            self.write_trace_labeled(inner, label);
        }
    }
}
