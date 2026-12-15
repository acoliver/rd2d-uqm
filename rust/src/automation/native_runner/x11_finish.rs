//! Final checks after the supervised Linux child has exited.

#[cfg(target_os = "linux")]
use super::read_regular_file_nofollow_bounded;
use super::{NativeWindowChildState, TraceRecord};
use crate::automation::lifecycle::TeardownReceipt;
use crate::automation::native_checkpoint::NativeCheckpointPlan;
use crate::automation::outcome::TerminalClass;
use crate::automation::trace::RecordKind;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::ExitStatus;

// Only the Linux-only x11_supervise module reads the exit evidence.
#[cfg(target_os = "linux")]
pub(super) fn verify_exit(
    output: &Path,
    status: ExitStatus,
    last_acknowledged: &NativeWindowChildState,
    plan: &NativeCheckpointPlan,
    handled: usize,
    trace_limit: u64,
) -> Result<(), String> {
    if !status.success() {
        return Err(format!("X11 child did not exit successfully: {status}"));
    }
    let trace = read_regular_file_nofollow_bounded(&output.join("trace.jsonl"), trace_limit)?;
    let receipt =
        read_regular_file_nofollow_bounded(&output.join("teardown-complete.json"), 65536)?;
    verify_evidence(&trace, &receipt, last_acknowledged, plan, handled)
}

fn verify_evidence(
    trace: &[u8],
    receipt: &[u8],
    last_acknowledged: &NativeWindowChildState,
    plan: &NativeCheckpointPlan,
    handled: usize,
) -> Result<(), String> {
    if handled != plan.checkpoints.len() {
        return Err("X11 child exited with outstanding checkpoints".into());
    }
    let prefix = last_acknowledged
        .trace_prefix
        .as_ref()
        .and_then(|prefix| prefix.verify(trace))
        .ok_or("final trace does not extend the last acknowledged prefix")?;
    let text = std::str::from_utf8(trace).map_err(|error| format!("final trace UTF-8: {error}"))?;
    if !text.ends_with('\n') {
        return Err("final trace is not newline terminated".into());
    }
    let records: Vec<TraceRecord> = text
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()
        .map_err(|error| format!("parse final X11 trace: {error}"))?;
    if records
        .iter()
        .enumerate()
        .any(|(index, record)| record.sequence != index as u64 || !record.has_valid_schema())
    {
        return Err("final trace has an invalid schema or sequence".into());
    }
    let committed_count = prefix.iter().filter(|&&byte| byte == b'\n').count();
    if records[committed_count..].iter().any(|record| {
        record.kind == RecordKind::Presentation
            || record.present_seen > last_acknowledged.committed_presentation
    }) {
        return Err("final trace contains an unacknowledged presentation".into());
    }
    if plan.committed(&records)?.len() != handled {
        return Err("final trace does not contain all acknowledged checkpoints".into());
    }
    if records
        .iter()
        .filter(|record| record.kind == RecordKind::RunEnd)
        .count()
        != 1
        || !records.last().is_some_and(|record| {
            record.kind == RecordKind::RunEnd
                && record.terminal_reason.as_deref() == Some("success")
        })
    {
        return Err("final trace lacks a unique successful terminal record".into());
    }
    let receipt: TeardownReceipt = serde_json::from_slice(receipt)
        .map_err(|error| format!("parse X11 teardown receipt: {error}"))?;
    if receipt.schema != "uqm-teardown-v1"
        || receipt.terminal != Some(TerminalClass::Success)
        || receipt.game_status != 0
        || receipt.process_status != 0
        || !receipt.runtime_finalized
        || !receipt.runtime_deactivated
        || !receipt.callbacks_quiescent
        || !receipt.trace_durable
    {
        return Err("X11 teardown receipt does not prove successful durable exit".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::native_window::{
        native_window_trace_semantic_snapshot, NativeTracePrefix, NativeWindowBounds,
    };
    use crate::automation::trace::PresentationEvidence;
    use sha2::{Digest, Sha256};

    fn fixtures() -> (
        NativeCheckpointPlan,
        Vec<u8>,
        NativeWindowChildState,
        TeardownReceipt,
    ) {
        let route = br#"{"version":1,"name":"finish","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"finish"}]}"#;
        let script = crate::automation::parse_script(route, "route.json").unwrap();
        let script = crate::automation::validate_script(script, "route.json").unwrap();
        let plan = NativeCheckpointPlan::derive(route, &script).unwrap();
        let mut presented: TraceRecord = serde_json::from_value(serde_json::json!({
            "schema": 2, "run": 1, "sequence": 0, "input_seen": 0, "present_seen": 1,
            "elapsed_ms": 1, "kind": "presentation"
        }))
        .unwrap();
        presented.presentation = Some(PresentationEvidence {
            count: 1,
            generation: 0,
            width: 640,
            height: 480,
        });
        let prefix = presented.to_jsonl().unwrap().into_bytes();
        let bounds = NativeWindowBounds {
            x: 0,
            y: 0,
            width: 640,
            height: 480,
        };
        let state = NativeWindowChildState {
            schema: crate::automation::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA.into(),
            nonce: "a".repeat(64),
            pid: 42,
            sdl_window_id: None,
            window_token: Some(1),
            os_window: Some(crate::automation::native_window::NativeOsWindow::X11(
                0x3c00001,
            )),
            committed_presentation: 1,
            shown: true,
            requested_client_bounds: bounds,
            client_bounds: bounds,
            semantic: native_window_trace_semantic_snapshot(&[presented.clone()]).unwrap(),
            trace_prefix: Some(NativeTracePrefix {
                byte_length: prefix.len() as u64,
                sha256: format!("{:x}", Sha256::digest(&prefix)),
            }),
        };
        let terminal: TraceRecord = serde_json::from_value(serde_json::json!({
            "schema": 2, "run": 1, "sequence": 1, "input_seen": 0, "present_seen": 1,
            "elapsed_ms": 2, "kind": "run_end", "terminal_reason": "success"
        }))
        .unwrap();
        let mut trace = prefix;
        trace.extend(terminal.to_jsonl().unwrap().as_bytes());
        let receipt = TeardownReceipt {
            schema: "uqm-teardown-v1".into(),
            terminal: Some(TerminalClass::Success),
            game_status: 0,
            process_status: 0,
            runtime_finalized: true,
            runtime_deactivated: true,
            callbacks_quiescent: true,
            trace_durable: true,
        };
        (plan, trace, state, receipt)
    }

    #[test]
    fn requires_an_unmodified_acknowledged_prefix_and_terminal_success() {
        let (plan, mut trace, state, receipt) = fixtures();
        let receipt = serde_json::to_vec(&receipt).unwrap();
        verify_evidence(&trace, &receipt, &state, &plan, 0).unwrap();
        let prefix_len = state.trace_prefix.as_ref().unwrap().byte_length as usize;
        assert!(
            verify_evidence(&trace[..prefix_len], &receipt, &state, &plan, 0)
                .unwrap_err()
                .contains("terminal")
        );
        trace[0] = b' ';
        assert!(verify_evidence(&trace, &receipt, &state, &plan, 0)
            .unwrap_err()
            .contains("prefix"));
    }

    #[test]
    fn refuses_incomplete_teardown_and_unhandled_checkpoints() {
        let (plan, trace, state, mut receipt) = fixtures();
        receipt.trace_durable = false;
        let receipt = serde_json::to_vec(&receipt).unwrap();
        assert!(verify_evidence(&trace, &receipt, &state, &plan, 0)
            .unwrap_err()
            .contains("durable exit"));
        let route = br#"{"version":1,"name":"finish","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"shot"},{"action":"finish"}]}"#;
        let script = crate::automation::parse_script(route, "route.json").unwrap();
        let script = crate::automation::validate_script(script, "route.json").unwrap();
        let plan = NativeCheckpointPlan::derive(route, &script).unwrap();
        assert!(verify_evidence(&trace, &receipt, &state, &plan, 0)
            .unwrap_err()
            .contains("outstanding checkpoints"));
    }

    #[test]
    fn refuses_an_unacknowledged_presentation_even_with_clean_teardown() {
        let (plan, trace, state, receipt) = fixtures();
        let receipt = serde_json::to_vec(&receipt).unwrap();
        let prefix_len = state.trace_prefix.as_ref().unwrap().byte_length as usize;
        let mut presented: TraceRecord = serde_json::from_slice(&trace[..prefix_len]).unwrap();
        presented.sequence = 1;
        presented.present_seen = 2;
        presented.presentation.as_mut().unwrap().count = 2;
        let mut terminal: TraceRecord = serde_json::from_slice(&trace[prefix_len..]).unwrap();
        terminal.sequence = 2;
        let mut extended = trace[..prefix_len].to_vec();
        extended.extend(presented.to_jsonl().unwrap().bytes());
        extended.extend(terminal.to_jsonl().unwrap().bytes());
        assert!(verify_evidence(&extended, &receipt, &state, &plan, 0)
            .unwrap_err()
            .contains("unacknowledged presentation"));
    }
}
