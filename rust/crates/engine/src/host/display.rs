//! The display port: compose and show one frame of the screen canvases.
//!
//! A display belongs to the game thread that draws (an SDL window cannot
//! move between threads), so it is separate from the process-wide platform
//! services.
use crate::graphics::{
    canvas::Canvas, geometry::Rect, presentation_diagnostics::PresentationSample,
    presented_frame::PresentedFrame,
};

#[cfg(feature = "debug-process")]
use super::{OutputReadback, WindowToken};
use super::{RestoreArmed, RestoreDeliveryStatus, WindowSurfaceChange};
use crate::observe_port::ShipSpinInvocation;

/// The native-window evidence triple: the window's owned token, its OS
/// window number and client bounds `(x, y, width, height)`.
#[cfg(feature = "debug-process")]
pub type NativeWindowInfo = (WindowToken, u32, (i32, i32, u32, u32));

/// One layer of a presented frame, drawn in order.
pub enum Layer<'a> {
    /// A screen canvas at `alpha`, whole or clipped to `rect`.
    Screen {
        screen: i32,
        canvas: &'a Canvas,
        alpha: u8,
        rect: Option<Rect>,
    },
    /// A fade colour over the whole frame.
    Color { rgba: [u8; 4] },
}

/// A frame to show: the swap state it was composed from and its layers.
pub struct PresentFrame<'a> {
    pub force_redraw: i32,
    pub transition: i32,
    pub fade: i32,
    pub layers: Vec<Layer<'a>>,
}

/// An unscaled, unmodulated Canvas replacement stamp. The source owns its
/// pixels and palette as they were when the draw command was executed.
pub struct SpriteStamp {
    pub source: Canvas,
    pub origin: [i32; 2],
}

/// The frame base a presented frame is composed from, plus the ordered
/// replacement stamps drawn over it.
pub struct TailSpriteBatch {
    pub base: Canvas,
    pub stamps: Vec<SpriteStamp>,
}

/// The display a game frame is presented on.
pub trait Display {
    /// Whether to collect adjacent replacement stamps for rasterization.
    fn accepts_sprite_batches(&self) -> bool {
        false
    }

    /// Apply the ordered stamps to the RGBx canvas using its current clip.
    /// Return `false` without changing the canvas to use the software path.
    /// Called synchronously during queue drain; must not reenter the renderer.
    fn rasterize_sprite_batch(&mut self, _stamps: &[SpriteStamp], _target: &mut Canvas) -> bool {
        false
    }

    /// Whether the display can present a frame from a `TailSpriteBatch`
    /// instead of composing the frame's layers itself.
    fn accepts_tail_sprite_batch(&self) -> bool {
        false
    }

    /// Present `frame` from `batch`: the stamps replace their sources over
    /// the batch base. The default ignores the batch and presents normally.
    fn present_with_tail_sprite_batch(
        &mut self,
        frame: &PresentFrame<'_>,
        _batch: &TailSpriteBatch,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame> {
        self.present(frame, capture)
    }

    /// Compose and show `frame`. Before showing it, `capture` receives the
    /// presentation count and the samples since the last present; when it
    /// returns a capture generation, the composed pixels are read back and
    /// returned with that generation.
    fn present(
        &mut self,
        frame: &PresentFrame<'_>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> Option<PresentedFrame>;

    /// Present the same frame, optionally registering the qualified restore on
    /// this acquisition only. An unsupported display presents normally.
    fn present_with_restore_request(
        &mut self,
        frame: &PresentFrame<'_>,
        _request: Option<ShipSpinInvocation>,
        capture: &mut dyn FnMut(u64, &[PresentationSample]) -> Option<u64>,
    ) -> (Option<PresentedFrame>, Option<RestoreArmed>) {
        (self.present(frame, capture), None)
    }

    /// Drain owned receipts against the live display gate, without presenting
    /// or calling back into the renderer.
    fn service_restore_delivery(&mut self, _armed: RestoreArmed) -> RestoreDeliveryStatus {
        RestoreDeliveryStatus::Pending
    }

    /// Notify the display of a possible surface change, without drawing or
    /// reconfiguring. A display acts only on events for its own window.
    fn window_surface_changed(&mut self, _change: WindowSurfaceChange) {}

    /// Retire only the matching restore dispatch, without presenting, draining
    /// its mailbox, or changing the surface epoch. Unsupported displays do nothing.
    fn retire_restore_delivery(&mut self, _invocation: ShipSpinInvocation) {}

    /// Record a diagnostic sample for the next present (window and display
    /// events, reconfiguration).
    fn record(&mut self, sample: PresentationSample);

    /// The window's owned `WindowToken`, OS window number and client bounds
    /// `(x, y, width, height)` for native-window proof; `show` raises the
    /// window first. The OS window number is the platform's native evidence
    /// identity (for example the macOS NSWindow number), not a token.
    #[cfg(feature = "debug-process")]
    fn native_window(&mut self, show: bool) -> NativeWindowInfo;

    /// The output-sized pixels of the last successful final pass, bound to
    /// the committed generation, for proof builds. Unsupported displays
    /// return `None`.
    #[cfg(feature = "debug-process")]
    fn read_back_output(&mut self) -> Option<OutputReadback> {
        None
    }

    /// Show later frames with `gamma`; `false` when it cannot be applied.
    fn set_gamma(&mut self, _gamma: f32) -> bool {
        false
    }

    /// Keep the game's shape in later frames, or stretch it over the window.
    fn set_keep_aspect(&mut self, _keep: bool) {}

    /// Apply a new video mode (fullscreen flag and window size).
    fn reconfigure(&mut self, flags: i32, width: i32, height: i32) -> Result<(), String>;
}
