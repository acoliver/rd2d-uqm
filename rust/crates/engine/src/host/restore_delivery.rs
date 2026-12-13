//! The opt-in restore delivery contract at the Display port.
use crate::observe_port::ShipSpinInvocation;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

/// Identity of one acquisition, independent of any backend drawable ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoreDeliveryKey {
    display: u64,
    epoch: u64,
    issuance: u64,
}

/// Synchronous marker for the acquisition armed by the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoreArmed {
    key: RestoreDeliveryKey,
    invocation: ShipSpinInvocation,
}

impl RestoreArmed {
    pub fn key(self) -> RestoreDeliveryKey {
        self.key
    }

    pub fn invocation(self) -> ShipSpinInvocation {
        self.invocation
    }
}

/// Owned data from a delivery producer; a receipt is not proof until serviced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RestoreReceipt {
    pub key: RestoreDeliveryKey,
    pub invocation: ShipSpinInvocation,
    pub presented_time: f64,
}

/// Result of servicing one published restore arming on its display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RestoreDeliveryStatus {
    /// No matching receipt is ready. The published marker is not invalidated.
    Pending,
    /// The marker belongs to a different display or surface epoch.
    Invalidated,
    /// The matching issuance was consumed by a valid presented receipt.
    Receipt(RestoreReceipt),
}

/// One display's gate and mailbox. Only the owning display thread issues or
/// consumes an arming; a delivery producer gets only a sender.
pub struct RestoreDelivery {
    display: u64,
    epoch: u64,
    issuance: u64,
    pending: Option<RestoreArmed>,
    sender: Sender<RestoreReceipt>,
    receiver: Receiver<RestoreReceipt>,
}

impl Default for RestoreDelivery {
    fn default() -> Self {
        static NEXT_DISPLAY: AtomicU64 = AtomicU64::new(1);
        #[allow(deprecated)] // fetch_update also supports the older toolchains.
        let display = NEXT_DISPLAY
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .unwrap_or_else(|_| panic!("restore display IDs exhausted"));
        let (sender, receiver) = mpsc::channel();
        Self {
            display,
            epoch: 1,
            issuance: 0,
            pending: None,
            sender,
            receiver,
        }
    }
}

impl RestoreDelivery {
    /// Call once for the chosen acquisition, before registration can notify.
    pub fn arm(&mut self, invocation: ShipSpinInvocation) -> RestoreArmed {
        self.issuance = self
            .issuance
            .checked_add(1)
            .unwrap_or_else(|| panic!("restore issuance exhausted"));
        let key = RestoreDeliveryKey {
            display: self.display,
            epoch: self.epoch,
            issuance: self.issuance,
        };
        let armed = RestoreArmed { key, invocation };
        self.pending = Some(armed);
        armed
    }

    pub fn sender(&self) -> Sender<RestoreReceipt> {
        self.sender.clone()
    }

    /// Retire only the matching dispatch, leaving the surface epoch unchanged.
    pub fn retire_invocation(&mut self, invocation: ShipSpinInvocation) {
        if self
            .pending
            .is_some_and(|armed| armed.invocation() == invocation)
        {
            self.pending = None;
        }
    }

    /// Retire the current surface. Already queued receipts lose authority too.
    pub fn invalidate(&mut self) {
        self.pending = None;
        self.epoch = self
            .epoch
            .checked_add(1)
            .unwrap_or_else(|| panic!("restore epoch exhausted"));
    }

    /// Accept only the still-live issuance matching the published marker.
    /// Invalid receipts do not spend a live issuance.
    pub fn service_status(&mut self, armed: RestoreArmed) -> RestoreDeliveryStatus {
        if armed.key.display != self.display || armed.key.epoch != self.epoch {
            return RestoreDeliveryStatus::Invalidated;
        }
        if self.pending != Some(armed) {
            return RestoreDeliveryStatus::Pending;
        }
        let Some(receipt) = self.receiver.try_iter().find(|receipt| {
            receipt.key == armed.key
                && receipt.invocation == armed.invocation
                && receipt.presented_time.is_finite()
                && receipt.presented_time > 0.0
        }) else {
            return RestoreDeliveryStatus::Pending;
        };
        self.pending = None;
        RestoreDeliveryStatus::Receipt(receipt)
    }

    /// Service a receipt when the caller does not need to distinguish no-receipt outcomes.
    pub fn service(&mut self, armed: RestoreArmed) -> Option<RestoreReceipt> {
        match self.service_status(armed) {
            RestoreDeliveryStatus::Receipt(receipt) => Some(receipt),
            RestoreDeliveryStatus::Pending | RestoreDeliveryStatus::Invalidated => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RestoreDeliveryStatus::{Invalidated, Pending, Receipt};

    fn receipt(armed: RestoreArmed) -> RestoreReceipt {
        RestoreReceipt {
            key: armed.key(),
            invocation: armed.invocation(),
            presented_time: 1.0,
        }
    }

    #[test]
    fn typed_restore_delivery_gate_classifies_retired_epoch_and_foreign_display() {
        let invocation = ShipSpinInvocation::new(0);
        let mut gate = RestoreDelivery::default();
        let retired = gate.arm(invocation);
        let sender = gate.sender();
        sender.send(receipt(retired)).unwrap();
        gate.invalidate();
        let live = gate.arm(invocation);
        let mut foreign = RestoreDelivery::default();
        // Give the other display the same epoch and issuance as the live one.
        foreign.arm(invocation);
        foreign.invalidate();
        let foreign = foreign.arm(invocation);
        sender.send(receipt(foreign)).unwrap();
        sender.send(receipt(live)).unwrap();

        assert_eq!(
            (gate.service_status(retired), gate.service_status(foreign)),
            (Invalidated, Invalidated),
            "retired epoch and foreign display must be invalidated"
        );
        assert_eq!(gate.service_status(live), Receipt(receipt(live)));
        assert_eq!(gate.service_status(live), Pending);
    }

    #[test]
    fn typed_restore_delivery_gate_preserves_live_issuance_until_an_exact_positive_receipt() {
        let invocation = ShipSpinInvocation::new(0);
        let other_invocation = ShipSpinInvocation::new(0);
        let mut gate = RestoreDelivery::default();
        let superseded = gate.arm(invocation);
        let live = gate.arm(invocation);
        let exact = receipt(live);
        let sender = gate.sender();
        assert_eq!(gate.service_status(live), Pending);
        sender.send(receipt(superseded)).unwrap();
        sender
            .send(RestoreReceipt {
                invocation: other_invocation,
                ..exact
            })
            .unwrap();
        for presented_time in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            sender
                .send(RestoreReceipt {
                    presented_time,
                    ..exact
                })
                .unwrap();
        }
        assert_eq!(gate.service_status(live), Pending);

        sender.send(exact).unwrap();
        sender.send(exact).unwrap();
        assert_eq!(gate.service_status(superseded), Pending);
        let wrong_invocation = RestoreArmed {
            invocation: other_invocation,
            ..live
        };
        assert_eq!(gate.service_status(wrong_invocation), Pending);
        assert_eq!(gate.service_status(live), Receipt(exact));
        assert_eq!(gate.service_status(live), Pending);
        assert_eq!(gate.service(live), None);
    }
}
