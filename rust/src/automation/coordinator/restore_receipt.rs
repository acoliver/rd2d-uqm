//! Application acceptance of a restore receipt. None of these facts is a present.

use super::{AutomationObserver, Instant};
use parking_lot::{MappedMutexGuard, MutexGuard};
use uqm_engine::{
    graphics::present::RestoreFact,
    host::{RestoreArmed, RestoreReceipt},
    observe::{ShipSpinInvocation, ShipSpinOutcome},
};

const ARILOU: u16 = 1;

#[derive(Default)]
pub(super) struct RestoreObservation {
    latest: Option<ShipSpinInvocation>,
    phase: Phase,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Started,
    /// Natural end or the player's exit from a playing movie.
    Completed,
    Armed(RestoreArmed),
    /// Only the acceptance tests read the receipt; the live path needs the
    /// fact that one was accepted.
    #[cfg(test)]
    Accepted(RestoreReceipt),
    #[cfg(not(test))]
    Accepted,
}

impl Phase {
    #[cfg(test)]
    fn accepted(receipt: RestoreReceipt) -> Self {
        Self::Accepted(receipt)
    }

    #[cfg(not(test))]
    fn accepted(_receipt: RestoreReceipt) -> Self {
        Self::Accepted
    }
}

impl AutomationObserver {
    #[cfg(test)]
    pub(super) fn set_restore_test_time(&self, now: Instant) {
        *self.restore_test_time.lock() = Some(now);
    }

    pub(super) fn retire_restore_observation(&self) {
        *self.restore_observation.lock() = None;
    }

    fn live_restore_observation(&self) -> Option<MappedMutexGuard<'_, RestoreObservation>> {
        let mut restore = self.restore_observation.lock();
        if restore.is_some() {
            #[cfg(test)]
            let now = self.restore_test_time.lock().unwrap_or_else(Instant::now);
            #[cfg(not(test))]
            let now = Instant::now();
            // Expire receipt state without admitting a watchdog or scheduler event.
            if now.duration_since(self.started_at) >= self.watchdog_limits.max_wallclock {
                *restore = None;
            }
        }
        MutexGuard::try_map(restore, Option::as_mut).ok()
    }

    #[cfg(test)]
    pub(super) fn enable_headless_restore_receipts(&self) {
        let mut restore = self.restore_observation.lock();
        assert!(
            restore.is_none(),
            "restore receipt observation already enabled"
        );
        *restore = Some(RestoreObservation::default());
    }

    #[cfg(test)]
    pub(super) fn accepted_restore_receipt(&self) -> Option<RestoreReceipt> {
        match self.restore_observation.lock().as_ref()?.phase {
            Phase::Accepted(receipt) => Some(receipt),
            _ => None,
        }
    }

    pub(crate) fn requests_ship_spin_restore(&self, invocation: ShipSpinInvocation) -> bool {
        let Some(_callback) = self.enter_callback() else {
            return false;
        };
        self.live_restore_observation().is_some_and(|state| {
            state.latest == Some(invocation) && matches!(state.phase, Phase::Started)
        })
    }

    // The application Handle already holds the callback guard for checkpoints.
    pub(crate) fn observe_restore_spin_start(&self, invocation: ShipSpinInvocation) {
        if let Some(mut state) = self.live_restore_observation() {
            if state
                .latest
                .is_none_or(|old| old.sequence() < invocation.sequence())
            {
                state.latest = Some(invocation);
                state.phase = if invocation.ship_index == ARILOU {
                    Phase::Started
                } else {
                    Phase::Idle
                };
            }
        }
    }

    pub(crate) fn observe_restore_spin_terminal(
        &self,
        invocation: ShipSpinInvocation,
        outcome: ShipSpinOutcome,
    ) {
        if let Some(mut state) = self.live_restore_observation() {
            if state.latest == Some(invocation) && matches!(state.phase, Phase::Started) {
                state.phase = if outcome.is_completed() {
                    Phase::Completed
                } else {
                    Phase::Idle
                };
            }
        }
    }

    pub(crate) fn observe_restore_picker_retirement(&self, invocation: ShipSpinInvocation) {
        if let Some(mut state) = self.live_restore_observation() {
            if state.latest == Some(invocation) {
                // Keep the start watermark so replay cannot restart this dispatch.
                state.phase = Phase::Idle;
            }
        }
    }

    pub(crate) fn observe_restore_fact(&self, fact: RestoreFact) {
        let Some(_callback) = self.enter_callback() else {
            return;
        };
        let Some(mut state) = self.live_restore_observation() else {
            return;
        };
        match (&state.phase, fact) {
            (Phase::Completed, RestoreFact::Armed(armed))
                if state.latest == Some(armed.invocation()) =>
            {
                state.phase = Phase::Armed(armed);
            }
            (Phase::Armed(armed), RestoreFact::Receipt(receipt))
                if armed.invocation() == receipt.invocation && armed.key() == receipt.key =>
            {
                state.phase = Phase::accepted(receipt);
            }
            // In particular, a different marker cannot replace the first one,
            // and replay cannot replace an accepted receipt.
            _ => {}
        }
    }
}
