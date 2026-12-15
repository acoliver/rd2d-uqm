//! The OS sound device for whole PCM clips, through rodio. rodio's output
//! stream is not `Send`, so it lives on its own thread fed by a channel.
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;

use rodio::{OutputStream, Sink};

use std::sync::Arc;

use uqm_engine::host::clock::RealClock;
use uqm_engine::host::{AudioMode, AudioPort};
use uqm_engine::logging::diagnostic;
use uqm_engine::sound::audio_device::{AudioCommand, PcmClip, ReplayAudioPort};

pub struct RodioDevice {
    sender: Mutex<Option<Sender<AudioCommand>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// The process's OS sound device.
pub static RODIO: RodioDevice = RodioDevice {
    sender: Mutex::new(None),
    thread: Mutex::new(None),
};

/// The clip port the process selected: the OS device, or clip bookkeeping on
/// the real clock that opens nothing.
pub struct ClipPort {
    mode: AudioMode,
    silent: ReplayAudioPort,
}

impl ClipPort {
    pub fn new(mode: AudioMode) -> Self {
        Self {
            mode,
            silent: ReplayAudioPort::new(Arc::new(RealClock)),
        }
    }

    pub fn mode(&self) -> AudioMode {
        self.mode
    }

    pub fn port(&self) -> &dyn AudioPort {
        match self.mode {
            AudioMode::Device => &RODIO,
            AudioMode::Silent => &self.silent,
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl AudioPort for RodioDevice {
    fn start(&self) -> bool {
        diagnostic("RUST_AUDIO_INIT: starting rodio audio system");
        let mut sender = locked(&self.sender);
        if sender.is_some() {
            diagnostic("RUST_AUDIO_INIT: already initialized");
            return true;
        }
        let (tx, rx) = mpsc::channel();
        let thread = match std::thread::Builder::new()
            .name("rodio audio".into())
            .spawn(move || device_thread(rx))
        {
            Ok(thread) => thread,
            Err(error) => {
                diagnostic(&format!("RUST_AUDIO_INIT: no audio thread: {error}"));
                return false;
            }
        };
        *sender = Some(tx);
        *locked(&self.thread) = Some(thread);
        diagnostic("RUST_AUDIO_INIT: success");
        true
    }

    fn send(&self, command: AudioCommand) -> bool {
        locked(&self.sender)
            .as_ref()
            .is_some_and(|sender| sender.send(command).is_ok())
    }

    fn shutdown(&self) -> Result<(), String> {
        self.send(AudioCommand::Shutdown);
        // Dropping the sender also ends a thread that is waiting for commands.
        *locked(&self.sender) = None;
        if let Some(handle) = locked(&self.thread).take() {
            handle
                .join()
                .map_err(|_| "movie audio worker panicked".to_owned())?;
        }
        Ok(())
    }
}

/// Serve commands until shutdown. Without an output device every clip gets
/// handle 0 and nothing reports playing.
fn device_thread(commands: Receiver<AudioCommand>) {
    diagnostic("RUST_AUDIO_THREAD: starting");
    let stream = match OutputStream::try_default() {
        Ok(stream) => {
            diagnostic("RUST_AUDIO_THREAD: output stream opened");
            Some(stream)
        }
        Err(error) => {
            diagnostic(&format!(
                "RUST_AUDIO_THREAD: failed to open output - {error}"
            ));
            None
        }
    };
    let output = stream.as_ref().map(|(_, output)| output);
    let mut sinks = HashMap::<u32, Sink>::new();
    let mut next_handle = 0u32;
    while let Ok(command) = commands.recv() {
        match command {
            AudioCommand::Play(clip, reply) => {
                let handle = match output.and_then(|output| play(output, clip)) {
                    Some(sink) => {
                        next_handle = next_handle.wrapping_add(1).max(1);
                        sinks.insert(next_handle, sink);
                        next_handle
                    }
                    None => 0,
                };
                let _ = reply.send(handle);
            }
            AudioCommand::Stop(handle) => {
                if let Some(sink) = sinks.remove(&handle) {
                    sink.stop();
                }
            }
            AudioCommand::IsPlaying(handle, reply) => {
                let _ = reply.send(sinks.get(&handle).is_some_and(|sink| !sink.empty()));
            }
            AudioCommand::Shutdown => break,
        }
    }
    for (_, sink) in sinks {
        sink.stop();
    }
    diagnostic("RUST_AUDIO_THREAD: stopped");
}

fn play(output: &rodio::OutputStreamHandle, clip: PcmClip) -> Option<Sink> {
    let sink = match Sink::try_new(output) {
        Ok(sink) => sink,
        Err(error) => {
            diagnostic(&format!("RUST_AUDIO: failed to create sink: {error}"));
            return None;
        }
    };
    let source = rodio::buffer::SamplesBuffer::new(clip.channels, clip.sample_rate, clip.samples);
    if clip.looping {
        sink.append(rodio::Source::repeat_infinite(source));
    } else {
        sink.append(source);
    }
    sink.play();
    Some(sink)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_plays_reports_and_stops_clips_and_shuts_down_once() {
        let device = RodioDevice {
            sender: Mutex::new(None),
            thread: Mutex::new(None),
        };
        assert!(
            !device.send(AudioCommand::Stop(1)),
            "nothing runs before start"
        );
        assert!(device.start());
        assert!(device.start(), "a second start keeps the running thread");
        let (reply, handle) = mpsc::channel();
        let clip = PcmClip::from_bytes(&[0; 400], 8000, 1, 16, false)
            .unwrap_or_else(|| panic!("silent clip"));
        assert!(device.send(AudioCommand::Play(clip, reply)));
        let handle = handle
            .recv()
            .unwrap_or_else(|error| panic!("play reply: {error}"));
        let (reply, playing) = mpsc::channel();
        assert!(device.send(AudioCommand::IsPlaying(handle, reply)));
        let playing = playing
            .recv()
            .unwrap_or_else(|error| panic!("query reply: {error}"));
        assert!(
            handle != 0 || !playing,
            "a clip without a device never plays"
        );
        assert!(device.send(AudioCommand::Stop(handle)));
        device.shutdown().unwrap();
        assert!(
            !device.send(AudioCommand::Stop(handle)),
            "nothing runs after shutdown"
        );
    }
    #[test]
    fn the_silent_selection_plays_clips_on_the_clock_without_starting_the_device() {
        crate::install_once_for_tests();
        let clips = ClipPort::new(AudioMode::Silent);
        let port = clips.port();
        assert!(port.start());
        let (reply, handle) = mpsc::channel();
        let clip = PcmClip::from_bytes(&[0; 32000], 8000, 1, 16, false)
            .unwrap_or_else(|| panic!("two second clip"));
        assert!(port.send(AudioCommand::Play(clip, reply)));
        let handle = handle
            .recv()
            .unwrap_or_else(|error| panic!("play reply: {error}"));
        assert_ne!(handle, 0, "a silent run still tracks the clip");
        let (reply, playing) = mpsc::channel();
        assert!(port.send(AudioCommand::IsPlaying(handle, reply)));
        assert!(
            playing.recv().unwrap_or(false),
            "the clip is playing for its length"
        );
        assert!(port.send(AudioCommand::Stop(handle)));
        let (reply, playing) = mpsc::channel();
        assert!(port.send(AudioCommand::IsPlaying(handle, reply)));
        assert!(!playing.recv().unwrap_or(true));
        port.shutdown().unwrap();
        assert!(
            locked(&RODIO.sender).is_none(),
            "the OS device never started"
        );
        assert!(locked(&RODIO.thread).is_none());
        assert_eq!(ClipPort::new(AudioMode::Device).mode(), AudioMode::Device);
    }

    #[test]
    fn a_silent_clip_finishes_when_its_duration_elapses_on_the_clock() {
        crate::install_once_for_tests();
        let clips = ClipPort::new(AudioMode::Silent);
        let port = clips.port();
        assert!(port.start());
        let (reply, handle) = mpsc::channel();
        // 3200 bytes of 16 bit mono at 8 kHz last 0.2 seconds.
        let clip = PcmClip::from_bytes(&[0; 3200], 8000, 1, 16, false)
            .unwrap_or_else(|| panic!("short clip"));
        assert!(port.send(AudioCommand::Play(clip, reply)));
        let handle = handle.recv().unwrap_or(0);
        let is_playing = |port: &dyn uqm_engine::host::AudioPort| {
            let (reply, playing) = mpsc::channel();
            assert!(port.send(AudioCommand::IsPlaying(handle, reply)));
            playing.recv().unwrap_or(true)
        };
        assert!(is_playing(port));
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!is_playing(port), "the clip ended without a device");
        port.shutdown().unwrap();
    }

    #[test]
    fn a_panicked_audio_worker_is_reported_and_can_be_restarted() {
        let device = RodioDevice {
            sender: Mutex::new(None),
            thread: Mutex::new(Some(std::thread::spawn(|| panic!("audio worker fault")))),
        };
        assert!(device.shutdown().unwrap_err().contains("panicked"));
        assert!(locked(&device.thread).is_none());
        assert!(device.start());
        device.shutdown().unwrap();
    }
}
