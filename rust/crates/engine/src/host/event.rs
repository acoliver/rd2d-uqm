//! What the window system reports to the engine, in the engine's terms.

/// Window-scoped notifications that can invalidate a presentation surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowSurfaceChangeReason {
    Resized,
    SizeChanged,
    DisplayChanged,
}

/// A surface change reported for a specific window, not a physical display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSurfaceChange {
    pub window_id: u32,
    pub reason: WindowSurfaceChangeReason,
}

/// One event from the platform's queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEvent {
    /// A key went down; `repeat` marks the auto-repeat of a held key.
    KeyDown {
        key: i32,
        numlock: bool,
        repeat: bool,
    },
    KeyUp {
        key: i32,
        numlock: bool,
    },
    /// Text typed while character mode is on.
    TextInput(String),
    MouseButton {
        down: bool,
    },
    JoyAdded {
        index: u32,
    },
    JoyRemoved {
        instance: u32,
    },
    JoyAxis {
        port: u32,
        axis: i32,
        value: i16,
    },
    JoyHat {
        port: u32,
        hat: i32,
        state: u8,
    },
    JoyButton {
        port: u32,
        button: i32,
        down: bool,
    },
    /// The user asked to close the game.
    Quit,
    /// A window or display change; `detail` is the platform's description,
    /// recorded as a presentation diagnostic, and `exposed` asks for a redraw.
    Window {
        detail: String,
        exposed: bool,
        surface_change: Option<WindowSurfaceChange>,
    },
}
