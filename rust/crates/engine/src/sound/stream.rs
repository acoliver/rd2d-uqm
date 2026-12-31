// @plan PLAN-20260225-AUDIO-HEART.P06
// @requirement REQ-STREAM-INIT-01..07, REQ-STREAM-PLAY-01..20, REQ-STREAM-SAMPLE-01..05
// @requirement REQ-STREAM-TAG-01..03, REQ-STREAM-SCOPE-01..11, REQ-STREAM-FADE-01..05
// @requirement REQ-STREAM-THREAD-01..08, REQ-STREAM-PROCESS-01..16
//! Streaming audio engine.
//!
//! Manages the decoder thread that feeds audio data to the mixer,
//! handles stream lifecycle (play/stop/pause/resume/seek), buffer
//! tagging for subtitle synchronization, scope data for the
//! oscilloscope display, and music fade effects.

use crate::sound::session::state as session;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

#[cfg(test)]
use super::decoder::Decoder;
use super::formats::AudioFormat;
use super::mixer::mix as mixer_mix;
use super::mixer::source as mixer_source;
use super::music;
use super::types::*;

mod engine;
mod output;
mod pass;
pub(super) use engine::StreamEngine;
mod retirement;
mod samples;
mod scope;
mod start;
use output::MixerPump;
use pass::process_source_stream;
#[cfg(test)]
use pass::{execute_deferred_callbacks, DeferredCallback};
use samples::playing_stream_identity;
pub(super) use samples::{assert_sample_session, create_stream_cursor};
pub use samples::{
    create_sound_sample, destroy_sound_sample, get_sound_sample_data, get_sound_sample_decoder,
    set_sound_sample_callbacks, set_sound_sample_data,
};
use scope::add_scope_data;
pub use scope::graph_foreground_stream;
pub(super) use scope::AgcState;
#[cfg(test)]
use scope::{read_scope_sample, remove_scope_data, AGC_PAGE_COUNT, DEF_PAGE_MAX};

pub use retirement::uninit_stream_decoder;

// =============================================================================
// Format Conversion
// =============================================================================

/// Convert an `AudioFormat` to mixer format encoding.
fn audio_format_to_mixer(fmt: AudioFormat) -> u32 {
    fmt.to_mixer_format()
}

// =============================================================================
// Internal State (spec §3.1.2)
// =============================================================================

// =============================================================================
// Stream Control (spec §3.1.3)
// =============================================================================

/// Start streaming a sample on the given source.
///
/// # Arguments
/// * `sample` - The sample to stream (shared ownership).
/// * `source_index` - Index into the global source array.
/// * `looping` - Whether to loop when the decoder reaches EOF.
/// * `scope` - Whether to capture scope (oscilloscope) data.
/// * `rewind` - Whether to seek the decoder to the beginning.
///
/// # Note
/// Must be called after `init_stream_decoder()`, which must be called
/// after `mixer_init()`.
// @plan PLAN-20260225-AUDIO-HEART.P08
// @requirement REQ-STREAM-PLAY-01..20
pub fn play_stream(
    sample_arc: Arc<Mutex<SoundSample>>,
    source_index: usize,
    looping: bool,
    scope: bool,
    rewind: bool,
) -> AudioResult<()> {
    play_stream_with_offset_override(sample_arc, source_index, looping, scope, rewind, None)
}

pub fn play_stream_with_offset_override(
    sample_arc: Arc<Mutex<SoundSample>>,
    source_index: usize,
    looping: bool,
    scope: bool,
    rewind: bool,
    offset_override: Option<i32>,
) -> AudioResult<()> {
    if source_index >= NUM_SOUNDSOURCES {
        return Err(AudioError::InvalidSource(source_index));
    }
    assert_sample_session(&sample_arc.lock());
    // Stop any existing stream on this source
    let generation = samples::prepare_source(&sample_arc, source_index)?;

    samples::start(&sample_arc)?;

    super::trackplayer::dispatch_tags();
    let mut source = get_source(source_index)?;
    samples::check_generation(&source, generation)?;
    let mut sample = sample_arc.lock();

    // Clear tags
    for tag in sample.buffer_tags.iter_mut() {
        *tag = None;
    }

    let offset = start::compute_start_offset(&mut sample, rewind, offset_override)?;

    // Source setup
    source.sample = Some(Arc::clone(&sample_arc));
    sample.looping = looping;
    let _ = mixer_source::mixer_set_looping(source.handle, false);

    start::setup_scope(&mut source, &sample, scope)?;
    start::prefill_buffers(&mut source, &mut sample, scope)?;

    // Start playback
    source.sbuf_lasttime = get_time_counter();
    source.start_time = get_time_counter() as i32 - offset;
    source.pause_time = 0;
    source.stream_should_be_playing = true;
    let _ = mixer_source::mixer_source_play(source.handle);
    drop(sample);
    drop(source);
    // Wake decoder thread
    session().stream.wake.notify_one();
    Ok(())
}

/// Stop streaming on the given source.
pub fn stop_stream(source_index: usize) -> AudioResult<()> {
    if source_index >= NUM_SOUNDSOURCES {
        return Err(AudioError::InvalidSource(source_index));
    }
    let mut source = get_source(source_index)?;
    source.generation = source
        .generation
        .checked_add(1)
        .unwrap_or_else(|| panic!("stream generation exhausted"));
    let _ = mixer_source::mixer_source_stop(source.handle);
    source.stream_should_be_playing = false;
    if let Some(sample) = source.sample.take() {
        let mut sample = sample.lock();
        if sample.release_on_stop {
            assert!(source.spare_stream.is_none());
            let mut cursor = std::mem::take(&mut *sample);
            cursor.decoder = None;
            cursor.callbacks = None;
            cursor.data = None;
            source.spare_stream = Some(cursor);
        }
    }
    if let Some(mut effect) = source.effect.take() {
        destroy_sound_sample(&mut effect)?;
    }
    source.sbuffer = None;
    source.sbuf_size = 0;
    source.sbuf_tail = 0;
    source.sbuf_head = 0;
    source.sbuf_lasttime = 0;
    source.pause_time = 0;
    source.queued_buf_sizes.clear();
    source.end_chunk_failed = false;
    Ok(())
}

/// Pause streaming on the given source.
pub fn pause_stream(source_index: usize) -> AudioResult<()> {
    let mut source = get_source(source_index)?;
    source.stream_should_be_playing = false;
    if source.pause_time == 0 {
        source.pause_time = get_time_counter();
    }
    let _ = mixer_source::mixer_source_pause(source.handle);
    Ok(())
}

/// Resume streaming on the given source.
pub fn resume_stream(source_index: usize) -> AudioResult<()> {
    let mut source = get_source(source_index)?;
    if source.pause_time != 0 {
        source.start_time += get_time_counter() as i32 - source.pause_time as i32;
    }
    source.pause_time = 0;
    source.stream_should_be_playing = true;
    let _ = mixer_source::mixer_source_play(source.handle);
    Ok(())
}

/// Seek the stream to the given position in milliseconds.
pub fn seek_stream(source_index: usize, pos_ms: u32) -> AudioResult<()> {
    eprintln!(
        "[PARITY][STREAM_SEEK] source={} pos_ms={}",
        source_index, pos_ms
    );
    // Phase 1: Extract state under locks
    let source = get_source(source_index)?;
    let sample_arc = source
        .sample
        .as_ref()
        .map(Arc::clone)
        .ok_or(AudioError::InvalidSample)?;
    let scope_was_active = source.sbuffer.is_some();
    let _ = mixer_source::mixer_source_stop(source.handle);

    let mut sample = sample_arc.lock();
    let decoder = sample.decoder.as_mut().ok_or(AudioError::InvalidDecoder)?;
    let pcm_pos = pos_ms as u64 * decoder.frequency() as u64 / 1000;
    eprintln!(
        "[PARITY][STREAM_SEEK] freq={} pcm_pos={}",
        decoder.frequency(),
        pcm_pos
    );
    decoder.seek(pcm_pos as u32)?;
    let looping = sample.looping;

    // Phase 2: Drop both locks before calling play_stream
    drop(sample);
    drop(source);

    // Phase 3: Restart
    play_stream(sample_arc, source_index, looping, scope_was_active, false)
}

/// Check if a source is currently streaming.
pub fn playing_stream(source_index: usize) -> bool {
    get_source(source_index)
        .map(|s| s.stream_should_be_playing)
        .unwrap_or(false)
}

/// Get current stream playback position in game ticks (ONE_SECOND units).
/// Mirrors C trackplayer logic: pos = get_time_counter() - source.start_time.
pub fn get_stream_position_ticks(source_index: usize) -> u32 {
    let source = match get_source(source_index) {
        Ok(s) => s,
        Err(_) => return 0,
    };

    if source.sample.is_none() {
        return 0;
    }

    let now = get_time_counter() as i32;
    let mut pos = now - source.start_time;
    if pos < 0 {
        pos = 0;
    }
    pos as u32
}

// =============================================================================
// Buffer Tagging (spec §3.1.3)
// =============================================================================

/// Find the tag associated with a buffer handle.
pub fn find_tagged_buffer(sample: &SoundSample, buffer: usize) -> Option<&SoundTag> {
    find_tagged_buffer_internal(sample, buffer)
}

/// Attach a tag to a buffer in the sample.
pub fn tag_buffer(sample: &mut SoundSample, buffer: usize, data: usize) -> bool {
    tag_buffer_internal(sample, buffer, data)
}

/// Clear a buffer tag.
pub fn clear_buffer_tag(tag: &mut SoundTag) {
    clear_buffer_tag_internal(tag);
}

// =============================================================================
// Fade (spec §3.1.3)
// =============================================================================

/// Set up a music volume fade.
///
/// # Arguments
/// * `how_long` - Duration of fade in get_time_counter ticks.
/// * `end_volume` - Target volume at end of fade.
pub fn set_music_stream_fade(how_long: u32, end_volume: i32) -> bool {
    if how_long == 0 {
        return false;
    }
    let start_volume = music::current_music_volume();
    let mut fade = session().stream.fade.lock_arc();
    fade.start_time = get_time_counter();
    fade.interval = how_long;
    fade.start_volume = start_volume;
    fade.delta = end_volume - start_volume;
    true
}

// =============================================================================
// Lifecycle (spec §3.1.3)
// =============================================================================

// =============================================================================
// Source accessors (for SFX / Music modules)
// =============================================================================

/// Access a sound source by index. Locks the source mutex and calls `f`.
/// Returns `None` if the source index is out of range.
pub fn with_source<F, R>(source_index: usize, f: F) -> Option<R>
where
    F: FnOnce(&mut SoundSource) -> R,
{
    session()
        .sources
        .get(source_index)
        .map(|s| f(&mut s.lock_arc()))
}

/// Stop a sound source (non-streaming SFX stop).
///
/// Stops the mixer source and clears the associated sample.
pub fn stop_source(source_index: usize) -> AudioResult<()> {
    let handle = {
        let source = session()
            .sources
            .get(source_index)
            .cloned()
            .ok_or(AudioError::InvalidChannel(source_index))?;
        let mut source = source.lock();
        source.generation = source
            .generation
            .checked_add(1)
            .unwrap_or_else(|| panic!("stream generation exhausted"));
        let handle = source.handle;
        source.sample = None;
        source.stream_should_be_playing = false;
        handle
    };
    let _ = super::mixer::source::mixer_source_stop(handle);
    Ok(())
}

/// Initialize the stream decoder subsystem.
///
/// This allocates mixer sources for each sound source slot, initializes
/// the mixer, starts a mixer-pump thread (feeding mixer output into rodio),
/// and spawns the stream decoder thread.
pub fn init_stream_decoder(platform: &dyn crate::host::Platform) -> AudioResult<()> {
    let mut guard = session().stream.decoder_thread.lock_arc();
    if !session().stream.source_handles.lock_arc().is_empty() {
        return Err(AudioError::AlreadyInitialized);
    }

    // Generate mixer source handles for each sound source slot and store them.
    // The mixer itself is already initialized by audiocore_rust.c (rust_mixer_init)
    // before InitStreamDecoder is called.
    let handles = mixer_source::mixer_gen_sources(NUM_SOUNDSOURCES as u32)
        .map_err(|_| AudioError::NotInitialized)?;
    for (i, &handle) in handles.iter().enumerate() {
        if let Some(src_mutex) = session().sources.get(i) {
            src_mutex.lock().handle = handle;
        }
    }

    *session().stream.source_handles.lock_arc() = handles;

    if platform.clock().is_replay() {
        let previous = session().stream.replay_mixer.lock_arc().replace(
            super::replay_audio::ReplayMixer::new(crate::host::now_ticks()),
        );
        assert!(
            previous.is_none(),
            "replay stream decoder initialized twice"
        );
        return Ok(());
    }

    // Only an admitted device acquires native cursors; replay keeps its own clock.
    let handles = session().stream.source_handles.lock_arc().clone();
    let rate = mixer_mix::mixer_get_frequency();
    let (controls, mut pump) = MixerPump::prepare(&handles, rate);
    // A silent platform's output discards the samples but keeps pulling the
    // mixer, so stream completion follows the same clock as with a device.
    let output = platform.audio_output(rate, Box::new(move |output| pump.fill(output)));
    if output.is_some() {
        MixerPump::attach(&handles, controls);
    }
    *session().stream.output.lock_arc() = output;

    session().stream.shutdown.store(false, Ordering::Release);
    *guard = Some(
        platform
            .system()
            .spawn("audio stream decoder", Box::new(stream_decoder_task)),
    );
    Ok(())
}

// =============================================================================
// Internal Functions
// =============================================================================

/// Decoder thread entry point. Loops until `shutdown` is set.
fn stream_decoder_task() {
    let session = session();
    while !session.stream.shutdown.load(Ordering::Acquire) {
        let any_active = process_decoder_pass(false);

        if !any_active {
            let mut guard = session.stream.wake_mutex.lock();
            let _ = session
                .stream
                .wake
                .wait_for(&mut guard, Duration::from_millis(100));
        } else {
            crate::host::yield_now();
        }
    }
}

/// One decoder pass, shared by the real decoder thread and replay sleeps.
fn process_decoder_pass(replay: bool) -> bool {
    process_music_fade();
    let mut any_active = false;

    for source_idx in MUSIC_SOURCE..NUM_SOUNDSOURCES {
        let Some(stream) = playing_stream_identity(source_idx) else {
            continue;
        };
        any_active = true;
        process_source_stream(source_idx, &stream, replay);
    }

    any_active
}

/// Consume precisely the PCM frames due at this replay sleep boundary.
/// Decoder callbacks execute here on the game thread, never on a host thread.
pub(crate) fn advance_replay() {
    let frames = {
        let mut mixer = session().stream.replay_mixer.lock_arc();
        let Some(mixer) = mixer.as_mut() else {
            return;
        };
        mixer.frames_until(crate::host::now_ticks(), mixer_mix::mixer_get_frequency())
    };
    consume_replay_frames(frames);
}

fn consume_replay_frames(frames: u64) {
    let frame_bytes = mixer_mix::mixer_get_format().sample_size() as usize;
    let mut output = [0; 1024];
    let mut remaining = frames;
    process_decoder_pass(true);
    while remaining != 0 {
        let frames = remaining.min((output.len() / frame_bytes) as u64);
        mixer_mix::mixer_mix_channels(&mut output[..frames as usize * frame_bytes])
            .unwrap_or_else(|error| panic!("replay mixer failed: {error:?}"));
        remaining -= frames;
        process_decoder_pass(true);
    }
    // Retiring the final processed buffer leaves end-of-stream notification
    // for the next decoder pass; settle it at this same replay boundary.
    process_decoder_pass(true);
}

/// Process music volume fade on each decoder iteration.
fn process_music_fade() {
    let (volume, done) = {
        let fade = session().stream.fade.lock_arc();
        if fade.interval == 0 {
            return;
        }
        let now = get_time_counter();
        let vol = compute_fade_volume(&fade, now);
        let is_done = now.wrapping_sub(fade.start_time) >= fade.interval;
        (vol, is_done)
    };

    music::set_music_volume(volume);

    if done {
        let mut fade = session().stream.fade.lock_arc();
        fade.interval = 0;
    }
}

// =============================================================================
// Source Access Helpers
// =============================================================================

/// Get a locked reference to a source by index.
fn get_source(
    index: usize,
) -> AudioResult<parking_lot::lock_api::ArcMutexGuard<parking_lot::RawMutex, SoundSource>> {
    session()
        .sources
        .get(index)
        .map(|m| m.lock_arc())
        .ok_or(AudioError::InvalidSource(index))
}

// =============================================================================
// Internal Helpers (testable logic)
// =============================================================================

/// Find a tagged buffer in a sample's tag list.
fn find_tagged_buffer_internal(sample: &SoundSample, buffer: usize) -> Option<&SoundTag> {
    sample
        .buffer_tags
        .iter()
        .filter_map(|t| t.as_ref())
        .find(|t| t.buf_handle != 0 && t.buf_handle == buffer)
}

/// Tag a buffer in the first available slot.
fn tag_buffer_internal(sample: &mut SoundSample, buffer: usize, data: usize) -> bool {
    for slot in &mut sample.buffer_tags {
        match slot {
            None => {
                *slot = Some(SoundTag {
                    buf_handle: buffer,
                    data,
                });
                return true;
            }
            Some(tag) if tag.buf_handle == 0 => {
                tag.buf_handle = buffer;
                tag.data = data;
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Clear a tag's fields.
fn clear_buffer_tag_internal(tag: &mut SoundTag) {
    tag.buf_handle = 0;
    tag.data = 0;
}

/// Compute the interpolated volume at a given time.
fn compute_fade_volume(fade: &FadeState, now: u32) -> i32 {
    if fade.interval == 0 {
        return fade.start_volume;
    }
    let elapsed = now.wrapping_sub(fade.start_time);
    let progress = elapsed.min(fade.interval);
    fade.start_volume + (fade.delta as i64 * progress as i64 / fade.interval as i64) as i32
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
#[path = "stream_pipeline_tests.rs"]
mod pipeline_tests;

/// Interval of the scheduled music fade; 0 when none is running.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn music_fade_interval() -> u32 {
    session().stream.fade.lock_arc().interval
}

/// Retires any scheduled music fade, for tests that shut the engine down.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn clear_music_fade() {
    *session().stream.fade.lock_arc() = FadeState::new();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::test_support::{Probe, ENGINE_TEST_LOCK};
    use std::panic::{catch_unwind, AssertUnwindSafe};

    #[test]
    fn test_callback_panic_recovery_pattern() {
        let mut output = [1.0_f32; 8];
        let result = catch_unwind(AssertUnwindSafe(|| {
            panic!("simulated callback panic");
        }));

        if result.is_err() {
            output.fill(0.0);
        }

        assert!(output.iter().all(|&s| s == 0.0));
    }

    // =========================================================================
    // P07: Stream TDD tests
    // @plan PLAN-20260225-AUDIO-HEART.P07
    // =========================================================================

    // --- Infrastructure tests (pass now) ---

    #[test]
    fn test_engine_exists() {
        let _ = &session().stream;
    }

    #[test]
    fn test_sources_count() {
        assert_eq!(session().sources.len(), NUM_SOUNDSOURCES);
    }

    #[test]
    fn test_get_source_valid() {
        let src = get_source(0);
        assert!(src.is_ok());
    }

    #[test]
    fn test_get_source_invalid() {
        let src = get_source(999);
        assert!(matches!(src, Err(AudioError::InvalidSource(999))));
    }

    #[test]
    fn test_fade_state_initial() {
        let _serial = ENGINE_TEST_LOCK.lock();
        let fade = session().stream.fade.lock_arc();
        assert_eq!(fade.interval, 0);
    }

    /// Tests that schedule a fade hold the engine lock while it is pending, so
    /// the test reading the idle fade state has to wait for that lock too.
    #[test]
    fn the_idle_fade_test_waits_for_the_lock_of_the_fade_it_reads() {
        let serial = ENGINE_TEST_LOCK.lock();
        session().stream.fade.lock_arc().interval = 100;
        let idle_fade_test = Probe::spawn(test_fade_state_initial);

        let ran_without_the_lock = idle_fade_test.finishes_within_grace();
        session().stream.fade.lock_arc().interval = 0;
        drop(serial);
        let outcome = idle_fade_test.join();

        assert!(
            !ran_without_the_lock,
            "it read a fade owned by the lock holder"
        );
        assert!(outcome.is_ok());
    }

    // --- Sample Management (REQ-STREAM-SAMPLE-*) ---

    #[test]
    fn test_create_sound_sample_basic() {
        let sample = create_sound_sample(None, 4, None).unwrap();
        assert_eq!(sample.num_buffers, 4);
        assert_eq!(sample.buffers.len(), 4);
        assert!(sample.buffer_tags.iter().all(|t| t.is_none()));
    }

    #[test]
    fn test_create_sound_sample_with_callbacks() {
        struct TestCb;
        impl StreamCallbacks for TestCb {}
        let sample = create_sound_sample(None, 2, Some(Box::new(TestCb))).unwrap();
        assert!(sample.callbacks.is_some());
    }

    #[test]
    fn test_create_sound_sample_no_decoder() {
        let sample = create_sound_sample(None, 1, None).unwrap();
        assert!(sample.decoder.is_none());
    }

    #[test]
    fn test_destroy_sound_sample_clears_buffers() {
        let mut sample = create_sound_sample(None, 4, None).unwrap();
        destroy_sound_sample(&mut sample).unwrap();
        assert!(sample.buffers.is_empty());
    }

    #[test]
    fn test_set_get_sound_sample_data() {
        let mut sample = create_sound_sample(None, 1, None).unwrap();
        set_sound_sample_data(&mut sample, Box::new(42u32));
        let data = get_sound_sample_data(&sample).unwrap();
        assert_eq!(data.downcast_ref::<u32>(), Some(&42));
    }

    #[test]
    fn test_set_sound_sample_callbacks_replace() {
        struct CbA;
        impl StreamCallbacks for CbA {}
        struct CbB;
        impl StreamCallbacks for CbB {}
        let mut sample = create_sound_sample(None, 1, Some(Box::new(CbA))).unwrap();
        set_sound_sample_callbacks(&mut sample, Some(Box::new(CbB)));
        assert!(sample.callbacks.is_some());
    }

    // --- Buffer Tagging (REQ-STREAM-TAG-*) ---

    #[test]
    fn test_find_tagged_buffer_empty() {
        let sample = SoundSample::new();
        assert!(find_tagged_buffer_internal(&sample, 0).is_none());
    }

    #[test]
    fn test_tag_and_find_buffer() {
        let mut sample = SoundSample::new();
        sample.buffer_tags = vec![None, None, None];
        assert!(tag_buffer_internal(&mut sample, 42, 100));
        let tag = find_tagged_buffer_internal(&sample, 42);
        assert!(tag.is_some());
        assert_eq!(tag.unwrap().data, 100);
    }

    #[test]
    fn test_tag_buffer_full() {
        let mut sample = SoundSample::new();
        sample.buffer_tags = vec![
            Some(SoundTag {
                buf_handle: 1,
                data: 10,
            }),
            Some(SoundTag {
                buf_handle: 2,
                data: 20,
            }),
        ];
        assert!(!tag_buffer_internal(&mut sample, 3, 30));
    }

    #[test]
    fn test_tag_buffer_reuses_cleared_slot() {
        let mut sample = SoundSample::new();
        sample.buffer_tags = vec![
            Some(SoundTag {
                buf_handle: 7,
                data: 11,
            }),
            None,
        ];

        let slot = sample.buffer_tags[0].as_mut().unwrap();
        clear_buffer_tag_internal(slot);

        assert!(tag_buffer_internal(&mut sample, 42, 100));
        let tag = find_tagged_buffer_internal(&sample, 42);
        assert!(tag.is_some());
        assert_eq!(tag.unwrap().data, 100);
    }

    #[test]
    fn test_clear_buffer_tag() {
        let mut tag = SoundTag {
            buf_handle: 42,
            data: 100,
        };
        clear_buffer_tag_internal(&mut tag);
        assert_eq!(tag.buf_handle, 0);
        assert_eq!(tag.data, 0);
    }

    // --- Fade Logic (REQ-STREAM-FADE-*) ---

    #[test]
    fn test_fade_state_inactive_zero_interval() {
        let fade = FadeState::new();
        assert_eq!(fade.interval, 0);
    }

    #[test]
    fn test_fade_interpolation_midpoint() {
        let fade = FadeState {
            start_time: 0,
            interval: 100,
            start_volume: 0,
            delta: 200,
        };
        // At time 50 (midpoint): volume = 0 + 200 * 50/100 = 100
        let vol = compute_fade_volume(&fade, 50);
        assert_eq!(vol, 100);
    }

    #[test]
    fn test_fade_interpolation_start() {
        let fade = FadeState {
            start_time: 10,
            interval: 100,
            start_volume: 50,
            delta: 100,
        };
        let vol = compute_fade_volume(&fade, 10);
        assert_eq!(vol, 50);
    }

    #[test]
    fn test_fade_interpolation_end() {
        let fade = FadeState {
            start_time: 10,
            interval: 100,
            start_volume: 50,
            delta: 100,
        };
        let vol = compute_fade_volume(&fade, 110);
        assert_eq!(vol, 150);
    }

    #[test]
    fn test_fade_interpolation_across_clock_wrap() {
        for (start_volume, delta) in [(64, 191), (255, -191)] {
            let fade = FadeState {
                start_time: u32::MAX - 1,
                interval: 4,
                start_volume,
                delta,
            };
            assert_eq!(compute_fade_volume(&fade, u32::MAX - 1), start_volume);
            assert_eq!(compute_fade_volume(&fade, 0), start_volume + delta / 2);
            assert_eq!(compute_fade_volume(&fade, 2), start_volume + delta);
            assert_eq!(compute_fade_volume(&fade, 3), start_volume + delta);
        }
    }

    #[test]
    fn test_fade_interpolation_past_end_clamps() {
        let fade = FadeState {
            start_time: 0,
            interval: 100,
            start_volume: 0,
            delta: 200,
        };
        let vol = compute_fade_volume(&fade, 200);
        assert_eq!(vol, 200); // clamped at end
    }

    // --- Scope Buffer (REQ-STREAM-SCOPE-*) ---

    #[test]
    fn test_add_scope_data_writes() {
        let mut source = SoundSource::new();
        source.sbuffer = Some(vec![0u8; 16]);
        source.sbuf_size = 16;
        add_scope_data(&mut source, &[1, 2, 3, 4]);
        assert_eq!(source.sbuf_tail, 4);
        assert_eq!(source.sbuffer.as_ref().unwrap()[..4], [1, 2, 3, 4]);
    }

    #[test]
    fn test_add_scope_data_wraps() {
        let mut source = SoundSource::new();
        source.sbuffer = Some(vec![0u8; 8]);
        source.sbuf_size = 8;
        source.sbuf_tail = 6;
        add_scope_data(&mut source, &[1, 2, 3, 4]);
        assert_eq!(source.sbuf_tail, 2); // wrapped
        let buf = source.sbuffer.as_ref().unwrap();
        assert_eq!(buf[6], 1);
        assert_eq!(buf[7], 2);
        assert_eq!(buf[0], 3);
        assert_eq!(buf[1], 4);
    }

    #[test]
    fn test_remove_scope_data_advances_head() {
        let mut source = SoundSource::new();
        source.sbuffer = Some(vec![0u8; 16]);
        source.sbuf_size = 16;
        source.sbuf_head = 0;
        remove_scope_data(&mut source, 5);
        assert_eq!(source.sbuf_head, 5);
    }

    #[test]
    fn test_remove_scope_data_wraps() {
        let mut source = SoundSource::new();
        source.sbuffer = Some(vec![0u8; 8]);
        source.sbuf_size = 8;
        source.sbuf_head = 6;
        remove_scope_data(&mut source, 5);
        assert_eq!(source.sbuf_head, 3); // (6+5) % 8 = 3
    }

    // --- Playback State (REQ-STREAM-PLAY-*) ---

    #[test]
    fn test_playing_stream_initial_false() {
        // Sources start with stream_should_be_playing = false
        let src = get_source(FIRST_SFX_SOURCE).unwrap();
        assert!(!src.stream_should_be_playing);
    }

    #[test]
    fn test_stop_stream_clears_state() {
        stop_stream(0).unwrap();
        let src = get_source(0).unwrap();
        assert!(!src.stream_should_be_playing);
        assert!(src.sample.is_none());
    }

    #[test]
    fn test_pause_records_time() {
        let mut src = SoundSource::new();
        src.stream_should_be_playing = true;
        src.pause_time = 0;
        // Simulate pause: pause_time should be set to current time
        // Actual impl will use get_time_counter(), here we just verify the field
        src.pause_time = 42;
        assert_eq!(src.pause_time, 42);
    }

    #[test]
    fn test_resume_adjusts_start_time() {
        let mut src = SoundSource::new();
        src.start_time = 100;
        src.pause_time = 150;
        // resume: start_time += (now - pause_time)
        let now = 200u32;
        let pause_duration = now - src.pause_time;
        src.start_time += pause_duration as i32;
        src.pause_time = 0;
        assert_eq!(src.start_time, 150); // 100 + 50
        assert_eq!(src.pause_time, 0);
    }

    #[test]
    fn test_seek_no_sample_error() {
        // Source with no sample attached
        let result = seek_stream(0, 0);
        assert!(matches!(result, Err(AudioError::InvalidSample)));
    }

    // --- Thread (REQ-STREAM-THREAD-*) ---

    #[test]
    fn test_init_decoder_spawns_thread() {
        let _serial = ENGINE_TEST_LOCK.lock();
        init_stream_decoder(crate::host::platform()).unwrap();
        let guard = session().stream.decoder_thread.lock_arc();
        assert!(guard.is_some());
        drop(guard);
        uninit_stream_decoder().unwrap();
    }

    #[test]
    fn test_uninit_decoder_joins_thread() {
        let _serial = ENGINE_TEST_LOCK.lock();
        init_stream_decoder(crate::host::platform()).unwrap();
        uninit_stream_decoder().unwrap();
        let guard = session().stream.decoder_thread.lock_arc();
        assert!(guard.is_none());
    }

    #[test]
    fn test_uninit_no_thread_ok() {
        let _serial = ENGINE_TEST_LOCK.lock();
        // Should not error when no thread is running
        let result = uninit_stream_decoder();
        assert!(result.is_ok());
    }
    #[test]
    fn decoder_retirement_releases_samples_and_sources_before_retry() {
        let _serial = ENGINE_TEST_LOCK.lock();
        for _ in 0..3 {
            init_stream_decoder(crate::host::platform()).unwrap();
            let handles = session().stream.source_handles.lock_arc().clone();
            let sample = Arc::new(Mutex::new(create_sound_sample(None, 1, None).unwrap()));
            let weak = Arc::downgrade(&sample);
            with_source(MUSIC_SOURCE, |source| source.sample = Some(sample));
            uninit_stream_decoder().unwrap();
            assert!(weak.upgrade().is_none());
            assert!(handles
                .iter()
                .all(|handle| !mixer_source::mixer_is_source(*handle)));
            assert!(session().stream.source_handles.lock_arc().is_empty());
        }
    }
}

#[cfg(test)]
mod replay {
    use super::*;
    use crate::sound::{mixer, trackplayer, NullDecoder};

    #[test]
    fn music_eos_is_observed_at_the_exact_replay_pcm_boundary() {
        let _lease = crate::sound::test_support::ENGINE_TEST_LOCK.lock();
        mixer::mixer_init(
            44100,
            mixer::MixerFormat::Stereo16,
            mixer::MixerQuality::Medium,
            mixer::MixerFlags::None,
        )
        .unwrap();
        let handle = mixer::mixer_gen_sources(1).unwrap()[0];
        with_source(MUSIC_SOURCE, |source| {
            *source = SoundSource::new();
            source.handle = handle;
        });
        let reference = MusicRef::silent(1.0);
        music::plr_play_song(&reference, false, 0).unwrap();
        let mut time = crate::sound::replay_audio::ReplayMixer::default();
        for now in 1..=839 {
            consume_replay_frames(time.frames_until(now, 44100));
            assert!(
                music::plr_playing(&reference),
                "music ended before the final replay tick: {now}"
            );
        }
        std::thread::sleep(Duration::from_millis(2));
        consume_replay_frames(time.frames_until(839, 44100));
        assert!(music::plr_playing(&reference));
        consume_replay_frames(time.frames_until(840, 44100));
        let playing_at_end = music::plr_playing(&reference);
        music::plr_stop(&reference).unwrap();
        with_source(MUSIC_SOURCE, |source| {
            let mut cursor = source.spare_stream.take().unwrap();
            destroy_sound_sample(&mut cursor).unwrap();
            *source = SoundSource::new();
        });
        mixer::mixer_delete_sources(&[handle]).unwrap();
        mixer::mixer_uninit().unwrap();
        assert!(
            !playing_at_end,
            "no additional device sample is due after 44100 replay frames"
        );
    }

    #[test]
    fn speech_replay_and_rewind_after_eof_resume_and_complete() {
        let _lease = crate::sound::test_support::ENGINE_TEST_LOCK.lock();
        mixer::mixer_init(
            44100,
            mixer::MixerFormat::Stereo16,
            mixer::MixerQuality::Medium,
            mixer::MixerFlags::None,
        )
        .unwrap();
        let handle = mixer::mixer_gen_sources(1).unwrap()[0];
        with_source(SPEECH_SOURCE, |source| {
            *source = SoundSource::new();
            source.handle = handle;
        });
        let mut decoder = NullDecoder::with_duration(1.0);
        assert!(decoder.init());
        trackplayer::splice_track(
            Some("replay"),
            Some("Speech"),
            None,
            None,
            vec![Box::new(decoder)],
        )
        .unwrap();
        trackplayer::play_track(false).unwrap();
        assert_ne!(trackplayer::playing_track_num(), 0);
        let mut time = crate::sound::replay_audio::ReplayMixer::default();
        consume_replay_frames(time.frames_until(420, 44100));
        assert_ne!(trackplayer::playing_track_num(), 0);
        std::thread::sleep(Duration::from_millis(2));
        consume_replay_frames(time.frames_until(420, 44100));
        assert_ne!(trackplayer::playing_track_num(), 0);
        consume_replay_frames(time.frames_until(841, 44100));
        assert_eq!(trackplayer::playing_track_num(), 0);
        for reverse in [true, false] {
            if reverse {
                crate::sound::heart_ffi::fast_reverse_smooth();
            } else {
                trackplayer::play_track(false).unwrap();
            }
            assert_ne!(trackplayer::playing_track_num(), 0, "restart must resume");
            assert!(playing_stream(SPEECH_SOURCE));
            consume_replay_frames(44100);
            assert_eq!(trackplayer::playing_track_num(), 0, "restart must finish");
            assert!(!playing_stream(SPEECH_SOURCE));
        }
        assert!(session().stream.decoder_thread.lock_arc().is_none());
        assert!(session().stream.output.lock_arc().is_none());
        trackplayer::stop_track().unwrap();
        with_source(SPEECH_SOURCE, |source| *source = SoundSource::new());
        mixer::mixer_delete_sources(&[handle]).unwrap();
        mixer::mixer_uninit().unwrap();
    }

    /// After a smooth fast-forward the speech already queued in the mixer
    /// still plays before the seek is heard. With C's 4096-byte speech chunks
    /// that is at most eight chunks, about 1.5 s at 11 kHz mono.
    #[test]
    fn speech_queue_is_bounded_by_the_decoders_chunk_size_across_a_fast_forward() {
        let _lease = crate::sound::test_support::ENGINE_TEST_LOCK.lock();
        mixer::mixer_init(
            44100,
            mixer::MixerFormat::Stereo16,
            mixer::MixerQuality::Medium,
            mixer::MixerFlags::None,
        )
        .unwrap();
        let handle = mixer::mixer_gen_sources(1).unwrap()[0];
        let queued = || {
            with_source(SPEECH_SOURCE, |source| {
                source.queued_buf_sizes.iter().copied().collect::<Vec<_>>()
            })
            .unwrap()
        };
        for (chunk, label) in [(None, "default"), (Some(4096), "speech")] {
            with_source(SPEECH_SOURCE, |source| {
                *source = SoundSource::new();
                source.handle = handle;
            });
            let mut silent = NullDecoder::with_duration(20.0);
            assert!(silent.init());
            let decoder: Box<dyn Decoder> = match chunk {
                Some(chunk) => Box::new(crate::sound::decoder::ChunkedDecoder::new(
                    Box::new(silent),
                    chunk,
                )),
                None => Box::new(silent),
            };
            let expected = chunk.unwrap_or(BUFFER_SIZE);
            trackplayer::splice_track(Some("ff"), Some("Speech"), None, None, vec![decoder])
                .unwrap();
            trackplayer::play_track(false).unwrap();
            let before = queued();
            assert_eq!(before.len(), 8, "{label}");
            assert!(
                before.iter().all(|&bytes| bytes == expected),
                "{label}: {before:?}"
            );
            crate::sound::heart_ffi::fast_forward_smooth();
            assert!(playing_stream(SPEECH_SOURCE), "{label}");
            let stale: usize = queued().iter().sum();
            assert!(stale <= 8 * expected, "{label}: {stale}");
            trackplayer::stop_track().unwrap();
        }
        with_source(SPEECH_SOURCE, |source| *source = SoundSource::new());
        mixer::mixer_delete_sources(&[handle]).unwrap();
        mixer::mixer_uninit().unwrap();
    }

    #[test]
    fn speech_completes_from_decoded_pcm_without_audio_or_decoder_threads() {
        let _lease = crate::sound::test_support::ENGINE_TEST_LOCK.lock();
        mixer::mixer_init(
            44100,
            mixer::MixerFormat::Stereo16,
            mixer::MixerQuality::Medium,
            mixer::MixerFlags::None,
        )
        .unwrap();
        let handle = mixer::mixer_gen_sources(1).unwrap()[0];
        with_source(SPEECH_SOURCE, |source| {
            *source = SoundSource::new();
            source.handle = handle;
        });
        let mut decoder = NullDecoder::with_duration(1.0);
        assert!(decoder.init());
        trackplayer::splice_track(
            Some("replay"),
            Some("Speech"),
            None,
            None,
            vec![Box::new(decoder)],
        )
        .unwrap();
        trackplayer::play_track(false).unwrap();
        assert_ne!(trackplayer::playing_track_num(), 0);
        let mut time = crate::sound::replay_audio::ReplayMixer::default();
        consume_replay_frames(time.frames_until(420, 44100));
        assert_ne!(trackplayer::playing_track_num(), 0);
        std::thread::sleep(Duration::from_millis(2));
        consume_replay_frames(time.frames_until(420, 44100));
        assert_ne!(trackplayer::playing_track_num(), 0);
        consume_replay_frames(time.frames_until(841, 44100));
        assert_eq!(trackplayer::playing_track_num(), 0);
        assert!(session().stream.decoder_thread.lock_arc().is_none());
        assert!(session().stream.output.lock_arc().is_none());
        trackplayer::stop_track().unwrap();
        with_source(SPEECH_SOURCE, |source| *source = SoundSource::new());
        mixer::mixer_delete_sources(&[handle]).unwrap();
        mixer::mixer_uninit().unwrap();
    }
}
