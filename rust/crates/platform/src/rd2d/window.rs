//! Window creation for `RdDisplay::open`, split out of `mod.rs`:
//! attribute construction, then the deprecated `EventLoop::create_window`
//! entry point. The attribute order, minimum size, borderless placement
//! and fullscreen-last rule are unchanged.

use super::{startup_fullscreen, WINDOW_TITLE};

/// The window attributes for `flags` and the native proof placement:
/// title and clamped inner size, borderless placement only when a native
/// position is given, and the startup fullscreen mode last.
pub(super) fn window_attributes(
    flags: i32,
    native_position: Option<(i32, i32)>,
    width: i32,
    height: i32,
) -> winit::window::WindowAttributes {
    let mut attributes = winit::window::Window::default_attributes()
        .with_title(WINDOW_TITLE)
        .with_inner_size(winit::dpi::PhysicalSize::new(
            width.max(1) as u32,
            height.max(1) as u32,
        ));
    if let Some((x, y)) = native_position {
        // A decorated client can exceed the work area once the menu bar
        // and Dock are included, and Cocoa then moves it on activation.
        // Proof placement is borderless and explicit.
        attributes = attributes
            .with_decorations(false)
            .with_position(winit::dpi::PhysicalPosition::new(x, y));
    }
    attributes.with_fullscreen(startup_fullscreen(flags))
}

/// Create the window on the event loop. The event loop's `create_window`
/// is deprecated in favour of `ActiveEventLoop::create_window`, which
/// needs a running loop; the presenter creates its window before the loop
/// runs, so use the `EventLoop` entry point and allow the deprecation
/// locally.
pub(super) fn create_window(
    event_loop: &winit::event_loop::EventLoop<()>,
    attributes: winit::window::WindowAttributes,
) -> Result<std::sync::Arc<super::WinitWindow>, String> {
    #[allow(deprecated)]
    let window = event_loop
        .create_window(attributes)
        .map_err(|e| format!("window creation failed: {e}"))?;
    Ok(std::sync::Arc::new(window))
}
