//! Oscilloscope data for the foreground stream (spec §3.1.3, §3.1.5).

use super::{get_source, get_time_counter, MUSIC_SOURCE, ONE_SECOND, SPEECH_SOURCE};
use crate::sound::session::state as session;
use crate::sound::types::SoundSource;

/// AGC page count for oscilloscope.
pub(super) const AGC_PAGE_COUNT: usize = 16;
/// AGC frame count per page.
const AGC_FRAME_COUNT: usize = 8;
/// Default page max for AGC initialization.
#[cfg(any(feature = "audio_heart", test, feature = "test-support"))]
pub(super) const DEF_PAGE_MAX: i32 = 28000;
/// VAD minimum energy threshold.
const VAD_MIN_ENERGY: i32 = 100;

/// Static AGC state matching C's `static` variables in `GraphForegroundStream`.
/// Persists across calls for smooth waveform normalization.
pub(in crate::sound) struct AgcState {
    pub(super) page_sum: i32,
    pub(super) pages: [i32; AGC_PAGE_COUNT],
    pub(super) page_head: usize,
    pub(super) frame_sum: i32,
    pub(super) frames: i32,
    pub(super) avg_amp: i32,
}

impl AgcState {
    #[cfg(any(feature = "audio_heart", test, feature = "test-support"))]
    pub(in crate::sound) fn new() -> Self {
        AgcState {
            page_sum: DEF_PAGE_MAX * AGC_PAGE_COUNT as i32,
            pages: [DEF_PAGE_MAX; AGC_PAGE_COUNT],
            page_head: 0,
            frame_sum: 0,
            frames: 0,
            avg_amp: DEF_PAGE_MAX,
        }
    }

    /// AGC update (matching C: VAD + page/frame accumulation).
    fn update(&mut self, max_a: i32, energy: i64) {
        if energy <= VAD_MIN_ENERGY as i64 {
            return;
        }
        self.frame_sum += max_a;
        self.frames += 1;
        if self.frames >= AGC_FRAME_COUNT as i32 {
            self.frame_sum /= AGC_FRAME_COUNT as i32;
            let head = self.page_head;
            let frame_avg = self.frame_sum;
            self.page_sum -= self.pages[head];
            self.page_sum += frame_avg;
            self.pages[head] = frame_avg;
            self.page_head = (head + 1) % AGC_PAGE_COUNT;
            self.frame_sum = 0;
            self.frames = 0;
            self.avg_amp = self.page_sum / AGC_PAGE_COUNT as i32;
        }
    }
}

/// A read position moving through the scope ring buffer, one point at a time.
struct ScopeReader<'a> {
    ring: &'a [u8],
    size: usize,
    pos: usize,
    step: usize,
    channels: usize,
    sample_size: usize,
}

impl ScopeReader<'_> {
    /// Read and sum channels (matching C: s += readSoundSample for each channel).
    fn next_point(&mut self) -> i32 {
        let mut s = read_scope_sample(self.ring, self.pos, self.size, self.sample_size) as i32;
        if self.channels > 1 {
            let right = self.pos + self.sample_size;
            s += read_scope_sample(self.ring, right, self.size, self.sample_size) as i32;
        }
        self.pos = (self.pos + self.step) % self.size;
        s
    }
}

/// Generate oscilloscope waveform data for the foreground stream.
///
/// Reads from the scope ring buffer of the active speech or music source.
/// Returns 1 when any point was drawn (matching C convention, not width).
pub fn graph_foreground_stream(
    data: &mut [u8],
    width: usize,
    height: usize,
    want_speech: bool,
) -> usize {
    let source_idx = foreground_source_index(want_speech);
    let source = match get_source(source_idx) {
        Ok(s) => s,
        Err(_) => return 0,
    };

    if !source.stream_should_be_playing
        || source.sample.is_none()
        || source.sbuffer.is_none()
        || source.sbuf_size == 0
    {
        return 0;
    }

    let sample_arc = match source.sample.as_ref() {
        Some(s) => s,
        None => return 0,
    };
    let sample = sample_arc.lock();
    let decoder = match sample.decoder.as_ref() {
        Some(d) => d,
        None => return 0,
    };

    let sbuf = match source.sbuffer.as_ref() {
        Some(b) => b,
        None => return 0,
    };
    let sbuf_size = source.sbuf_size as usize;
    // Determine channel/sample geometry (matching C's audio_GetFormatInfo)
    let channels = decoder.format().channels();
    let sample_size = if decoder.format().is_16bit() { 2 } else { 1 };
    let full_sample = channels * sample_size;

    // Step: 1 for speech, 4 for music (in 11025Hz units), scaled to source freq
    let base_step: usize = if source_idx == SPEECH_SOURCE { 1 } else { 4 };
    let step = (decoder.frequency() as usize * base_step / 11025).max(1) * full_sample;

    let reader = ScopeReader {
        ring: sbuf,
        size: sbuf_size,
        pos: scope_start_position(&source, decoder.frequency(), full_sample),
        step,
        channels,
        sample_size,
    };
    let count = width.min(data.len());
    let mut agc = session().agc.lock_arc();
    let (max_a, energy) = draw_scope_points(&mut data[..count], height, reader, agc.avg_amp);
    agc.update(max_a, energy);

    usize::from(count > 0)
}

/// Pick the source to draw, as C GraphForegroundStream does: speech only when
/// requested and actually available (non-null decoder), else music.
fn foreground_source_index(want_speech: bool) -> usize {
    if want_speech {
        let speech = get_source(SPEECH_SOURCE);
        let speech_available = speech
            .as_ref()
            .map(|s| {
                s.sample
                    .as_ref()
                    .map(|sa| {
                        let sample = sa.lock();
                        sample
                            .decoder
                            .as_ref()
                            .map(|d| !d.is_null())
                            .unwrap_or(false)
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if speech_available {
            SPEECH_SOURCE
        } else {
            MUSIC_SOURCE
        }
    } else {
        MUSIC_SOURCE
    }
}

/// Compute the read position from the scope head and the time since it moved.
fn scope_start_position(source: &SoundSource, frequency: u32, full_sample: usize) -> usize {
    let delta_time = get_time_counter().wrapping_sub(source.sbuf_lasttime);
    let delta_bytes =
        (delta_time as u64 * frequency as u64 * full_sample as u64 / ONE_SECOND as u64) as u32;
    // Align delta to sample boundary
    let delta_aligned = delta_bytes & !(full_sample as u32 - 1);
    ((source.sbuf_head + delta_aligned.min(source.sbuf_size)) % source.sbuf_size) as usize
}

/// Draw one point per byte of `data`; returns the peak and the mean energy.
fn draw_scope_points(
    data: &mut [u8],
    height: usize,
    mut reader: ScopeReader<'_>,
    avg_amp: i32,
) -> (i32, i64) {
    let target_amp = (height as i32 >> 1) >> 1;
    let scale = if avg_amp > 0 {
        avg_amp / target_amp.max(1)
    } else {
        1
    };
    let scale = scale.max(1);

    let mut max_a: i32 = 0;
    let mut energy: i64 = 0;
    for point in data.iter_mut() {
        let s = reader.next_point();
        energy += (s as i64 * s as i64) / 0x10000;
        max_a = max_a.max(s.abs());

        // Scale and center (matching C: s = (s / scale) + (height >> 1))
        let y = (s / scale) + (height as i32 >> 1);
        *point = y.clamp(0, height as i32 - 1) as u8;
    }
    if !data.is_empty() {
        energy /= data.len() as i64;
    }
    (max_a, energy)
}

/// Read a single sample from the scope ring buffer.
/// `sample_size` is 1 for 8-bit, 2 for 16-bit (matching C's readSoundSample).
pub(super) fn read_scope_sample(buffer: &[u8], pos: usize, size: usize, sample_size: usize) -> i16 {
    if size == 0 {
        return 0;
    }
    if sample_size <= 1 {
        let val = buffer[pos % size] as i16;
        (val - 128) << 8
    } else {
        let lo = buffer[pos % size] as i16;
        let hi = buffer[(pos + 1) % size] as i16;
        lo | (hi << 8)
    }
}

/// Add scope data from a buffer to the source's ring buffer.
pub(super) fn add_scope_data(source: &mut SoundSource, data: &[u8]) {
    if let Some(ref mut buf) = source.sbuffer {
        let size = source.sbuf_size as usize;
        if size == 0 {
            return;
        }
        for &byte in data {
            buf[source.sbuf_tail as usize] = byte;
            source.sbuf_tail = ((source.sbuf_tail as usize + 1) % size) as u32;
        }
    }
}

/// Remove scope data when a buffer is dequeued.
pub(super) fn remove_scope_data(source: &mut SoundSource, amount: usize) {
    let size = source.sbuf_size as usize;
    if size == 0 {
        return;
    }
    source.sbuf_head = ((source.sbuf_head as usize + amount) % size) as u32;
    // Critical: reset the oscilloscope read-position clock (matching C stream.c:320).
    // Without this, delta_time in graph_foreground_stream grows unbounded from
    // stream start, causing reads from stale/wrong positions in the ring buffer.
    source.sbuf_lasttime = get_time_counter();
}
