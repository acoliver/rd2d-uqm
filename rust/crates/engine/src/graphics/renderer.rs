//! The renderer: one owner of the graphics state of the thread that draws.
//!
//! A [`Renderer`] is a handle to its state; clones share it and the handle
//! is not `Send`. Leases, owners and queued commands keep the handle of the
//! renderer that issued them. The state is reached through
//! [`Renderer::with`], which must not be re-entered: every operation takes
//! the state for one step and releases it before calling out (callbacks,
//! event pumping, presentation observers). Screen commands a step queues are
//! pushed after it releases the state, because a full queue is flushed
//! first.
use super::canvas::{Canvas, PixelFormat};
use super::colormap::ColorMapTable;
use super::dcq::{DrawCommand, Queue, Screen};
use super::present::{Presentation, PresentationSource, Redraw};
use super::restore_frame::{InvocationState, RestoreFrameCandidate, RestoreInvocation};
use super::state::{
    Graphics, VideoMode, GFXFLAGS_SHOWFPS, GSCALE_IDENTITY, SCREEN_HEIGHT, SCREEN_WIDTH,
};
use crate::host::TailSpriteBatch;
use crate::observe_port::ShipSpinInvocation;
use std::cell::RefCell;
use std::rc::Rc;

/// A handle to one renderer's graphics state.
#[derive(Clone)]
pub struct Renderer(Rc<RefCell<Graphics>>);

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Renderer")
    }
}

/// Handles are equal when they name the same renderer.
impl PartialEq for Renderer {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Renderer {}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

fn now() -> u32 {
    crate::time::counter_abi::get_time_counter()
}

impl Renderer {
    /// A renderer with no screens and no display.
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(Graphics::new())))
    }

    /// Run `step` on the graphics state, then push the screen commands it
    /// queued.
    pub(crate) fn with<R>(&self, step: impl FnOnce(&mut Graphics) -> R) -> R {
        let (result, pending) = {
            let mut graphics = self
                .0
                .try_borrow_mut()
                .unwrap_or_else(|_| panic!("graphics state re-entered"));
            let result = step(&mut graphics);
            (result, graphics.take_pending())
        };
        for command in pending {
            self.push(command);
        }
        result
    }

    /// C: `TFB_DrawCommandQueue_Push`, flushing first when the queue is full.
    fn push(&self, command: DrawCommand) {
        while self.with(|g| g.queue.full()) {
            self.reset_batch();
            self.flush_ex(true);
        }
        self.with(|g| g.queue.push(command));
    }

    // ----- lifecycle -------------------------------------------------------

    /// Create the screens, queue and bounding box for `mode` and show them
    /// on `display` (C: `TFB_InitGraphics` after the window exists).
    pub(crate) fn init(&self, mode: VideoMode, display: Option<Presentation>) {
        self.with(|g| {
            assert!(g.screens.is_empty(), "graphics already initialized");
            g.video = mode;
            g.screens = Screen::ALL
                .iter()
                .map(|_| Canvas::new(PixelFormat::Rgbx, SCREEN_WIDTH, SCREEN_HEIGHT))
                .collect();
            g.queue = Queue::new();
            g.bbox = super::bbox::BoundingBox::new();
            g.bbox.init(SCREEN_WIDTH, SCREEN_HEIGHT);
            g.display = display;
        });
    }

    /// Release the screens and the display (C: `TFB_UninitGraphics`).
    pub(crate) fn uninit(&self) -> Option<Presentation> {
        self.purge();
        self.with(|g| {
            g.screens.clear();
            g.restore_invocation = None;
            g.restore_candidate = None;
            g.restore_armed = None;
            g.display.take()
        })
    }

    /// Lend the observing run's sink to this renderer.
    pub fn install_trace(&self, trace: crate::collections::observation::Sink) {
        self.with(|g| g.trace = trace);
    }

    /// Screens without a display, for headless replay and tests. Panics
    /// when graphics are already initialized.
    pub fn init_headless(&self, mode: VideoMode) {
        self.init(mode, None);
    }

    /// Screens with an in-process test display; no platform window is opened.
    #[cfg(feature = "test-support")]
    pub fn init_test_display(&self, mode: VideoMode, display: Box<dyn crate::host::Display>) {
        self.init(
            mode,
            Some(Presentation {
                display,
                marker: None,
                observer: None,
            }),
        );
    }

    #[cfg(feature = "test-support")]
    pub fn set_test_present_observer(&self, observer: Box<dyn super::present::PresentObserver>) {
        let installed = self.with(|g| {
            let display = g.display.as_mut();
            let Some(display) = display else {
                return false;
            };
            display.observer = Some(observer);
            true
        });
        assert!(installed, "test display missing");
    }

    #[cfg(feature = "test-support")]
    pub fn uninit_test_display(&self) {
        assert!(self.uninit().is_some(), "test display missing");
    }

    /// Release headless screens.
    pub fn uninit_headless(&self) {
        assert!(self.uninit().is_none(), "headless graphics had a display");
    }

    pub fn initialized(&self) -> bool {
        self.with(|g| !g.screens.is_empty())
    }

    /// Fail fast when `what` runs before the screens exist.
    pub fn require_initialized(&self, what: &str) {
        assert!(self.initialized(), "{what} requires initialized graphics");
    }

    pub fn video_mode(&self) -> VideoMode {
        self.with(|g| g.video)
    }

    /// Report frame rates in the log. This needs no mode switch.
    pub fn set_show_fps(&self, on: bool) {
        self.with(|g| {
            if !on {
                g.video.flags &= !GFXFLAGS_SHOWFPS;
                return;
            }
            if g.video.flags & GFXFLAGS_SHOWFPS == 0 {
                // The first reading must not cover the time reporting was off.
                g.flush.last_time = now();
                g.flush.fps_counter = 0;
                g.flush.rendered_frames = 0;
            }
            g.video.flags |= GFXFLAGS_SHOWFPS;
        });
    }

    pub fn quit_posted(&self) -> bool {
        self.with(|g| g.quit_posted)
    }

    pub fn game_active(&self) -> bool {
        self.with(|g| g.game_active)
    }

    /// C: `TFB_DrawScreen_ReinitVideo`: queue a mode switch.
    pub fn reinit_video(&self, mode: VideoMode) {
        self.with(|g| g.enqueue(DrawCommand::ReinitVideo(mode)));
    }

    /// Draw directly onto a screen canvas, outside the queue (movie frames).
    pub fn draw_on_screen<R>(&self, screen: Screen, draw: impl FnOnce(&mut Canvas) -> R) -> R {
        self.with(|g| draw(g.screen(screen)))
    }

    // ----- scale -----------------------------------------------------------

    /// C: `SetGraphicScale`; zero means identity. Returns the previous scale.
    pub fn set_graphic_scale(&self, scale: i32) -> i32 {
        self.with(|g| {
            std::mem::replace(
                &mut g.scale,
                if scale == 0 { GSCALE_IDENTITY } else { scale },
            )
        })
    }

    pub fn graphic_scale(&self) -> i32 {
        self.with(|g| g.scale)
    }

    /// C: `SetGraphicScaleMode`. Returns the previous mode.
    pub fn set_graphic_scale_mode(&self, mode: i32) -> i32 {
        assert!((1..=3).contains(&mode), "graphic scale mode {mode}");
        self.with(|g| std::mem::replace(&mut g.scale_mode, mode))
    }

    pub fn graphic_scale_mode(&self) -> i32 {
        self.with(|g| g.scale_mode)
    }

    // ----- colour maps -----------------------------------------------------

    /// C: `InitColorMaps`.
    pub fn init_color_maps(&self) {
        self.with(|g| g.colormaps.init());
    }

    /// C: `UninitColorMaps`.
    pub fn uninit_color_maps(&self) {
        self.with(|g| g.colormaps.uninit());
    }

    /// C: `SetColorMap`. A malformed table (game content) is reported and
    /// leaves every map unchanged.
    pub fn set_color_map(&self, bytes: &[u8]) {
        match ColorMapTable::parse(bytes) {
            Ok(table) => self.with(|g| g.colormaps.set(table)),
            Err(error) => log::error!("SetColorMap: {error}"),
        }
    }

    /// C: `GetFadeAmount`.
    pub fn fade_amount(&self) -> i32 {
        let now = now();
        self.with(|g| g.colormaps.fade_amount(now))
    }

    /// C: `FadeScreen`: start a fade; returns the tick it ends.
    pub fn fade_screen(&self, kind: u32, interval: i16) -> u32 {
        let now = now();
        self.with(|g| {
            let quit = g.quit_posted;
            g.colormaps.fade_screen(kind, interval, now, quit)
        })
    }

    /// C: `XFormColorMap`: returns the tick the transform ends; a malformed
    /// table is reported and starts nothing.
    pub fn xform_color_map(&self, bytes: &[u8], interval: i16) -> u32 {
        let table = match ColorMapTable::parse(bytes) {
            Ok(table) => table,
            Err(error) => {
                log::error!("XFormColorMap: {error}");
                return 0;
            }
        };
        let now = now();
        self.with(|g| {
            let quit = g.quit_posted;
            g.colormaps.xform(table, interval, now, quit)
        })
    }

    /// C: `XFormColorMap_step`.
    pub fn step_color_map_xforms(&self) -> bool {
        let now = now();
        self.with(|g| g.colormaps.step(now))
    }

    /// C: `FlushColorXForms`.
    pub fn flush_color_xforms(&self) {
        self.with(|g| g.colormaps.flush_xforms());
    }

    // ----- the draw command queue ------------------------------------------

    /// C: `TFB_BatchGraphics`.
    pub fn batch(&self) {
        self.with(|g| g.queue.batch());
    }

    /// C: `TFB_UnbatchGraphics`.
    pub fn unbatch(&self) {
        self.with(|g| g.queue.unbatch());
    }

    /// C: `TFB_GetBatchDepth`.
    pub fn batch_depth(&self) -> i32 {
        self.with(|g| g.queue.batch_depth())
    }

    /// Apply exactly `levels` batch corrections: positive ends batches,
    /// negative begins them.
    pub fn correct_batch_by(&self, levels: i32) {
        for _ in 0..levels.max(0) {
            self.unbatch();
        }
        for _ in 0..(-levels).max(0) {
            self.batch();
        }
    }

    /// C: `TFB_DrawScreen_Callback`: run `callback` when the queue reaches
    /// it.
    pub fn callback(&self, callback: impl FnOnce() + 'static) {
        self.with(|g| g.enqueue(DrawCommand::Callback(Box::new(callback))));
    }

    /// C: `TFB_BatchReset`.
    pub fn reset_batch(&self) {
        self.with(|g| g.queue.reset_batch());
    }

    /// C: `TFB_FlushGraphics`: replay the queue and present.
    pub fn flush(&self) {
        self.flush_ex(false);
    }

    pub(crate) fn flush_for_pacing(&self) {
        self.flush_ex_from(false, PresentationSource::PacingFlush);
    }

    /// C: `FlushGraphics` / `TFB_DrawScreen_WaitForSignal`: replay the
    /// queue, presenting unless batching is active.
    pub fn wait_for_signal(&self) {
        if self.batch_depth() > 0 {
            self.unbatch();
            self.flush_ex(true);
            self.batch();
        } else {
            self.flush();
        }
    }

    /// C: `TFB_FlushGraphicsEx`.
    pub fn flush_ex(&self, skip_swap: bool) {
        self.flush_ex_from(skip_swap, PresentationSource::Flush);
    }

    fn flush_ex_from(&self, skip_swap: bool, source: PresentationSource) {
        if self.with(|g| g.queue.visible() == 0) {
            self.flush_empty_queue(skip_swap, source);
            return;
        }
        if self.with(|g| g.video.flags & GFXFLAGS_SHOWFPS != 0) {
            self.compute_fps();
        }
        self.with(|g| g.bbox.reset());
        let tail = crate::threading::loop_timing::measure("render.queue", || {
            let sprite_batches = self.with(|g| {
                g.display
                    .as_ref()
                    .is_some_and(|p| p.display.accepts_sprite_batches())
            });
            if sprite_batches {
                self.drain_with_sprite_batches(skip_swap)
            } else {
                self.drain_without_sprite_batches();
                None
            }
        });
        if !skip_swap {
            self.swap_buffers_with_tail(Redraw::No, source, tail);
        }
        self.with(|g| g.flush.rendered_frames += 1);
    }

    /// The queue-empty path: present a fading frame only when the fade or
    /// transition moved, otherwise yield; never compute fps or count a frame.
    fn flush_empty_queue(&self, skip_swap: bool, source: PresentationSource) {
        let fade = self.fade_amount();
        let (swap, transition) = self.with(|g| {
            let transition = g.transition_amount;
            let last = &g.flush;
            let swap = !skip_swap
                && ((fade != 255 && fade != last.last_fade)
                    || (transition != 255 && transition != last.last_transition)
                    || (fade == 255 && last.last_fade != 255)
                    || (transition == 255 && last.last_transition != 255));
            (swap, transition)
        });
        if swap {
            self.swap_buffers_from(Redraw::Fading, source);
        } else {
            crate::threading::task_switch();
        }
        self.with(|g| {
            g.flush.last_fade = fade;
            g.flush.last_transition = transition;
        });
    }

    fn drain_without_sprite_batches(&self) {
        while let Some(command) = self.with(|g| g.queue.pop()) {
            self.execute(command);
        }
    }

    /// Drain the queue, rasterizing sprite stamps in batches of 32 and
    /// flushing them before any non-stamp command. The last batch becomes
    /// the display's tail when the caller may swap, stamps remain and the
    /// fade is 255.
    fn drain_with_sprite_batches(&self, skip_swap: bool) -> Option<TailSpriteBatch> {
        // Limit the snapshots retained before the destination is updated.
        const MAX_STAMPS_PER_BATCH: usize = 32;
        let mut stamps: Vec<crate::host::SpriteStamp> = Vec::new();
        while let Some(command) = self.with(|g| g.queue.pop()) {
            if let Some(stamp) = self.with(|g| super::state::snapshot_sprite(g, &command)) {
                stamps.push(stamp);
                if stamps.len() == MAX_STAMPS_PER_BATCH {
                    self.flush_stamps(&mut stamps);
                }
            } else {
                // Scissor, copy, callbacks and all software draws see the completed batch.
                self.flush_stamps(&mut stamps);
                self.execute(command);
            }
        }
        if !skip_swap && !stamps.is_empty() && self.fade_amount() == 255 {
            if let Some(base) = self.tail_base(&stamps) {
                return Some(TailSpriteBatch { base, stamps });
            }
        }
        self.flush_stamps(&mut stamps);
        None
    }

    fn flush_stamps(&self, stamps: &mut Vec<crate::host::SpriteStamp>) {
        if !stamps.is_empty() {
            self.with(|g| super::state::rasterize_sprites(g, stamps));
            stamps.clear();
        }
    }

    /// The base canvas for a tail, replaying the stamps on Main first.
    /// `None` when the tail is not usable, leaving Main untouched.
    fn tail_base(&self, stamps: &[crate::host::SpriteStamp]) -> Option<Canvas> {
        self.with(|g| {
            let main = &mut g.screens[Screen::Main.index()];
            if g.transition_amount != 255
                || g.swap.system_box.is_some()
                || !g.display.as_ref().is_some_and(|p| {
                    p.observer.is_none()
                        && p.marker.is_none()
                        && p.display.accepts_tail_sprite_batch()
                })
                || main.format() != PixelFormat::Rgbx
                || (main.width(), main.height()) != (SCREEN_WIDTH, SCREEN_HEIGHT)
            {
                return None;
            }
            let base = main.clone();
            // Keep Main authoritative even if the display skips the drawable.
            super::state::replay_sprites(main, stamps);
            Some(base)
        })
    }

    /// Execute the committed draws without publishing a frame.
    pub fn drain(&self) {
        self.flush_ex(true);
    }

    /// Start one opt-in scratch invocation, superseding any earlier one.
    pub fn begin_restore_invocation(&self) -> RestoreInvocation {
        self.start_restore_invocation(InvocationState::begin())
    }

    /// Track the dispatch itself as the restore key, without issuing a second identity.
    pub fn begin_ship_spin_restore(&self, spin: ShipSpinInvocation) -> RestoreInvocation {
        self.start_restore_invocation(InvocationState::for_ship_spin(spin))
    }

    fn start_restore_invocation(
        &self,
        (id, invocation): (RestoreInvocation, InvocationState),
    ) -> RestoreInvocation {
        self.with(|g| {
            assert!(
                !g.screens.is_empty(),
                "restore invocation requires initialized graphics"
            );
            g.restore_invocation = Some(invocation);
            g.restore_candidate = None;
            g.restore_armed = None;
            id
        })
    }

    /// Whether this invocation executed a full, exact save and restore. This
    /// reports past copy execution, not the current pixels or a presentation.
    pub fn restore_executed(&self, id: RestoreInvocation) -> bool {
        self.with(|g| {
            g.restore_invocation
                .as_ref()
                .is_some_and(|state| state.restored(id))
        })
    }

    /// Signal that this invocation's caller finished its color transforms.
    /// Only the next input-loop completion can qualify; this does not drain or present.
    pub fn finish_restore_invocation(&self, id: RestoreInvocation) -> bool {
        self.with(|g| {
            g.restore_invocation
                .as_mut()
                .is_some_and(|state| state.finish(id))
        })
    }

    /// Drop evidence for this dispatch. Queued copies still draw normally.
    pub fn retire_restore_invocation(&self, id: RestoreInvocation) {
        self.with(|g| {
            if g.restore_invocation
                .as_ref()
                .is_some_and(|state| state.owns(id))
            {
                g.restore_invocation = None;
                g.restore_candidate = None;
                g.restore_armed = None;
            }
        });
    }

    /// End a picker-owned dispatch without drawing or retiring the surface.
    /// The display gate can still hold this dispatch after renderer supersession.
    pub fn retire_ship_spin_restore(&self, spin: ShipSpinInvocation) {
        self.retire_restore_invocation(RestoreInvocation::for_ship_spin(spin));
        if let Some(mut presentation) = self.with(|g| g.display.take()) {
            presentation.display.retire_restore_delivery(spin);
            self.with(|g| {
                assert!(
                    g.display.is_none(),
                    "display replaced during restore retirement"
                );
                g.display = Some(presentation);
            });
        }
    }

    /// Take the immutable candidate from an eligible normal present, if any.
    pub fn take_restore_candidate(&self) -> Option<RestoreFrameCandidate> {
        self.with(|g| g.restore_candidate.take())
    }

    /// Drain the committed draws, then publish the frame they composed.
    pub fn commit(&self) {
        self.commit_from(PresentationSource::Commit);
    }

    /// Publish a committed frame and retain its caller for opt-in diagnostics.
    pub fn commit_from(&self, source: PresentationSource) {
        self.drain();
        self.swap_buffers_from(Redraw::No, source);
    }

    fn compute_fps(&self) {
        let now = now();
        self.with(|g| {
            let f = &mut g.flush;
            let delta = now.wrapping_sub(f.last_time);
            f.last_time = now;
            f.fps_counter = f.fps_counter.wrapping_add(delta);
            if f.fps_counter > 840 / 100 {
                log::info!(
                    "fps {:.2}, effective {:.2}",
                    840.0f32 / delta as f32,
                    840.0f32 * f.rendered_frames as f32 / f.fps_counter as f32
                );
                f.fps_counter = 0;
                f.rendered_frames = 0;
            }
        });
    }

    fn execute(&self, command: DrawCommand) {
        match command {
            DrawCommand::Callback(callback) => callback(),
            DrawCommand::ReinitVideo(mode) => self.apply_video_mode(mode),
            command => self.with(|g| {
                let copy = super::state::execute_drawing(g, command);
                #[cfg(test)]
                g.executed_copies.extend(copy);
                #[cfg(not(test))]
                let _ = copy;
            }),
        }
    }

    /// Discard visible and hidden work. Command-owned storage is released
    /// outside the state borrow because callbacks may hold contexts or
    /// drawable owners.
    pub fn purge(&self) {
        loop {
            let commands: Vec<_> = self.with(|g| g.queue.drain().collect());
            if commands.is_empty() {
                break;
            }
            drop(commands);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_renderers_keep_separate_queues_and_screens() {
        let first = Renderer::new();
        let second = Renderer::new();
        assert_ne!(first, second);
        assert_eq!(first, first.clone());
        first.init_headless(VideoMode::default());
        assert!(!second.initialized());
        second.init_headless(VideoMode::default());
        first.batch();
        first.draw_on_screen(Screen::Main, |canvas| canvas.set_pixel(1, 1, 0x0102_0300));
        assert_eq!((first.batch_depth(), second.batch_depth()), (1, 0));
        assert_eq!(
            second.draw_on_screen(Screen::Main, |canvas| canvas.pixel(1, 1)),
            0
        );
        first.reset_batch();
        first.uninit_headless();
        assert!(second.initialized());
        second.uninit_headless();
    }

    /// Owners keep the renderer that made them: equal names in two
    /// renderers stay apart, and a release waits in its own renderer's
    /// queue only.
    #[test]
    fn owners_release_into_the_renderer_that_created_them() {
        use super::super::drawable::LoadedDrawable;

        let first = Renderer::new();
        let second = Renderer::new();
        let a =
            LoadedDrawable::create(&first, 0, 2, 2, 1).unwrap_or_else(|| panic!("first drawable"));
        let b = LoadedDrawable::create(&second, 0, 3, 1, 1)
            .unwrap_or_else(|| panic!("second drawable"));
        assert_eq!(a.drawable(), b.drawable());
        assert_eq!((a.renderer(), b.renderer()), (&first, &second));
        assert_eq!(a.lease().frame_rect(0).extent.width, 2);
        assert_eq!(b.lease().frame_rect(0).extent.width, 3);
        let images = |renderer: &Renderer| renderer.with(|g| (g.images.len(), g.queue.visible()));
        drop(a);
        assert_eq!((images(&first), images(&second)), ((1, 1), (1, 0)));
        first.flush_ex(true);
        assert_eq!((images(&first), images(&second)), ((0, 0), (1, 0)));
        assert_eq!(b.lease().frame_count(), 1);
    }

    #[test]
    fn frame_rate_readings_start_when_reporting_is_switched_on() {
        let renderer = Renderer::new();
        let counters = |renderer: &Renderer| {
            renderer.with(|g| {
                let f = &g.flush;
                (f.last_time, f.fps_counter, f.rendered_frames)
            })
        };
        let long_ago = now().wrapping_sub(840 * 60);
        renderer.with(|g| {
            g.flush.last_time = long_ago;
            g.flush.fps_counter = 5;
            g.flush.rendered_frames = 1000;
        });
        let before = now();
        renderer.set_show_fps(true);
        let elapsed = now().wrapping_sub(before);
        let (started, counted, frames) = counters(&renderer);
        assert!(started.wrapping_sub(before) <= elapsed, "measured from now");
        assert_eq!((counted, frames), (0, 0));
        // Leaving Setup with reporting still on keeps the current reading.
        renderer.with(|g| g.flush.rendered_frames = 3);
        renderer.set_show_fps(true);
        assert_eq!(counters(&renderer), (started, 0, 3));
    }

    #[test]
    fn scale_and_batch_corrections_restore_their_previous_values() {
        let renderer = Renderer::new();
        assert_eq!(renderer.set_graphic_scale(0), GSCALE_IDENTITY);
        assert_eq!(renderer.set_graphic_scale(512), GSCALE_IDENTITY);
        assert_eq!(renderer.graphic_scale(), 512);
        assert_eq!(renderer.set_graphic_scale_mode(2), 1);
        assert_eq!(renderer.graphic_scale_mode(), 2);
        renderer.correct_batch_by(-2);
        assert_eq!(renderer.batch_depth(), 2);
        renderer.correct_batch_by(2);
        assert_eq!(renderer.batch_depth(), 0);
    }
}
