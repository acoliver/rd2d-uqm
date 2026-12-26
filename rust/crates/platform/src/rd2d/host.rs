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
#[cfg(target_os = "macos")]
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

use super::input::InputAdapter;
use super::joystick::JoystickHost;
use super::WinitWindow;

#[cfg(any(target_os = "macos", test))]
fn activation_override(proof_window: bool) -> Option<bool> {
    proof_window.then_some(false)
}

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
    proof_window: bool,
    f: impl FnOnce(&mut EventLoop<()>) -> Result<T, String>,
) -> Result<T, String> {
    EVENT_LOOP.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.is_none() {
            let mut builder = EventLoop::<()>::with_user_event();
            #[cfg(target_os = "macos")]
            if let Some(ignore_other_apps) = activation_override(proof_window) {
                // winit asks macOS to activate the app at launch even when
                // this flag is false, and macOS can grant it. The Prohibited
                // policy keeps the game out of front.
                builder
                    .with_activation_policy(ActivationPolicy::Prohibited)
                    .with_activate_ignoring_other_apps(ignore_other_apps);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = proof_window;
            *borrow = Some(
                builder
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
/// into the engine's `HostEvent` stream: window close, resize and surface
/// changes are translated here; keyboard, text and mouse go through the
/// shared `InputAdapter`; joystick events come from the shared `JoystickHost`.
/// Called at the existing poll boundaries; a nonblocking timeout keeps the
/// game loop responsive.
pub(crate) fn pump_app_events() -> Vec<uqm_engine::host::HostEvent> {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let result: Result<Vec<uqm_engine::host::HostEvent>, String> = PUMP.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.is_none() {
            *borrow = Some(PumpHandler::new());
        }
        let handler = borrow
            .as_mut()
            .ok_or("pump handler unavailable")
            .map_err(String::from)?;
        with_event_loop(false, |loop_| {
            loop_.pump_app_events(Some(std::time::Duration::ZERO), handler);
            Ok(())
        })?;
        Ok(borrow.as_mut().ok_or("pump handler unavailable")?.drain())
    });
    result.unwrap_or_default()
}

/// One-shot window creation: the attributes and token going in, the created
/// window or the error coming out. A request is served from the first of
/// `resumed` or `about_to_wait` that a pump reaches, and only once, so a
/// second callback in the same pump sees no pending request.
struct PendingCreation<W> {
    pending: Option<PendingWindowCreation>,
    outcome: Option<Result<W, String>>,
}

struct PendingWindowCreation {
    attributes: winit::window::WindowAttributes,
    token: uqm_engine::host::WindowToken,
}

impl<W> PendingCreation<W> {
    fn new() -> Self {
        Self {
            pending: None,
            outcome: None,
        }
    }

    fn request(
        &mut self,
        attributes: winit::window::WindowAttributes,
        token: uqm_engine::host::WindowToken,
    ) {
        self.pending = Some(PendingWindowCreation { attributes, token });
        self.outcome = None;
    }

    /// Run the creation step for a pending request, if one is waiting.
    /// Returns whether a request was served. The current window token is
    /// set only after the step succeeds, so window events dispatched later
    /// in the same pump attribute to the new window.
    fn serve(
        &mut self,
        create: impl FnOnce(winit::window::WindowAttributes) -> Result<W, String>,
    ) -> bool {
        let Some(request) = self.pending.take() else {
            return false;
        };
        let outcome = create(request.attributes);
        if outcome.is_ok() {
            set_current_window_token(request.token);
        }
        self.outcome = Some(outcome);
        true
    }

    /// Drop a pending request and any served outcome, so a later pump cannot
    /// create a stray window and an unclaimed one closes.
    fn cancel(&mut self) {
        self.pending = None;
        self.outcome = None;
    }

    /// The served outcome, or an error when the pump returned without
    /// serving the request. An unserved request is cleared here.
    fn finish(&mut self) -> Result<W, String> {
        self.pending = None;
        self.outcome.take().unwrap_or_else(|| {
            Err("window creation pump returned without creating a window".to_string())
        })
    }
}

/// A pending window creation for the live pump handler.
type WindowCreationRequest = PendingCreation<std::sync::Arc<WinitWindow>>;

/// Create the window through one zero-timeout pump of the event loop given,
/// served from the first `resumed` or `about_to_wait` the pump reaches.
/// The token is allocated before the pump and becomes current inside the
/// handler as soon as creation succeeds. Returns the window and its token.
pub(crate) fn create_window_in_pump(
    event_loop: &mut EventLoop<()>,
    attributes: winit::window::WindowAttributes,
) -> Result<(std::sync::Arc<WinitWindow>, uqm_engine::host::WindowToken), String> {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let token = next_window_token();
    PUMP.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let handler = borrow.get_or_insert_with(PumpHandler::new);
        handler.creation.request(attributes, token);
        let status = event_loop.pump_app_events(Some(std::time::Duration::ZERO), handler);
        match status {
            winit::platform::pump_events::PumpStatus::Exit(code) => {
                handler.creation.cancel();
                Err(format!("window creation pump exited with status {code}"))
            }
            winit::platform::pump_events::PumpStatus::Continue => {
                handler.creation.finish().map(|window| (window, token))
            }
        }
    })
}

/// Pump until macOS reports the new proof window visible, for about two
/// seconds at most. macOS delivers that report through the event loop, so a
/// first frame drawn without pumping finds the window still occluded. A
/// window that stays covered is refused later, at its first captured frame.
pub(crate) fn wait_for_visible_window(event_loop: &mut EventLoop<()>) -> Result<(), String> {
    use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
    let visible = PUMP.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let handler = borrow.get_or_insert_with(PumpHandler::new);
        pump_until_visible(120, || {
            if handler.window_visible {
                return Ok(true);
            }
            let timeout = Some(std::time::Duration::from_millis(16));
            match event_loop.pump_app_events(timeout, handler) {
                PumpStatus::Exit(code) => {
                    Err(format!("window visibility pump exited with status {code}"))
                }
                PumpStatus::Continue => Ok(handler.window_visible),
            }
        })
    })?;
    if !visible {
        eprintln!("RD2D_INIT: the proof window was not reported visible");
    }
    Ok(())
}

/// Call `pump` until it reports a visible window, at most `attempts` times.
fn pump_until_visible(
    attempts: u32,
    mut pump: impl FnMut() -> Result<bool, String>,
) -> Result<bool, String> {
    for _ in 0..attempts {
        if pump()? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The winit application handler that collects translated window events.
/// One instance lives per thread for the process lifetime, so the input
/// adapter's held-key, text-mode and modifier state persists across pumps.
struct PumpHandler {
    events: Vec<uqm_engine::host::HostEvent>,
    adapter: InputAdapter,
    joysticks: JoystickHost,
    creation: WindowCreationRequest,
    /// Whether the window system last reported the window visible.
    window_visible: bool,
}

impl PumpHandler {
    /// Serve a pending window creation, if one is waiting. `resumed` fires
    /// only on the first pump and `about_to_wait` may not fire in it, so
    /// both reach this helper and the request serves once.
    fn serve_creation(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.creation.serve(|attributes| {
            event_loop
                .create_window(attributes)
                .map(std::sync::Arc::new)
                .map_err(|e| format!("window creation failed: {e}"))
        });
    }

    fn new() -> Self {
        let joysticks = match JoystickHost::gilrs() {
            Ok(host) => host,
            // gilrs failed to start for a reason other than "no backend";
            // the game still runs, without joysticks.
            Err(error) => {
                eprintln!("RD2D_JOYSTICK: unavailable: {error}");
                JoystickHost::gilrs_disabled()
            }
        };
        Self {
            events: Vec::new(),
            adapter: InputAdapter::new(),
            joysticks,
            creation: WindowCreationRequest::new(),
            window_visible: false,
        }
    }

    fn drain(&mut self) -> Vec<uqm_engine::host::HostEvent> {
        std::mem::take(&mut self.events)
    }
}

thread_local! {
    /// The process pump handler, created on the game thread on first use.
    static PUMP: RefCell<Option<PumpHandler>> = const { RefCell::new(None) };
}

impl winit::application::ApplicationHandler for PumpHandler {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.serve_creation(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.serve_creation(event_loop);
    }

    fn window_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        use uqm_engine::host::{HostEvent, WindowSurfaceChange, WindowSurfaceChangeReason};
        if let winit::event::WindowEvent::Occluded(occluded) = event {
            self.window_visible = !occluded;
        }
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
            ref other => {
                self.adapter.on_window_event(other, &mut self.events);
                self.joysticks.poll(&mut self.events);
            }
        }
    }
}

/// Mirror of `Platform::set_text_input` into the live adapter and its window.
pub(crate) fn set_text_input(on: bool) {
    PUMP.with(|slot| {
        let mut pump = slot.borrow_mut();
        let Some(handler) = pump.as_mut() else { return };
        CURRENT_WINDOW.with(|window| {
            let windows = window.borrow();
            let Some(window) = windows.as_ref() else {
                return;
            };
            handler.adapter.set_text_input(window, on);
        });
    });
}

thread_local! {
    /// The live RD window, set on open so text input can reach the IME.
    /// winit windows are `!Send`, so this stays on the game thread.
    static CURRENT_WINDOW: RefCell<Option<std::sync::Arc<WinitWindow>>> =
        const { RefCell::new(None) };
}

/// Record the live RD window for text input mirroring.
pub(crate) fn set_current_window(window: std::sync::Arc<WinitWindow>) {
    CURRENT_WINDOW.with(|slot| *slot.borrow_mut() = Some(window));
}

#[cfg(all(feature = "debug-process", target_os = "macos"))]
/// The macOS NSWindow number for the winit window, for native-window proof.
pub(crate) fn macos_window_number(window: &WinitWindow) -> Result<u32, String> {
    crate::macos::window_number::macos_window_number(window)
}

#[cfg(all(feature = "debug-process", not(target_os = "macos")))]
pub(crate) fn macos_window_number(_window: &WinitWindow) -> Result<u32, String> {
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::host::WindowToken;

    fn request_attributes() -> winit::window::WindowAttributes {
        winit::window::Window::default_attributes()
    }

    #[test]
    fn the_visibility_wait_stops_at_the_first_visible_report() {
        let mut calls = 0;
        let visible = super::pump_until_visible(5, || {
            calls += 1;
            Ok(calls == 3)
        });
        assert_eq!((visible, calls), (Ok(true), 3));
    }

    #[test]
    fn the_visibility_wait_gives_up_on_a_covered_window() {
        let mut calls = 0;
        let visible = super::pump_until_visible(5, || {
            calls += 1;
            Ok(false)
        });
        assert_eq!((visible, calls), (Ok(false), 5));
    }

    #[test]
    fn only_proof_windows_override_event_loop_activation() {
        assert_eq!(activation_override(false), None);
        assert_eq!(activation_override(true), Some(false));
    }

    #[test]
    fn serve_runs_once_when_both_callbacks_fire() {
        let mut request = PendingCreation::<&'static str>::new();
        request.request(request_attributes(), WindowToken(42));
        let mut calls = 0;
        assert!(request.serve(|_attributes| {
            calls += 1;
            Ok("window")
        }));
        assert!(!request.serve(|_attributes| {
            calls += 1;
            Ok("window")
        }));
        assert_eq!(calls, 1);
        assert_eq!(request.finish(), Ok("window"));
    }

    #[test]
    fn serve_without_request_runs_nothing() {
        let mut request = PendingCreation::<&'static str>::new();
        let mut calls = 0;
        assert!(!request.serve(|_attributes| {
            calls += 1;
            Ok("window")
        }));
        assert_eq!(calls, 0);
    }

    #[test]
    fn failure_leaves_current_token_unchanged() {
        set_current_window_token(WindowToken(77));
        let mut request = PendingCreation::<&'static str>::new();
        request.request(request_attributes(), WindowToken(42));
        let mut calls = 0;
        assert!(request.serve(|_attributes| {
            calls += 1;
            Err("boom".to_string())
        }));
        assert_eq!(request.finish(), Err("boom".to_string()));
        assert_eq!(current_window_token(), WindowToken(77));
        assert!(!request.serve(|_attributes| {
            calls += 1;
            Err("boom".to_string())
        }));
        assert_eq!(calls, 1);
    }

    #[test]
    fn success_sets_current_token_before_serve_returns() {
        set_current_window_token(WindowToken(55));
        let mut request = PendingCreation::<&'static str>::new();
        request.request(request_attributes(), WindowToken(42));
        let seen_during_creation = std::cell::Cell::new(u64::MAX);
        assert!(request.serve(|_attributes| {
            seen_during_creation.set(current_window_token().0);
            Ok("window")
        }));
        // The token is set after creation, not before it runs.
        assert_eq!(seen_during_creation.get(), 55);
        assert_eq!(current_window_token(), WindowToken(42));
        assert!(!request.serve(|_attributes| Ok("window")));
        assert_eq!(current_window_token(), WindowToken(42));
    }

    #[test]
    fn unserved_request_reports_an_error_and_is_cleared() {
        let mut request = PendingCreation::<&'static str>::new();
        request.request(request_attributes(), WindowToken(42));
        let error = request.finish().unwrap_err();
        assert!(error.contains("without creating"), "{error}");
        assert!(!request.serve(|_attributes| Ok("window")));
    }

    #[test]
    fn cancelling_drops_a_pending_request_and_an_unclaimed_window() {
        let window = std::rc::Rc::new(());
        let mut request = PendingCreation::<std::rc::Rc<()>>::new();
        request.request(request_attributes(), WindowToken(42));
        request.cancel();
        assert!(!request.serve(|_attributes| Ok(window.clone())));

        request.request(request_attributes(), WindowToken(42));
        assert!(request.serve(|_attributes| Ok(window.clone())));
        request.cancel();
        assert_eq!(std::rc::Rc::strong_count(&window), 1);
    }
}
