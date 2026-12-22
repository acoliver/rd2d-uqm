//! Verify and retain one held X11 presentation before releasing it.

use super::x11::{self, X11Capture};
use super::x11_receipt::{self, CheckedObligation, VisualObligation, X11WindowObservation};
use super::{
    opened_parent, sys, verify_checkpoints_from, CheckpointPolicy, NativeWindowChildState,
};
use crate::automation::native_capture::validate_checkpoint_rgb;
use crate::automation::native_checkpoint::{NativeCheckpoint, NativeCheckpointPlan};
use crate::automation::native_trace_cursor::TraceCursor;
use crate::automation::native_window::{NativeWindowAckPublisher, NativeWindowStateReader};
use crate::automation::script::Action;
use crate::automation::trace::{RecordKind, TraceRecord};
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::AsFd as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(super) struct HeldTransaction<'a> {
    pub(super) reader: &'a NativeWindowStateReader,
    pub(super) publisher: &'a NativeWindowAckPublisher,
    pub(super) plan: &'a NativeCheckpointPlan,
    pub(super) automation: &'a Path,
    pub(super) receipts: &'a Path,
    pub(super) trace_limit: u64,
    pub(super) png_limit: u64,
}

impl HeldTransaction<'_> {
    // Only the Linux-only x11_supervise module acknowledges through the real
    // X11 capture; the transaction test drives acknowledge_with directly.
    #[cfg(target_os = "linux")]
    pub(super) fn acknowledge(
        &self,
        cursor: &mut TraceCursor,
        state: &NativeWindowChildState,
        handled: usize,
        deadline: Instant,
    ) -> Result<usize, String> {
        self.acknowledge_with(cursor, state, handled, deadline, || {
            let limit = usize::try_from(self.png_limit).map_err(|e| e.to_string())?;
            x11::capture(state.pid, state.client_bounds, deadline, limit)
        })
    }

    fn acknowledge_with(
        &self,
        cursor: &mut TraceCursor,
        state: &NativeWindowChildState,
        handled: usize,
        deadline: Instant,
        mut grab: impl FnMut() -> Result<X11Capture, String>,
    ) -> Result<usize, String> {
        self.require_held(state, deadline)?;
        let (trace_path, trace) = read_trace(self.automation, self.trace_limit)?;
        let checked = verify_checkpoints_from(
            cursor,
            Some(self.plan),
            state,
            handled,
            CheckpointPolicy::CommittedPrefixOnly,
            || Ok(trace.as_slice()),
        )
        .map_err(|error| error.to_string())?;
        // require_held above re-read the state through the reader's schema
        // validation, which rejects a non-v2 publication, so the committed
        // trace prefix is present here.
        let commitment = state
            .trace_prefix
            .as_ref()
            .ok_or_else(|| "X11 transaction lost its committed trace prefix".to_string())?;
        let prefix = &trace[..commitment.byte_length as usize];
        let records = cursor.loaded_records(state.semantic.trace_record_count as usize);
        check_latest_presentation(records, state)?;
        let built = build_obligations(
            checked,
            &self.plan.checkpoints[handled..handled + checked.len()],
            state,
            self.automation,
            self.png_limit,
            &mut grab,
        )?;
        let ack = x11_receipt::retain_verified_receipt(
            self.receipts,
            self.plan,
            state,
            built.observations.as_ref(),
            &built.obligations,
            prefix,
            records,
        )?;
        let count = handled + built.obligations.len();
        // Recheck backing bytes without deriving a second set of obligations.
        recheck_retained(
            &trace_path,
            prefix,
            self.trace_limit,
            built.references,
            self.png_limit,
        )?;
        self.require_held(state, deadline)?;
        self.publisher
            .acknowledge(&ack.nonce, ack.committed_presentation)?;
        Ok(count)
    }

    fn require_held(
        &self,
        state: &NativeWindowChildState,
        deadline: Instant,
    ) -> Result<(), String> {
        if Instant::now() >= deadline {
            return Err("X11 hold verification deadline expired".into());
        }
        let current = self
            .reader
            .read(&state.nonce, state.pid, state.requested_client_bounds)?;
        if current != *state {
            return Err("X11 state changed before acknowledgement".into());
        }
        Ok(())
    }
}

fn read_trace(automation: &Path, trace_limit: u64) -> Result<(PathBuf, Vec<u8>), String> {
    let trace_path = automation.join("trace.jsonl");
    let trace = read_and_sync(&trace_path, trace_limit)?;
    Ok((trace_path, trace))
}

fn check_latest_presentation(
    records: &[TraceRecord],
    state: &NativeWindowChildState,
) -> Result<(), String> {
    let latest = records
        .iter()
        .rev()
        .find(|record| record.kind == RecordKind::Presentation);
    if !latest
        .and_then(|record| record.presentation.as_ref())
        .is_some_and(|frame| {
            frame.count == state.committed_presentation
                && frame.width == state.client_bounds.width
                && frame.height == state.client_bounds.height
        })
    {
        return Err("held state does not match the latest committed trace presentation".into());
    }
    Ok(())
}

struct BuiltObligations {
    observations: Option<X11WindowObservation>,
    obligations: Vec<CheckedObligation>,
    references: Vec<(PathBuf, String)>,
}

fn build_obligations(
    checked: Vec<super::VerifiedCheckpoint>,
    steps: &[NativeCheckpoint],
    state: &NativeWindowChildState,
    automation: &Path,
    png_limit: u64,
    grab: &mut dyn FnMut() -> Result<X11Capture, String>,
) -> Result<BuiltObligations, String> {
    let mut observations = None;
    let mut obligations = Vec::with_capacity(checked.len());
    let mut references = Vec::new();
    for (check, step) in checked.into_iter().zip(steps) {
        let (obligation, reference) = build_obligation(
            &check,
            step,
            state,
            automation,
            png_limit,
            grab,
            &mut observations,
        )?;
        if let Some(reference) = reference {
            references.push(reference);
        }
        obligations.push(obligation);
    }
    Ok(BuiltObligations {
        observations,
        obligations,
        references,
    })
}

fn build_obligation(
    check: &super::VerifiedCheckpoint,
    step: &NativeCheckpoint,
    state: &NativeWindowChildState,
    automation: &Path,
    png_limit: u64,
    grab: &mut dyn FnMut() -> Result<X11Capture, String>,
    observations: &mut Option<X11WindowObservation>,
) -> Result<(CheckedObligation, Option<(PathBuf, String)>), String> {
    match (&step.action, &check.reference) {
        (Action::Capture(capture), Some(reference)) => {
            let visual = build_visual(
                capture,
                reference,
                step,
                state,
                automation,
                png_limit,
                grab,
                observations,
            )?;
            let reference_digest = super::sha256_hex(&visual.reference_png);
            let path = automation.join("captures").join(&reference.filename);
            Ok((
                CheckedObligation::Visual(visual),
                Some((path, reference_digest)),
            ))
        }
        (Action::Capture(_), None) | (_, Some(_)) => {
            Err("verified capture reference differs from the checkpoint plan".into())
        }
        (_, None) => Ok((
            CheckedObligation::Semantic {
                action_index: step.action_index,
                checkpoint_id: step.id.clone(),
                class: step.class,
            },
            None,
        )),
    }
}

fn build_visual(
    capture: &crate::automation::script::CaptureStep,
    reference: &crate::automation::native_checkpoint::CaptureReference,
    step: &NativeCheckpoint,
    state: &NativeWindowChildState,
    automation: &Path,
    png_limit: u64,
    grab: &mut dyn FnMut() -> Result<X11Capture, String>,
    observations: &mut Option<X11WindowObservation>,
) -> Result<VisualObligation, String> {
    let path = automation.join("captures").join(&reference.filename);
    let reference_png = read_and_sync(&path, png_limit)?;
    let native = grab()?;
    let observation = X11WindowObservation {
        xid: u64::from(native.window.xid),
        pid: native.window.pid,
        client_bounds: native.window.bounds,
    };
    if observations
        .as_ref()
        .is_some_and(|prior| prior != &observation)
    {
        return Err("X11 window changed between captures of the held presentation".into());
    }
    *observations = Some(observation);
    validate_checkpoint_rgb(
        &reference_png,
        &native.png,
        state.client_bounds.width,
        state.client_bounds.height,
        png_limit,
    )?;
    Ok(VisualObligation {
        action_index: step.action_index,
        checkpoint_id: step.id.clone(),
        capture_label: capture.label.clone(),
        capture_trace_sequence: reference.trace_sequence,
        presentation: reference.presentation.clone(),
        reference_png,
        native_png: native.png,
        pixels_verified: true,
    })
}

fn recheck_retained(
    trace_path: &Path,
    prefix: &[u8],
    trace_limit: u64,
    references: Vec<(PathBuf, String)>,
    png_limit: u64,
) -> Result<(), String> {
    let retained = super::read_regular_file_nofollow_bounded(trace_path, trace_limit)?;
    if !retained.starts_with(prefix) {
        return Err("held trace changed before acknowledgement".into());
    }
    for (path, digest) in references {
        let bytes = super::read_regular_file_nofollow_bounded(&path, png_limit)?;
        if super::sha256_hex(&bytes) != digest {
            return Err("held reference readback changed before acknowledgement".into());
        }
    }
    Ok(())
}

fn read_and_sync(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let (parent, filename) = opened_parent(path)?;
    let descriptor = sys::fd::open_at(
        parent.as_fd(),
        &filename,
        sys::O_RDONLY | sys::O_CLOEXEC | sys::O_NOFOLLOW | sys::O_NONBLOCK,
        0,
    )
    .map_err(|e| format!("open {}: {e}", path.display()))?;
    let file = File::from(descriptor);
    let inspect = || file.metadata();
    let read = || -> io::Result<Vec<u8>> {
        let metadata = inspect()?;
        if !metadata.is_file() || metadata.len() > limit {
            return Err(io::Error::other("evidence is not a bounded regular file"));
        }
        let mut bytes = Vec::new();
        (&file)
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 != metadata.len() || inspect()?.len() != metadata.len() {
            return Err(io::Error::other("evidence changed length while reading"));
        }
        file.sync_all()?;
        File::from(parent).sync_all()?;
        Ok(bytes)
    };
    read().map_err(|e| format!("read and sync {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::native_runner::x11_receipt::tests::{
        capture_plan, capture_prefix, committed_state,
    };
    use std::{fs, time::Duration};

    fn png(value: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1280, 960);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![value; 1280 * 960 * 3])
            .unwrap();
        writer.finish().unwrap();
        bytes
    }

    #[test]
    fn acknowledgement_is_last_and_failure_leaves_the_previous_ack_intact() {
        let reference = png(3);
        for failure in [
            None,
            Some("pixels"),
            Some("receipt"),
            Some("state"),
            Some("trace"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let automation = root.path().join("automation");
            let receipts = root.path().join("x11-checkpoints");
            fs::create_dir_all(automation.join("captures")).unwrap();
            fs::create_dir(&receipts).unwrap();
            let plan = capture_plan();
            let (records, trace) = capture_prefix(&plan, 2, "menu");
            let mut state = committed_state(&records, &trace, 2);
            // The grab below binds XID 12.
            state.os_window = Some(crate::automation::native_window::NativeOsWindow::X11(12));
            let trace_path = automation.join("trace.jsonl");
            fs::write(&trace_path, trace.as_bytes()).unwrap();
            let state_path = automation.join("native-window-state.json");
            fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
            let ack_path = automation.join("native-window-ack.json");
            let publisher = NativeWindowAckPublisher::bind(&ack_path).unwrap();
            publisher.acknowledge(&state.nonce, 1).unwrap();
            let prior = fs::read(&ack_path).unwrap();
            let reader = NativeWindowStateReader::bind(&state_path, 65536).unwrap();
            fs::write(automation.join("captures/menu.png"), &reference).unwrap();
            if failure == Some("receipt") {
                fs::write(receipts.join("2.json"), b"keep this file").unwrap();
            }
            let transaction = HeldTransaction {
                reader: &reader,
                publisher: &publisher,
                plan: &plan,
                automation: &automation,
                receipts: &receipts,
                trace_limit: 65536,
                png_limit: 8 * 1024 * 1024,
            };
            let result = transaction.acknowledge_with(
                &mut TraceCursor::default(),
                &state,
                0,
                Instant::now() + Duration::from_secs(10),
                || {
                    assert_eq!(fs::read(&ack_path).unwrap(), prior);
                    assert!(!receipts.join("checkpoint-0.png").exists());
                    if failure == Some("state") {
                        let mut changed = state.clone();
                        changed.window_token = Some(2);
                        fs::write(&state_path, serde_json::to_vec(&changed).unwrap()).unwrap();
                    }
                    if failure == Some("trace") {
                        fs::write(&trace_path, trace.replace("normal", "edited")).unwrap();
                    }
                    Ok(X11Capture {
                        window: x11::X11Window {
                            pid: state.pid,
                            xid: 12,
                            bounds: state.client_bounds,
                        },
                        png: if failure == Some("pixels") {
                            png(4)
                        } else {
                            reference.clone()
                        },
                    })
                },
            );
            match failure {
                None => {
                    assert_eq!(result.unwrap(), 1);
                    let ack: serde_json::Value =
                        serde_json::from_slice(&fs::read(ack_path).unwrap()).unwrap();
                    let receipt: serde_json::Value =
                        serde_json::from_slice(&fs::read(receipts.join("2.json")).unwrap())
                            .unwrap();
                    assert_eq!(ack, receipt["intended_ack"]);
                    assert_eq!(ack["committed_presentation"], 2);
                    assert_eq!(
                        fs::read(receipts.join("checkpoint-0.png")).unwrap(),
                        reference
                    );
                }
                Some(kind) => {
                    assert!(result.is_err(), "expected {kind} to fail");
                    assert_eq!(fs::read(&ack_path).unwrap(), prior);
                    assert_eq!(receipts.join("checkpoint-0.png").exists(), kind != "pixels");
                    if kind == "receipt" {
                        assert_eq!(
                            fs::read(receipts.join("2.json")).unwrap(),
                            b"keep this file"
                        );
                    }
                }
            }
        }
    }
}
