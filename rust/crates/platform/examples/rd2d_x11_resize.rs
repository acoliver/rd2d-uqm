//! Check logical GPU readback and winit window continuity across an X11 resize.
//!
//! Requires `UQM_RD2D_GPU_CAPTURE=1` externally. Requests generation 100 on the
//! last present before resize and generation 200 on the first present after
//! resize, asserts the exact returned generations and that GPU readback bytes
//! differ, then verifies exact client sizes 640x480 and 960x720 with the same
//! SDL window id.
//!
//! The GPU readback is of the fixed logical composition texture (320x240 from
//! the engine graphics state), independent of the native window bounds.
//!
//! This proves logical GPU readback changed across resize, not native window
//! proof: the readback bytes come from the logical GPU texture, while the
//! window identity and client-size assertions come from the native winit X11
//! window. Nothing here captures the X11 screen itself.
//!
//! Linux X11 only: the example refuses to launch on any other platform, so
//! type-checking it elsewhere (for example on macOS) is safe.
//!
//! Run with:
//!   UQM_RD2D_GPU_CAPTURE=1 cargo run -p uqm-platform --features debug-process \
//!     --example rd2d_x11_resize

use uqm_engine::graphics::presented_frame::PresentedFrame;
use uqm_engine::graphics::state::{SCREEN_HEIGHT, SCREEN_WIDTH};
use uqm_engine::host::{Display, Layer, PresentFrame};
use uqm_platform::rd2d::RdDisplay;

/// The fixed logical composition texture size, matching the RD2D path's
/// `LOGICAL` constant derived from the engine graphics state.
const LOGICAL_WIDTH: u32 = SCREEN_WIDTH as u32;
const LOGICAL_HEIGHT: u32 = SCREEN_HEIGHT as u32;

fn solid(rgba: [u8; 4]) -> PresentFrame<'static> {
    PresentFrame {
        force_redraw: 1,
        transition: 0,
        fade: 255,
        layers: vec![Layer::Color { rgba }],
    }
}

/// Present `rgba`, requesting the given capture generation, or `None` to warm
/// up the capture path without a request.
fn present(
    display: &mut RdDisplay,
    rgba: [u8; 4],
    generation: Option<u64>,
) -> Option<PresentedFrame> {
    let frame = solid(rgba);
    let presented = display.present(&frame, &mut |_, _| generation);
    println!(
        "PHASE: present rgba={rgba:?} generation={generation:?} returned={}",
        presented.is_some()
    );
    presented
}

fn main() {
    if !cfg!(target_os = "linux") {
        eprintln!("rd2d_x11_resize requires Linux X11");
        std::process::exit(1);
    }
    // Verify GPU capture is externally enabled before proceeding.
    assert_eq!(
        std::env::var("UQM_RD2D_GPU_CAPTURE").ok().as_deref(),
        Some("1"),
        "UQM_RD2D_GPU_CAPTURE=1 is required for this proof"
    );

    println!("PHASE: open");
    let mut display = uqm_platform::rd2d::host::with_event_loop(false, |event_loop| {
        RdDisplay::open(event_loop, 0, None, 640, 480)
    })
    .unwrap_or_else(|error| panic!("RdDisplay::open: {error}"));

    println!("PHASE: before_resize_window_state");
    let (token_before, _os, bounds_before) = display.native_window(true);
    println!("PHASE: window_before token={token_before:?} bounds={bounds_before:?}");

    // Warm up the capture path without requesting a generation.
    present(&mut display, [200u8, 30, 30, 255], None);
    present(&mut display, [30, 200, 30, 255], None);

    // Request generation 100 on the last present before resize. Production
    // panics if this lands on a non-submitted frame, so no retry is needed.
    let before_capture = present(&mut display, [30, 30, 200, 255], Some(100))
        .unwrap_or_else(|| panic!("present before resize must return capture"));
    assert_eq!(before_capture.generation, 100);
    assert_eq!(before_capture.width, LOGICAL_WIDTH);
    assert_eq!(before_capture.height, LOGICAL_HEIGHT);
    assert!(!before_capture.rgba.is_empty());
    println!(
        "PHASE: before_capture generation={} bytes={}",
        before_capture.generation,
        before_capture.rgba.len()
    );

    println!("PHASE: reconfigure");
    display
        .reconfigure(0, 960, 720)
        .unwrap_or_else(|error| panic!("reconfigure to 960x720: {error}"));

    println!("PHASE: after_resize_window_state");
    let (token_after, _os, bounds_after) = display.native_window(false);
    println!("PHASE: window_after token={token_after:?} bounds={bounds_after:?}");

    // Request generation 200 on the first present after resize. A single
    // explicit request that fails fast; production panics for GPU capture on a
    // non-submitted frame, so no retry loop is used.
    let after_capture = present(&mut display, [200, 200, 30, 255], Some(200))
        .unwrap_or_else(|| panic!("first suitable present after resize must return capture"));
    assert_eq!(after_capture.generation, 200);
    assert_eq!(after_capture.width, LOGICAL_WIDTH);
    assert_eq!(after_capture.height, LOGICAL_HEIGHT);
    assert!(!after_capture.rgba.is_empty());
    println!(
        "PHASE: after_capture generation={} bytes={}",
        after_capture.generation,
        after_capture.rgba.len()
    );

    // Assert GPU readback bytes differ (different solid colors composed).
    assert_ne!(
        before_capture.rgba, after_capture.rgba,
        "GPU readback bytes must differ between different solid colors"
    );

    // Verify exact client dimensions before and after.
    present(&mut display, [30, 200, 200, 255], None);
    present(&mut display, [200u8, 30, 200, 255], None);

    assert_eq!(
        token_before, token_after,
        "resize must keep the same window token: {token_before:?} -> {token_after:?}"
    );
    assert_eq!(
        (bounds_before.2, bounds_before.3),
        (640, 480),
        "client size before resize must be 640x480: {bounds_before:?}"
    );
    assert_eq!(
        (bounds_after.2, bounds_after.3),
        (960, 720),
        "client size after resize must be 960x720: {bounds_after:?}"
    );

    // Explicitly drop display before returning success.
    drop(display);

    println!(
        "PHASE: resize_proof_passed token={token_after:?} {bounds_before:?} -> {bounds_after:?}"
    );
}
