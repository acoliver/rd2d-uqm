//! Presenting the screens on the display, ported from sdl_common.c and
//! sdl2_common.c (GPL-2.0-or-later).
use super::committed_frame::CommittedFrame;
use super::dcq::DrawCommand;
use super::geometry::Rect;
use super::presentation_diagnostics::PresentationSample;
use super::presented_frame::PresentedFrame;
use super::renderer::Renderer;
use super::restore_frame::{
    matches_restore_view, InvocationState, RestoreFrameCandidate, RestoreInvocation,
};
use super::state::{VideoMode, GFXFLAGS_FULLSCREEN};
#[cfg(feature = "debug-process")]
use crate::host::OutputReadback;
use crate::host::{
    Display, RestoreArmed, RestoreDeliveryStatus, RestoreReceipt, TailSpriteBatch,
    WindowSurfaceChange,
};
use crate::threading::loop_timing::{
    begin_presentation_source, measure, PresentationTail, TailCheckpoint,
};
#[cfg(test)]
#[path = "present_tests.rs"]
mod callback_tests;
#[path = "window_frame_marker.rs"]
mod window_frame_marker;
use window_frame_marker::WindowFrameMarker;

/// Exact-acquisition restore evidence, separate from committed presents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RestoreFact {
    Armed(RestoreArmed),
    Receipt(RestoreReceipt),
}

/// Watches the frames the display shows (automation and replay capture).
pub trait PresentObserver {
    /// Whether to skip presenting (an observer that has finished).
    fn suppress_present(&mut self) -> bool;
    /// At the presentation boundary: the presentation count and the samples
    /// since the last one; a returned generation reads the frame back.
    fn capture(&mut self, count: u64, samples: &[PresentationSample]) -> Option<u64>;
    /// After `renderer` showed the frame, with its readback if one was
    /// captured.
    fn presented(&mut self, renderer: &Renderer, frame: Option<PresentedFrame>);
    /// A restore marker at publication, or its later receipt. Neither is a present.
    fn restore_fact(&mut self, _renderer: &Renderer, _fact: RestoreFact) {}
}

/// The display and the observer of what it shows.
pub(crate) struct Presentation {
    pub display: Box<dyn Display>,
    pub observer: Option<Box<dyn PresentObserver>>,
    pub marker: Option<WindowFrameMarker>,
}

/// C: the `TFB_REDRAW_*` values passed to `TFB_SwapBuffers`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redraw {
    No = 0,
    Fading = 1,
    Expose = 2,
    Yes = 3,
}

#[derive(Clone, Copy)]
pub enum PresentationSource {
    Direct,
    Flush,
    PacingFlush,
    Commit,
    InputLoopEntry,
    InputLoopComplete,
}

impl PresentationSource {
    fn label(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Flush => "flush",
            Self::PacingFlush => "pacing_flush",
            Self::Commit => "commit",
            Self::InputLoopEntry => "input_loop_entry",
            Self::InputLoopComplete => "input_loop_complete",
        }
    }
}

/// The inputs `show_prepared` needs beyond the prepared frame.
struct ShowInputs<'a> {
    pending_restore: Option<(RestoreInvocation, Box<[u32]>)>,
    sprite_tail: Option<&'a TailSpriteBatch>,
    source: PresentationSource,
}

/// What `show_prepared` returns to publish and notify.
struct Shown {
    frame: Option<PresentedFrame>,
    qualified: Option<RestoreInvocation>,
    armed: Option<RestoreArmed>,
    committed: CommittedFrame,
}

impl Renderer {
    /// C: `TFB_SwapBuffers`: compose the main screen, a running transition,
    /// the fade and the system box, and show them when anything changed.
    pub fn swap_buffers(&self, redraw: Redraw) {
        self.swap_buffers_from(redraw, PresentationSource::Direct);
    }

    pub(super) fn swap_buffers_from(&self, redraw: Redraw, source: PresentationSource) {
        self.swap_buffers_with_tail(redraw, source, None);
    }

    pub(super) fn swap_buffers_with_tail(
        &self,
        redraw: Redraw,
        source: PresentationSource,
        sprite_tail: Option<TailSpriteBatch>,
    ) {
        measure("render.swap", || {
            self.swap_buffers_inner(redraw, source, sprite_tail.as_ref())
        });
    }

    fn swap_buffers_inner(
        &self,
        redraw: Redraw,
        source: PresentationSource,
        sprite_tail: Option<&TailSpriteBatch>,
    ) {
        let pending_restore = self.take_pending_restore(source);
        let mut observer = self.take_present_observer();
        if observer
            .as_mut()
            .is_some_and(|observer| observer.suppress_present())
        {
            self.restore_observer(observer);
            return;
        }
        let fade = self.fade_amount();
        let prepared = measure("render.prepare", || self.prepare_frame(redraw, fade));
        let mut tail = None;
        let Some((mut presentation, committed)) = prepared else {
            self.restore_observer(observer);
            return;
        };
        let mut shown = measure("render.display", || {
            show_prepared(
                &mut presentation,
                committed,
                &mut observer,
                ShowInputs {
                    pending_restore,
                    sprite_tail,
                    source,
                },
                &mut tail,
            )
        });
        let frame = shown.frame.take();
        let published_armed = self.publish_shown(shown, presentation);
        if let Some(tail) = &mut tail {
            tail.mark(TailCheckpoint::DisplayRestored);
        }
        self.notify_presented(&mut observer, frame, published_armed);
        if let Some(tail) = &mut tail {
            tail.mark(TailCheckpoint::ObserverDone);
        }
        self.restore_observer(observer);
        if let Some(tail) = tail {
            tail.finish();
        }
    }

    /// Spend the one restore opportunity, only at input-loop completion.
    fn take_pending_restore(
        &self,
        source: PresentationSource,
    ) -> Option<(RestoreInvocation, Box<[u32]>)> {
        if !matches!(source, PresentationSource::InputLoopComplete) {
            return None;
        }
        self.with(|g| {
            g.restore_invocation
                .as_mut()
                .and_then(InvocationState::take_finished_restore)
        })
    }

    fn take_present_observer(&self) -> Option<Box<dyn PresentObserver>> {
        self.with(|g| {
            g.display
                .as_mut()
                .and_then(|presentation| presentation.observer.take())
        })
    }
}

/// Compose the view, apply the marker, pick the display call and show it,
/// marking the tail at `CaptureDone` and `DisplayDone`.
fn show_prepared(
    presentation: &mut Presentation,
    committed: CommittedFrame,
    observer: &mut Option<Box<dyn PresentObserver>>,
    inputs: ShowInputs<'_>,
    tail: &mut Option<PresentationTail>,
) -> Shown {
    let ShowInputs {
        pending_restore,
        sprite_tail,
        source,
    } = inputs;
    let mut view = committed.view();
    let expected = presentation.marker.as_mut().map(|marker| {
        let (attempt, layer) = marker.next();
        view.layers.push(layer);
        attempt
    });
    let sprite_tail = sprite_tail
        .filter(|_| observer.is_none() && expected.is_none() && is_plain_main_screen_view(&view));
    let qualified = pending_restore.and_then(|(id, original)| {
        (sprite_tail.is_none() && matches_restore_view(&view, &original)).then_some(id)
    });
    let mut capture = |count, samples: &[PresentationSample]| {
        *tail = begin_presentation_source(count, source.label());
        if let Some(expected) = expected {
            assert_eq!(count, expected, "window marker and display count diverged");
        }
        let generation = measure("render.capture_observer", || {
            observer
                .as_mut()
                .and_then(|observer| observer.capture(count, samples))
        });
        if let Some(tail) = tail.as_mut() {
            tail.mark(TailCheckpoint::CaptureDone);
        }
        generation
    };
    let request = qualified.and_then(|id| id.ship_spin());
    let (frame, armed) = present_view(
        presentation.display.as_mut(),
        &view,
        sprite_tail,
        request,
        &mut capture,
    );
    if let Some(armed) = armed {
        assert_eq!(Some(armed.invocation()), request, "armed the wrong restore");
    }
    if let Some(tail) = tail.as_mut() {
        tail.mark(TailCheckpoint::DisplayDone);
    }
    Shown {
        frame,
        qualified,
        armed,
        committed,
    }
}

/// The display call for the view: tail batch, restore request, or plain.
fn present_view(
    display: &mut dyn Display,
    view: &crate::host::PresentFrame<'_>,
    sprite_tail: Option<&TailSpriteBatch>,
    request: Option<crate::observe_port::ShipSpinInvocation>,
    capture: &mut impl FnMut(u64, &[PresentationSample]) -> Option<u64>,
) -> (Option<PresentedFrame>, Option<RestoreArmed>) {
    match (sprite_tail, request) {
        (Some(batch), _) => (
            display.present_with_tail_sprite_batch(view, batch, capture),
            None,
        ),
        (None, Some(request)) => display.present_with_restore_request(view, Some(request), capture),
        (None, None) => (display.present(view, capture), None),
    }
}

/// Whether `view` is a plain main-screen view: fade and transition 255 and
/// exactly one plain Screen 0 layer.
fn is_plain_main_screen_view(view: &crate::host::PresentFrame<'_>) -> bool {
    view.fade == 255
        && view.transition == 255
        && matches!(
            view.layers.as_slice(),
            [crate::host::Layer::Screen {
                screen: 0,
                alpha: 255,
                rect: None,
                ..
            }]
        )
}

impl Renderer {
    /// Put the presentation back, recording the restore candidate and armed
    /// marker only when the current invocation still owns the id.
    fn publish_shown(&self, shown: Shown, presentation: Presentation) -> Option<RestoreArmed> {
        let Shown {
            qualified,
            armed,
            committed,
            ..
        } = shown;
        self.with(|g| {
            assert!(g.display.is_none(), "display replaced during presentation");
            g.display = Some(presentation);
            // A display/capture callback may have superseded the invocation.
            if let Some(id) = qualified.filter(|&id| {
                g.restore_invocation
                    .as_ref()
                    .is_some_and(|state| state.owns(id))
            }) {
                g.restore_candidate = Some(RestoreFrameCandidate::new(id, committed, armed));
                g.restore_armed = armed;
                armed
            } else {
                None
            }
        })
    }

    /// Report the armed marker, then the presented frame, to the observer.
    fn notify_presented(
        &self,
        observer: &mut Option<Box<dyn PresentObserver>>,
        frame: Option<PresentedFrame>,
        published_armed: Option<RestoreArmed>,
    ) {
        if let Some(observer) = observer.as_mut() {
            if let Some(armed) = published_armed {
                observer.restore_fact(self, RestoreFact::Armed(armed));
            }
            measure("render.present_observer", || {
                observer.presented(self, frame)
            });
        }
    }

    fn prepare_frame(&self, redraw: Redraw, fade: i32) -> Option<(Presentation, CommittedFrame)> {
        self.with(|g| {
            let transition = g.transition_amount;
            let swap = &mut g.swap;
            let mut force = redraw as i32;
            if redraw == Redraw::No
                && !g.bbox.valid
                && fade == 255
                && transition == 255
                && swap.last_fade == 255
                && swap.last_transition == 255
            {
                return None;
            }
            if redraw == Redraw::No
                && (fade != 255
                    || transition != 255
                    || swap.last_fade != 255
                    || swap.last_transition != 255)
            {
                force = Redraw::Fading as i32;
            }
            swap.last_fade = fade;
            swap.last_transition = transition;
            let system_box = swap.system_box;
            let presentation = g.display.take()?;
            let frame = CommittedFrame::new(
                &g.screens,
                force,
                transition,
                g.transition_clip,
                fade,
                system_box,
            );
            Some((presentation, frame))
        })
    }

    fn restore_observer(&self, observer: Option<Box<dyn PresentObserver>>) {
        if observer.is_some() {
            self.with(|g| {
                if let Some(presentation) = g.display.as_mut() {
                    presentation.observer = observer;
                }
            });
        }
    }

    /// Service an armed restore on the owning game thread, independently of
    /// any swap. The marker is published with the candidate before this can
    /// return a receipt. The caller receives the fact outside the state borrow.
    pub fn service_restore_delivery(&self) -> Option<RestoreReceipt> {
        self.with(|g| {
            let armed = g.restore_armed?;
            match g.display.as_mut()?.display.service_restore_delivery(armed) {
                RestoreDeliveryStatus::Pending => None,
                RestoreDeliveryStatus::Invalidated => {
                    g.restore_armed = None;
                    if g.restore_candidate
                        .as_ref()
                        .is_some_and(|candidate| candidate.armed() == Some(armed))
                    {
                        g.restore_candidate = None;
                    }
                    None
                }
                RestoreDeliveryStatus::Receipt(receipt) => {
                    g.restore_armed = None;
                    Some(receipt)
                }
            }
        })
    }

    /// Service receipt observation on the owning game thread without a swap.
    pub fn observe_restore_delivery(&self) {
        let observer = self.with(|g| {
            g.restore_armed?;
            g.display.as_mut()?.observer.take()
        });
        let Some(mut observer) = observer else {
            // In particular, don't drain while publication holds the observer.
            return;
        };
        if let Some(receipt) = self.service_restore_delivery() {
            observer.restore_fact(self, RestoreFact::Receipt(receipt));
        }
        self.restore_observer(Some(observer));
    }

    pub(crate) fn window_surface_changed(&self, change: WindowSurfaceChange) {
        self.with(|g| {
            if let Some(presentation) = g.display.as_mut() {
                presentation.display.window_surface_changed(change);
            }
        });
    }

    /// Record a diagnostic sample with the display, if there is one.
    pub(crate) fn record(&self, sample: PresentationSample) {
        self.with(|g| {
            if let Some(presentation) = g.display.as_mut() {
                presentation.display.record(sample);
            }
        });
    }

    /// Whether a display is open.
    pub fn has_display(&self) -> bool {
        self.with(|g| g.display.is_some())
    }

    /// The display window's SDL id and client bounds; `None` without a
    /// display.
    #[cfg(feature = "debug-process")]
    pub fn native_window(&self, show: bool) -> Option<crate::host::NativeWindowInfo> {
        self.with(|g| match g.display.as_mut() {
            Some(presentation) => Some(presentation.display.native_window(show)),
            None => None,
        })
    }

    /// The display's output-sized pixels of its last successful final pass,
    /// bound to the committed generation. `None` without a display or when
    /// the display cannot read its output back.
    #[cfg(feature = "debug-process")]
    pub fn read_back_output(&self) -> Option<OutputReadback> {
        self.with(|g| {
            g.display
                .as_mut()
                .and_then(|presentation| presentation.display.read_back_output())
        })
    }

    /// C: `SetSystemRect` / `ClearSystemRect`: an area of the main screen
    /// drawn over the fade.
    pub fn set_system_rect(&self, rect: Option<Rect>) {
        self.with(|g| g.swap.system_box = rect);
    }

    /// Open the window and create the screens, leaving no display on
    /// failure.
    pub fn init_graphics(
        &self,
        platform: &dyn crate::host::Platform,
        driver: i32,
        flags: i32,
        options: GraphicsOptions,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        let display = platform.open_display(flags, options.native_position, width, height)?;
        self.init(
            VideoMode {
                driver,
                flags,
                width,
                height,
            },
            Some(Presentation {
                display,
                observer: options.observer,
                marker: WindowFrameMarker::when(options.window_frame_marker),
            }),
        );
        Ok(())
    }

    /// C: `TFB_UninitGraphics`.
    pub fn uninit_graphics(&self) {
        drop(self.uninit());
    }

    /// C: `TFB_ReInitGraphics`: apply a new mode to the open display.
    fn reinit_graphics(&self, mode: VideoMode) -> Result<(), String> {
        self.with(|g| {
            g.video.flags = mode.flags;
            let presentation = g
                .display
                .as_mut()
                .unwrap_or_else(|| panic!("video reinitialized without a display"));
            presentation
                .display
                .reconfigure(mode.flags, mode.width, mode.height)?;
            g.video = VideoMode { driver: 1, ..mode };
            Ok(())
        })
    }

    /// The queued `REINITVIDEO` command: switch modes, falling back to the
    /// previous one, then redraw.
    pub(super) fn apply_video_mode(&self, mode: VideoMode) {
        let previous = self.video_mode();
        if self.reinit_graphics(mode).is_err() {
            log::error!("Could not provide requested mode: reverting to last known driver.");
            if self.reinit_graphics(previous).is_err() {
                panic!("Video reinitialization failed after restoring the previous mode");
            }
        }
        self.swap_buffers(Redraw::Yes);
    }

    /// C: `TFB_SetGamma`. Returns whether the display accepted `gamma`.
    pub fn set_gamma(&self, gamma: f32) -> bool {
        self.with(|g| {
            g.display
                .as_mut()
                .is_some_and(|presentation| presentation.display.set_gamma(gamma))
        })
    }

    /// C: `optKeepAspectRatio`, read by every OpenGL redraw.
    pub fn set_keep_aspect(&self, keep: bool) {
        self.with(|g| {
            if let Some(presentation) = g.display.as_mut() {
                presentation.display.set_keep_aspect(keep);
            }
        });
    }

    /// Queue a switch between fullscreen and windowed.
    pub fn toggle_fullscreen(&self) {
        self.with(|g| {
            let mode = VideoMode {
                flags: g.video.flags ^ GFXFLAGS_FULLSCREEN,
                ..g.video
            };
            g.enqueue(DrawCommand::ReinitVideo(mode));
        });
    }
}

/// Options for opening the display.
#[derive(Default)]
pub struct GraphicsOptions {
    /// A borderless window at this desktop position (automation).
    pub native_position: Option<(i32, i32)>,
    pub observer: Option<Box<dyn PresentObserver>>,
    /// Draw the presentation-attempt marker for external window sampling.
    pub window_frame_marker: bool,
}

/// C: `TFB_SupportsHardwareScaling`.
pub fn supports_hardware_scaling() -> bool {
    true
}

/// A frame through the display, with what composition it carried; used by
/// tests of the swap rules.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::geometry::Color;
    #[cfg(feature = "debug-process")]
    use crate::host::WindowToken;
    use crate::host::{Layer, PresentFrame};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Shown {
        frames: Vec<(i32, i32, i32, usize)>,
        pixels: Vec<Color>,
        reconfigurations: Vec<(i32, i32, i32)>,
    }

    struct Recorder(Rc<RefCell<Shown>>);

    impl Display for Recorder {
        fn present(
            &mut self,
            frame: &PresentFrame<'_>,
            _: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
        ) -> Option<PresentedFrame> {
            self.0.borrow_mut().frames.push((
                frame.force_redraw,
                frame.transition,
                frame.fade,
                frame.layers.len(),
            ));
            let Layer::Screen { canvas, .. } = &frame.layers[0] else {
                panic!("first layer is the main screen");
            };
            self.0.borrow_mut().pixels.push(canvas.color_at(3, 4));
            None
        }

        fn record(&mut self, _: PresentationSample) {}

        #[cfg(feature = "debug-process")]
        fn native_window(&mut self, _: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
            (WindowToken(0), 0, (0, 0, 0, 0))
        }

        fn reconfigure(&mut self, flags: i32, width: i32, height: i32) -> Result<(), String> {
            self.0
                .borrow_mut()
                .reconfigurations
                .push((flags, width, height));
            if width == 800 {
                return Err("requested mode unavailable".into());
            }
            Ok(())
        }
    }

    #[test]
    fn swaps_skip_unchanged_frames_and_compose_the_system_box() {
        let shown = Rc::new(RefCell::new(Shown::default()));
        let renderer = Renderer::new();
        renderer.init(
            VideoMode::default(),
            Some(Presentation {
                display: Box::new(Recorder(shown.clone())),
                observer: None,
                marker: None,
            }),
        );
        renderer.swap_buffers(Redraw::No);
        assert!(shown.borrow().frames.is_empty());
        renderer.swap_buffers(Redraw::Expose);
        renderer.set_system_rect(Some(Rect::new(1, 2, 3, 4)));
        renderer.swap_buffers(Redraw::Yes);
        assert_eq!(shown.borrow().frames, [(2, 255, 255, 1), (3, 255, 255, 2)]);
        renderer.set_system_rect(None);
        drop(renderer.uninit());
    }

    #[test]
    fn image_draws_present_a_frame_only_when_they_land_on_the_main_screen() {
        use crate::graphics::{dcq::Screen, geometry::DrawMode, image::Image};

        let own = Color::rgb(31, 67, 99);
        let fill = Color::rgb(113, 151, 193);
        for (filled, dest, expected) in [
            (false, Screen::Main, vec![own]),
            (true, Screen::Main, vec![fill]),
            (false, Screen::Extra, vec![]),
            (true, Screen::Extra, vec![]),
        ] {
            let shown = Rc::new(RefCell::new(Shown::default()));
            let renderer = Renderer::new();
            renderer.init(
                VideoMode::default(),
                Some(Presentation {
                    display: Box::new(Recorder(shown.clone())),
                    observer: None,
                    marker: None,
                }),
            );
            renderer.with(|g| {
                let image = g.images.insert(Image::true_color(1, 1, true));
                let (x, y, mode) = (3, 4, DrawMode::REPLACE);
                let (scale, scale_mode) = (0, 0);
                g.images
                    .get_mut(&image)
                    .canvas_mut()
                    .set_pixel(0, 0, 0x1f43_63ff);
                g.enqueue(if filled {
                    DrawCommand::FilledImage {
                        image,
                        x,
                        y,
                        color: fill,
                        mode,
                        scale,
                        scale_mode,
                        dest,
                    }
                } else {
                    DrawCommand::Image {
                        image,
                        x,
                        y,
                        colormap: None,
                        mode,
                        scale,
                        scale_mode,
                        dest,
                    }
                });
            });
            renderer.flush_ex(true);
            renderer.swap_buffers(Redraw::No);
            assert_eq!(shown.borrow().pixels, expected, "{filled} {dest:?}");
            drop(renderer.uninit());
        }
    }

    #[test]
    fn reconfigure_is_an_ordered_barrier_and_callback_appends_drain_without_a_final_swap() {
        use crate::graphics::{context::LoadedContext, drawable::LoadedDrawable, geometry::Point};

        let shown = Rc::new(RefCell::new(Shown::default()));
        let previous = VideoMode {
            driver: 1,
            flags: 0,
            width: 640,
            height: 480,
        };
        let renderer = Renderer::new();
        renderer.init(
            previous,
            Some(Presentation {
                display: Box::new(Recorder(shown.clone())),
                observer: None,
                marker: None,
            }),
        );
        let display = LoadedDrawable::display(&renderer, 0);
        let owner = LoadedContext::create(&renderer, c"ordered reconfigure");
        let context = owner.lease();
        context.set_frame(display.lease().context_frame(0));
        let first = Color::rgb(31, 67, 99);
        let second = Color::rgb(113, 151, 193);
        let pending = context.batch();
        context.draw_point(first, Point::new(3, 4));
        renderer.reinit_video(VideoMode {
            width: 800,
            height: 600,
            flags: GFXFLAGS_FULLSCREEN,
            ..previous
        });
        let appended = context.clone();
        renderer.callback(move || appended.draw_point(second, Point::new(3, 4)));
        drop(pending);
        renderer.flush_ex(true);
        assert_eq!(renderer.video_mode(), previous);
        assert_eq!(
            shown.borrow().reconfigurations,
            [(GFXFLAGS_FULLSCREEN, 800, 600), (0, 640, 480)]
        );
        assert_eq!(shown.borrow().pixels, [first]);
        assert_eq!(context.batch_depth(), 0);
        renderer.swap_buffers(Redraw::No);
        assert_eq!(shown.borrow().pixels, [first, second]);
        drop(renderer.uninit());
    }

    #[test]
    fn reconfiguration_keeps_the_screen_canvases_and_records_the_mode() {
        use super::super::dcq::Screen;
        let renderer = Renderer::new();
        renderer
            .init_graphics(
                crate::host::platform(),
                1,
                0,
                GraphicsOptions::default(),
                640,
                480,
            )
            .unwrap();
        renderer.draw_on_screen(Screen::Main, |canvas| canvas.set_pixel(3, 4, 0x1234_5600));
        renderer.reinit_video(VideoMode {
            driver: 1,
            flags: GFXFLAGS_FULLSCREEN,
            width: 640,
            height: 480,
        });
        renderer.reinit_video(VideoMode {
            driver: 1,
            flags: 0,
            width: 800,
            height: 600,
        });
        renderer.flush();
        let mode = renderer.video_mode();
        assert_eq!((mode.width, mode.height, mode.flags), (800, 600, 0));
        assert_eq!(
            renderer.draw_on_screen(Screen::Main, |canvas| canvas.pixel(3, 4)),
            0x1234_5600
        );
        renderer.uninit_graphics();
        assert!(!renderer.initialized());
    }
}

#[cfg(test)]
#[path = "restore_frame_present_tests.rs"]
mod restore_frame_present_tests;
