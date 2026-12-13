//! The SDL2 display: window, renderer and event pump.
mod display;
#[cfg(feature = "rd2d")]
pub mod rd2d;
pub mod input;
#[cfg(all(feature = "debug-process", target_os = "macos"))]
mod macos;

pub use display::SdlDisplay;
#[cfg(feature = "rd2d")]
pub use rd2d::RdDisplay;

pub(crate) mod joystick;
