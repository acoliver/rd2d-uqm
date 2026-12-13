//! The SDL2 joystick path, retained until chunk 2's InputAdapter replaces it.
//! The SDL display, event pump and Metal/Xlib surface code are gone: RD on a
//! winit window is the only desktop presenter.

pub(crate) mod joystick;
