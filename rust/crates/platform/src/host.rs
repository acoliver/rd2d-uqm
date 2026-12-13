//! The process platforms: the OS one and the replay one, which shares the OS
//! display, files and threads but runs on the replay clock and silent audio.

use std::sync::Arc;

use super::rodio_device::ClipPort;
use super::system::{OsDisk, OsSystem};
use crate::sdl::{input, SdlDisplay};
use uqm_engine::callback::Dispatch;
use uqm_engine::host::clock::{Clock, RealClock, ReplayClock};
use uqm_engine::host::{
    AudioMode, AudioOutput, AudioPort, Display, Files, FillAudio, HostEvent, Net, Platform, System,
};
use uqm_engine::sound::audio_device::ReplayAudioPort;

fn open_display(
    flags: i32,
    position: Option<(i32, i32)>,
    width: i32,
    height: i32,
) -> Result<Box<dyn Display>, String> {
    #[cfg(feature = "rd2d")]
    if std::env::var_os("UQM_RD2D").is_some() {
        // The RD path is an explicit opt-in and never falls back: a failed
        // startup is a visible error, not a silent swap to stock SDL.
        return Ok(Box::new(crate::sdl::RdDisplay::open(
            flags, position, width, height,
        )?));
    }
    Ok(Box::new(SdlDisplay::open(flags, position, width, height)?))
}

struct OsPlatform {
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
        input::poll()
    }
    fn set_text_input(&self, on: bool) {
        input::set_text_input(on);
    }
    fn audio_output(&self, fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
        super::audio_output::start(self.clips.mode(), fill)
    }
    fn joysticks(&self) -> Result<Box<dyn uqm_engine::host::Joysticks>, String> {
        crate::sdl::joystick::start()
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
        open_display(flags, position, width, height)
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
    /// A replay has no window system: its input is the script's.
    fn poll_input(&self) -> Vec<HostEvent> {
        Vec::new()
    }
    fn set_text_input(&self, _on: bool) {}
    /// The replay mixes for its trace; nothing plays.
    fn audio_output(&self, _fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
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
        open_display(flags, position, width, height)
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
            clock: RealClock,
            clips: ClipPort::new(audio),
            dispatch: Dispatch::new(),
            system: OsSystem::new(),
        })
    }
}
