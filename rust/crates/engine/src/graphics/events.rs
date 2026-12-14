//! The event pump, ported from `TFB_ProcessEvents` in sdl_common.c
//! (GPL-2.0-or-later).
use super::present::Redraw;
use super::presentation_diagnostics::PresentationSample;
use super::renderer::Renderer;
use crate::host::HostEvent;

/// Dispatch pending platform events: input to the input port, window and
/// display events to the presentation diagnostics, and typed surface changes
/// to the current display. Remember quit requests and redraw exposed windows.
pub fn process_events(renderer: &Renderer, input: &crate::input::InputSession) {
    input.assert_live();
    if crate::host::is_replay() {
        return;
    }
    for event in crate::host::platform().poll_input() {
        if let HostEvent::Window {
            detail,
            surface_change,
            ..
        } = &event
        {
            renderer.record(PresentationSample::Display {
                event: detail.clone(),
            });
            if let Some(change) = surface_change {
                renderer.window_surface_changed(*change);
            }
        }
        crate::input_port::process_input_event(input, crate::host::platform(), &event);
        match event {
            HostEvent::Quit => renderer.with(|g| g.quit_posted = true),
            HostEvent::Window { exposed: true, .. } => renderer.swap_buffers(Redraw::Expose),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::committed_frame::CommittedFrame;
    use crate::graphics::present::{PresentObserver, Presentation, RestoreFact};
    use crate::graphics::presented_frame::PresentedFrame;
    use crate::graphics::restore_frame::RestoreFrameCandidate;
    use crate::graphics::state::VideoMode;
    use crate::host::{
        Display, PresentFrame, RestoreArmed, RestoreDelivery, RestoreDeliveryStatus,
        RestoreReceipt, WindowSurfaceChange, WindowSurfaceChangeReason, WindowToken,
    };
    use crate::observe_port::ShipSpinInvocation;
    use std::cell::RefCell;
    use std::rc::Rc;

    const OWNED_WINDOW: WindowToken = WindowToken(37);

    #[derive(Default)]
    struct Output {
        samples: Vec<PresentationSample>,
        redraws: Vec<i32>,
        observed_presents: usize,
        restore_facts: Vec<RestoreFact>,
    }

    struct ReceiptDisplay {
        gate: RestoreDelivery,
        output: Rc<RefCell<Output>>,
    }

    impl Display for ReceiptDisplay {
        fn window_surface_changed(&mut self, change: WindowSurfaceChange) {
            if change.window_id == OWNED_WINDOW {
                self.gate.invalidate();
            }
        }

        fn service_restore_delivery(&mut self, armed: RestoreArmed) -> RestoreDeliveryStatus {
            self.gate.service_status(armed)
        }

        fn present(
            &mut self,
            frame: &PresentFrame<'_>,
            _: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
        ) -> Option<PresentedFrame> {
            self.output.borrow_mut().redraws.push(frame.force_redraw);
            None
        }

        fn record(&mut self, sample: PresentationSample) {
            self.output.borrow_mut().samples.push(sample);
        }

        #[cfg(feature = "debug-process")]
        fn native_window(&mut self, _: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
            (OWNED_WINDOW, 37, (0, 0, 0, 0))
        }

        fn reconfigure(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
            panic!("window notices must not reconfigure the display")
        }
    }

    fn pump_with_queued_receipt(change: Option<WindowSurfaceChange>, exposed: bool, accepts: bool) {
        let renderer = Renderer::new();
        let mut gate = RestoreDelivery::default();
        let invocation = ShipSpinInvocation::new(0);
        let armed = gate.arm(invocation);
        let receipt = RestoreReceipt {
            key: armed.key(),
            invocation,
            presented_time: 1.0,
        };
        gate.sender().send(receipt).unwrap();
        let output = Rc::new(RefCell::new(Output::default()));
        renderer.init(
            VideoMode::default(),
            Some(Presentation {
                display: Box::new(ReceiptDisplay {
                    gate,
                    output: output.clone(),
                }),
                observer: None,
                marker: None,
            }),
        );
        renderer.with(|g| g.restore_armed = Some(armed));
        let detail = "window_id: 37, win_event: Resized(640, 480)".to_owned();
        crate::host::queue_input([HostEvent::Window {
            detail: detail.clone(),
            exposed,
            surface_change: change,
        }]);
        process_events(&renderer, &crate::input::InputSession::default());
        assert_eq!(
            output.borrow().samples,
            [PresentationSample::Display { event: detail }]
        );
        let expected_redraws: &[_] = if exposed {
            &[Redraw::Expose as i32]
        } else {
            &[]
        };
        assert_eq!(output.borrow().redraws.as_slice(), expected_redraws);
        assert_eq!(
            renderer.service_restore_delivery(),
            accepts.then_some(receipt),
            "queued receipt after pumping {change:?}"
        );
        assert_eq!(renderer.service_restore_delivery(), None);
        assert_eq!(output.borrow().redraws.as_slice(), expected_redraws);
    }

    struct ReceiptObserver(Rc<RefCell<Output>>);

    impl PresentObserver for ReceiptObserver {
        fn suppress_present(&mut self) -> bool {
            false
        }

        fn capture(&mut self, _: u64, _: &[PresentationSample]) -> Option<u64> {
            None
        }

        fn presented(&mut self, _: &Renderer, _: Option<PresentedFrame>) {
            self.0.borrow_mut().observed_presents += 1;
        }

        fn restore_fact(&mut self, _: &Renderer, fact: RestoreFact) {
            self.0.borrow_mut().restore_facts.push(fact);
        }
    }

    #[derive(Clone, Copy)]
    enum CandidateMarker {
        ServiceMarker,
        OtherIssuance,
        Unarmed,
    }

    struct DeliveryFixture {
        renderer: Renderer,
        output: Rc<RefCell<Output>>,
        sender: std::sync::mpsc::Sender<RestoreReceipt>,
        armed: RestoreArmed,
        receipt: RestoreReceipt,
        candidate_marker: Option<RestoreArmed>,
    }

    impl DeliveryFixture {
        fn new(marker: CandidateMarker) -> Self {
            let renderer = Renderer::new();
            let output = Rc::new(RefCell::new(Output::default()));
            let mut gate = RestoreDelivery::default();
            let invocation = ShipSpinInvocation::new(0);
            let other = gate.arm(invocation);
            let armed = gate.arm(invocation);
            let sender = gate.sender();
            let receipt = RestoreReceipt {
                key: armed.key(),
                invocation,
                presented_time: 1.0,
            };
            let candidate_marker = match marker {
                CandidateMarker::ServiceMarker => Some(armed),
                CandidateMarker::OtherIssuance => Some(other),
                CandidateMarker::Unarmed => None,
            };
            renderer.init(
                VideoMode::default(),
                Some(Presentation {
                    display: Box::new(ReceiptDisplay {
                        gate,
                        output: output.clone(),
                    }),
                    observer: Some(Box::new(ReceiptObserver(output.clone()))),
                    marker: None,
                }),
            );
            let id = renderer.begin_ship_spin_restore(invocation);
            renderer.with(|g| {
                let frame = CommittedFrame::new(&g.screens, 0, 255, g.transition_clip, 255, None);
                g.restore_candidate = Some(RestoreFrameCandidate::new(id, frame, candidate_marker));
                g.restore_armed = Some(armed);
            });
            Self {
                renderer,
                output,
                sender,
                armed,
                receipt,
                candidate_marker,
            }
        }

        fn assert_no_display_work(&self) {
            let output = self.output.borrow();
            assert!(output.redraws.is_empty());
            assert_eq!(output.observed_presents, 0);
        }
    }

    #[test]
    fn typed_restore_delivery_renderer_clears_only_invalidated_surface_evidence() {
        use CandidateMarker::{OtherIssuance, ServiceMarker, Unarmed};
        for marker in [ServiceMarker, OtherIssuance, Unarmed] {
            let fixture = DeliveryFixture::new(marker);
            let renderer = &fixture.renderer;
            fixture.sender.send(fixture.receipt).unwrap();
            renderer.window_surface_changed(WindowSurfaceChange {
                window_id: OWNED_WINDOW,
                reason: WindowSurfaceChangeReason::SizeChanged,
            });
            renderer.observe_restore_delivery();
            assert_eq!(
                renderer.with(|g| g.restore_armed),
                None,
                "invalidated arming must not remain installed"
            );
            fixture.sender.send(fixture.receipt).unwrap();
            renderer.observe_restore_delivery();
            assert!(fixture.output.borrow().restore_facts.is_empty());
            fixture.assert_no_display_work();
            assert_eq!(
                renderer
                    .take_restore_candidate()
                    .map(|candidate| candidate.armed()),
                (!matches!(marker, ServiceMarker)).then_some(fixture.candidate_marker),
                "clear only the candidate with the exact invalidated marker"
            );
            assert!(renderer.with(|g| g.restore_invocation.is_some()));
            renderer.swap_buffers(Redraw::Yes);
            let output = fixture.output.borrow();
            assert_eq!(output.redraws, [Redraw::Yes as i32]);
            assert_eq!(output.observed_presents, 1);
            assert!(output.restore_facts.is_empty());
        }
    }

    #[test]
    fn typed_restore_delivery_renderer_keeps_pending_and_notifies_exact_receipt_once() {
        let fixture = DeliveryFixture::new(CandidateMarker::ServiceMarker);
        let renderer = &fixture.renderer;
        renderer.observe_restore_delivery();
        assert_eq!(renderer.with(|g| g.restore_armed), Some(fixture.armed));
        assert!(fixture.output.borrow().restore_facts.is_empty());

        let observer = renderer.with(|g| g.display.as_mut().unwrap().observer.take());
        fixture.sender.send(fixture.receipt).unwrap();
        renderer.observe_restore_delivery();
        assert_eq!(renderer.with(|g| g.restore_armed), Some(fixture.armed));
        renderer.with(|g| g.display.as_mut().unwrap().observer = observer);

        renderer.observe_restore_delivery();
        fixture.sender.send(fixture.receipt).unwrap();
        renderer.observe_restore_delivery();
        assert_eq!(renderer.with(|g| g.restore_armed), None);
        assert_eq!(
            fixture.output.borrow().restore_facts,
            [RestoreFact::Receipt(fixture.receipt)]
        );
        assert_eq!(
            renderer.take_restore_candidate().unwrap().armed(),
            Some(fixture.armed)
        );
        fixture.assert_no_display_work();
    }

    const SURFACE_REASONS: [WindowSurfaceChangeReason; 3] = [
        WindowSurfaceChangeReason::Resized,
        WindowSurfaceChangeReason::SizeChanged,
        WindowSurfaceChangeReason::DisplayChanged,
    ];

    #[test]
    #[serial_test::serial]
    fn surface_invalidation_owned_window_rejects_queued_receipt_without_drawing() {
        for reason in SURFACE_REASONS {
            pump_with_queued_receipt(
                Some(WindowSurfaceChange {
                    window_id: OWNED_WINDOW,
                    reason,
                }),
                false,
                false,
            );
        }
    }

    #[test]
    #[serial_test::serial]
    fn surface_invalidation_wrong_window_and_diagnostics_keep_receipt_without_drawing() {
        for reason in SURFACE_REASONS {
            pump_with_queued_receipt(
                Some(WindowSurfaceChange {
                    window_id: WindowToken(OWNED_WINDOW.0 + 1),
                    reason,
                }),
                false,
                true,
            );
        }
        pump_with_queued_receipt(None, false, true);
    }

    #[test]
    #[serial_test::serial]
    fn surface_invalidation_expose_still_redraws_without_retiring_receipt() {
        pump_with_queued_receipt(None, true, true);
    }

    #[test]
    #[serial_test::serial]
    fn window_and_quit_events_reach_the_diagnostics_and_the_quit_flag() {
        let renderer = Renderer::new();
        crate::host::queue_input([
            HostEvent::Window {
                detail: "moved".into(),
                exposed: false,
                surface_change: None,
            },
            HostEvent::Quit,
        ]);
        process_events(&renderer, &crate::input::InputSession::default());
        assert!(renderer.quit_posted());
        renderer.with(|g| g.quit_posted = false);
        process_events(&renderer, &crate::input::InputSession::default());
        assert!(!renderer.quit_posted(), "each event is handled once");
    }
}
