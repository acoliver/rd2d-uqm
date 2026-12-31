use super::*;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};
#[cfg(feature = "debug-process")]
use uqm_engine::host::WindowToken;
use uqm_engine::{
    battle::{input::InputContext, Battle},
    graphics::{
        dcq::Screen, presentation_diagnostics::PresentationSample, presented_frame::PresentedFrame,
        renderer::Renderer, state::VideoMode,
    },
    host::{
        Display, Layer, PresentFrame, RestoreArmed, RestoreDelivery, RestoreDeliveryStatus,
        RestoreReceipt,
    },
    input::{
        frames::{InputState, KEY_MENU_CANCEL, KEY_MENU_SPECIAL},
        Frame, InputRuntime, InputSession,
    },
    observe::{
        CheckpointView, Injected, InputView, Observer, Presented, ShipSpinOutcome, Unobserved,
    },
    test_support::{native_process::own_graphics_process, native_session::ContentMount},
    Game,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Checkpoint(CheckpointView<'static>),
    FadeWait,
}

#[derive(Default)]
struct Driver {
    input: InputSession,
    cancel: Cell<bool>,
    interrupt: Cell<bool>,
    capture_restore: Cell<bool>,
    fake_display: Cell<bool>,
    picker_display: RefCell<Option<FakeDisplay>>,
    picker_exit: Cell<Option<(RestoreArmed, usize)>>,
    events: RefCell<Vec<Event>>,
    restored: RefCell<Vec<ShipSpinInvocation>>,
}

impl InputRuntime for Driver {
    fn input(&self) -> &InputSession {
        &self.input
    }
    fn observer(&self) -> Box<dyn Observer> {
        Box::new(Unobserved)
    }
    fn yield_poll(&self, _: &mut Cx<'_>) {}
    fn sleep(&self, _: &mut Cx<'_>, _: u32) {
        std::thread::sleep(Duration::from_millis(10));
    }
    fn sleep_until(&self, cx: &mut Cx<'_>, _: u32) {
        self.events.borrow_mut().push(Event::FadeWait);
        if self.fake_display.get() {
            // Let the queued draws execute and try a regular completion while
            // the spin is still inside its fade wait.
            notify_complete(cx);
            assert!(cx.kernel.renderer.take_restore_candidate().is_none());
        }
    }
    fn flush(&self) {}
    fn confirm_exit(&self, _: &mut Cx<'_>) -> bool {
        panic!("unexpected exit confirmation")
    }
    fn update(&self, _: &mut Cx<'_>) {}
    fn battle_input(&self, _: &InputContext) -> u8 {
        panic!("unexpected battle input")
    }
    fn run(&self, cx: &mut Cx<'_>, io: &mut Io<'_>, reset: bool, frame: &mut dyn Frame) {
        if !reset {
            let display = self
                .picker_display
                .borrow_mut()
                .take()
                .expect("picker fixture");
            let mut special = InputState::default();
            special.menu[KEY_MENU_SPECIAL as usize] = 1;
            self.input.advance(special, special, 1);
            assert!(frame.frame(cx, io));
            notify_complete(cx);
            let (armed, operations) = {
                let shown = display.0.borrow();
                let [DisplayEvent::Acquire, DisplayEvent::Submit, DisplayEvent::Registered(armed), DisplayEvent::Present] =
                    &shown.events[shown.events.len() - 4..]
                else {
                    panic!("completed spin did not arm the restore: {:?}", shown.events);
                };
                shown.delivery.sender().send(receipt(*armed, 1.25)).unwrap();
                (*armed, shown.events.len())
            };
            let mut cancel = InputState::default();
            cancel.menu[KEY_MENU_CANCEL as usize] = 1;
            self.input.advance(cancel, cancel, 2);
            assert!(!frame.frame(cx, io));
            self.picker_exit.set(Some((armed, operations)));
            return;
        }
        if self.interrupt.get() {
            return; // The admission path may leave before the first video callback.
        }
        let empty = InputState::default();
        self.input.advance(empty, empty, 0);
        if self.cancel.get() {
            let mut cancel = empty;
            cancel.menu[KEY_MENU_CANCEL as usize] = 1;
            self.input.advance(cancel, cancel, 1);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while frame.frame(cx, io) {
            assert!(
                Instant::now() < deadline,
                "one-frame spin did not terminate"
            );
        }
    }
}

struct Recorder(Rc<Driver>);
impl Observer for Recorder {
    fn input_admitted(&mut self, _: &InputView, _: &mut Cx<'_>) -> Injected {
        Injected::default()
    }
    fn presented(&mut self, _: &mut Presented) {}
    fn capture_ship_spin_restore(&self, _: ShipSpinInvocation) -> bool {
        self.0.capture_restore.get()
    }
    fn checkpoint(&mut self, view: &CheckpointView<'_>) {
        use CheckpointView::*;
        let owned = match *view {
            ShipSpinPickerRestored(id) => {
                self.0.restored.borrow_mut().push(id);
                return;
            }
            ShipSpinStarted(id) => ShipSpinStarted(id),
            ShipSpinTerminal {
                invocation,
                outcome,
            } => ShipSpinTerminal {
                invocation,
                outcome,
            },
            PresentationStarted => PresentationStarted,
            PresentationCompleted => PresentationCompleted,
            PresentationCancelled => PresentationCancelled,
            _ => return,
        };
        self.0.events.borrow_mut().push(Event::Checkpoint(owned));
    }
}

fn notify_complete(cx: &Cx<'_>) {
    use crate::input::frame::{notify_present, PresentationBoundary};
    notify_present(&cx.kernel.renderer, PresentationBoundary::CallbackComplete);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayEvent {
    Acquire,
    Submit,
    Registered(RestoreArmed),
    Present,
}

#[derive(Default)]
struct FakeState {
    frames: Vec<(i32, Vec<u32>)>,
    events: Vec<DisplayEvent>,
    delivery: RestoreDelivery,
    synchronous_receipt: bool,
    before_present_returns: Option<Renderer>,
    decline: bool,
}

#[derive(Clone, Default)]
struct FakeDisplay(Rc<RefCell<FakeState>>);

impl Display for FakeDisplay {
    fn present(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.present_with_restore_request(frame, None, capture).0
    }

    fn present_with_restore_request(
        &mut self,
        frame: &PresentFrame<'_>,
        request: Option<ShipSpinInvocation>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> (Option<PresentedFrame>, Option<RestoreArmed>) {
        let armed = {
            let mut shown = self.0.borrow_mut();
            shown
                .events
                .extend([DisplayEvent::Acquire, DisplayEvent::Submit]);
            let armed = request
                .filter(|_| !shown.decline)
                .map(|id| shown.delivery.arm(id));
            if let Some(armed) = armed {
                shown.events.push(DisplayEvent::Registered(armed));
                if shown.synchronous_receipt {
                    shown.delivery.sender().send(receipt(armed, 1.25)).unwrap();
                }
            }
            armed
        };
        let Layer::Screen {
            screen: 0, canvas, ..
        } = frame.layers[0]
        else {
            panic!("expected Main as the first layer");
        };
        let count = self.0.borrow().frames.len() as u64 + 1;
        assert_eq!(capture(count, &[]), None);
        let probe = self.0.borrow_mut().before_present_returns.take();
        if let Some(renderer) = probe {
            assert!(renderer.take_restore_candidate().is_none());
            assert_eq!(renderer.service_restore_delivery(), None);
        }
        let mut shown = self.0.borrow_mut();
        shown.events.push(DisplayEvent::Present);
        shown.frames.push((frame.fade, canvas.words().to_vec()));
        (None, armed)
    }

    fn service_restore_delivery(&mut self, armed: RestoreArmed) -> RestoreDeliveryStatus {
        self.0.borrow_mut().delivery.service_status(armed)
    }

    fn retire_restore_delivery(&mut self, invocation: ShipSpinInvocation) {
        self.0.borrow_mut().delivery.retire_invocation(invocation);
    }

    fn record(&mut self, _: PresentationSample) {}
    #[cfg(feature = "debug-process")]
    fn native_window(&mut self, _: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
        unreachable!()
    }
    fn reconfigure(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
        unreachable!()
    }
}

fn receipt(armed: RestoreArmed, presented_time: f64) -> RestoreReceipt {
    RestoreReceipt {
        key: armed.key(),
        invocation: armed.invocation(),
        presented_time,
    }
}

fn with_video_fixture(
    test: &str,
    display: Option<FakeDisplay>,
    replay: bool,
    body: impl FnOnce(&mut Cx<'_>, &mut Io<'_>, &Driver),
) {
    if !own_graphics_process(test) {
        return;
    }
    uqm_engine::host::install_test(replay);
    let dir = tempfile::tempdir().unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sc2/content/addons/3dovideo/ships");
    for name in ["ship01.duk", "ship01.hdr", "ship01.tbl"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    // One real Arilou frame; no looping or external audio tracks.
    std::fs::write(dir.path().join("ship01.frm"), [0_u8; 4]).unwrap();
    std::fs::write(
        dir.path().join("fixture.rmp"),
        concat!(
            "slides.spins.01 = 3DOVID:ship01.duk\n",
            "slides.spins.02 = 3DOVID:missing.duk\n",
            "slides.spins.03 = 3DOVID:broken.duk\n",
            "slides.spins.04 = INT32:42\n",
            "slides.ending = 3DOVID:ship01.duk\n",
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("broken.duk"), b"bad").unwrap();
    let mount = ContentMount::new(dir.path());
    let mut game = Game::new();
    game.kernel.admit_content(mount.load_index("fixture.rmp"));
    let fake_display = display.is_some();
    if let Some(display) = display {
        game.kernel
            .renderer
            .init_test_display(VideoMode::default(), Box::new(display));
    } else {
        game.kernel.renderer.init_headless(VideoMode::default());
    }
    assert!(game.kernel.open_screen());
    let driver = Rc::new(Driver::default());
    driver.fake_display.set(fake_display);
    game.kernel.install_input_runtime(driver.clone());
    let mut observer = Recorder(driver.clone());
    body(
        &mut Cx::new(&mut Battle::new(), &mut game.world, &mut game.kernel),
        &mut Io {
            observer: &mut observer,
        },
        &driver,
    );
    game.kernel.close_screen();
    uqm_engine::sound::audio_device::shutdown().unwrap();
    if fake_display {
        game.kernel.renderer.uninit_test_display();
    } else {
        game.kernel.renderer.uninit_headless();
    }
}

#[test]
fn ship_spin_diagnostic_pairs_natural_cancel_and_unavailable_before_cleanup() {
    use CheckpointView::*;
    use Event::*;
    with_video_fixture(
        concat!(
            module_path!(),
            "::ship_spin_diagnostic_pairs_natural_cancel_and_unavailable_before_cleanup"
        ),
        None,
        true,
        |cx, io, driver| {
            let mut previous = None;
            for (ship, cancel, expected) in [
                (1, false, ShipSpinOutcome::Natural),
                (1, true, ShipSpinOutcome::Cancelled),
                (2, false, ShipSpinOutcome::Unavailable),
                (3, false, ShipSpinOutcome::Unavailable),
                (4, false, ShipSpinOutcome::NotVideo),
                (5, false, ShipSpinOutcome::Unavailable),
            ] {
                driver.cancel.set(cancel);
                let invocation = ShipSpinInvocation::new(ship);
                do_ship_spin(cx, io, invocation, None);
                let events = driver.events.take();
                let [Checkpoint(ShipSpinStarted(id)), rest @ ..] = events.as_slice() else {
                    panic!("expected a start for ship {ship}: {events:?}");
                };
                assert_eq!(*id, invocation);
                assert_ne!(previous, Some(invocation), "invocation ID was reused");
                previous = Some(invocation);
                let terminal = Checkpoint(ShipSpinTerminal {
                    invocation,
                    outcome: expected,
                });
                match ship {
                    1 => assert_eq!(rest, [FadeWait, terminal, FadeWait, FadeWait, FadeWait]),
                    2 | 3 => assert_eq!(rest, [FadeWait, terminal, FadeWait, FadeWait]),
                    _ => assert_eq!(rest, [terminal, FadeWait, FadeWait]),
                }
            }
        },
    );
}

#[test]
fn ship_spin_diagnostic_does_not_change_ending_video_checkpoints() {
    use CheckpointView::*;
    use Event::*;
    with_video_fixture(
        concat!(
            module_path!(),
            "::ship_spin_diagnostic_does_not_change_ending_video_checkpoints"
        ),
        None,
        true,
        |cx, io, driver| {
            for (cancel, terminal) in [
                (false, PresentationCompleted),
                (true, PresentationCancelled),
            ] {
                driver.cancel.set(cancel);
                assert!(show_presentation(cx, io, c"slides.ending"));
                assert_eq!(
                    driver.events.take(),
                    [
                        FadeWait,
                        Checkpoint(PresentationStarted),
                        FadeWait,
                        Checkpoint(terminal)
                    ]
                );
            }
        },
    );
}

#[test]
fn ship_spin_reports_picker_restored_after_player_exit_or_natural_end_only() {
    with_video_fixture(
        concat!(
            module_path!(),
            "::ship_spin_reports_picker_restored_after_player_exit_or_natural_end_only"
        ),
        None,
        true,
        |cx, io, driver| {
            for (ship, cancel, interrupt, restored) in [
                (1, false, false, true),  // the one-frame fixture ends naturally
                (1, true, false, true),   // player exit while playing
                (1, false, true, false),  // abort before the first callback
                (2, false, false, false), // missing movie
                (3, false, false, false), // undecodable movie
                (4, false, false, false), // not a video
            ] {
                driver.cancel.set(cancel);
                driver.interrupt.set(interrupt);
                let invocation = ShipSpinInvocation::new(ship);
                do_ship_spin(cx, io, invocation, None);
                assert_eq!(
                    driver.restored.take(),
                    if restored {
                        vec![invocation]
                    } else {
                        Vec::new()
                    },
                    "ship {ship} cancel={cancel} interrupt={interrupt}"
                );
                driver.events.take();
            }
        },
    );
}

#[test]
fn picker_restore_binding() {
    use crate::supermelee::{native::build_picker::live::pick, session::MeleeSession};
    use CheckpointView::{ShipSpinStarted, ShipSpinTerminal};
    use Event::Checkpoint;
    use ShipSpinOutcome::*;

    let display = FakeDisplay::default();
    with_video_fixture(
        concat!(module_path!(), "::picker_restore_binding"),
        Some(display.clone()),
        true,
        |cx, io, driver| {
            let mut picker = MeleeSession::new(cx.world.activity_control(), Vec::new());
            let renderer = cx.kernel.renderer.clone();
            let mut previous = None;
            let mut previous_armed: Option<RestoreArmed> = None;
            let mut other_display = RestoreDelivery::default();
            for (case, (ship, opt_in, cancel, interrupt, expected)) in [
                (1, false, false, false, Natural),
                (1, true, false, false, Natural), // synchronous delivery, then replay
                (1, true, false, false, Natural), // simulated invalidation before service
                (1, true, false, false, Natural), // stale and malformed receipts, then valid
                (1, true, false, false, Natural), // backend declines to arm
                (1, true, false, false, Natural), // invocation retirement before service
                (1, true, true, false, Cancelled), // player exit, then delivery
                (1, true, false, true, Interrupted),
                (2, true, false, false, Unavailable),
            ]
            .into_iter()
            .enumerate()
            {
                // The picker is restored by the movie's natural end or by the
                // player leaving it while it plays; aborts and non-videos do not restore.
                let restored = matches!(expected, Natural | Cancelled);
                display.0.borrow_mut().synchronous_receipt = case == 1 || case == 5;
                display.0.borrow_mut().decline = case == 4;
                driver.capture_restore.set(opt_in);
                driver.cancel.set(cancel);
                driver.interrupt.set(interrupt);
                picker.current_ship = ship;
                let offset = u32::try_from(display.0.borrow().frames.len()).unwrap();
                let original = renderer.draw_on_screen(Screen::Main, |canvas| {
                    for x in 0..canvas.width() {
                        canvas.set_pixel(x, 0, 0x2345_0000 | ((x as u32 + offset) % 256) << 8);
                    }
                    canvas.words().to_vec()
                });
                let empty = InputState::default();
                driver.input.advance(empty, empty, 2);
                let mut special = empty;
                special.menu[KEY_MENU_SPECIAL as usize] = 1;
                driver.input.advance(special, special, 3);
                assert_eq!(pick(&mut picker, cx, io, &driver.input, &mut None), 1);
                assert_eq!(picker.current_ship, ship);
                let events = driver.events.take();
                let [Checkpoint(ShipSpinStarted(id)), ..] = events.as_slice() else {
                    panic!("no dispatch: {events:?}");
                };
                assert_eq!(u32::from(id.ship_index), ship);
                assert_ne!(previous, Some(*id));
                previous = Some(*id);
                assert_eq!(
                    events
                        .iter()
                        .filter_map(|event| match event {
                            Checkpoint(ShipSpinTerminal {
                                invocation,
                                outcome,
                            }) => Some((*invocation, *outcome)),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                    [(*id, expected)],
                );
                assert!(renderer.take_restore_candidate().is_none());
                assert_eq!(renderer.fade_amount(), 255);
                assert_eq!(renderer.service_restore_delivery(), None);
                let before = display.0.borrow().frames.len();
                let events_before = display.0.borrow().events.len();
                if case == 1 {
                    display.0.borrow_mut().before_present_returns = Some(renderer.clone());
                }
                notify_complete(cx);
                let candidate = renderer.take_restore_candidate();
                assert_eq!(
                    candidate.is_some(),
                    opt_in && restored,
                    "candidate for {id:?} ({expected:?}, opt-in={opt_in})"
                );
                let shown = display.0.borrow();
                assert_eq!(shown.frames.len(), before + 1);
                assert_eq!(shown.frames[before], (255, original));
                let armed = candidate.as_ref().and_then(|candidate| candidate.armed());
                assert_eq!(
                    armed.is_some(),
                    opt_in && restored && case != 4,
                    "eligible picker frame must return the exact armed marker"
                );
                if let Some(candidate) = candidate.as_ref() {
                    assert_eq!(candidate.invocation().ship_spin(), Some(*id));
                    assert_eq!(candidate.main().words(), shown.frames[before].1);
                }
                use DisplayEvent::*;
                let expected_events = if let Some(armed) = armed {
                    assert_eq!(armed.invocation(), *id);
                    vec![Acquire, Submit, Registered(armed), Present]
                } else {
                    vec![Acquire, Submit, Present]
                };
                assert_eq!(shown.events[events_before..], expected_events);
                let sender = shown.delivery.sender();
                drop(shown);

                // Only this service point can accept, after the marker returned
                // through the existing normal present. No swap is needed.
                match (case, armed) {
                    (1, Some(armed)) => {
                        assert_eq!(
                            renderer.service_restore_delivery(),
                            Some(receipt(armed, 1.25))
                        );
                        sender.send(receipt(armed, 1.25)).unwrap();
                    }
                    (2, Some(armed)) => {
                        let stale = previous_armed.unwrap();
                        assert_ne!(stale.key(), armed.key());
                        sender
                            .send(RestoreReceipt {
                                key: stale.key(),
                                ..receipt(armed, 2.0)
                            })
                            .unwrap();
                        assert_eq!(renderer.service_restore_delivery(), None);
                        sender.send(receipt(armed, 2.0)).unwrap();
                        display.0.borrow_mut().delivery.invalidate();
                    }
                    (3, Some(armed)) => {
                        assert_eq!(renderer.service_restore_delivery(), None, "receipt missing");
                        let stale = previous_armed.unwrap();
                        let foreign = other_display.arm(armed.invocation());
                        for bad_key in [stale.key(), foreign.key()] {
                            assert_ne!(bad_key, armed.key());
                            sender
                                .send(RestoreReceipt {
                                    key: bad_key,
                                    ..receipt(armed, 3.0)
                                })
                                .unwrap();
                        }
                        // Mismatched identity with the correct issuance.
                        sender
                            .send(RestoreReceipt {
                                invocation: stale.invocation(),
                                ..receipt(armed, 3.0)
                            })
                            .unwrap();
                        let mut wrong_ship = armed.invocation();
                        wrong_ship.ship_index = 2;
                        sender
                            .send(RestoreReceipt {
                                invocation: wrong_ship,
                                ..receipt(armed, 3.0)
                            })
                            .unwrap();
                        for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                            sender.send(receipt(armed, invalid)).unwrap();
                        }
                        assert_eq!(renderer.service_restore_delivery(), None);
                        sender.send(receipt(armed, 3.0)).unwrap();
                        assert_eq!(
                            renderer.service_restore_delivery(),
                            Some(receipt(armed, 3.0))
                        );
                    }
                    (5, Some(_)) => {
                        renderer.retire_restore_invocation(candidate.unwrap().invocation())
                    }
                    (6, Some(armed)) => {
                        sender.send(receipt(armed, 4.0)).unwrap();
                        assert_eq!(
                            renderer.service_restore_delivery(),
                            Some(receipt(armed, 4.0)),
                            "player exit delivers a receipt for its exact marker"
                        );
                    }
                    _ => {}
                }
                assert_eq!(renderer.service_restore_delivery(), None);
                if armed.is_some() {
                    previous_armed = armed;
                }
                // Callback-only drain resets the dirty box without drawing.
                renderer.callback(|| {});
                notify_complete(cx);
                assert!(renderer.take_restore_candidate().is_none());
                let shown = display.0.borrow();
                assert_eq!(shown.frames.len(), before + 1);
                assert_eq!(shown.events[events_before..], expected_events);
            }
        },
    );
}

#[test]
fn picker_restore_receipt_in_native_loop() {
    use crate::{
        input::NativeInputRuntime,
        supermelee::{native::build_picker::live::pick, session::MeleeSession},
    };
    use uqm_engine::graphics::present::{PresentObserver, RestoreFact};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Disabled,
        Synchronous,
        Delayed,
        Retired,
        Invalidated,
        Quit,
    }

    #[derive(Default)]
    struct Observations {
        facts: Vec<RestoreFact>,
        ordinary_presents: usize,
        publication: Option<(RestoreArmed, usize, usize)>,
    }

    struct RestoreObserver {
        case: Case,
        display: FakeDisplay,
        observed: Rc<RefCell<Observations>>,
    }

    impl PresentObserver for RestoreObserver {
        fn suppress_present(&mut self) -> bool {
            false
        }

        fn capture(&mut self, _: u64, _: &[PresentationSample]) -> Option<u64> {
            None
        }

        fn presented(&mut self, _: &Renderer, _: Option<PresentedFrame>) {
            self.observed.borrow_mut().ordinary_presents += 1;
        }

        fn restore_fact(&mut self, renderer: &Renderer, fact: RestoreFact) {
            // A receiver can inspect the renderer without a nested state borrow.
            assert!(renderer.has_display());
            let mut observed = self.observed.borrow_mut();
            observed.facts.push(fact);
            match fact {
                RestoreFact::Armed(armed) => {
                    let candidate = renderer
                        .take_restore_candidate()
                        .expect("published candidate");
                    assert_eq!(candidate.armed(), Some(armed));
                    let mut shown = self.display.0.borrow_mut();
                    use DisplayEvent::*;
                    assert!(shown
                        .events
                        .ends_with(&[Acquire, Submit, Registered(armed), Present]));
                    assert_eq!(candidate.main().words(), shown.frames.last().unwrap().1);
                    let presents = observed.ordinary_presents + 1;
                    assert!(observed
                        .publication
                        .replace((armed, shown.events.len(), presents,))
                        .is_none());
                    match self.case {
                        Case::Retired => renderer.retire_restore_invocation(candidate.invocation()),
                        Case::Invalidated => shown.delivery.invalidate(),
                        Case::Quit => {
                            uqm_engine::host::queue_input([uqm_engine::host::HostEvent::Quit])
                        }
                        _ => {}
                    }
                }
                RestoreFact::Receipt(received) => {
                    let (armed, events, presents) = observed.publication.expect("marker first");
                    assert_eq!(received, receipt(armed, 1.25));
                    assert_eq!(observed.ordinary_presents, presents);
                    let shown = self.display.0.borrow();
                    assert_eq!(
                        shown.events.len(),
                        events,
                        "delivery is not a display operation"
                    );
                    shown.delivery.sender().send(received).unwrap(); // replay on later passes
                }
            }
        }
    }

    struct PickerFrame<'a> {
        input: &'a InputSession,
        picker: MeleeSession,
        display: FakeDisplay,
        observed: Rc<RefCell<Observations>>,
        case: Case,
        pass: usize,
    }

    impl Frame for PickerFrame<'_> {
        fn samples_controls_automatically(&self) -> bool {
            false
        }

        fn admit(&mut self, cx: &mut Cx<'_>, _: &mut Io<'_>, view: InputView) -> Injected {
            assert_eq!(view, InputView::BeforeUpdate);
            self.pass += 1;
            let observed = self.observed.borrow();
            if self.pass == 1 {
                assert!(observed.facts.is_empty());
            } else if self.case == Case::Disabled {
                assert!(observed.facts.is_empty());
                assert!(self
                    .display
                    .0
                    .borrow()
                    .events
                    .iter()
                    .all(|event| { !matches!(event, DisplayEvent::Registered(_)) }));
            } else {
                let (armed, events, presents) =
                    observed.publication.expect("armed before next admission");
                assert_eq!(self.display.0.borrow().events.len(), events);
                assert_eq!(observed.ordinary_presents, presents);
                let delivered = self.case == Case::Synchronous
                    || (self.case == Case::Delayed && self.pass >= 3);
                let mut expected = vec![RestoreFact::Armed(armed)];
                if delivered {
                    expected.push(RestoreFact::Receipt(receipt(armed, 1.25)));
                }
                assert_eq!(
                    observed.facts, expected,
                    "{:?} at pass {}",
                    self.case, self.pass
                );
                if self.case == Case::Delayed && self.pass == 2 {
                    self.display
                        .0
                        .borrow()
                        .delivery
                        .sender()
                        .send(receipt(armed, 1.25))
                        .unwrap();
                }
                if self.case == Case::Quit {
                    assert!(cx.kernel.renderer.quit_posted());
                }
            }
            Injected {
                stop: self.pass == 4,
                ..Injected::default()
            }
        }

        fn frame(&mut self, cx: &mut Cx<'_>, io: &mut Io<'_>) -> bool {
            if self.pass == 1 {
                let empty = InputState::default();
                self.input.advance(empty, empty, 2);
                let mut special = empty;
                special.menu[KEY_MENU_SPECIAL as usize] = 1;
                self.input.advance(special, special, 3);
                assert_eq!(pick(&mut self.picker, cx, io, self.input, &mut None), 1);
            } else {
                // A callback-only drain resets dirty state without drawing.
                cx.kernel.renderer.callback(|| {});
            }
            true
        }
    }

    let display = FakeDisplay::default();
    with_video_fixture(
        concat!(module_path!(), "::picker_restore_receipt_in_native_loop"),
        Some(display.clone()),
        false, // Run native event pumping on the headless host.
        |cx, io, driver| {
            for case in [
                Case::Disabled,
                Case::Synchronous,
                Case::Delayed,
                Case::Retired,
                Case::Invalidated,
                Case::Quit,
            ] {
                let observed = Rc::new(RefCell::new(Observations::default()));
                driver.capture_restore.set(case != Case::Disabled);
                display.0.borrow_mut().synchronous_receipt = case != Case::Delayed;
                cx.kernel
                    .renderer
                    .set_test_present_observer(Box::new(RestoreObserver {
                        case,
                        display: display.clone(),
                        observed: observed.clone(),
                    }));
                let runtime = NativeInputRuntime::new(
                    None,
                    Default::default(),
                    cx.kernel.configuration.clone(),
                );
                let mut picker = MeleeSession::new(cx.world.activity_control(), Vec::new());
                picker.current_ship = 1;
                let mut frame = PickerFrame {
                    input: runtime.input(),
                    picker,
                    display: display.clone(),
                    observed,
                    case,
                    pass: 0,
                };
                runtime.run(cx, io, false, &mut frame);
                assert_eq!(frame.pass, 4);
                let events = driver.events.take();
                assert!(events.iter().any(|event| matches!(
                    event,
                    Event::Checkpoint(CheckpointView::ShipSpinTerminal {
                        outcome: ShipSpinOutcome::Natural,
                        ..
                    })
                )));
            }
        },
    );
}

#[test]
fn picker_exit_retires_queued_restore_without_display_work() {
    use crate::supermelee::{
        native::build_picker::live::{build_build_pick_frame, build_pick_ship},
        session::MeleeSession,
    };
    use uqm_content::ships::catalog::{self, ShipChoice};
    use uqm_engine::{
        battle::{frames::FrameSelection, kernel::CatalogEntry, record::RaceDescriptor, RaceDesc},
        graphics::{context::ContextLease, drawable::LoadedDrawable, font::LoadedFont},
        species::Species,
    };

    let display = FakeDisplay::default();
    with_video_fixture(
        concat!(
            module_path!(),
            "::picker_exit_retires_queued_restore_without_display_work"
        ),
        Some(display.clone()),
        true,
        |cx, io, driver| {
            let renderer = cx.kernel.renderer.clone();
            assert!(cx.kernel.create_contexts());
            // Supply only the resources used by the real popup and status drawing.
            let assets = tempfile::tempdir().unwrap();
            std::fs::create_dir(assets.path().join("font")).unwrap();
            image::RgbaImage::from_pixel(1, 1, image::Rgba([255; 4]))
                .save(assets.path().join("font/0030.png"))
                .unwrap();
            let mount = ContentMount::new(assets.path());
            let font =
                LoadedFont::load_file(&renderer, mount.content_directory(), c"font").unwrap();
            cx.kernel.star_con_font = Some(font.font());
            cx.kernel.tiny_font = Some(font.font());
            let tiles = LoadedDrawable::create(&renderer, 2, 110, 100, 6).unwrap();
            cx.kernel.status_frame = tiles.first_frame();
            for _ in 0..2 {
                let mut descriptor = RaceDescriptor::EMPTY;
                descriptor.stats.ship_info.icons = tiles.first_frame();
                descriptor.install_sound_fixture(1); // Supplies empty label storage.
                let id = cx
                    .kernel
                    .master_queue
                    .alloc(CatalogEntry {
                        species: Species::Arilou,
                        descriptor: RaceDesc::fixture(Box::new(descriptor)),
                    })
                    .expect("fixture catalog capacity");
                cx.kernel.master_queue.put(id);
            }
            let icon = FrameSelection::retain(&renderer, tiles.first_frame());
            let mut picker = MeleeSession::new(
                cx.world.activity_control(),
                vec![
                    ShipChoice {
                        cost: 0,
                        icon: icon.clone(),
                        melee_icon: icon,
                    };
                    25
                ],
            );
            picker.current_ship = 1;
            picker.build_picker = Some(build_build_pick_frame(
                ContextLease::require(&renderer, cx.kernel.off_screen_context),
                ContextLease::require(&renderer, cx.kernel.screen_context),
                tiles.lease().context_frame(0),
                &picker.catalog,
            ));

            driver.capture_restore.set(true);
            driver.picker_display.replace(Some(display.clone()));
            assert!(!build_pick_ship(cx, io, &driver.input, &mut picker));
            let (armed, operations) = driver.picker_exit.take().expect("picker ran both frames");
            assert_eq!(
                renderer.service_restore_delivery(),
                None,
                "renderer delivered a receipt after picker exit"
            );
            assert!(
                renderer.take_restore_candidate().is_none(),
                "candidate survived picker exit"
            );
            let mut shown = display.0.borrow_mut();
            assert_eq!(
                shown.delivery.service(armed),
                None,
                "display gate survived picker exit"
            );
            assert_eq!(
                shown.events.len(),
                operations,
                "exit and service cannot acquire, submit, or present"
            );
            drop(shown);

            drop(picker);
            catalog::free(cx.world, cx.kernel);
            cx.kernel.status_frame = uqm_engine::graphics::drawable::FrameId::NULL;
            cx.kernel.star_con_font = None;
            cx.kernel.tiny_font = None;
            cx.kernel.destroy_contexts();
        },
    );
}

#[test]
fn picker_exit_retirement_preserves_a_newer_restore() {
    use CheckpointView::{ShipSpinStarted, ShipSpinTerminal};
    use Event::Checkpoint;

    let display = FakeDisplay::default();
    with_video_fixture(
        concat!(
            module_path!(),
            "::picker_exit_retirement_preserves_a_newer_restore"
        ),
        Some(display.clone()),
        true,
        |cx, io, driver| {
            let renderer = cx.kernel.renderer.clone();
            driver.capture_restore.set(true);
            let stale = ShipSpinInvocation::new(1);
            // Each receipt is one-shot. Prove both service routes independently.
            for direct_gate in [false, true] {
                let newer = ShipSpinInvocation::new(1);
                let foreign = ShipSpinInvocation::new(1);
                let mut wrong_ship = newer;
                wrong_ship.ship_index = 2;
                do_ship_spin(cx, io, newer, None);
                assert_eq!(
                    driver
                        .events
                        .take()
                        .into_iter()
                        .filter(|event| { matches!(event, Checkpoint(_)) })
                        .collect::<Vec<_>>(),
                    [
                        Checkpoint(ShipSpinStarted(newer)),
                        Checkpoint(ShipSpinTerminal {
                            invocation: newer,
                            outcome: ShipSpinOutcome::Natural
                        }),
                    ]
                );
                notify_complete(cx);
                let (armed, operations) = {
                    let shown = display.0.borrow();
                    let [DisplayEvent::Acquire, DisplayEvent::Submit, DisplayEvent::Registered(armed), DisplayEvent::Present] =
                        &shown.events[shown.events.len() - 4..]
                    else {
                        panic!("newer restore was not armed");
                    };
                    assert_eq!(armed.invocation(), newer);
                    shown.delivery.sender().send(receipt(*armed, 1.25)).unwrap();
                    (*armed, shown.events.len())
                };
                for not_owned in [stale, foreign, wrong_ship, stale] {
                    renderer.retire_ship_spin_restore(not_owned);
                }
                let candidate = renderer.take_restore_candidate().expect("newer candidate");
                assert_eq!(candidate.invocation().ship_spin(), Some(newer));
                assert_eq!(candidate.armed(), Some(armed));
                let received = if direct_gate {
                    display.0.borrow_mut().delivery.service(armed)
                } else {
                    renderer.service_restore_delivery()
                };
                assert_eq!(received, Some(receipt(armed, 1.25)));
                assert_eq!(display.0.borrow().events.len(), operations);
            }
        },
    );
}

#[test]
fn picker_supersession_retires_receipt_before_exit() {
    check_picker_replacement(
        concat!(
            module_path!(),
            "::picker_supersession_retires_receipt_before_exit"
        ),
        2, // Non-Arilou never begins a tracked restore.
    );
}

#[test]
fn picker_supersession_delivers_fresh_arilou_receipt() {
    check_picker_replacement(
        concat!(
            module_path!(),
            "::picker_supersession_delivers_fresh_arilou_receipt"
        ),
        1,
    );
}

fn check_picker_replacement(case: &str, replacement_ship: u32) {
    use crate::supermelee::{native::build_picker::live::pick, session::MeleeSession};

    let display = FakeDisplay::default();
    with_video_fixture(case, Some(display.clone()), true, |cx, io, driver| {
        let renderer = cx.kernel.renderer.clone();
        let mut picker = MeleeSession::new(cx.world.activity_control(), Vec::new());
        let mut latest_spin = None;
        driver.capture_restore.set(true);
        let dispatch = |ship,
                        time,
                        picker: &mut MeleeSession,
                        cx: &mut Cx<'_>,
                        io: &mut Io<'_>,
                        latest_spin: &mut Option<ShipSpinInvocation>| {
            picker.current_ship = ship;
            let empty = InputState::default();
            driver.input.advance(empty, empty, time);
            let mut special = empty;
            special.menu[KEY_MENU_SPECIAL as usize] = 1;
            driver.input.advance(special, special, time + 1);
            assert_eq!(pick(picker, cx, io, &driver.input, latest_spin), 1);
            latest_spin.expect("special dispatched a spin")
        };

        let first = dispatch(1, 1, &mut picker, cx, io, &mut latest_spin);
        notify_complete(cx);
        // Take the candidate as an observer would, without servicing its receipt.
        let candidate = renderer
            .take_restore_candidate()
            .expect("first Arilou candidate");
        let stale = candidate.armed().expect("first Arilou receipt armed");
        assert_eq!(stale.invocation(), first);
        let sender = display.0.borrow().delivery.sender();
        sender.send(receipt(stale, 1.25)).unwrap();

        let replacement = dispatch(replacement_ship, 3, &mut picker, cx, io, &mut latest_spin);
        assert_eq!(u32::from(replacement.ship_index), replacement_ship);
        assert_ne!(first, replacement);
        if replacement_ship == 1 {
            notify_complete(cx);
            let candidate = renderer
                .take_restore_candidate()
                .expect("fresh Arilou candidate");
            let fresh = candidate.armed().expect("fresh Arilou receipt armed");
            assert_eq!(fresh.invocation(), replacement);
            assert_ne!(fresh.key(), stale.key());
            assert_eq!(display.0.borrow_mut().delivery.service(stale), None);
            sender.send(receipt(fresh, 2.0)).unwrap();
            assert_eq!(
                renderer.service_restore_delivery(),
                Some(receipt(fresh, 2.0))
            );
            assert_eq!(renderer.service_restore_delivery(), None);
        } else {
            // The replacement returned to the same picker. No exit or cancel ran.
            let operations = display.0.borrow().events.len();
            assert_eq!(
                renderer.service_restore_delivery(),
                None,
                "renderer delivered a superseded receipt before picker exit"
            );
            assert_eq!(
                display.0.borrow_mut().delivery.service(stale),
                None,
                "display gate retained a superseded receipt before picker exit"
            );
            assert!(renderer.take_restore_candidate().is_none());
            assert_eq!(display.0.borrow().events.len(), operations);
        }
    });
}
