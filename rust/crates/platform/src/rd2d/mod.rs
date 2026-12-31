//! The Real Disunity display: the game's composed frame drawn onto the
//! platform-owned winit window through the local engine snapshot under
//! `vendor/real-disunity-57e96002` (base 57e96002 plus a local patch).
//!
//! The winit window stays on the game thread; `rd2d::host` pumps its events
//! through the `InputAdapter`. The wgpu surface is created from the winit
//! window directly. Each present composes the ordered layers into one logical
//! `{SCREEN_WIDTH}x{SCREEN_HEIGHT}` RGBA buffer on the CPU (the same order as
//! the stock display, before any filter or scanlines), uploads it as a
//! persistent bottom-first RGBA8 texture and uses the engine's checked
//! nearest-copy draw (`CopyOutput`/`CopySource`) to scale it into a centered
//! aspect-preserving viewport of each acquired drawable. The graphics flags
//! can select an xBR upscale before that draw and scanlines over it, and the
//! draw applies the player's gamma. With "keep aspect ratio" off the viewport
//! is the whole drawable.
//!
//! RD is the only desktop presenter; a failed RD startup is a hard error and
//! a failed present exits visibly, never a silent fallback.
use std::time::{Duration, Instant};

use uqm_engine::graphics::canvas::{Canvas, PixelFormat};
use uqm_engine::graphics::presentation_diagnostics::PresentationSample;
use uqm_engine::graphics::presented_frame::PresentedFrame;
use uqm_engine::graphics::state::{GFXFLAGS_SCANLINES, SCREEN_HEIGHT, SCREEN_WIDTH};
use uqm_engine::host::{
    Display, Layer, PresentFrame, RestoreArmed, RestoreDelivery, RestoreDeliveryStatus,
    TailSpriteBatch, WindowSurfaceChange, WindowToken,
};
use uqm_engine::logging::diagnostic;
use worldrunner_render_gpu::surface::AcquiredFrame;
mod capture;
mod gamma;
mod gpu;
mod gpu_compose;
mod gpu_sprites;
pub mod host;
pub(crate) mod input;
pub(crate) mod joystick;
mod open;
mod present;
mod restore_surface;
mod scanlines;
#[cfg(test)]
mod test_gpu;
mod upscale;
mod window;
use gpu::{Gpu, PresentStage};
use gpu_sprites::GpuSprites;
use restore_surface::{PresentSurface, ReconfigureMutators};

/// The platform-owned winit window type used by the RD presenter.
pub use winit::window::Window as WinitWindow;

use crate::compose::compose_layers;

/// The persistent frame texture format: RGBA8 linear, uploaded directly from
/// the composed pixels without gamma conversion. The surface is BGRA8 and
/// wgpu handles the channel permutation during presentation.
const SOURCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The window title: the stock game name and the workspace version, the same
/// version `--version` prints.
const WINDOW_TITLE: &str = concat!("The Ur-Quan Masters v", env!("CARGO_PKG_VERSION"));

/// The engine pin the local vendor snapshot is based at: real-disunity
/// 57e96002a6a917d5122fedc7f1c031149d0b47fb, carried in
/// vendor/real-disunity-57e96002 with the local patch
/// real-disunity-render-post-57e96002-fmt.patch
/// (sha256 8f19c1df7e7e8c5dd0de850eba8d44e56b0936ecb936d32b1d44d27a6dde1bc9)
/// applied on top. Not proposed upstream; the pin names the base, not the
/// patched state.
const ENGINE_PIN: &str = "57e96002a6a917d5122fedc7f1c031149d0b47fb+local-patch";

fn invalidate_restore_for_window_change(
    delivery: &mut RestoreDelivery,
    owned_window_id: WindowToken,
    change: WindowSurfaceChange,
) {
    if change.window_id == owned_window_id {
        delivery.invalidate();
    }
}

/// Device limits for the presenter: the portable downlevel set, with texture
/// extents raised to what the adapter supports. The swapchain must cover a
/// fullscreen Retina display (3600x2156 on this host); the downlevel 2048
/// cap failed surface configuration there and left the old windowed extent.
fn presenter_limits(adapter: wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits::downlevel_defaults().using_resolution(adapter)
}

/// The surface extent to queue after a window change: the owned window's
/// current client size, or `None` for a foreign window. A zero dimension
/// (minimized) is passed through; the presenter suspends on it.
fn surface_size_for_window_change(
    owned_window_id: WindowToken,
    change: WindowSurfaceChange,
    client_size: (u32, u32),
) -> Option<[u32; 2]> {
    (change.window_id == owned_window_id).then_some([client_size.0, client_size.1])
}

/// The winit window plus the engine's checked present path.
///
/// Field order is drop order: restore delivery drops before the GPU state,
/// whose surface borrows the window. The window drops last.
pub struct RdDisplay {
    restore_delivery: RestoreDelivery,
    gpu: Gpu<'static>,
    window: std::sync::Arc<WinitWindow>,
    flags: i32,
    proof_window: bool,
    size: (u32, u32),
    /// The composed pixels of the current frame, for capture readback.
    composed: Vec<u8>,
    presentation_count: u64,
    submit_count: u64,
    samples: Vec<PresentationSample>,
    time_present: bool,
    gpu_capture: bool,
    gpu_capture_logged_zero: bool,
    gpu_capture_last_logged_generation: u64,
    gpu_sprites: Option<GpuSprites>,
    /// Whether the one-shot tail-first submit diagnostic has fired.
    tail_logged: bool,
    /// The platform-owned window token: opaque identity for surface-change
    /// invalidation, never an OS or winit id.
    token: WindowToken,
    /// The OS window number for native-window proof (macOS NSWindow number).
    #[cfg(feature = "debug-process")]
    os_window_number: u32,
    /// The captured generation of the last present, when its final pass was
    /// submitted to a drawable; the output readback is bound to it.
    #[cfg(feature = "debug-process")]
    last_output: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresentOutcome {
    Submitted,
    Skip,
    Occluded,
    Reconfigure,
}

/// Whether this present left the composed CPU frame in `RdDisplay::composed`.
///
/// Only a present that reached a drawable stages the frame, and only the CPU
/// path (no sprite tail, no GPU compose) composes it there. A capture of any
/// other present must compose the frame itself, or it reads an empty buffer
/// (before the first submit) or the previous frame.
fn present_composed_on_cpu(outcome: PresentOutcome, tail: bool, gpu_compose: bool) -> bool {
    outcome == PresentOutcome::Submitted && !tail && !gpu_compose
}

impl RdDisplay {
    fn window_size(&self) -> (u32, u32) {
        let size = self.window.inner_size();
        (size.width, size.height)
    }

    fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String> {
        let mut mutators = restore_surface::BorrowingReconfigureMutators {
            proof_window: self.proof_window,
            window: &self.window,
            presenter: &mut self.gpu.presenter,
            device: &self.gpu.device,
        };
        mutators.resize_presenter(size)
    }

    /// Open the winit window and build the RD present path. The event loop
    /// must already exist on the main thread (see `crate::rd2d::host`); this
    /// creates the window on that loop and builds the GPU state from the
    /// event loop's owned display handle and the window.
    pub fn open(
        event_loop: &mut winit::event_loop::EventLoop<()>,
        flags: i32,
        native_position: Option<(i32, i32)>,
        width: i32,
        height: i32,
    ) -> Result<Self, String> {
        eprintln!(
            "RD2D_INIT: flags=0x{flags:x} ({flags}) width={width} height={height} pin={ENGINE_PIN}"
        );
        let attributes = window::window_attributes(flags, native_position, width, height)?;
        let (window, token) = crate::rd2d::host::create_window_in_pump(event_loop, attributes)?;
        crate::rd2d::host::set_current_window(window.clone());
        if native_position.is_some() && cfg!(target_os = "macos") {
            crate::rd2d::host::wait_for_visible_window(event_loop)?;
        }
        let gpu_capture = std::env::var("UQM_RD2D_GPU_CAPTURE").as_deref() == Ok("1");
        let gpu_sprites_enabled = std::env::var("UQM_RD2D_GPU_SPRITES").as_deref() == Ok("1");
        let display_handle = event_loop.owned_display_handle();
        let gpu = Gpu::open(display_handle, window.clone(), gpu_capture)?;
        let gpu_sprites = gpu_sprites_enabled.then(|| GpuSprites::new(&gpu.device));
        #[cfg(feature = "debug-process")]
        let os_window_number = crate::rd2d::host::macos_window_number(&window)?;
        let mut display = Self {
            restore_delivery: RestoreDelivery::default(),
            gpu,
            window,
            flags,
            proof_window: native_position.is_some(),
            size: (width as u32, height as u32),
            composed: Vec::new(),
            presentation_count: 0,
            submit_count: 0,
            samples: Vec::new(),
            time_present: std::env::var("UQM_RD2D_TIMING").as_deref() == Ok("1"),
            gpu_capture,
            gpu_capture_logged_zero: false,
            gpu_capture_last_logged_generation: 0,
            gpu_sprites,
            tail_logged: false,
            token,
            #[cfg(feature = "debug-process")]
            os_window_number,
            #[cfg(feature = "debug-process")]
            last_output: None,
        };
        if display.gpu_sprites.is_some() {
            eprintln!("RD2D_GPU_SPRITES: enabled parity=byte-exact synchronous-readback performance=not-qualified");
        }
        // A failed RD startup exits visibly; there is no stock fallback.
        display.reconfigure(flags, width, height)?;
        eprintln!("RD2D_INIT: Success");
        Ok(display)
    }

    /// Compose the ordered layers, upload them and draw the surface.
    ///
    /// `tail` carries the host's sprite batch for a tail-first present: the
    /// ordinary compose and CPU upload are skipped and the batch is encoded
    /// and submitted directly inside the present encoder.
    fn present_gpu(
        &mut self,
        frame: &PresentFrame<'_>,
        tail: Option<&TailSpriteBatch>,
    ) -> Result<PresentOutcome, String> {
        if !self.time_present {
            return self.present_gpu_inner(frame, tail, |_| {});
        }
        let start = Instant::now();
        let mut previous = start;
        let mut stages = [Duration::ZERO; 7];
        let result = self.present_gpu_inner(frame, tail, |stage| {
            let now = Instant::now();
            stages[stage as usize] = now.duration_since(previous);
            previous = now;
        });
        let total = start.elapsed();
        if self.presentation_count == 0 || total >= Duration::from_millis(100) {
            let [configure, compose, upload, acquire, encode, submit, present] =
                stages.map(|d| d.as_micros());
            eprintln!(
                "RD2D_TIMING: attempt={} submitted={} total_us={} configure_us={configure} compose_us={compose} upload_us={upload} acquire_us={acquire} encode_us={encode} submit_us={submit} present_us={present}",
                self.presentation_count.saturating_add(1), self.submit_count, total.as_micros(),
            );
        }
        result
    }

    fn present_gpu_inner(
        &mut self,
        frame: &PresentFrame<'_>,
        tail: Option<&TailSpriteBatch>,
        mut mark: impl FnMut(PresentStage),
    ) -> Result<PresentOutcome, String> {
        self.retire_pending_transition()?;
        mark(PresentStage::Configure);
        // Acquire before staging any frame data. Queue writes are released
        // only by a later submit, so staging a frame that is then skipped
        // (no drawable) queues one frame-sized staging buffer per present
        // until the window accepts frames again.
        let acquired = self.acquire_frame()?;
        mark(PresentStage::Acquire);
        match acquired {
            AcquiredFrame::Frame(drawable) => {
                self.draw_acquired_frame(drawable, frame, tail, &mut mark)
            }
            AcquiredFrame::Skip => Ok(PresentOutcome::Skip),
            AcquiredFrame::Occluded => Ok(PresentOutcome::Occluded),
            AcquiredFrame::Reconfigure => self.handle_acquired_reconfigure(),
            AcquiredFrame::Recreate => self.handle_acquired_recreate(),
        }
    }

    /// Retire the old surface before any pending transition is applied,
    /// including when the application fails. The borrowing surface keeps
    /// the delivery owned by `self`; the gate is retired once, before the
    /// first mutator, and the old epoch is never restored.
    fn retire_pending_transition(&mut self) -> Result<(), String> {
        let mut surface = restore_surface::BorrowingSurface {
            presenter: &mut self.gpu.presenter,
            device: &self.gpu.device,
            gpu_capture: self.gpu_capture,
            proof_window: self.proof_window,
            submit_count: self.submit_count,
        };
        restore_surface::retire_restore_for_pending_transition(
            &mut self.restore_delivery,
            &mut surface,
        )
    }

    /// Acquire the next surface frame through the tested present surface.
    fn acquire_frame(&mut self) -> Result<AcquiredFrame, String> {
        let size = self.window_size();
        let mut surface = restore_surface::BorrowingSurface {
            presenter: &mut self.gpu.presenter,
            device: &self.gpu.device,
            gpu_capture: self.gpu_capture,
            proof_window: self.proof_window,
            submit_count: self.submit_count,
        };
        surface.acquire_outcome(size)
    }

    /// Draw one acquired frame: stage the frame unless a tail-first present
    /// skips both stages, then submit and report the outcome.
    fn draw_acquired_frame(
        &mut self,
        drawable: wgpu::SurfaceTexture,
        frame: &PresentFrame<'_>,
        tail: Option<&TailSpriteBatch>,
        mark: &mut impl FnMut(PresentStage),
    ) -> Result<PresentOutcome, String> {
        if tail.is_some() {
            mark(PresentStage::Compose);
            mark(PresentStage::Upload);
        } else if let Some(compositor) = &mut self.gpu.gpu_compose {
            compositor.stage(&self.gpu.queue, frame)?;
            mark(PresentStage::Compose);
            mark(PresentStage::Upload);
        } else {
            let composed = compose_layers(frame, &mut self.composed);
            mark(PresentStage::Compose);
            self.gpu.upload(composed)?;
            mark(PresentStage::Upload);
        }
        let draw_tail = match tail {
            Some(batch) => {
                let sprites = self
                    .gpu_sprites
                    .as_mut()
                    .ok_or("tail sprite capability missing")?;
                Some((batch, sprites, frame))
            }
            None => None,
        };
        let tail_submitted = self.gpu.draw(drawable, draw_tail, &mut *mark)?;
        self.submit_count += 1;
        if tail_submitted && !self.tail_logged {
            self.tail_logged = true;
            let batch = tail.ok_or("a direct tail submit requires a sprite batch")?;
            eprintln!(
                "RD2D_GPU_SPRITES_TAIL_FIRST_SUBMIT: attempt={} submit={} stamps={} readback=none",
                self.presentation_count.saturating_add(1),
                self.submit_count,
                batch.stamps.len()
            );
        }
        if self.submit_count == 1 {
            eprintln!("RD2D_FIRST_SUBMIT: first successful RD submit");
        }
        if self.submit_count % 60 == 1 {
            diagnostic(&format!(
                "RD2D: presented={} submitted={}",
                self.presentation_count, self.submit_count
            ));
        }
        Ok(PresentOutcome::Submitted)
    }

    /// Queue the presenter resize for an acquired `Reconfigure`, retiring
    /// the restore epoch first.
    fn handle_acquired_reconfigure(&mut self) -> Result<PresentOutcome, String> {
        let size = self.window_size();
        restore_surface::retire_restore_for_acquired_reconfigure(
            &mut self.restore_delivery,
            size,
            |resize_size| {
                self.gpu
                    .presenter
                    .resize(&self.gpu.device, resize_size)
                    .map_err(|e| format!("RD2D resize failed: {e}"))?;
                Ok(())
            },
        )?;
        Ok(PresentOutcome::Reconfigure)
    }

    /// Report a lost surface and return the surface-lost error, retiring
    /// the restore epoch first.
    fn handle_acquired_recreate(&mut self) -> Result<PresentOutcome, String> {
        restore_surface::retire_restore_for_acquired_recreate(
            &mut self.restore_delivery,
            &mut || {
                self.samples.push(PresentationSample::Display {
                    event: "surface lost; the RD path cannot recover in M1".into(),
                });
            },
        )?;
        Err("RD2D: the window surface was lost".into())
    }

    fn present_frame(
        &mut self,
        frame: &PresentFrame<'_>,
        tail: Option<&TailSpriteBatch>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.samples.push(PresentationSample::Preprocess {
            force_redraw: frame.force_redraw,
            transition_amount: frame.transition,
            fade_amount: frame.fade,
        });
        let outcome = match self.present_gpu(frame, tail) {
            Ok(outcome) => outcome,
            Err(error) => {
                diagnostic(&format!("RD2D_PRESENT: {error}"));
                panic!("RD2D presentation failed: {error}");
            }
        };
        self.presentation_count = self.presentation_count.saturating_add(1);
        let generation = capture(self.presentation_count, &self.samples);
        if let Err(error) = capture::require_visible_proof(outcome, self.proof_window, generation) {
            panic!("RD2D GPU capture refused: {error}");
        }
        // Only a captured generation whose final pass reached a drawable has
        // an output readback; any other present supersedes the last one.
        #[cfg(feature = "debug-process")]
        {
            self.last_output = generation.filter(|_| outcome == PresentOutcome::Submitted);
        }
        let presented = match (self.gpu_capture, generation) {
            (true, Some(generation)) => Some(self.gpu_capture(outcome, generation)),
            (true, None) => None,
            (false, generation) => {
                generation.map(|generation| self.cpu_composed(frame, outcome, tail, generation))
            }
        };
        self.samples.clear();
        presented
    }
}

impl Display for RdDisplay {
    /// The bounds are the ones C puts on a saved gamma. The setup slider extends
    /// its range for every accepted step past an end, so it needs a limit.
    fn set_gamma(&mut self, gamma: f32) -> bool {
        if !(0.03..=9.9).contains(&gamma) {
            return false;
        }
        if let Err(error) = self.gpu.set_gamma(gamma) {
            uqm_engine::logging::diagnostic(&format!("RD2D_GAMMA: {error}"));
            return false;
        }
        true
    }

    fn set_keep_aspect(&mut self, keep: bool) {
        self.gpu.keep_aspect = keep;
    }

    fn window_surface_changed(&mut self, change: WindowSurfaceChange) {
        invalidate_restore_for_window_change(&mut self.restore_delivery, self.token, change);
        // macOS finishes a fullscreen or resize transition asynchronously, so
        // `reconfigure` can only queue the size it saw before the animation.
        // The window's later Resized event carries the real client size;
        // queue it here and the next present applies it before acquiring.
        // Without this the surface keeps the old extent and the window
        // server stretches it to the new layer bounds.
        if let Some(size) = surface_size_for_window_change(self.token, change, self.window_size()) {
            if let Err(error) = self.resize_presenter(size) {
                self.samples.push(PresentationSample::Display {
                    event: format!("surface resize after window change failed: {error}"),
                });
            }
        }
    }

    fn present(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.present_frame(frame, None, capture)
    }

    fn accepts_tail_sprite_batch(&self) -> bool {
        self.accepts_sprite_batches() && self.gpu.gpu_compose.is_some() && !self.gpu_capture
    }

    fn present_with_tail_sprite_batch(
        &mut self,
        frame: &PresentFrame<'_>,
        batch: &TailSpriteBatch,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        assert!(
            self.accepts_tail_sprite_batch(),
            "tail sprite batch requires capability"
        );
        assert!(
            !batch.stamps.is_empty(),
            "tail sprite batch must not be empty"
        );
        let [Layer::Screen {
            screen: 0,
            canvas,
            alpha: 255,
            rect: None,
        }] = frame.layers.as_slice()
        else {
            panic!("tail sprite batch requires one full opaque Main layer");
        };
        assert_eq!((frame.fade, frame.transition), (255, 255));
        for canvas in [*canvas, &batch.base] {
            assert_eq!(
                (canvas.width(), canvas.height()),
                (SCREEN_WIDTH, SCREEN_HEIGHT)
            );
            assert_eq!(canvas.format(), PixelFormat::Rgbx);
        }
        self.present_frame(frame, Some(batch), capture)
    }

    fn accepts_sprite_batches(&self) -> bool {
        self.gpu_sprites.as_ref().is_some_and(GpuSprites::enabled)
    }

    fn rasterize_sprite_batch(
        &mut self,
        stamps: &[uqm_engine::host::SpriteStamp],
        target: &mut Canvas,
    ) -> bool {
        let Some(gpu_sprites) = self
            .gpu_sprites
            .as_mut()
            .filter(|sprites| sprites.enabled())
        else {
            return false;
        };
        if let Err(error) = gpu_sprites.rasterize(&self.gpu.device, &self.gpu.queue, stamps, target)
        {
            diagnostic(&format!(
                "RD2D_GPU_SPRITES: failed; disabling opt-in: {error}"
            ));
            gpu_sprites.disable();
            return false;
        }
        if !gpu_sprites.logged_first_batch() {
            eprintln!(
                "RD2D_GPU_SPRITES_FIRST_BATCH: stamps={} parity=byte-exact readback=synchronous",
                stamps.len()
            );
            gpu_sprites.mark_first_batch_logged();
        }
        true
    }

    #[cfg(feature = "debug-process")]
    fn native_window(
        &mut self,
        show: bool,
    ) -> (uqm_engine::host::WindowToken, u32, (i32, i32, u32, u32)) {
        let window = &self.window;
        if show && !self.proof_window {
            window.focus_window();
        }
        let bounds = window::window_list_bounds(
            window.inner_position().unwrap_or_default(),
            window.inner_size(),
            window.scale_factor(),
        );
        (self.token, self.os_window_number, bounds)
    }

    #[cfg(feature = "debug-process")]
    fn read_back_output(&mut self) -> Option<uqm_engine::host::OutputReadback> {
        let generation = self.last_output.take()?;
        let (width, height, rgba) = self
            .gpu
            .read_output()
            .unwrap_or_else(|error| panic!("RD2D output readback failed: {error}"));
        Some(uqm_engine::host::OutputReadback {
            generation,
            width,
            height,
            rgba,
        })
    }

    fn service_restore_delivery(&mut self, armed: RestoreArmed) -> RestoreDeliveryStatus {
        // Sample the read-only pending predicate before mailbox validation;
        // retire the old surface first, then classify the receipt. No
        // configure, acquire or present happens from service.
        let mut surface = restore_surface::BorrowingSurface {
            presenter: &mut self.gpu.presenter,
            device: &self.gpu.device,
            gpu_capture: self.gpu_capture,
            proof_window: self.proof_window,
            submit_count: self.submit_count,
        };
        restore_surface::service_restore_with_pending_retirement(
            &mut self.restore_delivery,
            &mut surface,
            armed,
        )
    }

    fn record(&mut self, sample: PresentationSample) {
        self.samples.push(sample);
    }

    fn reconfigure(&mut self, flags: i32, width: i32, height: i32) -> Result<(), String> {
        // The shared body retires the old surface once, after checking the
        // size and mode and before the first mutator, even for same dimensions or
        // when a mutator errors. The old epoch is never restored on
        // fallback or error.
        let mut mutators = restore_surface::BorrowingReconfigureMutators {
            proof_window: self.proof_window,
            window: &self.window,
            presenter: &mut self.gpu.presenter,
            device: &self.gpu.device,
        };
        restore_surface::reconfigure_body(
            &mut self.restore_delivery,
            &mut mutators,
            flags,
            width,
            height,
            &mut || {
                self.samples.push(PresentationSample::Display {
                    event: format!("reconfigure:flags={flags}:width={width}:height={height}"),
                });
            },
        )?;
        self.gpu.set_upscale(upscale::xbr_factor(flags))?;
        self.gpu.set_scanlines(flags & GFXFLAGS_SCANLINES != 0);
        self.flags = flags;
        self.size = (width as u32, height as u32);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rd2d::gpu::aspect_viewport;
    use crate::rd2d::restore_surface::{is_drawable_unavailable, retry_startup_drawable};
    use uqm_engine::host::{
        RestoreArmed, RestoreDelivery, RestoreReceipt, WindowSurfaceChange,
        WindowSurfaceChangeReason, WindowToken,
    };
    use uqm_engine::observe_port::ShipSpinInvocation;

    const OWNED_WINDOW_ID: WindowToken = WindowToken(17);
    const FOREIGN_WINDOW_ID: WindowToken = WindowToken(23);
    const SURFACE_CHANGE_REASONS: [WindowSurfaceChangeReason; 3] = [
        WindowSurfaceChangeReason::Resized,
        WindowSurfaceChangeReason::SizeChanged,
        WindowSurfaceChangeReason::DisplayChanged,
    ];

    fn queued_restore_receipt() -> (RestoreDelivery, RestoreArmed, RestoreReceipt) {
        let mut delivery = RestoreDelivery::default();
        let invocation = ShipSpinInvocation::new(4);
        let armed = delivery.arm(invocation);
        let receipt = RestoreReceipt {
            key: armed.key(),
            invocation,
            presented_time: 1.25,
        };
        delivery.sender().send(receipt).unwrap();
        (delivery, armed, receipt)
    }

    #[test]
    fn presenter_limits_cover_a_fullscreen_retina_surface() {
        let adapter = wgpu::Limits {
            max_texture_dimension_2d: 16384,
            ..wgpu::Limits::default()
        };
        let limits = presenter_limits(adapter);
        assert!(limits.max_texture_dimension_2d >= 3600);
        assert_eq!(
            limits.max_bind_groups,
            wgpu::Limits::downlevel_defaults().max_bind_groups
        );
    }

    #[test]
    fn the_window_title_names_the_workspace_version() {
        let version = env!("CARGO_PKG_VERSION");
        assert!(!version.is_empty());
        assert_eq!(WINDOW_TITLE, format!("The Ur-Quan Masters v{version}"));
    }

    #[test]
    fn the_fullscreen_flag_opens_a_borderless_fullscreen_window() {
        use uqm_engine::graphics::state::GFXFLAGS_FULLSCREEN;
        let attributes = |flags| window::window_attributes(flags, None, 640, 480).unwrap();

        assert!(matches!(
            attributes(GFXFLAGS_FULLSCREEN | 0x100).fullscreen,
            Some(winit::window::Fullscreen::Borderless(None))
        ));
        assert!(attributes(0x100).fullscreen.is_none());
    }

    #[test]
    fn an_owned_window_change_queues_its_current_client_size() {
        for reason in SURFACE_CHANGE_REASONS {
            let owned = WindowSurfaceChange {
                window_id: OWNED_WINDOW_ID,
                reason,
            };
            let foreign = WindowSurfaceChange {
                window_id: FOREIGN_WINDOW_ID,
                reason,
            };
            // A windowed 4:3 surface entering 16:10 fullscreen: the later
            // event must carry the fullscreen extent, not the old one.
            assert_eq!(
                surface_size_for_window_change(OWNED_WINDOW_ID, owned, (3456, 2168)),
                Some([3456, 2168])
            );
            assert_eq!(
                surface_size_for_window_change(OWNED_WINDOW_ID, foreign, (3456, 2168)),
                None
            );
        }
    }

    #[test]
    fn the_viewport_preserves_aspect_with_letterbox_and_pillarbox() {
        let game = 4.0 / 3.0;
        // 4:3 drawable: the viewport fills it exactly.
        assert_eq!(aspect_viewport((640, 480), game), (0, 0, 640, 480));
        // 16:10 drawable (the chunk 1 fullscreen capture, 3456x2168): the
        // game is pillarboxed, width limited by height.
        let (vx, vy, vw, vh) = aspect_viewport((3456, 2168), game);
        assert_eq!((vx, vy), (283, 0));
        assert_eq!((vw, vh), (2891, 2168));
        assert!((vw as f64 / vh as f64 - game).abs() < 0.01);
        // A taller-than-4:3 drawable (a portrait window): the game is
        // letterboxed, height limited by width.
        let (vx, vy, vw, vh) = aspect_viewport((800, 1200), game);
        assert_eq!((vx, vy), (0, 300));
        assert_eq!((vw, vh), (800, 600));
        assert!((vw as f64 / vh as f64 - game).abs() < 0.001);
    }

    #[test]
    fn the_picture_fills_the_window_only_when_its_shape_is_not_kept() {
        use crate::rd2d::gpu::game_viewport;
        assert_eq!(game_viewport((1000, 600), true), (100, 0, 800, 600));
        assert_eq!(game_viewport((1000, 600), false), (0, 0, 1000, 600));
        assert_eq!(game_viewport((800, 1200), false), (0, 0, 800, 1200));
    }

    #[test]
    fn foreign_window_surface_change_keeps_queued_restore_receipt_live() {
        for reason in SURFACE_CHANGE_REASONS {
            let (mut delivery, armed, receipt) = queued_restore_receipt();
            invalidate_restore_for_window_change(
                &mut delivery,
                OWNED_WINDOW_ID,
                WindowSurfaceChange {
                    window_id: FOREIGN_WINDOW_ID,
                    reason,
                },
            );
            assert_eq!(delivery.service(armed), Some(receipt), "{reason:?}");
        }
    }

    #[test]
    fn owned_window_surface_change_invalidates_queued_restore_receipt() {
        for reason in SURFACE_CHANGE_REASONS {
            let (mut delivery, armed, _) = queued_restore_receipt();
            invalidate_restore_for_window_change(
                &mut delivery,
                OWNED_WINDOW_ID,
                WindowSurfaceChange {
                    window_id: OWNED_WINDOW_ID,
                    reason,
                },
            );
            assert_eq!(delivery.service(armed), None, "{reason:?}");
        }
    }

    #[test]
    fn gpu_capture_startup_retries_skip_and_occlusion_at_most_four_times() {
        for initial in [AcquiredFrame::Skip, AcquiredFrame::Occluded] {
            assert!(is_drawable_unavailable(&initial));
            let mut attempts = 0;
            let unavailable = retry_startup_drawable(initial, || {
                attempts += 1;
                Ok(if attempts % 2 == 0 {
                    AcquiredFrame::Occluded
                } else {
                    AcquiredFrame::Skip
                })
            })
            .expect("retry result");
            assert_eq!(attempts, 4);
            assert!(matches!(unavailable, AcquiredFrame::Occluded));
        }

        let mut outcomes = [AcquiredFrame::Occluded, AcquiredFrame::Reconfigure].into_iter();
        let reconfigure = retry_startup_drawable(AcquiredFrame::Skip, || {
            Ok(outcomes.next().expect("must stop at reconfigure"))
        })
        .expect("retry result");
        assert!(matches!(reconfigure, AcquiredFrame::Reconfigure));
        assert!(!is_drawable_unavailable(&AcquiredFrame::Recreate));
        assert!(!is_drawable_unavailable(&AcquiredFrame::Reconfigure));
    }

    #[test]
    fn captures_compose_unless_the_present_composed_on_the_cpu() {
        // Only a submitted CPU present filled the composed frame.
        assert!(present_composed_on_cpu(
            PresentOutcome::Submitted,
            false,
            false
        ));
        // A skipped or reconfiguring present staged nothing, so a capture of
        // it must compose (the old order composed before acquiring).
        for outcome in [
            PresentOutcome::Skip,
            PresentOutcome::Occluded,
            PresentOutcome::Reconfigure,
        ] {
            assert!(!present_composed_on_cpu(outcome, false, false));
        }
        // Sprite tails and GPU compose never fill the CPU frame.
        assert!(!present_composed_on_cpu(
            PresentOutcome::Submitted,
            true,
            false
        ));
        assert!(!present_composed_on_cpu(
            PresentOutcome::Submitted,
            false,
            true
        ));
    }
}
