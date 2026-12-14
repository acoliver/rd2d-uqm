use super::*;
use crate::graphics::{
    colormap::FADE_ALL_TO_BLACK,
    context::ContextLease,
    dcq::Screen,
    restore_frame_tests::{fixture, save, FULL, REPLACEMENT},
};
#[cfg(feature = "debug-process")]
use crate::host::WindowToken;
use crate::host::{Layer, PresentFrame};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Debug)]
struct Shown {
    rgb: Vec<u32>,
    fade: i32,
    transition: i32,
    layers: usize,
    tail: bool,
}

#[derive(Default, Clone)]
struct FakeDisplay(Rc<RefCell<Vec<Shown>>>);

impl FakeDisplay {
    fn show(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
        tail: bool,
    ) -> Option<PresentedFrame> {
        let Layer::Screen {
            canvas,
            screen: 0,
            alpha: 255,
            rect: None,
        } = frame.layers[0]
        else {
            panic!("expected full opaque Main first");
        };
        let mut shown = self.0.borrow_mut();
        assert_eq!(capture(shown.len() as u64 + 1, &[]), None);
        shown.push(Shown {
            rgb: canvas
                .words()
                .iter()
                .map(|word| word & 0xffff_ff00)
                .collect(),
            fade: frame.fade,
            transition: frame.transition,
            layers: frame.layers.len(),
            tail,
        });
        None
    }
}

impl Display for FakeDisplay {
    fn present(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.show(frame, capture, false)
    }

    fn present_with_tail_sprite_batch(
        &mut self,
        frame: &PresentFrame<'_>,
        _: &TailSpriteBatch,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.show(frame, capture, true)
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

fn with_display(
    marker: bool,
    observer: Option<Box<dyn PresentObserver>>,
    test: impl FnOnce(&Renderer, &ContextLease, &FakeDisplay),
) {
    let renderer = Renderer::new();
    let display = FakeDisplay::default();
    renderer.init(
        VideoMode::default(),
        Some(Presentation {
            display: Box::new(display.clone()),
            marker: marker.then(WindowFrameMarker::new),
            observer,
        }),
    );
    fixture(&renderer, |renderer, context| {
        test(renderer, context, &display)
    });
    drop(renderer.uninit());
}

#[test]
fn existing_completion_drains_and_offers_one_immutable_candidate_without_extra_presents() {
    with_display(false, None, |renderer, context, display| {
        let (id, original) = save(renderer, context);
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.set_pixel(0, 0, REPLACEMENT));
        context.restore_screen_region_for(FULL, id);
        assert!(!renderer.restore_executed(id));
        assert!(renderer.finish_restore_invocation(id));
        assert!(renderer.take_restore_candidate().is_none());
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert!(renderer.restore_executed(id));
        let candidate = renderer
            .take_restore_candidate()
            .expect("eligible completion");
        assert_eq!(candidate.invocation(), id);
        {
            let shown = display.0.borrow();
            let [frame] = shown.as_slice() else {
                panic!("one normal present expected");
            };
            assert_eq!(
                (frame.fade, frame.transition, frame.layers, frame.tail),
                (255, 255, 1, false)
            );
            assert_eq!(frame.rgb, original);
        }
        assert!(renderer.take_restore_candidate().is_none());
        // A callback-only drain starts a clean dirty box without changing pixels.
        renderer.callback(|| {});
        renderer.commit_from(PresentationSource::InputLoopComplete);
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert_eq!(display.0.borrow().len(), 1);
        assert!(renderer.take_restore_candidate().is_none());
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.set_pixel(0, 0, REPLACEMENT));
        assert_eq!(candidate.main().words(), original);
    });
}

#[test]
fn neutral_presents_before_finish_or_from_other_sources_never_offer_the_candidate() {
    with_display(false, None, |renderer, context, display| {
        let (id, _) = save(renderer, context);
        context.restore_screen_region_for(FULL, id);
        renderer.flush_for_pacing();
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert!(renderer.restore_executed(id));
        assert!(!display.0.borrow().is_empty());
        assert!(display
            .0
            .borrow()
            .iter()
            .all(|f| (f.fade, f.transition) == (255, 255)));
        assert!(renderer.take_restore_candidate().is_none());
        assert!(renderer.finish_restore_invocation(id));
        renderer.commit_from(PresentationSource::InputLoopEntry);
        renderer.swap_buffers(Redraw::Yes);
        assert!(renderer.take_restore_candidate().is_none());
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert_eq!(renderer.take_restore_candidate().unwrap().invocation(), id);
        assert!(!renderer.finish_restore_invocation(id));
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert!(renderer.take_restore_candidate().is_none());
    });
}

#[test]
fn one_completion_rejects_changed_main_non_neutral_composition_and_overlay_layers() {
    #[derive(Clone, Copy, Debug)]
    enum Reject {
        Main,
        Fade,
        Transition,
        System,
        Marker,
    }
    for reason in [
        Reject::Main,
        Reject::Fade,
        Reject::Transition,
        Reject::System,
        Reject::Marker,
    ] {
        with_display(
            matches!(reason, Reject::Marker),
            None,
            |renderer, context, display| {
                let (id, original) = save(renderer, context);
                context.restore_screen_region_for(FULL, id);
                match reason {
                    Reject::Main => {
                        let renderer_at_copy = renderer.clone();
                        renderer.callback(move || {
                            renderer_at_copy
                                .draw_on_screen(Screen::Main, |c| c.set_pixel(0, 0, REPLACEMENT));
                        });
                    }
                    Reject::Fade => {
                        renderer.fade_screen(FADE_ALL_TO_BLACK, 0);
                    }
                    Reject::Transition => renderer.with(|g| {
                        g.transition_amount = 200;
                        g.transition_clip = FULL;
                    }),
                    Reject::System => renderer.set_system_rect(Some(Rect::new(3, 4, 5, 6))),
                    Reject::Marker => {}
                }
                assert!(renderer.finish_restore_invocation(id));
                renderer.commit_from(PresentationSource::InputLoopComplete);
                assert!(renderer.restore_executed(id));
                assert!(renderer.take_restore_candidate().is_none(), "{reason:?}");
                let shown = display.0.borrow();
                let [frame] = shown.as_slice() else {
                    panic!("one normal present expected for {reason:?}");
                };
                assert_eq!(frame.rgb == original, !matches!(reason, Reject::Main));
                assert_eq!(
                    frame.fade,
                    if matches!(reason, Reject::Fade) {
                        0
                    } else {
                        255
                    }
                );
                assert_eq!(
                    frame.transition,
                    if matches!(reason, Reject::Transition) {
                        200
                    } else {
                        255
                    }
                );
                assert_eq!(
                    frame.layers,
                    if matches!(reason, Reject::Main) { 1 } else { 2 }
                );
                assert!(!frame.tail);
            },
        );
    }
}

#[test]
fn hidden_restore_cannot_qualify_at_completion_or_a_later_completion() {
    with_display(false, None, |renderer, context, display| {
        let (id, original) = save(renderer, context);
        context.restore_screen_region(FULL); // Normal visible work, no invocation credit.
        renderer.batch();
        context.restore_screen_region_for(FULL, id);
        assert!(renderer.finish_restore_invocation(id));
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert_eq!(display.0.borrow()[0].rgb, original);
        assert!(!renderer.restore_executed(id));
        assert!(renderer.take_restore_candidate().is_none());
        renderer.unbatch();
        renderer.commit_from(PresentationSource::InputLoopComplete);
        assert_eq!(display.0.borrow()[1].rgb, original);
        assert!(renderer.take_restore_candidate().is_none());
    });
}

#[test]
fn suppressed_completion_never_issues_a_candidate_or_retries_it() {
    struct Suppress(Rc<Cell<bool>>);
    impl PresentObserver for Suppress {
        fn suppress_present(&mut self) -> bool {
            self.0.get()
        }
        fn capture(&mut self, _: u64, _: &[PresentationSample]) -> Option<u64> {
            None
        }
        fn presented(&mut self, _: &Renderer, _: Option<PresentedFrame>) {}
    }
    let suppress = Rc::new(Cell::new(true));
    with_display(
        false,
        Some(Box::new(Suppress(suppress.clone()))),
        |renderer, context, display| {
            let (id, _) = save(renderer, context);
            context.restore_screen_region_for(FULL, id);
            assert!(renderer.finish_restore_invocation(id));
            renderer.commit_from(PresentationSource::InputLoopComplete);
            assert!(renderer.restore_executed(id));
            assert!(display.0.borrow().is_empty());
            assert!(renderer.take_restore_candidate().is_none());
            suppress.set(false);
            renderer.commit_from(PresentationSource::InputLoopComplete);
            assert_eq!(display.0.borrow().len(), 1);
            assert!(renderer.take_restore_candidate().is_none());
        },
    );
}

#[test]
fn sprite_tail_substitution_is_not_a_normal_restore_candidate() {
    with_display(false, None, |renderer, context, display| {
        let (id, original) = save(renderer, context);
        context.restore_screen_region_for(FULL, id);
        renderer.drain();
        assert!(renderer.finish_restore_invocation(id));
        // No tail is passed by commit_from. Exercise the guard at the shared swap boundary.
        let base = renderer.draw_on_screen(Screen::Main, |c| c.clone());
        renderer.swap_buffers_with_tail(
            Redraw::No,
            PresentationSource::InputLoopComplete,
            Some(TailSpriteBatch {
                base,
                stamps: vec![],
            }),
        );
        let shown = display.0.borrow();
        let [frame] = shown.as_slice() else {
            panic!("expected one present");
        };
        assert_eq!(frame.rgb, original);
        assert!(frame.tail);
        assert!(renderer.take_restore_candidate().is_none());
    });
}
