//! Speech and response actions the script takes in a conversation.

use super::*;

impl AutomationObserver {
    /// Whether the current semantic response action is waiting for NPC speech
    /// to finish before its pending response list can become selectable.
    #[must_use]
    pub fn should_skip_pending_communication_speech(&self) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        if self.in_transaction() {
            return false;
        }
        let coord = self;
        let inner = coord.inner.lock();
        let index = match coord.actions.get(inner.sched_state.step_index) {
            Some(Action::SelectCommunicationResponse(select)) => select.index,
            Some(Action::SelectResponse(_)) => 0,
            _ => return false,
        };
        let (generation, count, ready) = self.ui.communication_responses();
        generation > inner.consumed_response_generation && count > index && !ready
    }

    /// Report whether a response action later in the current synchronous
    /// prerequisite chain targets the pending communication list.
    #[must_use]
    pub fn pending_communication_response_action(&self, response_count: usize) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        if self.in_transaction() {
            return false;
        }
        if response_count == 0 {
            return false;
        }
        let inner = self.inner.lock();
        self.actions
            .get(inner.sched_state.step_index..)
            .unwrap_or_default()
            .iter()
            // State assertions observe the prerequisite chain without injecting
            // input or waiting. Adding one must not disable semantic speech skip.
            .filter(|action| !matches!(action, Action::AssertState(_)))
            .take(SEMANTIC_LOOKAHEAD)
            .any(|action| {
                matches!(action, Action::SelectCommunicationResponse(select) if response_count > select.index)
                    || matches!(action, Action::SelectResponse(_))
            })
    }

    /// Whether automation is waiting for this communication to close and can
    /// therefore skip its final NPC speech segment.
    #[must_use]
    pub fn should_skip_communication_closing_speech(&self) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        if self.in_transaction() {
            return false;
        }
        let coord = self;
        let inner = coord.inner.lock();
        matches!(
            coord.actions.get(inner.sched_state.step_index),
            Some(Action::WaitForCommunicationEnd(_))
        )
    }

    /// Advance one scheduler callback at a synchronous boundary and report
    /// whether a pending semantic response action now requires speech skipping.
    #[must_use]
    pub(crate) fn service_and_should_skip_pending_communication_speech(
        &self,
        capture: &mut dyn FnMut() -> campaign_state::CampaignView,
        setup: &mut crate::automation::input_admission::Target<'_>,
    ) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        if self.in_transaction() {
            return false;
        }
        for _ in 0..4 {
            if self.should_skip_pending_communication_speech() {
                return true;
            }

            let before = self.inner.lock().sched_state.step_index;
            if self.process_input_at_boundary(capture, false, setup) {
                return false;
            }
            if self.should_skip_pending_communication_speech() {
                return true;
            }
            let after = self.inner.lock().sched_state.step_index;
            if after == before {
                return false;
            }
        }
        false
    }

    /// Consume an already-observed communication completion after hail teardown
    /// and expose the next action before returning to the outer game loop.
    pub(crate) fn service_communication_completion_boundary(
        &self,
        capture: &mut dyn FnMut() -> campaign_state::CampaignView,
        setup: &mut crate::automation::input_admission::Target<'_>,
    ) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        if self.in_transaction() {
            return false;
        }
        for _ in 0..2 {
            let before = self.inner.lock().sched_state.step_index;
            if self.process_input_at_boundary(capture, false, setup) {
                return true;
            }
            let after = self.inner.lock().sched_state.step_index;
            if after == before {
                break;
            }
        }
        false
    }
}
