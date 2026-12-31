//! Audio subsystem bring-up and tear-down: the Rust mixer and the stream
//! decoder thread owned by the audio heart.

use std::sync::Arc;

use crate::sound::mixer::{mixer_init, mixer_uninit, MixerFlags, MixerFormat, MixerQuality};

/// The player's quality in C's `audio_QUALITY_*` flags; medium unless high or low is set.
fn admitted_quality() -> MixerQuality {
    let flags = super::volume_globals::sound_options().flags;
    if flags & 1 != 0 {
        MixerQuality::High
    } else if flags & 4 != 0 {
        MixerQuality::Low
    } else {
        MixerQuality::Medium
    }
}

/// The output rate C `mixSDL_Init` asks for at each quality.
fn wanted_rate(quality: MixerQuality) -> u32 {
    match quality {
        MixerQuality::Low => 22050,
        MixerQuality::Medium | MixerQuality::High => 44100,
    }
}

/// Start the mixer in 16-bit stereo, in the admitted quality. Like C, it runs at
/// the rate the device gives, which can differ from the one asked for.
fn start_mixer(platform: &dyn crate::host::Platform) -> bool {
    let quality = admitted_quality();
    let frequency = platform.output_rate(wanted_rate(quality));
    let log = crate::logging::diagnostic;
    // The log keeps the C encoding: MIX_FORMAT_MAKE(2, 2) and the quality number.
    log(&format!(
        "RUST_MIXER_INIT: freq={frequency} format=0x202 quality={} flags=0",
        quality as u32
    ));
    log(&format!(
        "RUST_MIXER_INIT: decoded format={:?}",
        MixerFormat::Stereo16
    ));
    match mixer_init(frequency, MixerFormat::Stereo16, quality, MixerFlags::None) {
        Ok(()) => {
            log("RUST_MIXER_INIT: success");
            true
        }
        Err(error) => {
            log(&format!("RUST_MIXER_INIT: failed {error:?}"));
            false
        }
    }
}

/// Owns both audio backends, decoder work, voices and the mixer's storage.
pub struct AudioSession {
    state: Option<Arc<super::session::Playback>>,
    platform: &'static dyn crate::host::Platform,
}

/// Acquires an isolated playback session. Failed admission retires its acquired prefix.
pub fn init_audio(
    platform: &'static dyn crate::host::Platform,
) -> Result<AudioSession, super::types::AudioError> {
    let state = Arc::new(super::session::Playback::new());
    super::session::install(&state);
    let owner = AudioSession {
        state: Some(state),
        platform,
    };
    log::info!("initAudio: Using Rust mixer backend");
    if platform.audio_mode() == crate::host::AudioMode::Silent {
        log::info!("initAudio: silent selection, no output device is opened");
    }
    if !start_mixer(platform) {
        return Err(super::types::AudioError::NotInitialized);
    }
    super::stream::init_stream_decoder(platform)?;
    // C `initAudio`: the admitted scales reach every voice before anything plays.
    owner.effects().apply_scale();
    super::control::apply_speech_scale();
    super::music::set_music_volume(super::types::NORMAL_VOLUME);
    Ok(owner)
}

impl AudioSession {
    pub fn effects(&self) -> &super::sfx::Effects {
        &self
            .state
            .as_ref()
            .unwrap_or_else(|| panic!("effect playback outside its acquired session"))
            .sfx
    }

    pub fn finish(&mut self) -> Result<(), super::types::AudioError> {
        if self.state.is_none() {
            return Ok(());
        }
        crate::video::legacy::stop_player();
        let decoder = super::stream::uninit_stream_decoder();
        let clips = self
            .platform
            .audio()
            .shutdown()
            .map_err(super::types::AudioError::DecoderError);
        let mixer = mixer_uninit().map_err(super::types::AudioError::from);
        self.state = None;
        decoder.and(clips).and(mixer)
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            eprintln!("Audio session finalization failed: {error}");
        }
    }
}
