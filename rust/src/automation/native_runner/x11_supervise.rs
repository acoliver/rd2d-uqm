//! Drive the Linux hold protocol until the pinned child exits.

use super::x11_finish::verify_exit;
use super::x11_transaction::HeldTransaction;
use super::NativeWindowConfigFile;
use crate::automation::native_checkpoint::NativeCheckpointPlan;
use crate::automation::native_trace_cursor::TraceCursor;
use crate::automation::native_window::{
    NativeWindowAckPublisher, NativeWindowChildState, NativeWindowStateReader,
};
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

pub(super) struct SuperviseInputs<'a> {
    pub(super) plan: &'a NativeCheckpointPlan,
    pub(super) config: &'a NativeWindowConfigFile,
    pub(super) automation: &'a Path,
    pub(super) receipts: &'a Path,
    pub(super) trace_limit: u64,
    pub(super) outer_deadline: Instant,
}

pub(super) fn supervise(child: &mut Child, inputs: SuperviseInputs<'_>) -> Result<(), String> {
    let runtime = inputs.config.runtime_contract;
    let reader = NativeWindowStateReader::bind(
        &inputs.automation.join("native-window-state.json"),
        runtime.observer_response_budget_bytes,
    )?;
    let wake = reader.change_wake()?;
    let publisher =
        NativeWindowAckPublisher::bind(&inputs.automation.join("native-window-ack.json"))?;
    let transaction = HeldTransaction {
        reader: &reader,
        publisher: &publisher,
        plan: inputs.plan,
        automation: inputs.automation,
        receipts: inputs.receipts,
        trace_limit: inputs.trace_limit,
        png_limit: runtime.capture_budget_bytes,
    };
    let pid = child.id();
    let read_state =
        || reader.read_if_present(&inputs.config.nonce, pid, inputs.config.client_bounds);
    let mut cursor = TraceCursor::default();
    let mut last: Option<NativeWindowChildState> = None;
    let mut handled = 0;
    loop {
        if Instant::now() >= inputs.outer_deadline {
            return Err("X11 child exceeded its outer deadline".into());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("check X11 child: {e}"))?
        {
            if !status.success() {
                return Err(format!("X11 child did not exit successfully: {status}"));
            }
            let last = last
                .as_ref()
                .ok_or("X11 child exited without an acknowledged publication")?;
            if read_state()?.as_ref() != Some(last) {
                return Err(
                    "final X11 state differs from the last acknowledged publication".into(),
                );
            }
            return verify_exit(
                inputs.automation,
                status,
                last,
                inputs.plan,
                handled,
                inputs.trace_limit,
            );
        }
        if wake.take_changed() {
            let observed = Instant::now();
            if let Some(state) = read_state()? {
                if is_new_publication(last.as_ref(), &state)? {
                    let deadline = observed
                        .checked_add(Duration::from_millis(runtime.observer_timeout_ms))
                        .ok_or("X11 observation deadline overflows")?
                        .min(inputs.outer_deadline);
                    handled = transaction
                        .acknowledge(&mut cursor, &state, handled, deadline)
                        .map_err(|e| {
                            format!("X11 presentation {}: {e}", state.committed_presentation)
                        })?;
                    last = Some(state);
                }
            } else if last.is_some() {
                return Err("acknowledged X11 state disappeared".into());
            }
        }
        // The directory watch gates rereads. The bounded wait also lets us
        // reap a process that exits without touching the evidence directory.
        wake.wait(
            inputs
                .outer_deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(100)),
        )
        .map_err(|e| format!("wait for X11 publication: {e}"))?;
    }
}

fn is_new_publication(
    last: Option<&NativeWindowChildState>,
    next: &NativeWindowChildState,
) -> Result<bool, String> {
    match last {
        None if next.committed_presentation == 1 => Ok(true),
        None => Err("X11 proof missed the first presentation".into()),
        Some(previous) if next == previous => Ok(false),
        Some(previous) if next.committed_presentation <= previous.committed_presentation => {
            Err("X11 held state changed without advancing the presentation".into())
        }
        Some(previous)
            if next.semantic.trace_record_count <= previous.semantic.trace_record_count =>
        {
            Err("X11 trace did not advance with the new presentation".into())
        }
        // The game publishes boundaries and the last recorded presentation,
        // not every intervening frame.
        Some(_) => Ok(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::native_runner::x11_receipt::tests::{
        capture_plan, capture_prefix, committed_state,
    };

    #[test]
    fn allows_sparse_advancement_but_never_releases_a_replaced_or_duplicate_hold() {
        let plan = capture_plan();
        let (records, trace) = capture_prefix(&plan, 1, "menu");
        let first = committed_state(&records, &trace, 1);
        assert_eq!(is_new_publication(None, &first), Ok(true));
        assert_eq!(is_new_publication(Some(&first), &first), Ok(false));
        let mut later = first.clone();
        later.window_token = Some(2);
        assert!(is_new_publication(Some(&first), &later).is_err());
        later.committed_presentation = 5;
        assert!(is_new_publication(None, &later).is_err());
        assert!(is_new_publication(Some(&first), &later).is_err());
        later.semantic.trace_record_count += 4;
        assert_eq!(is_new_publication(Some(&first), &later), Ok(true));
        assert!(is_new_publication(Some(&later), &first).is_err());
    }
}
