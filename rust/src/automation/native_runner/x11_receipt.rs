//! Durable checkpoint receipts for the Linux X11 finale proof.
//!
//! One receipt is retained per presentation binding that must be
//! acknowledged, so a replay can check each retained prefix against the
//! final trace and recompute the image comparison after the run:
//!
//! - `x11-checkpoints/<committed-presentation>.json`, the receipt, and for a
//!   visual obligation `x11-checkpoints/checkpoint-<action-index>.png`, the
//!   already-verified X11 grab written before the receipt.
//!
//! Every file is published with the runner's no-clobber file-and-parent
//! write, and the intended [`NativeWindowAck`] is returned only after both
//! writes succeed. This module never publishes an acknowledgement itself,
//! never writes outside the caller-supplied receipt directory, and never
//! reads or verifies evidence: all checks arrive as inputs. The only
//! evidence this module re-derives is the digests of the bytes it retains,
//! and it refuses a binding whose checked inputs do not match.
//!
//! Only the Linux runner and the tests use this module, so it follows the
//! cfg of its siblings in `native_runner`.
#![cfg(any(target_os = "linux", test))]

use super::write_json_atomic;
use crate::automation::native_checkpoint::{
    CheckpointClass, NativeCheckpoint, NativeCheckpointPlan,
};
use crate::automation::native_window::{
    native_window_trace_semantic_snapshot, NativeOsWindow, NativeTracePrefix, NativeWindowAck,
    NativeWindowBounds, NativeWindowChildState, NATIVE_WINDOW_ACK_SCHEMA,
};
use crate::automation::script::Action;
use crate::automation::trace::{PresentationEvidence, RecordKind, TraceRecord};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) const X11_CHECKPOINT_RECEIPT_SCHEMA: &str = "uqm-x11-checkpoint-receipt-v1";

/// Receipt directory inside the caller's fresh run root, per the barrier
/// design. The caller supplies the root; this module only the child name.
#[must_use]
pub(super) fn receipt_directory(run_root: &Path) -> PathBuf {
    run_root.join("x11-checkpoints")
}

/// The already-checked X11 observations bound to one committed presentation.
/// These establish window identity, not frame identity; the caller owns the
/// grab, the map-state and the bounds rechecks around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct X11WindowObservation {
    pub xid: u64,
    pub pid: u32,
    pub client_bounds: NativeWindowBounds,
}

/// The caller-verified reference to the output readback PNG for one capture
/// action, and the exact encoded bytes the caller compared pixel-wise. The
/// capture sequence and presentation come from the caller's verified trace
/// prefix, mirroring `NativeCheckpoint::capture_reference`; the caller
/// resolves the reference PNG inside the evidence captures directory by
/// label, never from a journal label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VisualObligation {
    pub action_index: usize,
    /// Plan checkpoint identity for this action index.
    pub checkpoint_id: String,
    /// Validated route label; the reference filename is `<label>.png`.
    pub capture_label: String,
    /// Sequence of the verified capture record in the checked prefix.
    pub capture_trace_sequence: u64,
    /// Presentation evidence of the verified capture reference record.
    pub presentation: PresentationEvidence,
    /// Encoded bytes of the reference output readback PNG, digested here.
    pub reference_png: Vec<u8>,
    /// Encoded bytes of the X11 `import -window` grab, digested and
    /// retained here.
    pub native_png: Vec<u8>,
    /// Verified by the caller: a decoded-frame match of the two PNGs with
    /// alpha and PNG encoding ignored. A mismatch gets no ack, so the
    /// caller must not pass this as `true`.
    pub pixels_verified: bool,
}

/// A checked obligation for one presentation binding. An explicit semantic
/// obligation (wait, assertion or fight action in this proof) needs no image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CheckedObligation {
    Visual(VisualObligation),
    Semantic {
        action_index: usize,
        checkpoint_id: String,
        class: CheckpointClass,
    },
}

impl CheckedObligation {
    fn action_index(&self) -> usize {
        match self {
            Self::Visual(visual) => visual.action_index,
            Self::Semantic { action_index, .. } => *action_index,
        }
    }

    fn checkpoint_id(&self) -> &str {
        match self {
            Self::Visual(visual) => &visual.checkpoint_id,
            Self::Semantic { checkpoint_id, .. } => checkpoint_id,
        }
    }
}

/// The retained receipt document, one per presentation binding.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct X11CheckpointReceipt {
    schema: String,
    /// Exact v2 child state publication the receipt binds to.
    state: NativeWindowChildState,
    /// The exact acknowledgement this receipt authorizes, carrying the same
    /// nonce and committed presentation as the state above.
    intended_ack: NativeWindowAck,
    /// Presentation binding and prefix commitment repeated at the top level
    /// so a replay can join receipts without walking the state.
    committed_presentation: u64,
    trace_prefix: NativeTracePrefix,
    nonce: String,
    checkpoint: CheckedReceipt,
    /// PID/XID/client bounds observed by the caller's X11 checks. A
    /// semantic-only boundary may be retained without an XID only when it
    /// carries no visual obligation; a visual one may not.
    observation: Option<X11ReceiptObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct X11ReceiptObservation {
    xid: u64,
    pid: u32,
    client_bounds: NativeWindowBounds,
}

/// The checked obligations of one presentation binding, in plan order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckedReceipt {
    /// Action indexes covered by this binding, strictly ascending. The
    /// caller passes exactly the obligations newly committed by this
    /// publication's prefix, plus any earlier still-outstanding obligation.
    committed_action_indexes: Vec<usize>,
    obligations: Vec<ReceiptObligation>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ReceiptObligation {
    Visual(ReceiptVisualObligation),
    Semantic {
        action_index: usize,
        checkpoint_id: String,
        class: CheckpointClass,
    },
}

/// Both encoded PNG identities of a verified visual obligation. The digests
/// cover the exact encoded bytes; the pixel verdict ignores encoding, so
/// both encodings are retained for the replay recompute.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptVisualObligation {
    action_index: usize,
    checkpoint_id: String,
    /// Reference filename inside the evidence captures directory.
    reference_filename: String,
    /// Trace record sequence of the verified capture reference record.
    capture_trace_sequence: u64,
    presentation: PresentationEvidence,
    reference: ReceiptPngDigest,
    native: ReceiptPngDigest,
    /// Retained receipt image inside this receipt directory, written before
    /// this receipt.
    retained_png: String,
    pixels_verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptPngDigest {
    byte_length: u64,
    sha256: String,
}

fn png_digest(bytes: &[u8]) -> Result<ReceiptPngDigest, String> {
    if bytes.is_empty() {
        return Err("checkpoint PNG evidence is empty".to_string());
    }
    Ok(ReceiptPngDigest {
        byte_length: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    })
}

fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn validate_visual(visual: &VisualObligation) -> Result<(), String> {
    if !visual.pixels_verified {
        return Err(format!(
            "checkpoint action {} has an unverified image comparison",
            visual.action_index
        ));
    }
    if visual.presentation.generation == 0 {
        return Err(format!(
            "checkpoint action {} reference has no generated frame",
            visual.action_index
        ));
    }
    if visual.checkpoint_id.is_empty() {
        return Err(format!(
            "checkpoint action {} has an empty checkpoint identity",
            visual.action_index
        ));
    }
    // The label becomes a captures filename only inside the caller's
    // evidence directory; mirror the script validator so no traversal or
    // control character reaches a receipt.
    if !crate::automation::script::is_valid_label(&visual.capture_label) {
        return Err(format!(
            "checkpoint action {} has an invalid capture label",
            visual.action_index
        ));
    }
    png_digest(&visual.reference_png)?;
    png_digest(&visual.native_png)?;
    Ok(())
}

/// Validate one checked obligation against the plan and the state's claimed
/// prefix records. Returns the checkpoint the obligation covers.
fn validate_obligation<'a>(
    plan: &'a NativeCheckpointPlan,
    state: &NativeWindowChildState,
    records: &[TraceRecord],
    obligation: &CheckedObligation,
) -> Result<&'a NativeCheckpoint, String> {
    let checkpoint = plan
        .checkpoints
        .iter()
        .find(|item| item.action_index == obligation.action_index())
        .ok_or_else(|| {
            format!(
                "checkpoint action {} is outside the selected plan",
                obligation.action_index()
            )
        })?;
    if checkpoint.id != obligation.checkpoint_id() {
        return Err(format!(
            "checkpoint action {} identity differs from the selected plan",
            obligation.action_index()
        ));
    }
    match (obligation, &checkpoint.action) {
        (CheckedObligation::Visual(visual), Action::Capture(step)) => {
            validate_visual(visual)?;
            if visual.capture_label != step.label {
                return Err(format!(
                    "checkpoint action {} label differs from the route capture step",
                    visual.action_index
                ));
            }
            // The presentation binding: the prefix must carry this action's
            // marker at the committed presentation with a generated frame.
            let marker = records.iter().find(|record| {
                record.kind == RecordKind::Checkpoint
                    && record
                        .checkpoint
                        .as_ref()
                        .is_some_and(|evidence| evidence.id == checkpoint.id)
            });
            let Some(marker) = marker else {
                return Err(format!(
                    "checkpoint action {} has no marker in the committed prefix",
                    visual.action_index
                ));
            };
            let frame = marker.presentation.as_ref().ok_or_else(|| {
                format!(
                    "checkpoint action {} marker lacks presentation evidence",
                    visual.action_index
                )
            })?;
            if frame.count != state.committed_presentation {
                return Err(format!(
                    "checkpoint action {} marker frame differs from the committed presentation",
                    visual.action_index
                ));
            }
            if frame.generation == 0 || *frame != visual.presentation {
                return Err(format!(
                    "checkpoint action {} presentation differs from its verified marker",
                    visual.action_index
                ));
            }
        }
        (CheckedObligation::Semantic { class, .. }, _) => {
            if checkpoint.class != *class || matches!(checkpoint.class, CheckpointClass::Capture) {
                return Err(format!(
                    "checkpoint action {} class differs from its plan obligation",
                    obligation.action_index()
                ));
            }
        }
        (CheckedObligation::Visual(_), _) => {
            return Err(format!(
                "checkpoint action {} is not a capture obligation",
                obligation.action_index()
            ));
        }
    }
    Ok(checkpoint)
}

/// Validate every checked input of one presentation binding before anything
/// is written. The plan, the v2 state and its prefix commitment, the intended
/// ack identity, the marker frame binding and the obligation classes are all
/// checked here, so an unchecked binding can never reach a receipt.
fn validate_binding(
    plan: &NativeCheckpointPlan,
    state: &NativeWindowChildState,
    prefix_bytes: &[u8],
    observation: Option<&X11WindowObservation>,
    obligations: &[CheckedObligation],
    records: &[TraceRecord],
) -> Result<(), String> {
    if state.schema != crate::automation::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA
        && state.schema != crate::automation::native_window::COMMITTED_WINDOW_STATE_SCHEMA
    {
        return Err("receipt requires a committed state publication".to_string());
    }
    if !is_lower_hex(&state.nonce, 64) {
        return Err("receipt state carries an invalid nonce".to_string());
    }
    if state.committed_presentation == 0 {
        return Err("receipt requires a nonzero committed presentation".to_string());
    }
    if !state.shown {
        return Err("receipt requires a shown committed presentation".to_string());
    }
    let prefix = state
        .trace_prefix
        .as_ref()
        .ok_or("receipt requires a committed trace prefix")?;
    if prefix.byte_length == 0
        || prefix.byte_length as usize != prefix_bytes.len()
        || !is_lower_hex(&prefix.sha256, 64)
        || format!("{:x}", Sha256::digest(prefix_bytes)) != prefix.sha256
    {
        return Err("receipt trace prefix commitment is malformed".to_string());
    }
    // The state's semantic snapshot must be exactly the snapshot of the
    // claimed prefix, so a receipt never binds a contradictory publication.
    let semantic = native_window_trace_semantic_snapshot(records)
        .map_err(|error| format!("checkpoint prefix semantic snapshot differs: {error:?}"))?;
    if semantic != state.semantic {
        return Err("state semantic snapshot differs from the claimed prefix".to_string());
    }

    let mut previous: Option<usize> = None;
    for obligation in obligations {
        validate_obligation(plan, state, records, obligation)?;
        if previous.is_some_and(|prior| prior >= obligation.action_index()) {
            return Err("checked obligations are not in strictly ascending plan order".to_string());
        }
        previous = Some(obligation.action_index());
    }

    match observation {
        Some(observed) => {
            if observed.pid != state.pid {
                return Err("X11 observation PID differs from the state publication".to_string());
            }
            if observed.client_bounds != state.client_bounds {
                return Err("X11 observation bounds differ from the state publication".to_string());
            }
            match state.os_window {
                Some(NativeOsWindow::X11(xid)) if xid != observed.xid => {
                    return Err(format!(
                        "state publication claims XID {xid:#x} but the grab bound XID {:#x}",
                        observed.xid
                    ));
                }
                Some(NativeOsWindow::X11(_)) | None => {}
                Some(_) => {
                    return Err(
                        "state publication claims a window that X11 tools cannot observe"
                            .to_string(),
                    );
                }
            }
        }
        // A semantic-only binding may be retained without an XID; a visual
        // obligation cannot, because it has a pixel to prove.
        None => {
            if obligations
                .iter()
                .any(|item| matches!(item, CheckedObligation::Visual(_)))
            {
                return Err(
                    "a visual obligation cannot be retained without an X11 observation".to_string(),
                );
            }
        }
    }
    Ok(())
}

fn receipt_obligation(obligation: &CheckedObligation) -> Result<ReceiptObligation, String> {
    Ok(match obligation {
        CheckedObligation::Semantic {
            action_index,
            checkpoint_id,
            class,
        } => ReceiptObligation::Semantic {
            action_index: *action_index,
            checkpoint_id: checkpoint_id.clone(),
            class: *class,
        },
        CheckedObligation::Visual(visual) => {
            let reference = png_digest(&visual.reference_png)?;
            let native = png_digest(&visual.native_png)?;
            ReceiptObligation::Visual(ReceiptVisualObligation {
                action_index: visual.action_index,
                checkpoint_id: visual.checkpoint_id.clone(),
                reference_filename: format!("{}.png", visual.capture_label),
                capture_trace_sequence: visual.capture_trace_sequence,
                presentation: visual.presentation.clone(),
                reference,
                native,
                retained_png: format!("checkpoint-{}.png", visual.action_index),
                pixels_verified: visual.pixels_verified,
            })
        }
    })
}

/// Retain one durable receipt for one presentation binding and return the
/// intended acknowledgement for the caller to publish through the normal
/// ack channel.
///
/// `receipt_dir` is the caller's `x11-checkpoints` directory inside a fresh
/// run root and must already exist. `prefix_bytes` are the exact journal
/// bytes the state's prefix commitment claims; they are re-digested here so
/// a receipt is never taken over bytes that changed since the caller's
/// check. For a visual obligation the verified X11 grab bytes are first
/// written as `checkpoint-<action-index>.png`, then the receipt
/// `<committed-presentation>.json` is written. Both writes are no-clobber
/// file-and-parent-sync operations; only after both succeed is the
/// [`NativeWindowAck`] returned. Nothing else is read or written, and no
/// acknowledgement is published to the child.
pub(super) fn retain_verified_receipt(
    receipt_dir: &Path,
    plan: &NativeCheckpointPlan,
    state: &NativeWindowChildState,
    observation: Option<&X11WindowObservation>,
    obligations: &[CheckedObligation],
    prefix_bytes: &[u8],
    records: &[TraceRecord],
) -> Result<NativeWindowAck, String> {
    validate_binding(plan, state, prefix_bytes, observation, obligations, records)?;
    let prefix = state
        .trace_prefix
        .as_ref()
        .ok_or_else(|| "checkpoint receipt requires a committed trace prefix".to_string())?;

    // The exact acknowledgement is computed before anything is written so
    // the receipt binds the same identity the controller would publish.
    let intended_ack = NativeWindowAck {
        schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
        nonce: state.nonce.clone(),
        committed_presentation: state.committed_presentation,
    };

    // A semantic-only receipt needs no image; a visual one persists the
    // verified grab first, so a receipt never outruns its evidence.
    for obligation in obligations {
        if let CheckedObligation::Visual(visual) = obligation {
            let retained_png = receipt_dir.join(format!("checkpoint-{}.png", visual.action_index));
            super::write_bytes_atomic_noclobber(&retained_png, &visual.native_png)?;
        }
    }

    let receipt_obligations = obligations
        .iter()
        .map(receipt_obligation)
        .collect::<Result<Vec<_>, _>>()?;
    let receipt = X11CheckpointReceipt {
        schema: X11_CHECKPOINT_RECEIPT_SCHEMA.to_string(),
        state: state.clone(),
        intended_ack: intended_ack.clone(),
        committed_presentation: state.committed_presentation,
        trace_prefix: prefix.clone(),
        nonce: state.nonce.clone(),
        checkpoint: CheckedReceipt {
            committed_action_indexes: obligations
                .iter()
                .map(CheckedObligation::action_index)
                .collect(),
            obligations: receipt_obligations,
        },
        observation: observation.map(|observed| X11ReceiptObservation {
            xid: observed.xid,
            pid: observed.pid,
            client_bounds: observed.client_bounds,
        }),
    };
    write_json_atomic(
        &receipt_dir.join(format!("{}.json", state.committed_presentation)),
        &receipt,
    )?;
    Ok(intended_ack)
}

/// Parse the claimed prefix into records with checked sequence and schema,
/// matching the runner's journal parse. The caller has already verified the
/// bytes against the commitment; this only fails if the caller's own
/// verified bytes were not well-formed records.
#[cfg(test)]
fn parse_prefix_records(prefix_bytes: &[u8]) -> Result<Vec<TraceRecord>, String> {
    let text = std::str::from_utf8(prefix_bytes)
        .map_err(|error| format!("checkpoint prefix UTF-8: {error}"))?;
    text.lines()
        .enumerate()
        .map(|(sequence, line)| {
            let record: TraceRecord = serde_json::from_str(line)
                .map_err(|error| format!("parse trace record: {error}"))?;
            if record.sequence != sequence as u64 || !record.has_valid_schema() {
                return Err("checkpoint prefix record sequence or schema differs".to_string());
            }
            Ok(record)
        })
        .collect()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::automation::native_checkpoint::NativeCheckpointPlan;
    use crate::automation::script::{parse_script, validate_script};
    use crate::automation::trace::CheckpointEvidence;
    use std::fs;

    fn retain_presentation_receipt(
        receipt_dir: &Path,
        plan: &NativeCheckpointPlan,
        state: &NativeWindowChildState,
        observation: Option<&X11WindowObservation>,
        obligations: &[CheckedObligation],
        prefix_bytes: &[u8],
    ) -> Result<NativeWindowAck, String> {
        let records = parse_prefix_records(prefix_bytes)?;
        retain_verified_receipt(
            receipt_dir,
            plan,
            state,
            observation,
            obligations,
            prefix_bytes,
            &records,
        )
    }

    const NONCE: &str = "a9f2c4e6b8d013579acebf1234567890abcdef1234567890abcdef1234567890";

    fn bounds() -> NativeWindowBounds {
        NativeWindowBounds {
            x: 80,
            y: 80,
            width: 1280,
            height: 960,
        }
    }

    pub(in crate::automation::native_runner) fn capture_plan() -> NativeCheckpointPlan {
        let source = br#"{"version":1,"name":"receipt","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"capture","label":"menu"},{"action":"wait_input_ticks","count":5},{"action":"finish"}]}"#;
        let script = validate_script(parse_script(source, "script.json").unwrap(), "script.json")
            .expect("test script validates");
        NativeCheckpointPlan::derive(source, &script).expect("test plan derives")
    }

    /// Build a verified prefix for the capture checkpoint of `plan`: one
    /// presentation, one capture record, one checkpoint marker, all at the
    /// given committed presentation.
    pub(in crate::automation::native_runner) fn capture_prefix(
        plan: &NativeCheckpointPlan,
        committed_presentation: u64,
        label: &str,
    ) -> (Vec<TraceRecord>, String) {
        let frame = PresentationEvidence {
            count: committed_presentation,
            generation: committed_presentation,
            width: 1280,
            height: 960,
        };
        let presented = TraceRecord {
            schema: TraceRecord::SCHEMA,
            run: 1,
            sequence: 0,
            input_seen: 0,
            present_seen: 1,
            elapsed_ms: 0,
            kind: RecordKind::Presentation,
            label: Some("normal".to_string()),
            from: None,
            to: None,
            terminal_reason: None,
            seed_application: None,
            presentation: Some(frame.clone()),
            activity: None,
            readiness: None,
            command_acknowledgement: None,
            checkpoint: None,
            failure: None,
            native_battle: None,
            #[cfg(feature = "debug-process")]
            ship_spin: None,
        };
        let mut capture = presented.clone();
        capture.sequence = 1;
        capture.kind = RecordKind::Capture;
        capture.label = Some(format!("{label}_gen{}", frame.generation));
        capture.present_seen = 0;
        let mut marker = capture.clone();
        marker.sequence = 2;
        marker.kind = RecordKind::Checkpoint;
        marker.checkpoint = Some(CheckpointEvidence {
            id: plan.checkpoints[0].id.clone(),
        });
        let records = vec![presented, capture, marker];
        let journal = records
            .iter()
            .map(|record| record.to_jsonl().expect("record serializes"))
            .collect::<String>();
        (records, journal)
    }

    pub(in crate::automation::native_runner) fn committed_state(
        records: &[TraceRecord],
        journal: &str,
        committed_presentation: u64,
    ) -> NativeWindowChildState {
        let semantic =
            native_window_trace_semantic_snapshot(records).expect("test semantic snapshot");
        NativeWindowChildState {
            schema: crate::automation::native_window::COMMITTED_NATIVE_WINDOW_STATE_SCHEMA
                .to_string(),
            nonce: NONCE.to_string(),
            pid: 1234,
            sdl_window_id: None,
            window_token: Some(7),
            os_window: Some(NativeOsWindow::X11(0x3c00001)),
            committed_presentation,
            shown: true,
            requested_client_bounds: bounds(),
            client_bounds: bounds(),
            semantic,
            trace_prefix: Some(NativeTracePrefix {
                byte_length: journal.len() as u64,
                sha256: format!("{:x}", Sha256::digest(journal.as_bytes())),
            }),
        }
    }

    fn visual_obligation(plan: &NativeCheckpointPlan) -> CheckedObligation {
        CheckedObligation::Visual(VisualObligation {
            action_index: 0,
            checkpoint_id: plan.checkpoints[0].id.clone(),
            capture_label: "menu".to_string(),
            capture_trace_sequence: 1,
            presentation: PresentationEvidence {
                count: 1,
                generation: 1,
                width: 1280,
                height: 960,
            },
            reference_png: b"reference-encoded-png".to_vec(),
            native_png: b"native-grab-encoded-png".to_vec(),
            pixels_verified: true,
        })
    }

    fn observation() -> X11WindowObservation {
        X11WindowObservation {
            xid: 0x3c00001,
            pid: 1234,
            client_bounds: bounds(),
        }
    }

    fn receipt_value(root: &Path, committed_presentation: u64) -> serde_json::Value {
        let path = root.join(format!("{committed_presentation}.json"));
        serde_json::from_slice(&fs::read(path).expect("receipt persists")).expect("receipt parses")
    }

    #[test]
    fn visual_receipt_persists_image_first_and_returns_the_exact_ack() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = receipt_directory(root.path());
        fs::create_dir(&dir).expect("receipt directory");
        let plan = capture_plan();
        let (records, journal) = capture_prefix(&plan, 1, "menu");
        let state = committed_state(&records, &journal, 1);
        let obligation = visual_obligation(&plan);

        let ack = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            Some(&observation()),
            &[obligation],
            journal.as_bytes(),
        )
        .expect("visual receipt retained");

        assert_eq!(
            ack,
            NativeWindowAck {
                schema: NATIVE_WINDOW_ACK_SCHEMA.to_string(),
                nonce: NONCE.to_string(),
                committed_presentation: 1,
            }
        );

        // The grab is retained byte-identical to the supplied PNG.
        assert_eq!(
            fs::read(dir.join("checkpoint-0.png")).expect("retained PNG"),
            b"native-grab-encoded-png"
        );

        let receipt = receipt_value(&dir, 1);
        assert_eq!(
            receipt["schema"],
            serde_json::json!(X11_CHECKPOINT_RECEIPT_SCHEMA)
        );
        assert_eq!(
            receipt["intended_ack"],
            serde_json::json!({
                "schema": NATIVE_WINDOW_ACK_SCHEMA,
                "nonce": NONCE,
                "committed_presentation": 1,
            })
        );
        assert_eq!(receipt["state"]["nonce"], serde_json::json!(NONCE));
        assert_eq!(
            receipt["state"]["committed_presentation"],
            serde_json::json!(1)
        );
        let obligation = &receipt["checkpoint"]["obligations"][0];
        assert_eq!(
            obligation["reference"]["sha256"],
            serde_json::json!(format!("{:x}", Sha256::digest(b"reference-encoded-png")))
        );
        assert_eq!(
            obligation["native"]["sha256"],
            serde_json::json!(format!("{:x}", Sha256::digest(b"native-grab-encoded-png")))
        );
        assert_eq!(
            obligation["reference"]["byte_length"],
            serde_json::json!(b"reference-encoded-png".len())
        );
        assert_eq!(
            obligation["native"]["byte_length"],
            serde_json::json!(b"native-grab-encoded-png".len())
        );
        assert_eq!(
            obligation["capture_trace_sequence"],
            serde_json::json!(records[1].sequence)
        );
        assert_eq!(
            obligation["reference_filename"],
            serde_json::json!("menu.png")
        );
        assert_eq!(
            obligation["retained_png"],
            serde_json::json!("checkpoint-0.png")
        );
        assert_eq!(obligation["pixels_verified"], serde_json::json!(true));
        assert_eq!(
            receipt["observation"]["xid"],
            serde_json::json!(0x3c00001u64)
        );
        assert_eq!(receipt["observation"]["pid"], serde_json::json!(1234));
    }

    #[test]
    fn a_state_claiming_another_window_than_the_grabbed_xid_is_refused() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = receipt_directory(root.path());
        fs::create_dir(&dir).expect("receipt directory");
        let plan = capture_plan();
        let (records, journal) = capture_prefix(&plan, 1, "menu");
        for claim in [
            NativeOsWindow::X11(0x3c00002),
            NativeOsWindow::Wayland,
            NativeOsWindow::MacosWindowNumber(9),
        ] {
            let mut state = committed_state(&records, &journal, 1);
            state.os_window = Some(claim);
            let error = retain_presentation_receipt(
                &dir,
                &plan,
                &state,
                Some(&observation()),
                &[visual_obligation(&plan)],
                journal.as_bytes(),
            )
            .expect_err("a claim the grab does not confirm");
            assert!(error.contains("claims"), "{claim:?}: {error}");
            assert!(!dir.join("1.json").exists());
            assert!(!dir.join("checkpoint-0.png").exists());
        }
    }

    #[test]
    fn semantic_only_receipt_needs_no_image_and_no_xid() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = receipt_directory(root.path());
        fs::create_dir(&dir).expect("receipt directory");
        let source = br#"{"version":1,"name":"semantic","budgets":{"max_input_ticks":100,"max_presentations":100,"max_wallclock_seconds":60},"steps":[{"action":"assert_activity","mask":0,"equals":0},{"action":"finish"}]}"#;
        let script = validate_script(parse_script(source, "script.json").unwrap(), "script.json")
            .expect("test script validates");
        let plan = NativeCheckpointPlan::derive(source, &script).expect("test plan derives");
        let frame = PresentationEvidence {
            count: 1,
            generation: 0,
            width: 1280,
            height: 960,
        };
        let presented = TraceRecord {
            schema: TraceRecord::SCHEMA,
            run: 1,
            sequence: 0,
            input_seen: 0,
            present_seen: 1,
            elapsed_ms: 0,
            kind: RecordKind::Presentation,
            label: Some("normal".to_string()),
            from: None,
            to: None,
            terminal_reason: None,
            seed_application: None,
            presentation: Some(frame.clone()),
            activity: None,
            readiness: None,
            command_acknowledgement: None,
            checkpoint: None,
            failure: None,
            native_battle: None,
            #[cfg(feature = "debug-process")]
            ship_spin: None,
        };
        let mut marker = presented.clone();
        marker.sequence = 1;
        marker.kind = RecordKind::Checkpoint;
        marker.checkpoint = Some(CheckpointEvidence {
            id: plan.checkpoints[0].id.clone(),
        });
        let records = vec![presented, marker];
        let journal = records
            .iter()
            .map(|record| record.to_jsonl().expect("record serializes"))
            .collect::<String>();
        let state = committed_state(&records, &journal, 1);
        let obligations = [CheckedObligation::Semantic {
            action_index: 0,
            checkpoint_id: plan.checkpoints[0].id.clone(),
            class: CheckpointClass::Assertion,
        }];

        let ack = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            None,
            &obligations,
            journal.as_bytes(),
        )
        .expect("semantic receipt retained");
        assert_eq!(ack.committed_presentation, 1);
        // No image was written for a semantic-only binding.
        assert!(!dir.join("checkpoint-0.png").exists());
        let receipt = receipt_value(&dir, 1);
        assert_eq!(receipt["observation"], serde_json::Value::Null);
        assert_eq!(
            receipt["checkpoint"]["obligations"][0]["class"],
            serde_json::json!("assertion")
        );
    }

    #[test]
    fn failure_paths_write_nothing_and_never_clobber_a_retained_receipt() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = receipt_directory(root.path());
        fs::create_dir(&dir).expect("receipt directory");
        let plan = capture_plan();
        let (records, journal) = capture_prefix(&plan, 1, "menu");
        let state = committed_state(&records, &journal, 1);
        let obligation = visual_obligation(&plan);

        // Unverified pixels get no receipt.
        let mut unverified = obligation.clone();
        if let CheckedObligation::Visual(visual) = &mut unverified {
            visual.pixels_verified = false;
        }
        let error = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            Some(&observation()),
            &[unverified],
            journal.as_bytes(),
        )
        .expect_err("unverified pixels");
        assert!(error.contains("unverified"));
        assert!(!dir.join("checkpoint-0.png").exists());
        assert!(!dir.join("1.json").exists());

        // A visual obligation cannot be retained without an XID.
        let error = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            None,
            std::slice::from_ref(&obligation),
            journal.as_bytes(),
        )
        .expect_err("visual without XID");
        assert!(error.contains("without an X11 observation"));

        // A PID mismatch is refused.
        let wrong_pid = X11WindowObservation {
            xid: 0x3c00001,
            pid: 4321,
            client_bounds: bounds(),
        };
        let error = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            Some(&wrong_pid),
            std::slice::from_ref(&obligation),
            journal.as_bytes(),
        )
        .expect_err("wrong PID");
        assert!(error.contains("PID"));

        // A change to the committed bytes must fail even if it still parses.
        let mut tampered = journal.as_bytes().to_vec();
        tampered.insert(0, b' ');
        let error = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            Some(&observation()),
            std::slice::from_ref(&obligation),
            &tampered,
        )
        .expect_err("tampered prefix");
        assert!(error.contains("malformed"));
        assert!(!dir.join("checkpoint-0.png").exists());
        assert!(!dir.join("1.json").exists());

        // A receipt for an already-retained presentation never clobbers.
        retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            Some(&observation()),
            std::slice::from_ref(&obligation),
            journal.as_bytes(),
        )
        .expect("first receipt retained");
        let retained = fs::read(dir.join("1.json")).expect("first receipt");
        let error = retain_presentation_receipt(
            &dir,
            &plan,
            &state,
            Some(&observation()),
            &[obligation],
            journal.as_bytes(),
        )
        .expect_err("clobber refused");
        assert!(!error.is_empty());
        assert_eq!(
            fs::read(dir.join("1.json")).expect("receipt unchanged"),
            retained
        );
    }
}
