//! The default output device pulls stereo at the mixer rate from device-owned cursors.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use uqm_engine::host::{AudioMode, AudioOutput, FillAudio};

#[derive(Default)]
struct CallbackStats {
    calls: AtomicU64,
    overruns: AtomicU64,
    longest_ns: AtomicU64,
}

impl CallbackStats {
    fn record(&self, samples: usize, rate: u32, elapsed: Duration) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let nanos = elapsed.as_nanos().min(u128::from(u64::MAX)) as u64;
        self.longest_ns.fetch_max(nanos, Ordering::Relaxed);
        if elapsed.as_secs_f64() > samples as f64 / samples_per_second(rate) {
            self.overruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// What went wrong while the output was playing.
#[derive(Default)]
struct Failures {
    /// The mixer panicked; it is not called again.
    mixer: AtomicBool,
    /// The device reported an error; later ones are not printed.
    device_error: AtomicBool,
}

/// The cpal stream stays on its acquiring thread because it is not Send.
struct CpalOutput {
    shutdown: mpsc::Sender<()>,
    released: mpsc::Receiver<()>,
    completed: mpsc::Receiver<()>,
    thread: std::thread::JoinHandle<()>,
    failures: Arc<Failures>,
    stats: Arc<CallbackStats>,
}

impl AudioOutput for CpalOutput {
    fn stop(self: Box<Self>) -> Result<(), String> {
        let _ = self.shutdown.send(());
        if self.released.recv().is_err() {
            return self
                .thread
                .join()
                .map_err(|_| "mixer output worker panicked".to_owned());
        }
        match self.completed.recv_timeout(STREAM_CLOSE_BOUND) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.thread
                    .join()
                    .map_err(|_| "mixer output worker panicked".to_owned())?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        eprintln!(
            "[mixer_pump] callbacks={} overruns={} longest_ns={}",
            self.stats.calls.load(Ordering::Relaxed),
            self.stats.overruns.load(Ordering::Relaxed),
            self.stats.longest_ns.load(Ordering::Relaxed)
        );
        if self.failures.mixer.load(Ordering::Acquire) {
            return Err("mixer output callback failed".into());
        }
        Ok(())
    }
}

/// A silent run's output: the mixer is pulled at the device sample rate on
/// the real clock and the samples are dropped, so streams advance and
/// complete exactly as they would with a device.
struct DiscardOutput {
    shutdown: mpsc::Sender<()>,
    thread: std::thread::JoinHandle<bool>,
}

impl AudioOutput for DiscardOutput {
    fn stop(self: Box<Self>) -> Result<(), String> {
        let _ = self.shutdown.send(());
        match self.thread.join() {
            Ok(true) => Ok(()),
            Ok(false) => Err("mixer output callback failed".into()),
            Err(_) => Err("mixer output worker panicked".into()),
        }
    }
}

/// Interleaved stereo samples per second at the mixer rate.
fn samples_per_second(rate: u32) -> f64 {
    f64::from(rate) * 2.0
}

const DISCARD_BLOCK: usize = 1024;
const DISCARD_PERIOD: Duration = Duration::from_millis(5);
/// How often the output worker checks callback progress.
const DEVICE_CHECK_PERIOD: Duration = Duration::from_millis(50);
/// A device that asks for nothing this long is treated as lost.
const DEVICE_STALL_PERIOD: Duration = Duration::from_secs(1);
/// Closing can take forever on Linux, where cpal keeps retrying a lost device.
const STREAM_CLOSE_BOUND: Duration = Duration::from_secs(1);

fn start_discard(rate: u32, mut fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
    let (shutdown, stop) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("mixer pump".into())
        .spawn(move || discard(rate, &mut fill, &stop))
        .ok()?;
    Some(Box::new(DiscardOutput { shutdown, thread }))
}

/// Pull the mixer on the clock and drop the samples until told to stop; false
/// when the mixer panicked.
fn discard(rate: u32, fill: &mut FillAudio, stop: &mpsc::Receiver<()>) -> bool {
    let begin = Instant::now();
    let mut pulled: u64 = 0;
    let mut block = [0.0f32; DISCARD_BLOCK];
    loop {
        // Whole stereo frames only: the mixer alternates channels per sample.
        let due = (begin.elapsed().as_secs_f64() * samples_per_second(rate)) as u64 & !1;
        while pulled < due {
            let count = (due - pulled).min(DISCARD_BLOCK as u64) as usize;
            if !fill_output(fill, &mut block[..count]) {
                return false;
            }
            pulled += count as u64;
        }
        match stop.recv_timeout(DISCARD_PERIOD) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => return true,
        }
    }
}

/// The selected mixer output. Silent opens no device but still pulls the
/// mixer on the clock and discards the samples. A device that cannot be opened
/// or fails during play is replaced the same way, so music and speech still
/// reach their end.
pub fn start(mode: AudioMode, rate: u32, fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
    start_selected(mode, rate, fill, move |fill, failures, stats| {
        open(rate, fill, failures, stats)
    })
}

fn start_selected<R: 'static>(
    mode: AudioMode,
    rate: u32,
    fill: FillAudio,
    open: impl FnOnce(FillAudio, Arc<Failures>, Arc<CallbackStats>) -> Result<R, String>
        + Send
        + 'static,
) -> Option<Box<dyn AudioOutput>> {
    match mode {
        AudioMode::Device => {
            let shared = Arc::new(Mutex::new(fill));
            start_with(rate, &shared, open).or_else(|| {
                eprintln!("[mixer_pump] continuing without sound");
                start_discard(rate, share(&shared))
            })
        }
        AudioMode::Silent => start_discard(rate, fill),
    }
}

/// A callback writes silence rather than waiting for another mixer pull.
fn share(fill: &Arc<Mutex<FillAudio>>) -> FillAudio {
    let fill = fill.clone();
    Box::new(move |output| {
        let mut fill = match fill.try_lock() {
            Ok(fill) => fill,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => {
                output.fill(0.0);
                return;
            }
        };
        (*fill)(output);
    })
}

fn start_with<R: 'static>(
    rate: u32,
    fill: &Arc<Mutex<FillAudio>>,
    open: impl FnOnce(FillAudio, Arc<Failures>, Arc<CallbackStats>) -> Result<R, String>
        + Send
        + 'static,
) -> Option<Box<dyn AudioOutput>> {
    let (shutdown, stop) = mpsc::channel();
    let (released_tx, released) = mpsc::channel();
    let (completed_tx, completed) = mpsc::channel();
    let (admitted, admission) = mpsc::channel();
    let failures = Arc::new(Failures::default());
    let callback_failures = failures.clone();
    let worker_failures = failures.clone();
    let (device_fill, mut spare_fill) = (share(fill), share(fill));
    let shared = fill.clone();
    let stats = Arc::new(CallbackStats::default());
    let callback_stats = stats.clone();
    let worker_stats = stats.clone();
    let thread = std::thread::Builder::new()
        .name("mixer pump".into())
        .spawn(move || {
            let stream = match open(device_fill, callback_failures, callback_stats) {
                Ok(stream) => stream,
                Err(error) => {
                    eprintln!("[mixer_pump] {error}");
                    return;
                }
            };
            if admitted.send(()).is_err() {
                return;
            }
            let mut previous_calls = worker_stats.calls.load(Ordering::Relaxed);
            let mut stalled_at = None;
            let mut pulled = 0u64;
            let mut block = [0.0f32; DISCARD_BLOCK];
            let mut stopped = false;
            while !stopped && !worker_failures.mixer.load(Ordering::Acquire) {
                let calls = worker_stats.calls.load(Ordering::Relaxed);
                if calls != previous_calls {
                    previous_calls = calls;
                    stalled_at = None;
                    pulled = 0;
                } else {
                    let stall = stalled_at.get_or_insert_with(Instant::now);
                    if stall.elapsed() >= DEVICE_STALL_PERIOD {
                        let due =
                            (stall.elapsed().as_secs_f64() * samples_per_second(rate)) as u64 & !1;
                        // The device takes over again as soon as it asks.
                        while pulled < due
                            && worker_stats.calls.load(Ordering::Relaxed) == previous_calls
                        {
                            let count = (due - pulled).min(DISCARD_BLOCK as u64) as usize;
                            if !fill_output(&mut spare_fill, &mut block[..count]) {
                                worker_failures.mixer.store(true, Ordering::Release);
                                break;
                            }
                            pulled += count as u64;
                        }
                    }
                }
                stopped = !matches!(
                    stop.recv_timeout(DEVICE_CHECK_PERIOD),
                    Err(mpsc::RecvTimeoutError::Timeout)
                );
            }
            *shared.lock().unwrap_or_else(PoisonError::into_inner) =
                Box::new(|output| output.fill(0.0));
            let _ = released_tx.send(());
            drop(stream);
            let _ = completed_tx.send(());
        })
        .ok()?;
    if admission.recv().is_err() {
        if thread.join().is_err() {
            eprintln!("[mixer_pump] device acquisition worker panicked");
        }
        return None;
    }
    Some(Box::new(CpalOutput {
        shutdown,
        released,
        completed,
        thread,
        failures,
        stats,
    }))
}

/// The rate to run the mixer at: `wanted`, or the device's own rate when it
/// refuses that. Windows shared mode takes only the rates it is set up for.
pub fn output_rate(mode: AudioMode, wanted: u32) -> u32 {
    if mode == AudioMode::Silent {
        return wanted;
    }
    // Asked on a worker thread because a cpal stream is not Send.
    std::thread::spawn(move || accepted_rate(wanted, try_rate, device_rate))
        .join()
        .unwrap_or(wanted)
}

fn accepted_rate(
    wanted: u32,
    accepts: impl FnOnce(u32) -> Result<(), String>,
    device: impl FnOnce() -> Option<u32>,
) -> u32 {
    let Err(error) = accepts(wanted) else {
        return wanted;
    };
    let rate = device().unwrap_or(wanted);
    eprintln!("[mixer_pump] {wanted} Hz: {error}; using {rate} Hz");
    rate
}

/// Opens and closes a silent stream. The device's listed rates cannot answer
/// this: macOS lists hardware rates only but converts from any other.
fn try_rate(rate: u32) -> Result<(), String> {
    probe_rate(move || {
        open(
            rate,
            Box::new(|output| output.fill(0.0)),
            Arc::default(),
            Arc::default(),
        )
    })
}

fn probe_rate<R: 'static>(
    open: impl FnOnce() -> Result<R, String> + Send + 'static,
) -> Result<(), String> {
    let (answer_tx, answer_rx) = mpsc::channel();
    let (closed_tx, closed_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("mixer rate probe".into())
        .spawn(move || match open() {
            Ok(stream) => {
                let _ = answer_tx.send(Ok(()));
                drop(stream);
                let _ = closed_tx.send(());
            }
            Err(error) => {
                let _ = answer_tx.send(Err(error));
            }
        })
        .map_err(|error| format!("failed to start rate probe: {error}"))?;
    let answer = answer_rx
        .recv()
        .map_err(|_| "rate probe worker panicked".to_owned())?;
    if answer.is_ok() {
        let _ = closed_rx.recv_timeout(STREAM_CLOSE_BOUND);
    }
    answer
}

fn device_rate() -> Option<u32> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let config = cpal::default_host()
        .default_output_device()?
        .default_output_config()
        .ok()?;
    Some(config.sample_rate().0)
}

fn open(
    rate: u32,
    mut fill: FillAudio,
    failures: Arc<Failures>,
    stats: Arc<CallbackStats>,
) -> Result<cpal::Stream, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no output audio device found")?;
    // Windows shared mode takes only the channel count it is set up for.
    let channels = device
        .default_output_config()
        .map_or(2, |config| config.channels());
    let format = cpal::StreamConfig {
        channels,
        sample_rate: cpal::SampleRate(rate),
        buffer_size: cpal::BufferSize::Default,
    };
    let device_failures = failures.clone();
    let stream = device
        .build_output_stream(
            &format,
            move |output: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let start = Instant::now();
                if failures.mixer.load(Ordering::Acquire) {
                    output.fill(0.0);
                } else if !fill_channels(&mut fill, output, channels.into()) {
                    failures.mixer.store(true, Ordering::Release);
                }
                let samples = output.len() / usize::from(channels) * 2;
                stats.record(samples, rate, start.elapsed());
            },
            move |error| {
                if !device_failures.device_error.swap(true, Ordering::AcqRel) {
                    eprintln!("[mixer_pump] audio stream error: {error}");
                } else if cfg!(target_os = "linux") {
                    // cpal retries a failed ALSA write at once, so slow it down.
                    std::thread::sleep(DEVICE_CHECK_PERIOD);
                }
            },
            None,
        )
        .map_err(|error| format!("failed to build output stream: {error}"))?;
    stream
        .play()
        .map_err(|error| format!("failed to start playback: {error}"))?;
    Ok(stream)
}

/// Fill a device buffer of `channels` interleaved channels from the stereo mix:
/// one channel gets the average, more than two get it in the front pair.
fn fill_channels(fill: &mut FillAudio, output: &mut [f32], channels: usize) -> bool {
    if channels == 2 {
        return fill_output(fill, output);
    }
    let mut stereo = [0.0f32; DISCARD_BLOCK];
    for frames in output.chunks_mut(channels * (DISCARD_BLOCK / 2)) {
        let mix = &mut stereo[..frames.len() / channels * 2];
        if !fill_output(fill, mix) {
            output.fill(0.0);
            return false;
        }
        for (frame, mix) in frames
            .chunks_exact_mut(channels)
            .zip(mix.as_chunks::<2>().0)
        {
            if let [mono] = frame {
                *mono = (mix[0] + mix[1]) / 2.0;
            } else {
                frame.fill(0.0);
                frame[..2].copy_from_slice(mix);
            }
        }
    }
    true
}

fn fill_output(fill: &mut FillAudio, output: &mut [f32]) -> bool {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    if catch_unwind(AssertUnwindSafe(|| fill(output))).is_err() {
        output.fill(0.0);
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
