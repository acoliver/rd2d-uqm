//! The process platforms: the OS one and the replay one, which shares the OS
//! files and threads but runs on the replay clock, silent audio and the
//! headless display. The OS platform can also be built with the headless
//! display, the explicit no-window policy for scripted runs that are not
//! native evidence.

use std::sync::Arc;

use super::rodio_device::ClipPort;
use super::system::{OsDisk, OsSystem};
use crate::headless::HeadlessDisplay;
use crate::rd2d::RdDisplay;
use uqm_engine::callback::Dispatch;
use uqm_engine::host::clock::{Clock, RealClock, ReplayClock};
use uqm_engine::host::{
    AudioMode, AudioOutput, AudioPort, Display, Files, FillAudio, HostEvent, Net, Platform, System,
};
use uqm_engine::sound::audio_device::ReplayAudioPort;

/// Whether a process platform opens a window or composes frames in memory.
/// Headless is only ever chosen for a replay or by an explicit scripted-run
/// launch option, never as an interactive renderer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DisplayPolicy {
    Window,
    Headless,
}

/// A headless run has no joystick hardware to enumerate.
struct NoDevices;

impl uqm_engine::host::Joysticks for NoDevices {
    fn names(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn open(&self, index: u32) -> Result<Box<dyn uqm_engine::host::JoystickDevice>, String> {
        Err(format!("joystick {index} is unavailable"))
    }
}

fn open_display(
    policy: DisplayPolicy,
    flags: i32,
    position: Option<(i32, i32)>,
    width: i32,
    height: i32,
) -> Result<Box<dyn Display>, String> {
    if policy == DisplayPolicy::Headless {
        return Ok(Box::new(HeadlessDisplay::open(width, height)?));
    }
    // RD is the only desktop presenter; there is no renderer selection and
    // no fallback. A failed startup is a visible error.
    crate::rd2d::host::with_event_loop(
        position.is_some(),
        |event_loop| -> Result<Box<dyn Display>, String> {
            Ok(Box::new(RdDisplay::open(
                event_loop, flags, position, width, height,
            )?))
        },
    )
}

struct OsPlatform {
    display: DisplayPolicy,
    clock: RealClock,
    clips: ClipPort,
    dispatch: Dispatch,
    system: OsSystem,
}

impl Platform for OsPlatform {
    fn clock(&self) -> &dyn Clock {
        &self.clock
    }
    fn audio(&self) -> &dyn AudioPort {
        self.clips.port()
    }
    fn audio_mode(&self) -> AudioMode {
        self.clips.mode()
    }
    fn dispatch(&self) -> &Dispatch {
        &self.dispatch
    }
    fn poll_input(&self) -> Vec<HostEvent> {
        match self.display {
            DisplayPolicy::Window => crate::rd2d::host::pump_app_events(),
            DisplayPolicy::Headless => Vec::new(),
        }
    }
    fn set_text_input(&self, on: bool) {
        if self.display == DisplayPolicy::Window {
            crate::rd2d::host::set_text_input(on);
        }
    }
    fn output_rate(&self, wanted: u32) -> u32 {
        super::audio_output::output_rate(self.clips.mode(), wanted)
    }
    fn audio_output(&self, rate: u32, fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
        super::audio_output::start(self.clips.mode(), rate, fill)
    }
    fn joysticks(&self) -> Result<Box<dyn uqm_engine::host::Joysticks>, String> {
        match self.display {
            DisplayPolicy::Window => crate::rd2d::joystick::joysticks(),
            DisplayPolicy::Headless => Ok(Box::new(NoDevices)),
        }
    }
    fn system(&self) -> &dyn System {
        &self.system
    }
    fn net(&self) -> Box<dyn Net> {
        Box::new(crate::net::NativeNet::default())
    }
    fn disk(&self) -> Arc<dyn Files + Send + Sync> {
        Arc::new(OsDisk)
    }
    fn open_display(
        &self,
        flags: i32,
        position: Option<(i32, i32)>,
        width: i32,
        height: i32,
    ) -> Result<Box<dyn Display>, String> {
        open_display(self.display, flags, position, width, height)
    }
}

struct ReplayPlatform {
    clock: Arc<ReplayClock>,
    audio: ReplayAudioPort,
    dispatch: Dispatch,
    system: OsSystem,
}

impl Platform for ReplayPlatform {
    fn clock(&self) -> &dyn Clock {
        &*self.clock
    }
    fn audio(&self) -> &dyn AudioPort {
        &self.audio
    }
    fn dispatch(&self) -> &Dispatch {
        &self.dispatch
    }
    fn audio_mode(&self) -> AudioMode {
        AudioMode::Silent
    }
    /// A replay has no window system: its input is the script's and its
    /// display is headless.
    fn poll_input(&self) -> Vec<HostEvent> {
        Vec::new()
    }
    fn set_text_input(&self, _on: bool) {}
    /// The replay mixes for its trace; nothing plays.
    fn audio_output(&self, _rate: u32, _fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
        None
    }
    fn system(&self) -> &dyn System {
        &self.system
    }
    fn net(&self) -> Box<dyn Net> {
        Box::new(crate::net::NativeNet::default())
    }
    fn disk(&self) -> Arc<dyn Files + Send + Sync> {
        Arc::new(OsDisk)
    }
    fn open_display(
        &self,
        flags: i32,
        position: Option<(i32, i32)>,
        width: i32,
        height: i32,
    ) -> Result<Box<dyn Display>, String> {
        open_display(DisplayPolicy::Headless, flags, position, width, height)
    }
}

/// Build the process platform: the replay clock and audio for a replay, the
/// OS clock and the sound device otherwise.
pub fn new(replay: bool) -> Box<dyn Platform> {
    new_with(replay, AudioMode::Device)
}

/// Build the process platform with an explicit audio selection. A replay is
/// always silent; a live run with `AudioMode::Silent` opens no sound device.
pub fn new_with(replay: bool, audio: AudioMode) -> Box<dyn Platform> {
    build(replay, audio, DisplayPolicy::Window)
}

/// Build the process platform for a scripted run that is not native
/// evidence: no window and no window-system input. A replay is headless
/// already; a live run keeps the OS clock and audio.
pub fn new_headless_with(replay: bool, audio: AudioMode) -> Box<dyn Platform> {
    build(replay, audio, DisplayPolicy::Headless)
}

fn build(replay: bool, audio: AudioMode, display: DisplayPolicy) -> Box<dyn Platform> {
    if replay {
        let clock = Arc::new(ReplayClock::default());
        Box::new(ReplayPlatform {
            audio: ReplayAudioPort::new(clock.clone()),
            clock,
            dispatch: Dispatch::new(),
            system: OsSystem::new(),
        })
    } else {
        Box::new(OsPlatform {
            display,
            clock: RealClock,
            clips: ClipPort::new(audio),
            dispatch: Dispatch::new(),
            system: OsSystem::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::host::PresentFrame;

    #[test]
    fn replay_and_headless_platforms_open_no_window_and_read_no_input() {
        for (name, platform) in [
            ("replay", new(true)),
            (
                "headless replay",
                new_headless_with(true, AudioMode::Device),
            ),
            ("headless live", new_headless_with(false, AudioMode::Device)),
        ] {
            let mut display = platform
                .open_display(0, None, 320, 240)
                .unwrap_or_else(|error| panic!("{name} display: {error}"));
            let frame = PresentFrame {
                force_redraw: 0,
                transition: 0,
                fade: 0,
                layers: Vec::new(),
            };
            let captured = display
                .present(&frame, &mut |_, _| Some(3))
                .unwrap_or_else(|| panic!("{name} captured no frame"));
            assert_eq!(
                (captured.generation, captured.width, captured.height),
                (3, 320, 240)
            );
            assert!(platform.poll_input().is_empty(), "{name}");
            let devices = platform
                .joysticks()
                .unwrap_or_else(|_| panic!("{name} joysticks"));
            assert_eq!(devices.names(), Ok(Vec::new()), "{name}");
        }
    }
}
