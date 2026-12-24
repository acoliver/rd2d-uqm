//! One decoder pass over a source: retire played buffers, decode and requeue.

use std::sync::Weak;

use parking_lot::Mutex;

use super::samples::{current_stream, decode_buffer};
use super::scope::{add_scope_data, remove_scope_data};
use super::{audio_format_to_mixer, find_tagged_buffer_internal};
use crate::sound::decoder::{DecodeError, DecodeResult};
use crate::sound::formats::AudioFormat;
use crate::sound::mixer::buffer as mixer_buffer;
use crate::sound::mixer::mix as mixer_mix;
use crate::sound::mixer::source as mixer_source;
use crate::sound::session::state as session;
use crate::sound::types::{SoundSample, SoundSource, SoundTag, BUFFER_SIZE};
use crate::sound::{replay_audio, trackplayer};

/// Deferred callback actions collected during source processing.
pub(super) enum DeferredCallback {
    EndStream,
    EndChunk { buf_handle: usize },
    TaggedBuffer { buf_handle: usize, tag_data: usize },
    QueueBuffer { buf_handle: usize },
}

/// Process one source's stream: decode, buffer, queue.
pub(super) fn process_source_stream(
    source_index: usize,
    stream: &Weak<Mutex<SoundSample>>,
    replay: bool,
) {
    let mut deferred: Vec<DeferredCallback> = Vec::new();
    {
        let mut source = match session().sources.get(source_index) {
            Some(s) => s.lock_arc(),
            None => return,
        };
        // The decoder thread captured `stream` under an earlier lock of this
        // source. C holds stream_mutex from that check through the processing; here
        // the lock is released in between, so a stop or a new stream may have won
        // the source since. Without this recheck the stale pass would queue buffers
        // and set stream_should_be_playing again, restarting a stopped stream.
        // `sample_arc` is dropped before `source` on every path.
        let Some(sample_arc) =
            current_stream(&source, stream).filter(|_| source.stream_should_be_playing)
        else {
            return;
        };
        let mut sample = sample_arc.lock();
        let processed = mixer_source::mixer_source_status(source.handle)
            .map(|status| status.processed)
            .unwrap_or(0);

        if processed == 0 {
            process_drained_source(&mut source, &mut sample, &mut deferred, replay);
            // Drop locks, execute deferred
            drop(sample);
            drop(sample_arc);
            drop(source);
            execute_deferred_callbacks(deferred, stream, source_index);
            return;
        }

        // Match C process_stream (stream.c:392-504) exactly:
        //   1. Unqueue buffer
        //   2. Process tagged buffer callback
        //   3. Remove scope data
        //   4. Check decoder->error from PREVIOUS decode (persistent state)
        //      - If EOF: call OnEndChunk(sample, last_q_buf), get new decoder
        //   5. Decode with (possibly new) decoder
        //   6. BufferData + Queue the buffer
        //   7. Update last_q_buf, fire OnQueueBuffer
        //
        // In C, decoder->error is persistent on the decoder struct. When
        // SoundDecoder_Decode returns partial bytes at EOF, those bytes ARE
        // queued, and decoder->error == EOF is only checked next iteration.
        // In Rust, decode() returns Err(EndOfFile) with no bytes, so we must
        // handle EOF immediately: fire EndChunk, get new decoder, re-decode.
        for _ in 0..processed {
            if refill_one_buffer(&mut source, &mut sample, &mut deferred) == RefillAction::Stop {
                break;
            }
        }
    } // locks dropped here

    execute_deferred_callbacks(deferred, stream, source_index);
}

/// Whether the pass goes on to the next processed buffer.
#[derive(PartialEq, Eq)]
enum RefillAction {
    Continue,
    Stop,
}

/// Restart a source that ran out of queued buffers, or end its stream.
fn process_drained_source(
    source: &mut SoundSource,
    sample: &mut SoundSample,
    deferred: &mut Vec<DeferredCallback>,
    replay: bool,
) {
    if !replay_audio::source_may_have_drained(source.handle, replay) {
        return;
    }
    let queued = mixer_source::mixer_source_status(source.handle)
        .map(|status| status.queued)
        .unwrap_or(0);
    if queued != 0 {
        return;
    }

    // If a decoder still exists, try to keep feeding the stream before ending.
    if refill_drained_source(source, sample, deferred) {
        source.stream_should_be_playing = true;
        let _ = mixer_source::mixer_source_play(source.handle);
    } else {
        source.stream_should_be_playing = false;
        deferred.push(DeferredCallback::EndStream);
    }
}

/// Decode into every buffer of the sample; returns whether any was queued.
fn refill_drained_source(
    source: &mut SoundSource,
    sample: &mut SoundSample,
    deferred: &mut Vec<DeferredCallback>,
) -> bool {
    let looping = sample.looping;
    let Some(decoder) = sample.decoder.as_mut() else {
        return false;
    };
    let mut did_queue = false;
    for &buf_handle in &sample.buffers {
        let mut buf = vec![0u8; decoder.buffer_size()];
        let (freq, format) = (decoder.frequency(), decoder.format());
        let n = match decode_buffer(decoder.as_mut(), looping, &mut buf) {
            Ok(n) => n,
            Err(DecodeError::EndOfFile) => {
                deferred.push(DeferredCallback::EndChunk { buf_handle });
                0
            }
            Err(_) => 0,
        };
        if n > 0 {
            queue_buffer(source, buf_handle, freq, format, &buf[..n]);
            deferred.push(DeferredCallback::QueueBuffer { buf_handle });
            did_queue = true;
        }
    }
    did_queue
}

/// Hand decoded data to the mixer and record it as the source's newest buffer.
fn queue_buffer(
    source: &mut SoundSource,
    buf_handle: usize,
    freq: u32,
    format: AudioFormat,
    data: &[u8],
) {
    let mixer_freq = mixer_mix::mixer_get_frequency();
    let mixer_fmt = mixer_mix::mixer_get_format();
    let mix_format = audio_format_to_mixer(format);
    let _ =
        mixer_buffer::mixer_buffer_data(buf_handle, mix_format, data, freq, mixer_freq, mixer_fmt);
    let _ = mixer_source::mixer_source_queue_buffers(source.handle, &[buf_handle]);
    source.last_q_buf = buf_handle;
    source.queued_buf_sizes.push_back(data.len());
}

/// Unqueue one processed buffer, decode into it and queue it again.
fn refill_one_buffer(
    source: &mut SoundSource,
    sample: &mut SoundSample,
    deferred: &mut Vec<DeferredCallback>,
) -> RefillAction {
    let buf_handle = match mixer_source::mixer_source_unqueue_buffers(source.handle, 1) {
        Ok(bufs) if !bufs.is_empty() => bufs[0],
        _ => return RefillAction::Stop,
    };

    defer_tagged_buffer(sample, deferred, buf_handle);

    // Scope remove — use actual decoded size tracked per buffer
    if source.sbuffer.is_some() {
        let buf_bytes = source.queued_buf_sizes.pop_front().unwrap_or(BUFFER_SIZE);
        remove_scope_data(source, buf_bytes);
    }

    let looping = sample.looping;
    let Some(decoder) = sample.decoder.as_mut() else {
        return RefillAction::Continue;
    };
    let mut buf = vec![0u8; decoder.buffer_size()];
    let decoded = match decode_buffer(decoder.as_mut(), looping, &mut buf) {
        Err(DecodeError::EndOfFile) => decode_next_chunk(source, sample, &mut buf),
        result => result,
    };
    let n = match decoded {
        // No data decoded — buffer lost (C comment: "should never get here")
        Ok(0) | Err(DecodeError::EndOfFile) => return RefillAction::Continue,
        Ok(n) => n,
        Err(_) => {
            source.stream_should_be_playing = false;
            return RefillAction::Stop;
        }
    };

    let (freq, format) = sample
        .decoder
        .as_ref()
        .map(|d| (d.frequency(), d.format()))
        .unwrap_or((22050, AudioFormat::Stereo16));
    queue_buffer(source, buf_handle, freq, format, &buf[..n]);
    deferred.push(DeferredCallback::QueueBuffer { buf_handle });
    if source.sbuffer.is_some() {
        add_scope_data(source, &buf[..n]);
    }
    RefillAction::Continue
}

/// Collect the tag callback of a buffer that has finished playing.
fn defer_tagged_buffer(
    sample: &SoundSample,
    deferred: &mut Vec<DeferredCallback>,
    buf_handle: usize,
) {
    if find_tagged_buffer_internal(sample, buf_handle).is_some() {
        let tag_data = sample
            .buffer_tags
            .iter()
            .filter_map(|t| t.as_ref())
            .find(|t| t.buf_handle == buf_handle)
            .map(|t| t.data)
            .unwrap_or(0);
        deferred.push(DeferredCallback::TaggedBuffer {
            buf_handle,
            tag_data,
        });
    }
}

/// Ask OnEndChunk for the next decoder and decode from it.
///
/// In C, decoder->error == EOF is checked at the START of the next iteration.
/// Our decode() returns no partial bytes at EOF, so the change of decoder has
/// to happen before this buffer can be filled.
fn decode_next_chunk(
    source: &mut SoundSource,
    sample: &mut SoundSample,
    buf: &mut [u8],
) -> DecodeResult<usize> {
    if source.end_chunk_failed {
        return Err(DecodeError::EndOfFile);
    }

    let mut cbs = sample.callbacks.take();
    let replaced = match cbs {
        Some(ref mut cb) => cb.on_end_chunk(sample, source.last_q_buf),
        None => false,
    };
    sample.callbacks = cbs;
    if !replaced {
        source.end_chunk_failed = true;
        return Err(DecodeError::EndOfFile);
    }

    // OnEndChunk succeeded — new decoder set. Now decode with it.
    let Some(decoder) = sample.decoder.as_mut() else {
        return Ok(0);
    };
    let decoded = decoder.decode(buf);
    if matches!(decoded, Err(DecodeError::EndOfFile)) {
        // The new decoder is already at its end, so do not ask for another.
        source.end_chunk_failed = true;
    }
    decoded
}

/// Execute the callbacks a pass collected, each under the source lock as in
/// C, with tag dispatch to the game between them and no lock held.
///
/// Holding the source lock across a callback is what keeps a concurrent stop
/// from returning while the callback still owns the sample.
pub(super) fn execute_deferred_callbacks(
    deferred: Vec<DeferredCallback>,
    stream: &Weak<Mutex<SoundSample>>,
    source_index: usize,
) {
    if deferred.is_empty() {
        return;
    }

    for action in deferred {
        let Some(source) = session().sources.get(source_index).map(|s| s.lock_arc()) else {
            return;
        };
        // The stream was stopped or replaced since the pass collected this.
        let Some(sample_arc) = current_stream(&source, stream) else {
            return;
        };

        let mut sample = sample_arc.lock();
        let mut cbs = sample.callbacks.take();
        match action {
            DeferredCallback::EndStream => {
                if let Some(ref mut cb) = cbs {
                    cb.on_end_stream(&mut sample);
                }
            }
            DeferredCallback::EndChunk { buf_handle } => {
                if let Some(ref mut cb) = cbs {
                    let _ = cb.on_end_chunk(&mut sample, buf_handle);
                }
            }
            DeferredCallback::TaggedBuffer {
                buf_handle,
                tag_data,
            } => {
                let tag = SoundTag {
                    buf_handle,
                    data: tag_data,
                };
                if let Some(ref mut cb) = cbs {
                    cb.on_tagged_buffer(&mut sample, &tag);
                }
            }
            DeferredCallback::QueueBuffer { buf_handle } => {
                if let Some(ref mut cb) = cbs {
                    cb.on_queue_buffer(&mut sample, buf_handle);
                }
            }
        }
        sample.callbacks = cbs;
        drop(sample);
        drop(sample_arc);
        drop(source);
        trackplayer::dispatch_tags();
    }
}
