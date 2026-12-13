//! The winit lifecycle owner for the RD presenter: one process event loop on
//! the main thread, the platform window-token counter and the macOS
//! window-number lookup for native proof.
//!
//! The event loop is created lazily on first use and reused for the process
//! lifetime, including session retry. The winit event loop is `!Send`, so it
//! lives in thread-local owner state, never inside the `Send + Sync` platform
//! object.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use winit::event_loop::EventLoop;

use super::WinitWindow;

/// The platform window-token counter. Tokens are opaque engine identities,
/// never OS or winit ids.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Allocate the next owned window token.
pub(crate) fn next_window_token() -> uqm_engine::host::WindowToken {
    let value = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    uqm_engine::host::WindowToken(value)
}

thread_local! {
    /// The owned window token of the live RD display, set on open so the
    /// pump can attribute surface changes to the right window. Zero before
    /// any display opens.
    static CURRENT_TOKEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Record the owned window token of the live RD display.
pub(crate) fn set_current_window_token(token: uqm_engine::host::WindowToken) {
    CURRENT_TOKEN.with(|cell| cell.set(token.0));
}

/// The owned window token of the live RD display, for pump attribution.
fn current_window_token() -> uqm_engine::host::WindowToken {
    CURRENT_TOKEN.with(|cell| uqm_engine::host::WindowToken(cell.get()))
}

thread_local! {
    /// The process event loop, created on the main thread on first use.
    static EVENT_LOOP: RefCell<Option<EventLoop<()>>> = const { RefCell::new(None) };
}

/// Run `f` with the process event loop, creating it on the main thread on
/// first use. winit allows one event loop per process; a later call reuses it.
pub fn with_event_loop<T>(
    f: impl FnOnce(&mut EventLoop<()>) -> Result<T, String>,
) -> Result<T, String> {
    EVENT_LOOP.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.is_none() {
            *borrow = Some(
                EventLoop::<()>::with_user_event()
                    .build()
                    .map_err(|e| format!("event loop creation failed: {e}"))?,
            );
        }
        let loop_ = borrow
            .as_mut()
            .ok_or_else(|| "event loop not initialised".to_string())?;
        f(loop_)
    })
}

/// Pump pending window-system events without blocking, translating them
/// into the engine's `HostEvent` stream. Called at the existing poll
/// boundaries; a nonblocking timeout keeps the game loop responsive.
///
/// This is the temporary keyboard/close translation. Chunk 2's `InputAdapter`
/// replaces it; until then it covers the keys the menu and utility paths read
/// plus window close, resize and surface changes.
pub(crate) fn pump_app_events() -> Vec<uqm_engine::host::HostEvent> {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let mut handler = PumpHandler::default();
    let _ = with_event_loop(|loop_| {
        loop_.pump_app_events(Some(std::time::Duration::ZERO), &mut handler);
        Ok(())
    });
    handler.drain()
}

/// The winit application handler that collects translated window events.
#[derive(Default)]
struct PumpHandler {
    events: Vec<uqm_engine::host::HostEvent>,
}

impl PumpHandler {
    fn drain(&mut self) -> Vec<uqm_engine::host::HostEvent> {
        std::mem::take(&mut self.events)
    }
}

impl winit::application::ApplicationHandler for PumpHandler {
    fn resumed(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {}

    fn window_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        use uqm_engine::host::{HostEvent, WindowSurfaceChange, WindowSurfaceChangeReason};
        match event {
            winit::event::WindowEvent::CloseRequested => {
                self.events.push(HostEvent::Quit);
            }
            winit::event::WindowEvent::Resized(size) => {
                self.events.push(HostEvent::Window {
                    detail: format!("Resized({},{})", size.width, size.height),
                    exposed: false,
                    surface_change: Some(WindowSurfaceChange {
                        window_id: current_window_token(),
                        reason: WindowSurfaceChangeReason::Resized,
                    }),
                });
            }
            winit::event::WindowEvent::KeyboardInput {
                event: key,
                is_synthetic: false,
                ..
            } => {
                let down = matches!(key.state, winit::event::ElementState::Pressed);
                let repeat = key.repeat;
                let key = translate_key(&key);
                if down {
                    self.events.push(HostEvent::KeyDown {
                        key,
                        numlock: false,
                        repeat,
                    });
                } else {
                    self.events.push(HostEvent::KeyUp {
                        key,
                        numlock: false,
                    });
                }
            }
            _ => {}
        }
    }
}

/// Translate a winit key event into the engine's SDL2 keycode space.
/// Temporary until chunk 2's InputAdapter lands.
fn translate_key(key: &winit::event::KeyEvent) -> i32 {
    use winit::keyboard::{Key, NamedKey};
    match &key.logical_key {
        Key::Character(text) => {
            let lower = text.to_lowercase();
            let mut chars = lower.chars();
            chars.next().unwrap_or(' ') as i32
        }
        Key::Named(named) => match named {
            NamedKey::Escape => 27,
            NamedKey::Enter => 13,
            NamedKey::Tab => 9,
            NamedKey::Backspace => 8,
            NamedKey::Space => 32,
            NamedKey::Delete => 127,
            _ => 0,
        },
        _ => 0,
    }
}

#[cfg(all(feature = "debug-process", target_os = "macos"))]
/// The macOS NSWindow number for the winit window, for native-window proof.
pub(crate) fn macos_window_number(window: &WinitWindow) -> Result<u32, String> {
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

#[cfg(all(not(feature = "debug-process"), target_os = "macos"))]
#[allow(dead_code)]
pub(crate) fn macos_window_number(_window: &WinitWindow) -> Result<u32, String> {
    Ok(0)
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
pub(crate) fn macos_window_number(_window: &WinitWindow) -> Result<u32, String> {
    Ok(0)
}
