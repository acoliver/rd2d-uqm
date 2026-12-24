use crate::sound::decoder::DecodeError;
use crate::sound::formats::AudioFormat;
use crate::sound::mixer::buffer as mixer_buffer;
use crate::sound::mixer::mix as mixer_mix;
use crate::sound::mixer::source as mixer_source;
use crate::sound::types::{
    get_decoder_time, AudioError, AudioResult, SoundSample, SoundSource, ONE_SECOND,
    PAD_SCOPE_BYTES,
};

use super::add_scope_data;
use super::audio_format_to_mixer;
use super::samples::decode_buffer;

/// Decoder parameters read once before pre-fill, used for every buffer
/// even if `on_end_chunk` installs a new decoder during the loop.
struct DecoderParams {
    freq: u32,
    format: AudioFormat,
}

/// One decoded buffer awaiting queueing.
struct DecodedData {
    bytes: Vec<u8>,
    len: usize,
}

/// Result of one decoder read during pre-fill.
enum DecodedBuffer {
    Data(DecodedData),
    EndOfFile,
}

/// Compute the playback offset, seeking to the start when `rewind` is set.
///
/// With an offset override a missing decoder is not an error at this step;
/// without one it is `InvalidDecoder`. Seek errors are ignored.
pub(super) fn compute_start_offset(
    sample: &mut SoundSample,
    rewind: bool,
    offset_override: Option<i32>,
) -> AudioResult<i32> {
    if let Some(override_offset) = offset_override {
        if rewind {
            if let Some(decoder) = sample.decoder.as_mut() {
                let _ = decoder.seek(0);
            }
        }
        return Ok(override_offset);
    }
    let base_offset = sample.offset;
    let decoder = sample.decoder.as_mut().ok_or(AudioError::InvalidDecoder)?;
    if rewind {
        let _ = decoder.seek(0);
        Ok(base_offset)
    } else {
        Ok(base_offset + (get_decoder_time(decoder.as_ref()) * ONE_SECOND as f32) as i32)
    }
}

/// Allocate the oscilloscope ring buffer when scope capture is requested.
pub(super) fn setup_scope(
    source: &mut SoundSource,
    sample: &SoundSample,
    scope: bool,
) -> AudioResult<()> {
    if !scope {
        return Ok(());
    }
    let decoder = sample.decoder.as_ref().ok_or(AudioError::InvalidDecoder)?;
    let buf_size = decoder.buffer_size() as u32;
    let scope_size = sample.num_buffers * buf_size + PAD_SCOPE_BYTES as u32;
    source.sbuf_size = scope_size;
    source.sbuffer = Some(vec![0u8; scope_size as usize]);
    source.sbuf_tail = 0;
    source.sbuf_head = 0;
    Ok(())
}

/// Read one buffer from the decoder.
///
/// Returns `None` when pre-fill should stop: a decode of 0 bytes or a
/// decode error other than end of file.
fn decode_next(sample: &mut SoundSample) -> AudioResult<Option<DecodedBuffer>> {
    let looping = sample.looping;
    let decoder = sample.decoder.as_mut().ok_or(AudioError::InvalidDecoder)?;
    let mut buf = vec![0u8; decoder.buffer_size()];
    match decode_buffer(decoder.as_mut(), looping, &mut buf) {
        Ok(0) => Ok(None),
        Ok(n) => Ok(Some(DecodedBuffer::Data(DecodedData {
            bytes: buf,
            len: n,
        }))),
        Err(DecodeError::EndOfFile) => Ok(Some(DecodedBuffer::EndOfFile)),
        Err(_) => Ok(None),
    }
}

/// Queue one decoded buffer, record its size, notify callbacks, and add
/// scope data when scope capture is on.
fn queue_decoded_buffer(
    source: &mut SoundSource,
    sample: &mut SoundSample,
    buf_handle: usize,
    decoded: &DecodedData,
    params: &DecoderParams,
    scope: bool,
) {
    let data = &decoded.bytes[..decoded.len];
    let mixer_freq = mixer_mix::mixer_get_frequency();
    let mixer_fmt = mixer_mix::mixer_get_format();
    let _ = mixer_buffer::mixer_buffer_data(
        buf_handle,
        audio_format_to_mixer(params.format),
        data,
        params.freq,
        mixer_freq,
        mixer_fmt,
    );
    let _ = mixer_source::mixer_source_queue_buffers(source.handle, &[buf_handle]);
    source.queued_buf_sizes.push_back(decoded.len);
    let mut cbs = sample.callbacks.take();
    if let Some(ref mut cb) = cbs {
        cb.on_queue_buffer(sample, buf_handle);
    }
    sample.callbacks = cbs;
    if scope {
        add_scope_data(source, data);
    }
}

/// Invoke `on_end_chunk` at end of file, taking the callbacks out of the
/// sample first. Returns whether a new decoder was installed.
fn handle_end_of_file(sample: &mut SoundSample, buf_handle: usize) -> bool {
    let mut cbs = sample.callbacks.take();
    let replaced = if let Some(ref mut cb) = cbs {
        cb.on_end_chunk(sample, buf_handle)
    } else {
        false
    };
    sample.callbacks = cbs;
    replaced
}

/// Decode into the source's buffers until they are full or the decoder
/// stops producing data.
pub(super) fn prefill_buffers(
    source: &mut SoundSource,
    sample: &mut SoundSample,
    scope: bool,
) -> AudioResult<()> {
    let (params, num_buffers) = {
        let decoder = sample.decoder.as_ref().ok_or(AudioError::InvalidDecoder)?;
        (
            DecoderParams {
                freq: decoder.frequency(),
                format: decoder.format(),
            },
            sample.num_buffers as usize,
        )
    };
    let buf_handles: Vec<usize> = sample.buffers[..num_buffers.min(sample.buffers.len())].to_vec();
    for &buf_handle in &buf_handles {
        match decode_next(sample)? {
            None => break,
            Some(DecodedBuffer::EndOfFile) => {
                if !handle_end_of_file(sample, buf_handle) {
                    break;
                }
            }
            Some(DecodedBuffer::Data(decoded)) => {
                queue_decoded_buffer(source, sample, buf_handle, &decoded, &params, scope);
            }
        }
    }
    Ok(())
}
