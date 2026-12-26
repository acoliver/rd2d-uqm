//! The window `RdDisplay::open` presents to: its attributes.

use super::WINDOW_TITLE;
use uqm_engine::graphics::state::GFXFLAGS_FULLSCREEN;

/// The window attributes for `flags` and the native proof placement:
/// title and clamped inner size, borderless inactive placement only when a
/// native position is given, and the startup fullscreen mode last.
pub(super) fn window_attributes(
    flags: i32,
    native_position: Option<(i32, i32)>,
    width: i32,
    height: i32,
) -> Result<winit::window::WindowAttributes, String> {
    let fullscreen = fullscreen_requested(native_position.is_some(), flags)?
        .then_some(winit::window::Fullscreen::Borderless(None));
    let mut attributes = winit::window::Window::default_attributes()
        .with_title(WINDOW_TITLE)
        .with_inner_size(requested_size(
            native_position.is_some(),
            width.max(1) as u32,
            height.max(1) as u32,
        ));
    if let Some((x, y)) = native_position {
        // A decorated client can exceed the work area once the menu bar
        // and Dock are included, and Cocoa then moves it on activation.
        // Proof placement is borderless and explicit.
        attributes = attributes
            .with_decorations(false)
            .with_active(false)
            .with_position(proof_position(x, y));
    }
    Ok(attributes.with_fullscreen(fullscreen))
}

/// Resolve the requested startup or reconfiguration mode before touching a
/// native window. Proof windows must remain windowed regardless of other flags.
pub(super) fn fullscreen_requested(proof_window: bool, flags: i32) -> Result<bool, String> {
    let fullscreen = flags & GFXFLAGS_FULLSCREEN != 0;
    if proof_window && fullscreen {
        return Err("fullscreen is unsupported for native proof windows".into());
    }
    Ok(fullscreen)
}

/// The inner size to request from winit. A proof window on macOS is sized in
/// points, because the observer matches it against the window server's list,
/// which is in points. Every other window is sized in pixels.
pub(super) fn requested_size(proof_window: bool, width: u32, height: u32) -> winit::dpi::Size {
    if proof_window && cfg!(target_os = "macos") {
        winit::dpi::LogicalSize::new(width, height).into()
    } else {
        winit::dpi::PhysicalSize::new(width, height).into()
    }
}

/// The proof position, in the same units as [`requested_size`].
fn proof_position(x: i32, y: i32) -> winit::dpi::Position {
    if cfg!(target_os = "macos") {
        winit::dpi::LogicalPosition::new(x, y).into()
    } else {
        winit::dpi::PhysicalPosition::new(x, y).into()
    }
}

/// The client bounds in the units of the platform's window list: points on
/// macOS, pixels elsewhere.
#[cfg(any(feature = "debug-process", test))]
pub(super) fn window_list_bounds(
    position: winit::dpi::PhysicalPosition<i32>,
    size: winit::dpi::PhysicalSize<u32>,
    scale_factor: f64,
) -> (i32, i32, u32, u32) {
    let scale = if cfg!(target_os = "macos") {
        scale_factor
    } else {
        1.0
    };
    let position = position.to_logical::<i32>(scale);
    let size = size.to_logical::<u32>(scale);
    (position.x, position.y, size.width, size.height)
}

#[cfg(test)]
mod tests {
    use super::{requested_size, window_attributes, window_list_bounds};
    use uqm_engine::graphics::state::GFXFLAGS_FULLSCREEN;
    use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};

    #[test]
    fn proof_window_attributes_are_inactive_and_normal_attributes_are_active() {
        assert!(!window_attributes(0, Some((0, 0)), 640, 480).unwrap().active);
        assert!(window_attributes(0, None, 640, 480).unwrap().active);
    }

    #[test]
    fn proof_window_rejects_fullscreen_at_startup() {
        for flags in [GFXFLAGS_FULLSCREEN, GFXFLAGS_FULLSCREEN | 0x100] {
            let error = window_attributes(flags, Some((80, 48)), 640, 480)
                .expect_err("proof window must stay windowed");
            assert_eq!(error, "fullscreen is unsupported for native proof windows");
        }
    }

    #[test]
    fn proof_windows_are_placed_in_window_list_units() {
        let attributes = window_attributes(0, Some((80, 48)), 1280, 960).unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(
                attributes.position,
                Some(LogicalPosition::new(80, 48).into())
            );
            assert_eq!(
                attributes.inner_size,
                Some(LogicalSize::new(1280, 960).into())
            );
        } else {
            assert_eq!(
                attributes.position,
                Some(PhysicalPosition::new(80, 48).into())
            );
            assert_eq!(
                attributes.inner_size,
                Some(PhysicalSize::new(1280, 960).into())
            );
        }
    }

    #[test]
    fn normal_windows_are_sized_in_pixels() {
        assert_eq!(
            requested_size(false, 1280, 960),
            PhysicalSize::new(1280, 960).into()
        );
    }

    #[test]
    fn reported_bounds_use_window_list_units() {
        let bounds = |scale| {
            window_list_bounds(
                PhysicalPosition::new(160, 96),
                PhysicalSize::new(2560, 1920),
                scale,
            )
        };
        assert_eq!(bounds(1.0), (160, 96, 2560, 1920));
        let scaled = if cfg!(target_os = "macos") {
            (80, 48, 1280, 960)
        } else {
            (160, 96, 2560, 1920)
        };
        assert_eq!(bounds(2.0), scaled);
    }
}
