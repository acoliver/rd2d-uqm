use super::*;
use crate::automation::observer::Handle;
use std::{cell::Cell, rc::Rc, sync::mpsc::Sender};
use uqm_engine::{
    graphics::{
        context::LoadedContext,
        drawable::LoadedDrawable,
        geometry::Rect,
        present::{PresentObserver, PresentationSource, Redraw, RestoreFact},
        presentation_diagnostics::PresentationSample,
        presented_frame::PresentedFrame,
        renderer::Renderer,
        state::{VideoMode, SCREEN_HEIGHT, SCREEN_WIDTH},
    },
    host::{
        Display, PresentFrame, RestoreArmed, RestoreDelivery, RestoreDeliveryStatus, RestoreReceipt,
    },
    observe::{CheckpointView, Observer, ShipSpinInvocation, ShipSpinOutcome},
};

#[derive(Default)]
struct DisplayRecord {
    count: Cell<u64>,
    armed: Cell<Option<RestoreArmed>>,
}

struct FakeDisplay {
    record: Rc<DisplayRecord>,
    gate: RestoreDelivery,
}

impl Display for FakeDisplay {
    fn present(
        &mut self,
        _: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        let count = self.record.count.get() + 1;
        self.record.count.set(count);
        Some(PresentedFrame {
            count,
            generation: capture(count, &[]).expect("live scheduler capture generation"),
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        })
    }

    fn present_with_restore_request(
        &mut self,
        frame: &PresentFrame<'_>,
        invocation: Option<ShipSpinInvocation>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> (Option<PresentedFrame>, Option<RestoreArmed>) {
        let result = self.present(frame, capture);
        let armed = invocation.map(|invocation| self.gate.arm(invocation));
        self.record.armed.set(armed);
        (result, armed)
    }

    fn service_restore_delivery(&mut self, armed: RestoreArmed) -> RestoreDeliveryStatus {
        self.gate.service_status(armed)
    }

    fn record(&mut self, _: PresentationSample) {}

    #[cfg(feature = "debug-process")]
    fn native_window(
        &mut self,
        _: bool,
    ) -> (uqm_engine::host::WindowToken, u32, (i32, i32, u32, u32)) {
        unreachable!("no native window")
    }

    fn reconfigure(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
        unreachable!("no reconfiguration")
    }
}

fn receipt(armed: RestoreArmed, presented_time: f64) -> RestoreReceipt {
    RestoreReceipt {
        key: armed.key(),
        invocation: armed.invocation(),
        presented_time,
    }
}

fn hooks(owner: &Arc<AutomationObserver>) -> Box<dyn PresentObserver> {
    input_ffi::graphics_options(Some(owner.clone()))
        .observer
        .unwrap()
}

fn fixture(root: &std::path::Path) -> Arc<AutomationObserver> {
    let path = "test.json";
    let script = crate::automation::validate_script(
        crate::automation::parse_script(
            br#"{"version":1,"name":"restore-receipt","steps":[{"action":"wait_presentations","count":8},{"action":"finish"}],"budgets":{"max_input_ticks":10,"max_presentations":20,"max_wallclock_seconds":60}}"#,
            path,
        ).unwrap(),
        path,
    ).unwrap();
    AutomationObserver::init_with_native_checkpoints(
        script,
        root.into(),
        None,
        uqm_engine::World::new().activity_control(),
        Default::default(),
        Default::default(),
    )
}

fn present_counts(owner: &AutomationObserver) -> (u64, u64) {
    let inner = owner.inner.lock();
    let ActionPhase::WaitingPresentations { remaining } = inner.sched_state.phase else {
        panic!(
            "expected live presentation wait, got {:?}",
            inner.sched_state
        );
    };
    (inner.present_seen, 8 - remaining)
}

fn terminal(handle: &mut Handle, invocation: ShipSpinInvocation, outcome: ShipSpinOutcome) {
    handle.checkpoint(&CheckpointView::ShipSpinTerminal {
        invocation,
        outcome,
    });
}

#[test]
fn arilou_receipt_coordinator_keeps_real_committed_presents_unchanged() {
    fn run(enabled: bool) -> (u64, u64) {
        let root = tempfile::tempdir().unwrap();
        let owner = fixture(root.path());
        let mut handle = Handle(owner.clone());
        let renderer = Renderer::new();
        let record = Rc::new(DisplayRecord::default());
        let gate = RestoreDelivery::default();
        let sender: Sender<RestoreReceipt> = gate.sender();
        renderer.init_test_display(
            VideoMode::default(),
            Box::new(FakeDisplay {
                record: record.clone(),
                gate,
            }),
        );
        renderer.set_test_present_observer(hooks(&owner));
        let mut ingress = hooks(&owner);
        assert!(!tests::process_supplied(&owner));
        assert_eq!(present_counts(&owner), (0, 0));

        let stale = ShipSpinInvocation::new(1);
        let spin = ShipSpinInvocation::new(1);
        let other_ship = ShipSpinInvocation::new(2);
        assert!(!handle.capture_ship_spin_restore(spin), "default off");
        if enabled {
            owner.enable_headless_restore_receipts();
        }
        let mut synthetic_gate = RestoreDelivery::default();
        let stale_marker = synthetic_gate.arm(stale);
        let early = synthetic_gate.arm(spin);
        let other_marker = synthetic_gate.arm(other_ship);

        terminal(&mut handle, spin, ShipSpinOutcome::Natural); // no Started
        ingress.restore_fact(&renderer, RestoreFact::Armed(early));
        ingress.restore_fact(&renderer, RestoreFact::Receipt(receipt(early, 1.0)));
        assert_eq!(owner.accepted_restore_receipt(), None);

        handle.checkpoint(&CheckpointView::ShipSpinStarted(stale));
        terminal(&mut handle, stale, ShipSpinOutcome::Natural);
        ingress.restore_fact(&renderer, RestoreFact::Armed(stale_marker));
        handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
        let requested = handle.capture_ship_spin_restore(spin);
        terminal(&mut handle, stale, ShipSpinOutcome::Natural);
        terminal(&mut handle, other_ship, ShipSpinOutcome::Natural);
        ingress.restore_fact(&renderer, RestoreFact::Receipt(receipt(stale_marker, 1.0)));
        handle.checkpoint(&CheckpointView::Won);
        handle.checkpoint(&CheckpointView::PresentationStarted);
        handle.checkpoint(&CheckpointView::PresentationCompleted);
        assert!(owner.ending.lock().presentation_completed);
        handle.checkpoint(&CheckpointView::PresentationCancelled);
        ingress.restore_fact(&renderer, RestoreFact::Armed(early));
        ingress.restore_fact(&renderer, RestoreFact::Receipt(receipt(early, 2.0)));
        assert_eq!(owner.accepted_restore_receipt(), None);
        terminal(&mut handle, spin, ShipSpinOutcome::Natural);
        ingress.restore_fact(&renderer, RestoreFact::Receipt(receipt(early, 3.0)));
        ingress.restore_fact(&renderer, RestoreFact::Armed(stale_marker));
        ingress.restore_fact(&renderer, RestoreFact::Armed(other_marker));
        ingress.restore_fact(&renderer, RestoreFact::Receipt(receipt(stale_marker, 3.0)));
        assert_eq!(
            owner.accepted_restore_receipt(),
            None,
            "a completed terminal needs its own later marker"
        );

        renderer.swap_buffers(Redraw::Yes);
        let draw = LoadedDrawable::display(&renderer, 0);
        let context = LoadedContext::create(&renderer, c"restore receipt");
        let lease = context.lease();
        lease.set_frame(draw.lease().context_frame(0));
        let area = Rect::new(0, 0, SCREEN_WIDTH as i16, SCREEN_HEIGHT as i16);
        // Drive the same executed save/restore and callback-completion seam
        // in both cases, even when application receipt acceptance is off.
        let id = renderer.begin_ship_spin_restore(spin);
        lease.save_screen_region_for(area, id);
        renderer.drain();
        lease.restore_screen_region_for(area, id);
        assert!(renderer.finish_restore_invocation(id));
        renderer.commit_from(PresentationSource::InputLoopComplete);
        let armed = record
            .armed
            .get()
            .expect("renderer armed the exact acquisition");
        let valid = receipt(armed, 7.0);
        let before = present_counts(&owner);
        assert_eq!(before, (2, 2));
        assert_eq!(
            owner.accepted_restore_receipt(),
            None,
            "marker alone is not a receipt"
        );
        // Inject at actual application ingress so coordinator rejection is
        // exercised even for facts the display gate would normally filter.
        ingress.restore_fact(&renderer, RestoreFact::Armed(early));
        for invalid in [
            receipt(early, 4.0),
            RestoreReceipt {
                key: stale_marker.key(),
                ..valid
            },
            RestoreReceipt {
                invocation: stale,
                ..valid
            },
            RestoreReceipt {
                invocation: other_ship,
                ..valid
            },
        ] {
            ingress.restore_fact(&renderer, RestoreFact::Receipt(invalid));
            assert_eq!(owner.accepted_restore_receipt(), None);
        }
        sender.send(valid).unwrap();
        renderer.observe_restore_delivery();
        assert_eq!(
            owner.accepted_restore_receipt(),
            enabled.then_some(valid),
            "ordered receipt reaches the application coordinator"
        );
        assert_eq!(requested, enabled, "active Arilou dispatch");
        assert_eq!(
            present_counts(&owner),
            before,
            "service cannot commit a present"
        );
        assert_eq!(record.count.get(), 2, "service cannot swap");
        sender.send(valid).unwrap();
        renderer.observe_restore_delivery();
        handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
        terminal(&mut handle, spin, ShipSpinOutcome::Natural);
        ingress.restore_fact(&renderer, RestoreFact::Armed(armed));
        ingress.restore_fact(&renderer, RestoreFact::Receipt(receipt(armed, 9.0)));
        assert_eq!(
            owner.accepted_restore_receipt(),
            enabled.then_some(valid),
            "cannot replace the accepted receipt"
        );
        renderer.swap_buffers(Redraw::Yes);
        let measured = present_counts(&owner);
        assert_eq!(measured, (3, 3));
        assert_eq!(record.count.get(), 3);
        assert_eq!(owner.terminal_class(), None);
        eprintln!(
            "receipt_enabled={enabled} before_service={before:?} final={measured:?} (watchdog presents, scheduler CommittedPresent decrements)"
        );
        drop((lease, context, draw));
        renderer.uninit_test_display();
        measured
    }
    assert_eq!(run(false), run(true));
}

/// Drive one dispatch through the coordinator and report the accepted receipt.
fn accepted_after(ship: u16, outcome: Option<ShipSpinOutcome>) -> Option<RestoreReceipt> {
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    owner.enable_headless_restore_receipts();
    let renderer = Renderer::new();
    let mut hook = hooks(&owner);
    let mut handle = Handle(owner.clone());
    let mut gate = RestoreDelivery::default();
    let spin = ShipSpinInvocation::new(ship);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
    if let Some(outcome) = outcome {
        terminal(&mut handle, spin, outcome);
    }
    let armed = gate.arm(spin);
    hook.restore_fact(&renderer, RestoreFact::Armed(armed));
    hook.restore_fact(&renderer, RestoreFact::Receipt(receipt(armed, 1.0)));
    owner.accepted_restore_receipt()
}

#[test]
fn arilou_receipt_coordinator_accepts_player_exit_from_a_playing_arilou_spin() {
    // Shipped spins loop, so the player's exit is the ordinary terminal.
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    owner.enable_headless_restore_receipts();
    let renderer = Renderer::new();
    let mut hook = hooks(&owner);
    let mut handle = Handle(owner.clone());
    let mut gate = RestoreDelivery::default();
    let spin = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
    assert!(handle.capture_ship_spin_restore(spin));
    terminal(&mut handle, spin, ShipSpinOutcome::Cancelled);
    let armed = gate.arm(spin);
    hook.restore_fact(&renderer, RestoreFact::Armed(armed));
    assert_eq!(owner.accepted_restore_receipt(), None, "marker alone");
    hook.restore_fact(&renderer, RestoreFact::Receipt(receipt(armed, 1.0)));
    assert_eq!(owner.accepted_restore_receipt(), Some(receipt(armed, 1.0)));
}

#[test]
fn arilou_receipt_coordinator_rejects_non_qualifying_dispatches() {
    for outcome in [
        ShipSpinOutcome::Interrupted,
        ShipSpinOutcome::Unavailable,
        ShipSpinOutcome::NotVideo,
    ] {
        assert_eq!(accepted_after(1, Some(outcome)), None, "{outcome:?}");
    }
    assert_eq!(accepted_after(1, None), None, "no terminal");
    for outcome in [ShipSpinOutcome::Cancelled, ShipSpinOutcome::Natural] {
        assert_eq!(
            accepted_after(2, Some(outcome)),
            None,
            "non-Arilou {outcome:?}"
        );
    }

    // An aborted dispatch cannot be upgraded by a later terminal.
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    owner.enable_headless_restore_receipts();
    let renderer = Renderer::new();
    let mut hook = hooks(&owner);
    let mut handle = Handle(owner.clone());
    let mut gate = RestoreDelivery::default();
    let spin = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
    assert!(handle.capture_ship_spin_restore(spin));
    terminal(&mut handle, spin, ShipSpinOutcome::Interrupted);
    terminal(&mut handle, spin, ShipSpinOutcome::Cancelled);
    terminal(&mut handle, spin, ShipSpinOutcome::Natural);
    let armed = gate.arm(spin);
    hook.restore_fact(&renderer, RestoreFact::Armed(armed));
    hook.restore_fact(&renderer, RestoreFact::Receipt(receipt(armed, 1.0)));
    assert_eq!(owner.accepted_restore_receipt(), None);
}

#[test]
fn arilou_receipt_coordinator_does_not_request_restore_for_non_arilou() {
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    owner.enable_headless_restore_receipts();
    let mut handle = Handle(owner);
    let other = ShipSpinInvocation::new(2);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(other));
    assert!(!handle.capture_ship_spin_restore(other));
}

struct QueuedRestore {
    renderer: Renderer,
    display: Rc<DisplayRecord>,
    handle: Handle,
    valid: RestoreReceipt,
}

impl QueuedRestore {
    fn new(owner: &Arc<AutomationObserver>) -> Self {
        owner.enable_headless_restore_receipts();
        let renderer = Renderer::new();
        let display = Rc::new(DisplayRecord::default());
        let gate = RestoreDelivery::default();
        let sender = gate.sender();
        renderer.init_test_display(
            VideoMode::default(),
            Box::new(FakeDisplay {
                record: display.clone(),
                gate,
            }),
        );
        renderer.set_test_present_observer(hooks(owner));
        assert!(!tests::process_supplied(owner));
        renderer.swap_buffers(Redraw::Yes);
        let spin = ShipSpinInvocation::new(1);
        let mut handle = Handle(owner.clone());
        handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
        assert!(handle.capture_ship_spin_restore(spin));
        terminal(&mut handle, spin, ShipSpinOutcome::Cancelled);
        {
            let draw = LoadedDrawable::display(&renderer, 0);
            let context = LoadedContext::create(&renderer, c"queued restore");
            let lease = context.lease();
            lease.set_frame(draw.lease().context_frame(0));
            let area = Rect::new(0, 0, SCREEN_WIDTH as i16, SCREEN_HEIGHT as i16);
            let id = renderer.begin_ship_spin_restore(spin);
            lease.save_screen_region_for(area, id);
            renderer.drain();
            lease.restore_screen_region_for(area, id);
            assert!(renderer.finish_restore_invocation(id));
            renderer.commit_from(PresentationSource::InputLoopComplete);
        }
        let armed = display
            .armed
            .get()
            .expect("completion must arm the fake display");
        let valid = receipt(armed, 1.0);
        sender.send(valid).unwrap();
        assert_eq!(owner.accepted_restore_receipt(), None);
        assert_eq!(present_counts(owner), (2, 2));
        Self {
            renderer,
            display,
            handle,
            valid,
        }
    }

    fn drain(&self, owner: &AutomationObserver, expected: Option<RestoreReceipt>) {
        self.renderer.observe_restore_delivery();
        assert_eq!(owner.accepted_restore_receipt(), expected);
        assert_eq!(self.display.count.get(), 2);
        assert_eq!(present_counts(owner), (2, 2));
    }
}

impl Drop for QueuedRestore {
    fn drop(&mut self) {
        self.renderer.uninit_test_display();
    }
}

#[test]
fn arilou_receipt_coordinator_retires_at_run_terminal() {
    for consumed in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let owner = fixture(root.path());
        let mut pending = QueuedRestore::new(&owner);
        if consumed {
            pending.drain(&owner, Some(pending.valid));
        }
        owner.external_trace_failure("headless terminal boundary");
        assert_eq!(owner.terminal_class(), Some(TerminalClass::TraceFailure));
        pending.drain(&owner, None);
        let next = ShipSpinInvocation::new(1);
        pending
            .handle
            .checkpoint(&CheckpointView::ShipSpinStarted(next));
        assert!(!pending.handle.capture_ship_spin_restore(next));
    }
}

#[test]
fn arilou_receipt_coordinator_retires_at_run_close() {
    for consumed in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let owner = fixture(root.path());
        let mut pending = QueuedRestore::new(&owner);
        if consumed {
            pending.drain(&owner, Some(pending.valid));
        }
        assert_eq!(owner.terminal_class(), None);
        assert_eq!(
            owner.finalize(0).unwrap(),
            active_automation_status(Some(TerminalClass::SemanticMismatch), 0).unwrap()
        );
        assert!(owner.enter_callback().is_none());
        pending.drain(&owner, None);
        let next = ShipSpinInvocation::new(1);
        pending
            .handle
            .checkpoint(&CheckpointView::ShipSpinStarted(next));
        assert!(!pending.handle.capture_ship_spin_restore(next));
    }
}

#[test]
fn arilou_receipt_coordinator_rejects_queued_receipt_at_run_deadline() {
    for at_deadline in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let owner = fixture(root.path());
        owner.set_restore_test_time(owner.started_at);
        let pending = QueuedRestore::new(&owner);
        let deadline = owner.started_at + owner.watchdog_limits.max_wallclock;
        owner.set_restore_test_time(if at_deadline {
            deadline
        } else {
            deadline - Duration::from_nanos(1)
        });
        pending.drain(&owner, (!at_deadline).then_some(pending.valid));
        assert_eq!(
            owner.terminal_class(),
            None,
            "receipt ingress does not drive the scheduler or watchdog"
        );
    }
}

#[test]
fn arilou_receipt_coordinator_does_not_start_at_run_deadline() {
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    owner.enable_headless_restore_receipts();
    owner.set_restore_test_time(owner.started_at + owner.watchdog_limits.max_wallclock);
    let mut handle = Handle(owner.clone());
    let spin = ShipSpinInvocation::new(1);
    handle.checkpoint(&CheckpointView::ShipSpinStarted(spin));
    assert!(!handle.capture_ship_spin_restore(spin));
    assert_eq!(owner.terminal_class(), None);
}

#[test]
fn arilou_receipt_coordinator_picker_exit_retires_only_the_matching_dispatch() {
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    let stale = ShipSpinInvocation::new(1);
    let mut pending = QueuedRestore::new(&owner);
    let live = pending.valid.invocation;
    let foreign = ShipSpinInvocation::new(1);
    let mut wrong_ship = live;
    wrong_ship.ship_index = 2;
    for unrelated in [stale, foreign, wrong_ship] {
        pending
            .handle
            .checkpoint(&CheckpointView::ShipSpinPickerRetired(unrelated));
    }
    pending.drain(&owner, Some(pending.valid));
    pending
        .handle
        .checkpoint(&CheckpointView::ShipSpinPickerRetired(live));
    assert_eq!(owner.accepted_restore_receipt(), None);
    assert_eq!(present_counts(&owner), (2, 2));
}

#[test]
fn arilou_receipt_coordinator_picker_exit_keeps_the_replay_watermark() {
    let root = tempfile::tempdir().unwrap();
    let owner = fixture(root.path());
    let stale = ShipSpinInvocation::new(1);
    let mut pending = QueuedRestore::new(&owner);
    let retired = pending.valid.invocation;
    pending
        .handle
        .checkpoint(&CheckpointView::ShipSpinPickerRetired(retired));
    // Leave the renderer and gate intact here: the coordinator must independently
    // reject ingress for its retired observation, even after replayed starts.
    for replay in [retired, stale] {
        pending
            .handle
            .checkpoint(&CheckpointView::ShipSpinStarted(replay));
        assert!(!pending.handle.capture_ship_spin_restore(replay));
        terminal(&mut pending.handle, replay, ShipSpinOutcome::Natural);
    }
    let armed = pending.display.armed.get().unwrap();
    hooks(&owner).restore_fact(&pending.renderer, RestoreFact::Armed(armed));
    pending.drain(&owner, None);
    let next = ShipSpinInvocation::new(1);
    pending
        .handle
        .checkpoint(&CheckpointView::ShipSpinStarted(next));
    pending
        .handle
        .checkpoint(&CheckpointView::ShipSpinPickerRetired(retired));
    assert!(pending.handle.capture_ship_spin_restore(next));
    assert_eq!(owner.terminal_class(), None);
    assert_eq!(present_counts(&owner), (2, 2));
}
