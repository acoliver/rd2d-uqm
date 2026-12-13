use super::*;
use crate::automation::observer::Handle;
use crate::automation::trace::{has_completed_arilou_ship_spin, RecordKind};
use uqm_engine::observe::{CheckpointView, Observer, ShipSpinInvocation, ShipSpinOutcome};

fn observer(root: &std::path::Path, native: bool) -> (Arc<AutomationObserver>, Handle) {
    let parsed = crate::automation::parse_script(
        br#"{"version":1,"name":"ship-spin-trace","steps":[{"action":"finish"}],"budgets":{"max_input_ticks":10,"max_presentations":100,"max_wallclock_seconds":60}}"#,
        "test.json",
    )
    .unwrap_or_else(|error| panic!("parse script: {error}"));
    let script = crate::automation::validate_script(parsed, "test.json")
        .unwrap_or_else(|error| panic!("validate script: {error}"));
    let owner = AutomationObserver::init_with_native_checkpoints(
        script,
        root.into(),
        native.then_some(16384),
        uqm_engine::World::new().activity_control(),
        Default::default(),
        Default::default(),
    );
    let handle = Handle(owner.clone());
    (owner, handle)
}

#[test]
fn ship_spin_trace_publishes_typed_pair_through_the_application_observer() {
    let root = tempfile::tempdir().unwrap();
    let (owner, mut handle) = observer(root.path(), true);
    let invocation = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::PresentationStarted);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(invocation));
    handle.checkpoint(&CheckpointView::PresentationCompleted);
    handle.checkpoint(&CheckpointView::ShipSpinTerminal {
        invocation,
        outcome: ShipSpinOutcome::Natural,
    });
    owner.write_native_trace(true).unwrap();
    let trace = std::fs::read_to_string(root.path().join("trace.jsonl")).unwrap();
    let rows: Vec<serde_json::Value> = trace
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let spin: Vec<_> = rows
        .iter()
        .filter(|row| row["kind"] == "native_ship_spin")
        .collect();
    assert_eq!(
        spin.len(),
        2,
        "expected only the two ship-spin rows in {trace}"
    );
    let expected = invocation.into();
    let invocation = serde_json::json!({"ship_index": 1, "sequence": invocation.sequence()});
    assert_eq!(
        spin[0]["ship_spin"],
        serde_json::json!({"phase":"started", "invocation":invocation})
    );
    assert_eq!(
        spin[1]["ship_spin"],
        serde_json::json!({"phase":"terminal", "invocation":invocation, "outcome":"natural"})
    );
    assert_eq!(spin[0]["schema"], TraceRecord::NATIVE_SCHEMA);
    assert_eq!(spin[1]["schema"], TraceRecord::NATIVE_SCHEMA);
    assert!(spin[0]["sequence"].as_u64().unwrap() < spin[1]["sequence"].as_u64().unwrap());
    let mut records = parse_trace(&trace);
    assert!(has_completed_arilou_ship_spin(&records, 1, expected));
    assert!(!has_completed_arilou_ship_spin(&records, 2, expected));
    let terminal = records.pop().unwrap();
    assert!(!has_completed_arilou_ship_spin(&records, 1, expected));

    // Generic checkpoint rows, even with a completion label, are not spin terminals.
    let mut ending = TraceRecord::header(RecordKind::Checkpoint, 0, 0, 0);
    ending.sequence = terminal.sequence;
    ending.checkpoint = Some(crate::automation::trace::CheckpointEvidence {
        id: "ending_completed".into(),
    });
    records.push(ending);
    assert!(!has_completed_arilou_ship_spin(&records, 1, expected));
    records.pop();
    records.push(terminal);
    records.swap(1, 2);
    assert!(!has_completed_arilou_ship_spin(&records, 1, expected));
}

fn parse_trace(trace: &str) -> Vec<TraceRecord> {
    trace
        .lines()
        .map(|line| {
            TraceRecord::from_jsonl(line).unwrap_or_else(|error| panic!("trace record: {error}"))
        })
        .collect()
}

#[test]
fn ship_spin_trace_generic_ending_does_not_prove_completion_but_player_exit_does() {
    let root = tempfile::tempdir().unwrap();
    let (owner, mut handle) = observer(root.path(), true);
    let invocation = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(invocation));
    handle.checkpoint(&CheckpointView::Won);
    handle.checkpoint(&CheckpointView::PresentationStarted);
    handle.checkpoint(&CheckpointView::PresentationCompleted);
    owner.write_native_trace(true).unwrap();
    let path = root.path().join("trace.jsonl");
    let records = parse_trace(&std::fs::read_to_string(&path).unwrap());
    assert_eq!(
        records
            .iter()
            .filter(|row| row.kind == RecordKind::NativeShipSpin)
            .count(),
        1
    );
    assert!(!has_completed_arilou_ship_spin(
        &records,
        1,
        invocation.into()
    ));

    handle.checkpoint(&CheckpointView::ShipSpinTerminal {
        invocation,
        outcome: ShipSpinOutcome::Cancelled,
    });
    owner.write_native_trace(true).unwrap();
    let trace = std::fs::read_to_string(&path).unwrap();
    let records = parse_trace(&trace);
    assert_eq!(
        records
            .iter()
            .filter(|row| row.kind == RecordKind::NativeShipSpin)
            .count(),
        2
    );
    assert!(trace.contains(r#""outcome":"cancelled""#));
    assert!(has_completed_arilou_ship_spin(
        &records,
        1,
        invocation.into()
    ));

    // An aborted dispatch is not completion evidence.
    let aborted = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(aborted));
    handle.checkpoint(&CheckpointView::ShipSpinTerminal {
        invocation: aborted,
        outcome: ShipSpinOutcome::Interrupted,
    });
    owner.write_native_trace(true).unwrap();
    let trace = std::fs::read_to_string(&path).unwrap();
    assert!(trace.contains(r#""outcome":"interrupted""#));
    let records = parse_trace(&trace);
    assert!(!has_completed_arilou_ship_spin(&records, 1, aborted.into()));
    assert!(has_completed_arilou_ship_spin(
        &records,
        1,
        invocation.into()
    ));
}

#[test]
fn ship_spin_trace_does_not_add_records_without_native_journal() {
    let root = tempfile::tempdir().unwrap();
    let (owner, mut handle) = observer(root.path(), false);
    let before = owner.run.commit.next_sequence();
    let invocation = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(invocation));
    handle.checkpoint(&CheckpointView::ShipSpinTerminal {
        invocation,
        outcome: ShipSpinOutcome::Natural,
    });
    assert_eq!(owner.run.commit.next_sequence(), before);
}
