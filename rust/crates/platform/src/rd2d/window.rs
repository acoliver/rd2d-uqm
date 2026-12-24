//! The window `RdDisplay::open` presents to: its attributes.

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
