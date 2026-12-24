/// The macOS NSWindow number for the winit window, for native-window proof.
pub(crate) fn macos_window_number(window: &winit::window::Window) -> Result<u32, String> {
    use objc2_app_kit::NSView;
    use wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    let handle = window
        .window_handle()
        .map_err(|e| format!("window handle error: {e}"))?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return Err("expected an AppKit window handle".into());
    };
    // SAFETY: the NSView pointer comes from the live winit window and is
    // valid for the window's lifetime.
    let ns_view: &NSView = unsafe { &*(appkit.ns_view.as_ptr() as *const NSView) };
    let ns_window = ns_view
        .window()
        .ok_or_else(|| "the window has no NSWindow".to_string())?;
    Ok(ns_window.windowNumber() as u32)
}
