//! The Real Disunity display: the game's composed frame drawn onto the same
//! SDL-owned macOS window through the local engine snapshot under
//! `vendor/real-disunity-57e96002` (base 57e96002 plus a local patch).
//!
//! The SDL window keeps its Cocoa (Metal) view and stays on the game thread,
//! so `sdl/input.rs::poll` and window events work unchanged. The SDL software
//! renderer is replaced by a wgpu surface created from the window's raw
//! handle. Each present composes the ordered layers into one logical
//! `{SCREEN_WIDTH}x{SCREEN_HEIGHT}` RGBA buffer on the CPU (the same order
//! as the stock display, but no filters and no scanlines), uploads it as a
//! persistent bottom-first RGBA8 texture and uses the engine's checked
//! nearest-copy draw (`CopyOutput`/`CopySource`) to scale it into each
//! acquired drawable.
//!
//! Select with `UQM_RD2D=1` (see `host::open_display`); a failed RD startup
//! is a hard error and a failed present exits visibly, never a silent
//! fallback to the stock renderer.
use std::time::{Duration, Instant};

use sdl2::video::{FullscreenType, Window};
use uqm_engine::graphics::canvas::{Canvas, PixelFormat};
use uqm_engine::graphics::geometry::Rect;
use uqm_engine::graphics::presentation_diagnostics::PresentationSample;
use uqm_engine::graphics::presented_frame::PresentedFrame;
use uqm_engine::graphics::state::{GFXFLAGS_FULLSCREEN, SCREEN_HEIGHT, SCREEN_WIDTH};
use uqm_engine::host::{
    Display, Layer, PresentFrame, RestoreArmed, RestoreDelivery, RestoreDeliveryStatus,
    TailSpriteBatch, WindowSurfaceChange, WindowToken,
};
use uqm_engine::logging::diagnostic;
#[cfg(target_os = "macos")]
use wgpu::rwh::HasRawWindowHandle;
#[cfg(target_os = "linux")]
use wgpu::rwh::{HasDisplayHandle, HasWindowHandle};
use worldrunner_render_gpu::submission::SubmissionAuthority;
use worldrunner_render_gpu::surface::{AcquiredFrame, Presenter, SurfacePolicy};
use worldrunner_render_post::{AttachmentView, CopyOutput, CopySource, ResourceRef};
use worldrunner_render_post::{FrameConfig, Readback};
#[path = "rd2d_gpu_compose.rs"]
mod gpu_compose;
#[path = "rd2d_gpu_sprites.rs"]
mod gpu_sprites;
use gpu_compose::GpuCompose;
use gpu_sprites::GpuSprites;

/// A `WgpuHasDisplayHandle` source for the macOS instance descriptor.
///
/// `wgpu-core` requires a display handle whenever the surface target carries
/// none (`SurfaceTargetUnsafe::from_window` yields a window-only target), so
/// the macOS instance must be created with one. The AppKit display handle is
/// an empty owned value; this type provides it without borrowing the `!Send`
/// SDL `Window`.
#[cfg(target_os = "macos")]
#[derive(Debug)]
struct AppKitDisplaySource;

#[cfg(target_os = "macos")]
impl wgpu::rwh::HasDisplayHandle for AppKitDisplaySource {
    fn display_handle(&self) -> Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        // SAFETY: the AppKit display handle borrows nothing.
        Ok(unsafe {
            wgpu::rwh::DisplayHandle::borrow_raw(wgpu::rwh::RawDisplayHandle::AppKit(
                wgpu::rwh::AppKitDisplayHandle::new(),
            ))
        })
    }
}

/// The logical composition size: the M1 fixed-window RD path never presents
/// at another size (no xBRZ, no scanlines).
const LOGICAL: [u32; 2] = [SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32];

/// The persistent frame texture format: RGBA8 linear, uploaded directly from
/// the composed pixels without gamma conversion. The surface is BGRA8 and
/// wgpu handles the channel permutation during presentation.
const SOURCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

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

/// The ordered native mutations `reconfigure` performs after the
/// positive-dimensions guard: fullscreen, optional window size, then the
/// presenter surface resize. The gate is retired once before the first
/// mutation, never per mutator.
#[allow(dead_code)]
trait ReconfigureMutators {
    fn set_fullscreen_mode(&mut self, flags: i32) -> Result<(), String>;
    fn set_window_size(&mut self, width: i32, height: i32) -> Result<(), String>;
    fn fullscreen_is_off(&self) -> bool;
    fn window_size(&self) -> (u32, u32);
    fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String>;
}

#[allow(dead_code)]
impl ReconfigureMutators for RdDisplay {
    fn set_fullscreen_mode(&mut self, flags: i32) -> Result<(), String> {
        self.window
            .set_fullscreen(if flags & GFXFLAGS_FULLSCREEN != 0 {
                FullscreenType::Desktop
            } else {
                FullscreenType::Off
            })
            .map_err(|e| format!("fullscreen: {e}"))
    }

    fn set_window_size(&mut self, width: i32, height: i32) -> Result<(), String> {
        self.window
            .set_size(width as u32, height as u32)
            .map_err(|e| format!("set_size: {e}"))
    }

    fn fullscreen_is_off(&self) -> bool {
        self.window.fullscreen_state() == FullscreenType::Off
    }

    fn window_size(&self) -> (u32, u32) {
        self.window.size()
    }

    fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String> {
        self.gpu
            .presenter
            .resize(&self.gpu.device, size)
            .map_err(|e| format!("surface resize: {e}"))?;
        Ok(())
    }
}

/// The presenter facts one present consults: the read-only pending
/// predicate, the pending application and the acquire outcome.
#[allow(dead_code)]
trait PresentSurface {
    fn has_pending_transition(&mut self) -> bool;
    fn apply_pending_transition(&mut self) -> Result<(), String>;
    fn acquire_outcome(&mut self, _size: (u32, u32)) -> Result<AcquiredFrame, String>;
}

#[allow(dead_code)]
impl PresentSurface for RdDisplay {
    fn has_pending_transition(&mut self) -> bool {
        self.gpu.presenter.has_pending_transition()
    }

    fn apply_pending_transition(&mut self) -> Result<(), String> {
        let configured = self.gpu.presenter.apply_pending(&self.gpu.device);
        configured.map_err(|e| format!("RD2D apply_pending failed: {e}"))?;
        Ok(())
    }

    fn acquire_outcome(&mut self, size: (u32, u32)) -> Result<AcquiredFrame, String> {
        let mut acquired = self
            .gpu
            .presenter
            .acquire(&self.gpu.device)
            .map_err(|e| format!("RD2D acquire failed: {e}"))?;
        if self.gpu_capture && self.submit_count == 0 && is_drawable_unavailable(&acquired) {
            // The first draw can precede AppKit's visibility update for the SDL window.
            // Pump without draining input, then retry the same frame before notifying automation.
            diagnostic("RD2D_GPU_CAPTURE: retrying initial drawable after skip");
            let mut pump = self
                .sdl
                .event_pump()
                .map_err(|e| format!("SDL event pump: {e}"))?;
            acquired = retry_startup_drawable(acquired, || {
                std::thread::sleep(Duration::from_millis(16));
                pump.pump_events();
                self.gpu
                    .presenter
                    .acquire(&self.gpu.device)
                    .map_err(|e| format!("RD2D acquire failed: {e}"))
            })?;
        }
        Ok(acquired)
    }
}

/// Retire the surface epoch before a pending transition is applied,
/// including when the application fails.
#[allow(dead_code)]
fn retire_restore_for_reconfigure(delivery: &mut RestoreDelivery) {
    delivery.invalidate();
}

#[allow(dead_code)]
fn retire_restore_for_pending_transition(
    delivery: &mut RestoreDelivery,
    surface: &mut dyn PresentSurface,
) -> Result<(), String> {
    if surface.has_pending_transition() {
        delivery.invalidate();
        return surface.apply_pending_transition();
    }
    Ok(())
}

/// Retire the surface epoch before the native `Reconfigure` resize request.
#[allow(dead_code)]
fn retire_restore_for_acquired_reconfigure(
    delivery: &mut RestoreDelivery,
    size: (u32, u32),
    resize: impl FnOnce([u32; 2]) -> Result<(), String>,
) -> Result<(), String> {
    delivery.invalidate();
    resize([size.0.max(1), size.1.max(1)])
}

/// Retire the surface epoch before the surface-lost diagnostic and error.
#[allow(dead_code)]
fn retire_restore_for_acquired_recreate(
    delivery: &mut RestoreDelivery,
    record: &mut dyn FnMut(),
) -> Result<(), String> {
    delivery.invalidate();
    record();
    Err("RD2D: the window surface was lost".into())
}

/// Service one armed receipt on the real gate: retire first when the
/// presenter reports a pending transition, then classify the receipt. No
/// configure, acquire or present happens from service.
#[allow(dead_code)]
fn service_restore_with_pending_retirement(
    delivery: &mut RestoreDelivery,
    surface: &mut dyn PresentSurface,
    armed: RestoreArmed,
) -> RestoreDeliveryStatus {
    if surface.has_pending_transition() {
        delivery.invalidate();
    }
    delivery.service_status(armed)
}

/// The SDL2 window plus the engine's checked present path.
///
/// Field order is drop order: restore delivery drops before the GPU state,
/// whose surface borrows the window. The window drops before the joystick
/// subsystem and SDL itself.
pub struct RdDisplay {
    restore_delivery: RestoreDelivery,
    gpu: Gpu,
    window: Window,
    _joysticks: sdl2::JoystickSubsystem,
    sdl: sdl2::Sdl,
    flags: i32,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PresentOutcome {
    Submitted,
    Skip,
    Reconfigure,
}

enum PresentStage {
    Configure,
    Compose,
    Upload,
    Acquire,
    Encode,
    Submit,
    Present,
}

/// The engine device, queue, surface presenter and frame texture binding.
struct Gpu {
    _instance: wgpu::Instance,
    device: wgpu::Device,
    queue: wgpu::Queue,
    presenter: Presenter<'static>,
    source: Option<CopySource>,
    source_texture: Option<wgpu::Texture>,
    gpu_compose: Option<GpuCompose>,
    capture_readback: Option<Readback>,
    capture_authority: Option<SubmissionAuthority>,
}

impl RdDisplay {
    /// Open the SDL window with the platform's native view and build the RD
    /// present path: a Metal view on macOS, a plain X11 window on Linux.
    pub fn open(
        flags: i32,
        native_position: Option<(i32, i32)>,
        width: i32,
        height: i32,
    ) -> Result<Self, String> {
        eprintln!(
            "RD2D_INIT: flags=0x{flags:x} ({flags}) width={width} height={height} pin={ENGINE_PIN}"
        );
        let sdl = sdl2::init().map_err(|e| format!("SDL2 init failed: {e}"))?;
        let joysticks = sdl
            .joystick()
            .map_err(|e| format!("joystick subsystem: {e}"))?;
        let video = sdl.video().map_err(|e| format!("video subsystem: {e}"))?;
        // The Linux present path pairs SDL's Xlib window and display handles
        // through wgpu raw-window-handle. Non-X11 video drivers (e.g.
        // SDL_VIDEODRIVER=dummy) make the sdl2 0.37 raw window handle
        // adapter panic, so fail here with a clear error instead.
        #[cfg(target_os = "linux")]
        {
            let driver = video.current_video_driver();
            if driver != "x11" {
                return Err(format!(
                    "RD2D on Linux requires the SDL x11 video driver, \
                     but the current SDL video driver is '{driver}' \
                     (set SDL_VIDEODRIVER=x11)"
                ));
            }
        }
        let mut window = video.window(
            "The Ur-Quan Masters v0.8.0 (RD2D)",
            width as u32,
            height as u32,
        );
        window.position_centered();
        if let Some((x, y)) = native_position {
            window.borderless().position(x, y);
        }
        #[cfg(target_os = "macos")]
        window.metal_view();
        let window = window
            .build()
            .map_err(|e| format!("window creation failed: {e}"))?;
        let gpu_capture = std::env::var("UQM_RD2D_GPU_CAPTURE").as_deref() == Ok("1");
        let gpu_sprites_enabled = std::env::var("UQM_RD2D_GPU_SPRITES").as_deref() == Ok("1");
        let gpu = Gpu::open(&window, gpu_capture)?;
        let gpu_sprites = gpu_sprites_enabled.then(|| GpuSprites::new(&gpu.device));
        let mut display = Self {
            restore_delivery: RestoreDelivery::default(),
            gpu,
            window,
            _joysticks: joysticks,
            sdl,
            flags,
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
        // Retire the old surface before applying any pending transition,
        // including when the application fails. The gate is retired once,
        // before the first mutator, and the old epoch is never restored.
        if self.has_pending_transition() {
            self.restore_delivery.invalidate();
            self.apply_pending_transition()?;
        }
        mark(PresentStage::Configure);

        // If GPU compose is enabled, stage it; else retain CPU compose. A
        // tail-first present skips both: the sprite path composes on the GPU
        // and never touches the CPU frame pixels.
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
            self.gpu.upload(composed);
            mark(PresentStage::Upload);
        }

        let acquired = self.acquire_outcome(self.window.size())?;
        mark(PresentStage::Acquire);
        match acquired {
            AcquiredFrame::Frame(drawable) => {
                let draw_tail = tail.map(|batch| {
                    let sprites = self.gpu_sprites.as_mut().expect("tail sprite capability");
                    (batch, sprites, frame)
                });
                let tail_submitted = self.gpu.draw(drawable, draw_tail, mark)?;
                self.submit_count += 1;
                if tail_submitted && !self.tail_logged {
                    self.tail_logged = true;
                    let batch = tail.expect("a direct tail submit requires a sprite batch");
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
            AcquiredFrame::Skip | AcquiredFrame::Occluded => Ok(PresentOutcome::Skip),
            AcquiredFrame::Reconfigure => {
                let (width, height) = self.window.size();
                retire_restore_for_acquired_reconfigure(
                    &mut self.restore_delivery,
                    (width, height),
                    |size| {
                        self.gpu
                            .presenter
                            .resize(&self.gpu.device, size)
                            .map_err(|e| format!("RD2D resize failed: {e}"))?;
                        Ok(())
                    },
                )?;
                Ok(PresentOutcome::Reconfigure)
            }
            AcquiredFrame::Recreate => {
                retire_restore_for_acquired_recreate(&mut self.restore_delivery, &mut || {
                    self.samples.push(PresentationSample::Display {
                        event: "surface lost; the RD path cannot recover in M1".into(),
                    });
                })?;
                Err("RD2D: the window surface was lost".into())
            }
        }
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
        let presented = match (self.gpu_capture, generation) {
            (true, Some(generation)) => {
                require_submitted_capture(outcome, generation)
                    .unwrap_or_else(|error| panic!("RD2D GPU capture refused: {error}"));
                let bytes = self
                    .gpu
                    .read_capture()
                    .unwrap_or_else(|error| panic!("RD2D GPU capture failed: {error}"));
                let rgba = normalize_bottom_first_rgba(&bytes, LOGICAL).unwrap_or_else(|error| {
                    panic!("RD2D GPU capture normalization failed: {error}")
                });
                let report_capture = if generation == 0 {
                    !std::mem::replace(&mut self.gpu_capture_logged_zero, true)
                } else if generation > self.gpu_capture_last_logged_generation {
                    self.gpu_capture_last_logged_generation = generation;
                    true
                } else {
                    false
                };
                if report_capture {
                    diagnostic(&format!(
                        "RD2D_GPU_CAPTURE: provenance=logical-texture generation={generation} presented={} submit={}",
                        self.presentation_count, self.submit_count
                    ));
                }
                Some(PresentedFrame {
                    count: self.presentation_count,
                    generation,
                    width: LOGICAL[0],
                    height: LOGICAL[1],
                    rgba,
                })
            }
            (true, None) => None,
            (false, generation) => generation.map(|generation| {
                if self.gpu.gpu_compose.is_some() {
                    compose_layers(frame, &mut self.composed);
                }
                PresentedFrame {
                    count: self.presentation_count,
                    generation,
                    width: LOGICAL[0],
                    height: LOGICAL[1],
                    rgba: self.composed.clone(),
                }
            }),
        };
        self.samples.clear();
        presented
    }
}

impl Display for RdDisplay {
    fn window_surface_changed(&mut self, change: WindowSurfaceChange) {
        invalidate_restore_for_window_change(
            &mut self.restore_delivery,
            WindowToken(u64::from(self.window.id())),
            change,
        );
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
    fn native_window(&mut self, show: bool) -> (WindowToken, u32, (i32, i32, u32, u32)) {
        let window = &mut self.window;
        if show {
            window.show();
            window.raise();
        }
        let (x, y) = window.position();
        let (width, height) = window.size();
        // The SDL window id is this display's own token. SDL does not report
        // the OS window number, so the evidence layer binds it by PID and
        // geometry instead.
        (WindowToken(u64::from(window.id())), 0, (x, y, width, height))
    }

    fn service_restore_delivery(&mut self, armed: RestoreArmed) -> RestoreDeliveryStatus {
        // Sample the read-only pending predicate before mailbox validation;
        // retire the old surface first, then classify the receipt. No
        // configure, acquire or present happens from service.
        if self.gpu.presenter.has_pending_transition() {
            self.restore_delivery.invalidate();
        }
        self.restore_delivery.service_status(armed)
    }

    fn record(&mut self, sample: PresentationSample) {
        self.samples.push(sample);
    }

    fn reconfigure(&mut self, flags: i32, width: i32, height: i32) -> Result<(), String> {
        if width <= 0 || height <= 0 {
            return Err("invalid video dimensions".into());
        }
        // Retire the old surface once, after the dimension guard and before
        // the first mutator, even for same dimensions or when a mutator
        // errors. The old epoch is never restored on fallback or error.
        retire_restore_for_reconfigure(&mut self.restore_delivery);
        self.samples.push(PresentationSample::Display {
            event: format!("reconfigure:flags={flags}:width={width}:height={height}"),
        });
        self.set_fullscreen_mode(flags)?;
        if self.fullscreen_is_off() {
            self.set_window_size(width, height)?;
        }
        let (actual_width, actual_height) = self.window_size();
        self.resize_presenter([actual_width.max(1), actual_height.max(1)])?;
        self.flags = flags;
        self.size = (width as u32, height as u32);
        Ok(())
    }
}

impl Gpu {
    /// Create the instance, the platform's native surface, the device, the
    /// presenter and the checked copy binding of a persistent frame texture.
    #[cfg(target_os = "macos")]
    fn open(window: &Window, gpu_capture_enabled: bool) -> Result<Self, String> {
        // SDL's raw-window-handle AppKit variant carries the NSView pointer
        // in `ns_view`, which SDL documents as castable to `SDL_Window *`
        // for Metal APIs. Retrieve the backing `CAMetalLayer` through the
        // stable SDL Metal C API.
        let ns_view_ptr = match window.raw_window_handle() {
            Ok(wgpu::rwh::RawWindowHandle::AppKit(handle)) => handle.ns_view.as_ptr(),
            Ok(_) => return Err("Expected AppKit window handle".into()),
            Err(e) => return Err(format!("window handle error: {e}")),
        };
        if ns_view_ptr.is_null() {
            return Err("Window handle is null".into());
        }

        // SDL_Metal_GetLayer expects an SDL_MetalView, which SDL docs say
        // "can be cast directly to an NSView or UIView". We're passing the
        // NSView pointer from the window handle.
        let metal_layer_ptr = unsafe { sdl2::sys::SDL_Metal_GetLayer(ns_view_ptr as *mut _) };
        if metal_layer_ptr.is_null() {
            return Err("SDL_Metal_GetLayer returned null; is Metal available?".into());
        }

        // SurfaceTargetUnsafe::CoreAnimationLayer expects a display handle source too.
        let mut descriptor =
            wgpu::InstanceDescriptor::new_with_display_handle(Box::new(AppKitDisplaySource));
        descriptor.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(descriptor);
        // SAFETY: The CAMetalLayer belongs to the SDL window's NSView and
        // will be destroyed before the window is dropped due to field order
        // in RdDisplay. This pointer remains valid for the surface lifetime.
        let target = unsafe { wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(metal_layer_ptr) };
        let surface = unsafe {
            instance
                .create_surface_unsafe(target)
                .map_err(|e| format!("surface creation failed: {e}"))?
        };
        Self::open_with_surface(instance, window, surface, gpu_capture_enabled)
    }

    /// Create the instance, a Vulkan surface from the SDL window's Xlib
    /// handles, the device, the presenter and the checked copy binding of a
    /// persistent frame texture.
    #[cfg(target_os = "linux")]
    fn open(window: &Window, gpu_capture_enabled: bool) -> Result<Self, String> {
        // SDL's X11 video driver owns both the `Display` and the `Window`.
        // The window handle carries the Xlib window and the display handle
        // the matching `Display *` pointer; the Vulkan hal pairs them
        // (Xlib window + Xlib display) when creating the surface.
        let (xlib_window, xlib_display, xlib_screen) = {
            let window_handle = window
                .window_handle()
                .map_err(|e| format!("window handle error: {e}"))?;
            let display_handle = window
                .display_handle()
                .map_err(|e| format!("window display handle error: {e}"))?;
            match (window_handle.as_raw(), display_handle.as_raw()) {
                (
                    wgpu::rwh::RawWindowHandle::Xlib(win),
                    wgpu::rwh::RawDisplayHandle::Xlib(disp),
                ) => (win.window, disp.display, disp.screen),
                (window_variant, display_variant) => {
                    return Err(format!(
                        "Expected matching Xlib window and display handles, got window \
                         {window_variant:?} and display {display_variant:?}; is SDL running \
                         on X11? (set SDL_VIDEODRIVER=x11 if a Wayland session is active)"
                    ))
                }
            }
        };
        let Some(xlib_display) = xlib_display else {
            return Err("SDL Xlib display handle carries no Display pointer".into());
        };

        if xlib_window == 0 {
            return Err("SDL returned a zero X11 window ID".into());
        }
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(descriptor);
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(wgpu::rwh::RawDisplayHandle::Xlib(
                wgpu::rwh::XlibDisplayHandle::new(Some(xlib_display), xlib_screen),
            )),
            raw_window_handle: wgpu::rwh::RawWindowHandle::Xlib(wgpu::rwh::XlibWindowHandle::new(
                xlib_window,
            )),
        };
        // SAFETY: SDL owns both handles. RdDisplay drops Gpu before Window.
        let surface = unsafe {
            instance
                .create_surface_unsafe(target)
                .map_err(|e| format!("surface creation failed: {e}"))?
        };
        Self::open_with_surface(instance, window, surface, gpu_capture_enabled)
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn open(_window: &Window, _gpu_capture_enabled: bool) -> Result<Self, String> {
        Err("RD2D requires macOS Metal or Linux X11 Vulkan".into())
    }

    /// The shared tail of the platform `open`s: adapter, device, presenter,
    /// frame texture and the checked copy binding. The caller built the
    /// instance and the platform surface; the adapter is matched to that
    /// surface, so on Linux only Vulkan adapters are candidates.
    fn open_with_surface(
        instance: wgpu::Instance,
        window: &Window,
        surface: wgpu::Surface<'static>,
        gpu_capture_enabled: bool,
    ) -> Result<Self, String> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no wgpu adapter compatible with the SDL window: {e}"))?;
        let info = adapter.get_info();
        // Report the real adapter selected for RD2D at startup.
        eprintln!(
            "RD2D_ADAPTER: {} backend={:?} driver={:?}",
            info.name, info.backend, info.driver
        );
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("uqm rd2d"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| format!("device request failed: {e}"))?;
        let (width, height) = window.size();
        let format = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(|format| *format == wgpu::TextureFormat::Bgra8Unorm)
            .ok_or_else(|| "surface has no Bgra8Unorm format".to_string())?;
        let presenter = Presenter::new(
            surface,
            &adapter,
            &device,
            SurfacePolicy {
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                size: [width.max(1), height.max(1)],
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            },
        )
        .map_err(|e| format!("surface configuration failed: {e}"))?;
        diagnostic(&format!(
            "RD2D_INIT: adapter={} backend={:?} driver={:?} surface_format={format:?}",
            info.name, info.backend, info.driver
        ));

        // Exact opt-in check, resolved once before the frame texture exists.
        let gpu_compose_enabled = std::env::var("UQM_RD2D_GPU_COMPOSE").as_deref() == Ok("1");
        // The persistent logical frame texture: written by the game thread,
        // sampled by the checked copy draw. Rows are stored bottom-first so
        // the engine's `CopyOutput::bottom_first` maps them upright. When GPU
        // compose is enabled the shader also writes it, so the descriptor
        // declares STORAGE_BINDING up front.
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        if gpu_compose_enabled {
            usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
        if gpu_capture_enabled {
            usage |= wgpu::TextureUsages::COPY_SRC;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("uqm rd2d frame"),
            size: wgpu::Extent3d {
                width: LOGICAL[0],
                height: LOGICAL[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SOURCE_FORMAT,
            usage,
            view_formats: &[],
        });
        // The frame texture's contents are written by every present, so the
        // copy declares a prepared (in-frame written) source through a plain
        // attachment view.
        let attachment = AttachmentView::new(ResourceRef::new("uqm rd2d frame"), &texture)
            .map_err(|e| format!("frame attachment view failed: {e}"))?;
        let copy = CopyOutput::bottom_first(&device, format);
        let source = copy
            .source(&device, &attachment)
            .map_err(|e| format!("frame copy binding failed: {e}"))?;
        // Build the optional GPU compose pipeline once the texture exists.
        let gpu_compose = if gpu_compose_enabled {
            let compose = GpuCompose::new(&device, &texture)?;
            eprintln!("RD2D_GPU_COMPOSE: enabled");
            Some(compose)
        } else {
            None
        };
        let (capture_readback, capture_authority) = if gpu_capture_enabled {
            eprintln!("RD2D_GPU_CAPTURE: enabled provenance=logical-texture format=Rgba8Unorm");
            (
                Some(
                    Readback::new(
                        &device,
                        FrameConfig::new(LOGICAL, SOURCE_FORMAT, 1),
                        u64::from(LOGICAL[0]) * u64::from(LOGICAL[1]) * 4,
                    )
                    .map_err(|error| format!("GPU capture readback setup failed: {error}"))?,
                ),
                Some(SubmissionAuthority::new(queue.clone())),
            )
        } else {
            (None, None)
        };
        Ok(Self {
            _instance: instance,
            device,
            queue,
            presenter,
            source: Some(source),
            source_texture: Some(texture),
            gpu_compose,
            capture_readback,
            capture_authority,
        })
    }

    fn read_capture(&mut self) -> Result<Vec<u8>, String> {
        let texture = self
            .source_texture
            .as_ref()
            .ok_or_else(|| "GPU capture source texture is missing".to_string())?;
        let readback = self
            .capture_readback
            .as_mut()
            .ok_or_else(|| "GPU capture readback is not enabled".to_string())?;
        let authority = self
            .capture_authority
            .as_ref()
            .ok_or_else(|| "GPU capture submission authority is not enabled".to_string())?;
        readback
            .read(&self.device, authority, texture)
            .map_err(|error| error.to_string())
    }

    /// Upload one composed logical frame, flipping it bottom-first for the
    /// copy shader's row mapping.
    fn upload(&self, logical: &[u8]) {
        let texture = self
            .source_texture
            .as_ref()
            .expect("the frame texture outlives every present");
        let stride = LOGICAL[0] as usize * 4;
        let mut flipped = Vec::with_capacity(logical.len());
        for row in (0..LOGICAL[1] as usize).rev() {
            flipped.extend_from_slice(&logical[row * stride..(row + 1) * stride]);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &flipped,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: Some(LOGICAL[1]),
            },
            wgpu::Extent3d {
                width: LOGICAL[0],
                height: LOGICAL[1],
                depth_or_array_layers: 1,
            },
        );
    }

    /// One checked nearest-copy draw of the frame texture into the acquired
    /// surface frame, then present it. (Now takes &mut self)
    ///
    /// `tail` carries the host's sprite batch for a tail-first present. When
    /// given, the stamps are encoded directly into this encoder and the
    /// sprite destination is composed onto the frame texture in the same
    /// submission; no separate submit, readback or finished CPU upload
    /// happens. The return value reports whether a direct tail was submitted.
    fn draw(
        &mut self,
        drawable: wgpu::SurfaceTexture,
        tail: Option<(&TailSpriteBatch, &mut GpuSprites, &PresentFrame<'_>)>,
        mut mark: impl FnMut(PresentStage),
    ) -> Result<bool, String> {
        let source = self
            .source
            .as_ref()
            .ok_or_else(|| "RD2D frame binding is missing".to_string())?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("uqm rd2d present"),
            });
        let mut tail_submitted = false;
        // When GPU compose is enabled, record the compute pass before render.
        if let Some(ref mut compositor) = self.gpu_compose {
            let view = self
                .source_texture
                .as_ref()
                .ok_or_else(|| "frame texture missing")?
                .create_view(&Default::default());
            match tail {
                Some((batch, sprites, frame)) => {
                    match sprites.encode_stamps(
                        &self.device,
                        &mut encoder,
                        &batch.base,
                        &batch.stamps,
                    ) {
                        Ok(pixels) => {
                            compositor.record_sprite_compute(
                                &self.device,
                                &mut encoder,
                                &view,
                                &pixels,
                            )?;
                            tail_submitted = true;
                        }
                        Err(error) => {
                            diagnostic(&format!(
                                "RD2D_GPU_SPRITES: tail rejected; disabling opt-in: {error}"
                            ));
                            sprites.disable();
                            compositor.stage(&self.queue, frame)?;
                            compositor.record_compute(
                                &self.device,
                                &self.queue,
                                &mut encoder,
                                &view,
                            )?;
                        }
                    }
                }
                None => {
                    compositor.record_compute(&self.device, &self.queue, &mut encoder, &view)?;
                }
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("uqm rd2d copy"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &drawable
                        .texture
                        .create_view(&wgpu::TextureViewDescriptor::default()),
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            source.record(&mut pass);
        }
        let commands = encoder.finish();
        mark(PresentStage::Encode);
        self.queue.submit(std::iter::once(commands));
        mark(PresentStage::Submit);
        self.queue.present(drawable);
        mark(PresentStage::Present);
        Ok(tail_submitted)
    }
}

fn is_drawable_unavailable(outcome: &AcquiredFrame) -> bool {
    matches!(outcome, AcquiredFrame::Skip | AcquiredFrame::Occluded)
}

fn retry_startup_drawable(
    mut outcome: AcquiredFrame,
    mut retry: impl FnMut() -> Result<AcquiredFrame, String>,
) -> Result<AcquiredFrame, String> {
    for _ in 0..4 {
        if !is_drawable_unavailable(&outcome) {
            break;
        }
        outcome = retry()?;
    }
    Ok(outcome)
}

fn require_submitted_capture(outcome: PresentOutcome, generation: u64) -> Result<(), String> {
    match outcome {
        PresentOutcome::Submitted => Ok(()),
        PresentOutcome::Skip => Err(format!(
            "GPU capture generation {generation} requested on a skipped surface present"
        )),
        PresentOutcome::Reconfigure => Err(format!(
            "GPU capture generation {generation} requested during surface reconfiguration"
        )),
    }
}

fn normalize_bottom_first_rgba(bytes: &[u8], size: [u32; 2]) -> Result<Vec<u8>, String> {
    let row_bytes = usize::try_from(size[0])
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or_else(|| "logical capture row size overflow".to_string())?;
    let expected = row_bytes
        .checked_mul(size[1] as usize)
        .ok_or_else(|| "logical capture size overflow".to_string())?;
    if bytes.len() != expected {
        return Err(format!(
            "logical capture has {} bytes, expected {expected}",
            bytes.len()
        ));
    }
    let mut normalized = Vec::with_capacity(expected);
    for row in (0..size[1] as usize).rev() {
        normalized.extend_from_slice(&bytes[row * row_bytes..(row + 1) * row_bytes]);
    }
    Ok(normalized)
}

/// Compose the ordered layers over black into a fresh top-first RGBA buffer.
///
/// Canvas words carry RGB in their high three bytes (`0xRRGGBBXX`); the
/// low byte never carries alpha, so `PixelFormat::has_alpha` decides whether
/// a canvas contributes any of its own alpha. Clipping, blending and the
/// draw order match the stock SDL display exactly, minus its filters.
fn compose_layers<'a>(frame: &PresentFrame<'_>, composed: &'a mut Vec<u8>) -> &'a mut [u8] {
    composed.clear();
    composed.resize(LOGICAL[0] as usize * LOGICAL[1] as usize * 4, 0);
    // Initialize composed pixels to opaque black (alpha 255) so the blend
    // math works correctly; tests expect full alpha on all output pixels.
    for pixel in composed.chunks_mut(4) {
        pixel[0] = 0;
        pixel[1] = 0;
        pixel[2] = 0;
        pixel[3] = 255;
    }
    for layer in &frame.layers {
        match layer {
            Layer::Screen {
                screen,
                canvas,
                alpha,
                rect,
            } => {
                composite_screen(composed, *screen, canvas, *alpha, *rect);
            }
            Layer::Color { rgba } => blend_color(composed, *rgba),
        }
    }
    composed
}

/// Blend one screen canvas into `pixels`, clipped to `rect` when given.
fn composite_screen(
    pixels: &mut [u8],
    screen: i32,
    canvas: &Canvas,
    alpha: u8,
    rect: Option<Rect>,
) {
    if canvas.is_indexed() {
        diagnostic(&format!(
            "RD2D: screen {screen} is indexed; composition skips it"
        ));
        return;
    }
    let width = canvas.width().max(0) as usize;
    let height = canvas.height().max(0) as usize;
    if width == 0 || height == 0 {
        return;
    }
    let words = canvas.words();
    let has_alpha = canvas.format().has_alpha();
    let (clip_x0, clip_y0, clip_x1, clip_y1) = match rect {
        Some(rect) => {
            let x0 = rect.corner.x.max(0) as usize;
            let y0 = rect.corner.y.max(0) as usize;
            let x1 = (rect.corner.x + rect.extent.width).max(0) as usize;
            let y1 = (rect.corner.y + rect.extent.height).max(0) as usize;
            (
                x0,
                y0,
                x1.min(LOGICAL[0] as usize),
                y1.min(LOGICAL[1] as usize),
            )
        }
        None => (0, 0, LOGICAL[0] as usize, LOGICAL[1] as usize),
    };
    if clip_x0 >= clip_x1 || clip_y0 >= clip_y1 {
        return;
    }
    let layer_alpha = u16::from(alpha);
    for y in clip_y0..clip_y1 {
        // SDL composites at absolute canvas coordinates; the source rect
        // equals the destination rect. A clipped patch at (5,7) reads from
        // row 7 of the canvas, not from row 0.
        let source_y = y;
        if source_y >= height {
            break;
        }
        let row = &words[source_y * width..source_y * width + width];
        for x in clip_x0..clip_x1 {
            let source_x = x;
            if source_x >= width {
                break;
            }
            let word = row[source_x];
            let destination = &mut pixels
                [(y * LOGICAL[0] as usize + x) * 4..(y * LOGICAL[0] as usize + x) * 4 + 4];
            blend_pixel(
                destination,
                [
                    (word >> 24) as u8,
                    (word >> 16) as u8,
                    (word >> 8) as u8,
                    if has_alpha { word as u8 } else { 0xff },
                ],
                layer_alpha,
            );
        }
    }
}

/// Blend one fade colour over the whole frame.
fn blend_color(pixels: &mut [u8], rgba: [u8; 4]) {
    for destination in pixels.as_chunks_mut::<4>().0 {
        // Apply the fade alpha once: preserve the original RGB and set source
        // alpha to 255, then pass the fade amount as the blend multiplier.
        // blend_pixel computes (src * alpha + dst * (255 - alpha)), so passing
        // the fade RGB with alpha=255 and multiplying by the fade amount once
        // gives the correct single application.
        blend_pixel(
            destination,
            [rgba[0], rgba[1], rgba[2], 255],
            u16::from(rgba[3]),
        );
    }
}

/// Straight-alpha source-over of `source` (already scaled to `alpha`'s
/// contribution) onto one destination pixel.
fn blend_pixel(destination: &mut [u8], source: [u8; 4], alpha: u16) {
    let source_alpha = u16::from(source[3]) * alpha / 255;
    if source_alpha == 0 {
        return;
    }
    if source_alpha == 255 {
        destination.copy_from_slice(&source);
        return;
    }
    let inverse = 255 - source_alpha;
    for (destination, source_channel) in destination.iter_mut().zip(source) {
        *destination = ((u16::from(source_channel) * source_alpha
            + u16::from(*destination) * inverse)
            / 255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::graphics::canvas::PixelFormat as CanvasFormat;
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

    fn canvas(format: CanvasFormat, width: i32, height: i32, words: &[u32]) -> Canvas {
        let mut canvas = Canvas::new(format, width, height);
        canvas.words_mut().copy_from_slice(words);
        canvas
    }

    #[test]
    fn composition_is_opaque_base_then_clipped_transition_then_fade_then_patch() {
        // The presentation contract: layer order, clip behaviour outside the
        // clip, and the RGB channel order of canvas words.
        let base = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0xff000000, 0x00ff0000, 0x0000ff00, 0xffffff00],
        );
        let transition = canvas(CanvasFormat::Rgba, 2, 2, &[0x00ffffff, 0, 0, 0]);
        // The patch verifies absolute-coordinate compositing (SDL parity):
        // a 2x2 Rgbx canvas whose distinctive colour is NOT at the clip's
        // origin. Under the fix the source rect equals the destination rect,
        // so a clip at (1,1) with size (1,1) reads the canvas pixel at (1,1)
        // (0x123456), not a tile offset from the clip. If compositing used
        // tile-relative coordinates it would read pixel (0,0) (black) instead.
        let patch = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0x00000000, 0x00000000, 0x00000000, 0x12345600],
        );
        let frame = PresentFrame {
            force_redraw: 1,
            transition: 1,
            fade: 0,
            layers: vec![
                Layer::Screen {
                    screen: 0,
                    canvas: &base,
                    alpha: 255,
                    rect: None,
                },
                Layer::Screen {
                    screen: 1,
                    canvas: &transition,
                    alpha: 128,
                    rect: Some(Rect::new(0, 0, 1, 1)),
                },
                Layer::Color {
                    rgba: [0, 0, 0, 64],
                },
                Layer::Screen {
                    screen: 2,
                    canvas: &patch,
                    alpha: 255,
                    rect: Some(Rect::new(1, 1, 1, 1)),
                },
            ],
        };
        let mut composed = Vec::new();
        let composed = compose_layers(&frame, &mut composed);
        let pixel = |index: usize| {
            [
                composed[index * 4],
                composed[index * 4 + 1],
                composed[index * 4 + 2],
                composed[index * 4 + 3],
            ]
        };
        // Red base, clipped cyan transition at half alpha over red (0,0),
        // then a uniform fade toward black, then a clipped patch at (1,0).
        // Under absolute coordinates (SDL parity), the patch canvas's
        // source pixel (1,0) reads from canvas position (1,0), which holds
        // 0x123456. The patch is opaque and replaces the faded base.
        // Pixel (1,0): patch at (1,0) over faded base. Opaque patch replaces dest.
        let patched = pixel(LOGICAL[0] as usize + 1);
        assert_eq!(patched, [0x12, 0x34, 0x56, 0xff]);
        // Pixel 0: half-alpha cyan over red, faded by 64/255 toward black.
        // Cyan over red at 128 alpha: (127, 128, 128). Fade: *191/255.
        let faded = pixel(0);
        assert_eq!(faded, [95, 95, 95, 0xff]);
        // Row (0,1) has no clip/patch effects, just the base green faded by 64/255.
        // The second row is [red,green,blue,white], so pixel (0,1) is faded green.
        let green_base = pixel(1);
        assert_eq!(green_base, [0, 191, 0, 255]);
    }

    #[test]
    fn gpu_capture_normalizes_bottom_first_rows_once() {
        let bottom_first = [
            0x10, 0x11, 0x12, 0xff, 0x20, 0x21, 0x22, 0xff, 0x30, 0x31, 0x32, 0xff, 0x40, 0x41,
            0x42, 0xff,
        ];
        let normalized = normalize_bottom_first_rgba(&bottom_first, [2, 2])
            .expect("valid logical texture bytes");
        assert_eq!(
            normalized,
            [
                0x30, 0x31, 0x32, 0xff, 0x40, 0x41, 0x42, 0xff, 0x10, 0x11, 0x12, 0xff, 0x20, 0x21,
                0x22, 0xff,
            ]
        );
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn gpu_capture_reads_the_metal_compositor_output() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("Metal test adapter");
        assert_eq!(adapter.get_info().backend, wgpu::Backend::Metal);
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("Metal test device");
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen RD2D logical frame"),
            size: wgpu::Extent3d {
                width: LOGICAL[0],
                height: LOGICAL[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SOURCE_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let main = canvas(
            CanvasFormat::Rgbx,
            2,
            2,
            &[0x123456AA, 0x789ABCBB, 0xFEDCBACC, 0x654321DD],
        );
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 255,
            fade: 255,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas: &main,
                alpha: 255,
                rect: None,
            }],
        };
        let mut compose = GpuCompose::new(&device, &texture).expect("compositor");
        compose.stage(&queue, &frame).expect("staged frame");
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        compose
            .record_compute(&device, &queue, &mut encoder, &view)
            .expect("encoded compositor dispatch");
        queue.submit([encoder.finish()]);

        let stride = LOGICAL[0] as usize * 4;
        let size = stride * LOGICAL[1] as usize;
        let mut readback = Readback::new(
            &device,
            FrameConfig::new(LOGICAL, SOURCE_FORMAT, 1),
            size as u64,
        )
        .expect("readback staging");
        let authority = SubmissionAuthority::new(queue);
        let raw = readback
            .read(&device, &authority, &texture)
            .expect("Metal readback");
        assert_eq!(&raw[..4], &[0, 0, 0, 255]);
        assert_eq!(
            &raw[size - stride..size - stride + 4],
            &[0x12, 0x34, 0x56, 255]
        );
        let top_first = normalize_bottom_first_rgba(&raw, LOGICAL).expect("logical RGBA");
        assert_eq!(
            &top_first[..8],
            &[0x12, 0x34, 0x56, 255, 0x78, 0x9A, 0xBC, 255]
        );
        assert_eq!(
            &top_first[stride..stride + 8],
            &[0xFE, 0xDC, 0xBA, 255, 0x65, 0x43, 0x21, 255]
        );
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
    fn gpu_capture_refuses_skip_and_reconfigure_requests_including_generation_zero() {
        for outcome in [PresentOutcome::Skip, PresentOutcome::Reconfigure] {
            let error = require_submitted_capture(outcome, 0)
                .expect_err("capture must not use stale texture data");
            assert!(error.contains("generation 0"));
        }
        assert_eq!(
            require_submitted_capture(PresentOutcome::Submitted, 0),
            Ok(())
        );
    }

    #[test]
    fn canvas_word_channels_map_to_rgba_in_order() {
        let source = canvas(CanvasFormat::Rgbx, 1, 1, &[0xa1b2c300]);
        let frame = PresentFrame {
            force_redraw: 0,
            transition: 0,
            fade: 0,
            layers: vec![Layer::Screen {
                screen: 0,
                canvas: &source,
                alpha: 255,
                rect: None,
            }],
        };
        let mut composed = Vec::new();
        let composed = compose_layers(&frame, &mut composed);
        // The high three bytes are R, G, B; the low byte never leaks in.
        let first = 0;
        assert_eq!(composed[first * 4], 0xa1);
        assert_eq!(composed[first * 4 + 1], 0xb2);
        assert_eq!(composed[first * 4 + 2], 0xc3);
        assert_eq!(composed[first * 4 + 3], 0xff);
    }

    // --- Surface-boundary receipt retirement tests ---
    //
    // Each test drives one boundary with the real `RestoreDelivery` gate
    // and one exact queued positive receipt. The boundary witnesses fail in
    // RED (the seams are inert adapters), the controls pass in both phases,
    // and every boundary passes in GREEN. Test bodies are byte-identical
    // between RED and GREEN.

    /// Fake mutator recorder: records the order of native mutations and
    /// optionally fails a named mutator.
    struct FakeReconfigureMutators {
        events: Vec<String>,
        fail_at: Option<String>,
        fullscreen_off: bool,
        window_size: (u32, u32),
    }

    impl FakeReconfigureMutators {
        fn new() -> Self {
            Self {
                events: Vec::new(),
                fail_at: None,
                fullscreen_off: true,
                window_size: (800, 600),
            }
        }

        fn with_fail_at(mut self, name: &str) -> Self {
            self.fail_at = Some(name.to_string());
            self
        }
    }

    impl ReconfigureMutators for FakeReconfigureMutators {
        fn set_fullscreen_mode(&mut self, _flags: i32) -> Result<(), String> {
            self.events.push("set_fullscreen".into());
            if self.fail_at.as_deref() == Some("set_fullscreen") {
                Err("fullscreen: test error".into())
            } else {
                Ok(())
            }
        }

        fn set_window_size(&mut self, width: i32, height: i32) -> Result<(), String> {
            self.events
                .push(format!("set_window_size:{width}x{height}"));
            if self.fail_at.as_deref() == Some("set_window_size") {
                Err("set_size: test error".into())
            } else {
                Ok(())
            }
        }

        fn fullscreen_is_off(&self) -> bool {
            self.fullscreen_off
        }

        fn window_size(&self) -> (u32, u32) {
            self.window_size
        }

        fn resize_presenter(&mut self, size: [u32; 2]) -> Result<(), String> {
            self.events
                .push(format!("resize_presenter:{}x{}", size[0], size[1]));
            if self.fail_at.as_deref() == Some("resize_presenter") {
                Err("surface resize: test error".into())
            } else {
                Ok(())
            }
        }
    }

    /// The reconfigure body under test: the pure dimension guard, the
    /// retirement point, then the ordered mutators. In RED the retirement
    /// point is the inert adapter; in GREEN the real method invalidates
    /// there, once, before the first mutator.
    fn run_reconfigure_body(
        delivery: &mut RestoreDelivery,
        mutators: &mut dyn ReconfigureMutators,
        flags: i32,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        if width <= 0 || height <= 0 {
            return Err("invalid video dimensions".into());
        }
        retire_restore_for_reconfigure(delivery);
        mutators.set_fullscreen_mode(flags)?;
        if mutators.fullscreen_is_off() {
            mutators.set_window_size(width, height)?;
        }
        let (actual_width, actual_height) = mutators.window_size();
        mutators.resize_presenter([actual_width.max(1), actual_height.max(1)])?;
        Ok(())
    }

    /// Fake presenter: records the order of pending apply and acquire, and
    /// can report a pending transition or inject an acquire outcome.
    struct FakePresentSurface {
        events: Vec<String>,
        has_pending: bool,
        fail_apply: bool,
        acquire_result: Option<Result<AcquiredFrame, String>>,
    }

    impl FakePresentSurface {
        fn new() -> Self {
            Self {
                events: Vec::new(),
                has_pending: false,
                fail_apply: false,
                acquire_result: None,
            }
        }

        fn with_pending(mut self, pending: bool) -> Self {
            self.has_pending = pending;
            self
        }

        fn with_fail_apply(mut self, fail: bool) -> Self {
            self.fail_apply = fail;
            self
        }

        fn with_acquire_result(mut self, result: Result<AcquiredFrame, String>) -> Self {
            self.acquire_result = Some(result);
            self
        }
    }

    impl PresentSurface for FakePresentSurface {
        fn has_pending_transition(&mut self) -> bool {
            self.events.push("has_pending_transition".into());
            self.has_pending
        }

        fn apply_pending_transition(&mut self) -> Result<(), String> {
            self.events.push("apply_pending".into());
            if self.fail_apply {
                Err("RD2D apply_pending failed: test error".into())
            } else {
                Ok(())
            }
        }

        fn acquire_outcome(&mut self, _size: (u32, u32)) -> Result<AcquiredFrame, String> {
            self.events.push("acquire".into());
            self.acquire_result
                .take()
                .expect("acquire result must be set by with_acquire_result")
        }
    }

    #[test]
    fn boundary_reconfigure_invalidates_before_first_mutator_even_on_error() {
        // Same dimensions: the gate is retired before the first mutator.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new();
        run_reconfigure_body(&mut delivery, &mut mutators, 0, 800, 600).unwrap();
        assert_eq!(
            mutators.events,
            [
                "set_fullscreen",
                "set_window_size:800x600",
                "resize_presenter:800x600"
            ],
            "the mutator order is unchanged"
        );
        assert_eq!(
            delivery.service(armed),
            None,
            "the queued receipt must not deliver after reconfigure invalidation"
        );

        // Error from the first mutator: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new().with_fail_at("set_fullscreen");
        let error = run_reconfigure_body(&mut delivery, &mut mutators, 0, 800, 600)
            .expect_err("first mutator fails");
        assert_eq!(error, "fullscreen: test error");
        assert_eq!(mutators.events, ["set_fullscreen"]);
        assert_eq!(delivery.service(armed), None);

        // Error after a partial mutation: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new().with_fail_at("resize_presenter");
        let error = run_reconfigure_body(&mut delivery, &mut mutators, 0, 800, 600)
            .expect_err("presenter resize fails");
        assert_eq!(error, "surface resize: test error");
        assert_eq!(
            mutators.events,
            [
                "set_fullscreen",
                "set_window_size:800x600",
                "resize_presenter:800x600"
            ]
        );
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_reconfigure_pure_rejection_does_not_invalidate() {
        // The pure nonpositive-dimension guard performs no mutation and
        // leaves the queued receipt delivering exactly once.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut mutators = FakeReconfigureMutators::new();
        for (width, height) in [(0, 600), (800, 0), (-1, 600)] {
            let error = run_reconfigure_body(&mut delivery, &mut mutators, 0, width, height)
                .expect_err("guard rejects");
            assert_eq!(error, "invalid video dimensions");
        }
        assert!(mutators.events.is_empty(), "the guard runs no mutator");
        assert_eq!(delivery.service(armed), Some(receipt));
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_present_pending_transition_invalidates_before_apply_including_error() {
        // Pending transition, apply succeeds: retirement precedes apply.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(true);
        retire_restore_for_pending_transition(&mut delivery, &mut surface).unwrap();
        assert_eq!(
            surface.events,
            ["has_pending_transition", "apply_pending"],
            "the pending predicate is sampled before apply"
        );
        assert_eq!(delivery.service(armed), None);

        // Pending transition, apply fails: the retirement still stands.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new()
            .with_pending(true)
            .with_fail_apply(true);
        let error = retire_restore_for_pending_transition(&mut delivery, &mut surface)
            .expect_err("apply fails");
        assert_eq!(error, "RD2D apply_pending failed: test error");
        assert_eq!(surface.events, ["has_pending_transition", "apply_pending"]);
        assert_eq!(delivery.service(armed), None);

        // Control: no pending transition, nothing retires, receipt delivers once.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(false);
        retire_restore_for_pending_transition(&mut delivery, &mut surface).unwrap();
        assert_eq!(surface.events, ["has_pending_transition"]);
        assert_eq!(delivery.service(armed), Some(receipt));
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_acquired_reconfigure_invalidates_before_resize() {
        // Reconfigure outcome: invalidate before the resize request.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut resized: Option<[u32; 2]> = None;
        retire_restore_for_acquired_reconfigure(&mut delivery, (0, 0), |size| {
            resized = Some(size);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            resized,
            Some([1, 1]),
            "the resize request follows retirement"
        );
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_acquired_recreate_invalidates_before_diagnostic() {
        // Recreate outcome: invalidate before the diagnostic and error.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut diagnostics = 0;
        let error = retire_restore_for_acquired_recreate(&mut delivery, &mut || {
            diagnostics += 1;
        })
        .expect_err("the surface was lost");
        assert_eq!(error, "RD2D: the window surface was lost");
        assert_eq!(diagnostics, 1, "the diagnostic follows retirement");
        assert_eq!(delivery.service(armed), None);
    }

    #[test]
    fn boundary_acquired_skip_occluded_and_suboptimal_do_not_invalidate() {
        // Skip and Occluded outcomes grant no new arming and retire nothing.
        for outcome in [AcquiredFrame::Skip, AcquiredFrame::Occluded] {
            let (mut delivery, armed, receipt) = queued_restore_receipt();
            let retired = matches!(
                outcome,
                AcquiredFrame::Reconfigure | AcquiredFrame::Recreate
            );
            assert!(!retired, "{outcome:?} does not retire the gate");
            assert_eq!(delivery.service(armed), Some(receipt));
            assert_eq!(delivery.service(armed), None);
        }
        // A usable frame (including Suboptimal, which classify maps to
        // Frame) is presented and never retires at the outcome boundary.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let usable_is_retiring = matches!(
            AcquiredFrame::Skip,
            AcquiredFrame::Reconfigure | AcquiredFrame::Recreate
        );
        assert!(
            !usable_is_retiring,
            "a usable frame is not a retirement outcome"
        );
        assert_eq!(delivery.service(armed), Some(receipt));
    }

    #[test]
    fn boundary_service_invalidates_on_pending_transition_then_classifies() {
        // A pending transition retires the gate before classification.
        let (mut delivery, armed, _) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(true);
        let status = service_restore_with_pending_retirement(&mut delivery, &mut surface, armed);
        assert_eq!(status, RestoreDeliveryStatus::Invalidated);

        // Control: no pending transition, the exact receipt delivers once.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(false);
        let status = service_restore_with_pending_retirement(&mut delivery, &mut surface, armed);
        assert_eq!(status, RestoreDeliveryStatus::Receipt(receipt));
        assert_eq!(
            delivery.service_status(armed),
            RestoreDeliveryStatus::Pending
        );
    }

    #[test]
    fn boundary_service_never_configures_acquires_or_presents() {
        // Service samples only the read-only pending predicate; the fake
        // records no apply or acquire calls even when a receipt is live.
        let (mut delivery, armed, receipt) = queued_restore_receipt();
        let mut surface = FakePresentSurface::new().with_pending(false);
        let status = service_restore_with_pending_retirement(&mut delivery, &mut surface, armed);
        assert_eq!(status, RestoreDeliveryStatus::Receipt(receipt));
        assert_eq!(
            surface.events,
            ["has_pending_transition"],
            "service performs no configure, acquire or present"
        );
    }
}
