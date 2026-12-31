use super::*;

#[test]
fn a_panicking_mixer_leaves_silence_and_a_working_one_fills_the_buffer() {
    let mut working: FillAudio = Box::new(|output: &mut [f32]| output.fill(0.5));
    let mut output = [0.0; 4];
    assert!(fill_output(&mut working, &mut output));
    assert_eq!(output, [0.5; 4]);
    let mut broken: FillAudio = Box::new(|_: &mut [f32]| panic!("mixer"));
    assert!(!fill_output(&mut broken, &mut output));
    assert_eq!(output, [0.0; 4]);
}

#[test]
fn the_pump_starts_and_stops_with_or_without_a_device() {
    let fill: FillAudio = Box::new(|output: &mut [f32]| output.fill(0.0));
    if let Some(output) = start(AudioMode::Device, 44100, fill) {
        output.stop().unwrap();
    }
}

#[test]
fn a_refused_rate_falls_back_to_the_rate_of_the_device() {
    let refuse = |_| Err("not supported".to_owned());
    assert_eq!(accepted_rate(22050, |_| Ok(()), || Some(48000)), 22050);
    assert_eq!(accepted_rate(22050, refuse, || Some(48000)), 48000);
    assert_eq!(accepted_rate(22050, refuse, || None), 22050);
}

#[test]
fn a_device_that_cannot_open_still_has_its_mixer_pulled() {
    let (pulled, pulls) = mpsc::channel();
    let fill: FillAudio = Box::new(move |output| {
        output.fill(0.0);
        let _ = pulled.send(());
    });
    let output = start_selected::<()>(AudioMode::Device, 44100, fill, |_, _, _| {
        Err("no output audio device found".to_owned())
    })
    .expect("replacement output");
    pulls
        .recv_timeout(Duration::from_secs(2))
        .expect("mixer was pulled");
    output.stop().unwrap();
}

#[test]
fn a_device_that_fails_during_play_still_has_its_mixer_pulled() {
    let (pulled, pulls) = mpsc::channel();
    let fill: FillAudio = Box::new(move |output| {
        output.fill(0.0);
        let _ = pulled.send(());
    });
    // The device opens but never asks for samples and reports no error.
    let output = start_selected(AudioMode::Device, 44100, fill, |fill, _, _| Ok(fill))
        .expect("device output");
    pulls.recv_timeout(PATIENCE).expect("mixer was pulled");
    output.stop().unwrap();
}

#[test]
fn stalled_callbacks_pull_the_mixer_until_callback_progress_resumes() {
    let pulls = Arc::new(AtomicU64::new(0));
    let counter = pulls.clone();
    let fill: FillAudio = Box::new(move |output| {
        counter.fetch_add(1, Ordering::Relaxed);
        output.fill(0.0);
    });
    let (stats_tx, stats_rx) = mpsc::channel();
    let output = start_selected(AudioMode::Device, 44100, fill, move |mut fill, _, stats| {
        fill(&mut [0.0; 2]);
        stats.record(2, 44100, Duration::ZERO);
        stats_tx.send(stats).unwrap();
        Ok(())
    })
    .unwrap();
    let stats = stats_rx.recv().unwrap();
    let begin = Instant::now();
    while pulls.load(Ordering::Relaxed) == 1 {
        assert!(begin.elapsed() < PATIENCE, "the stalled mixer was pulled");
        std::thread::sleep(DEVICE_CHECK_PERIOD);
    }
    // The first wait lets a pull that had already begun finish.
    let after_callback = || {
        stats.record(2, 44100, Duration::ZERO);
        std::thread::sleep(DEVICE_CHECK_PERIOD * 3);
        pulls.load(Ordering::Relaxed)
    };
    assert_eq!(after_callback(), after_callback(), "the device plays again");
    output.stop().unwrap();
}

#[test]
fn a_device_that_resumes_ends_the_catch_up_at_once() {
    let pulls = Arc::new(AtomicU64::new(0));
    let counter = pulls.clone();
    let (pulled, first_pull) = mpsc::channel();
    let (stats_tx, stats_rx) = mpsc::channel::<Arc<CallbackStats>>();
    let mut device = None;
    // The device asks again during the first of about 87 catch-up pulls.
    let fill: FillAudio = Box::new(move |output| {
        output.fill(0.0);
        counter.fetch_add(1, Ordering::Relaxed);
        device
            .get_or_insert_with(|| stats_rx.recv().unwrap())
            .record(2, 44100, Duration::ZERO);
        let _ = pulled.send(());
    });
    let output = start_selected(AudioMode::Device, 44100, fill, move |fill, _, stats| {
        stats_tx.send(stats).unwrap();
        Ok(fill)
    })
    .unwrap();
    first_pull.recv_timeout(PATIENCE).expect("mixer was pulled");
    output.stop().unwrap();
    assert_eq!(pulls.load(Ordering::Relaxed), 1);
}

/// Far above any expected wait, for loaded machines.
const PATIENCE: Duration = Duration::from_secs(20);

/// A lost device whose thread never ends, so closing it never returns.
struct StuckClose;

impl Drop for StuckClose {
    fn drop(&mut self) {
        loop {
            std::thread::park();
        }
    }
}

#[test]
fn stop_returns_and_releases_the_mixer_when_a_lost_device_cannot_close() {
    let owner = Arc::new(());
    let retained = Arc::downgrade(&owner);
    let (pulled, pulls) = mpsc::channel();
    let fill: FillAudio = Box::new(move |output| {
        let _ = &owner;
        output.fill(0.0);
        let _ = pulled.send(());
    });
    let output = start_selected(AudioMode::Device, 44100, fill, |fill, _, _| {
        Ok((fill, StuckClose))
    })
    .expect("device output");
    pulls.recv_timeout(PATIENCE).expect("mixer was pulled");
    let (done, completed) = mpsc::channel();
    std::thread::spawn(move || done.send(output.stop()));
    completed
        .recv_timeout(PATIENCE)
        .expect("stop returned")
        .unwrap();
    assert!(retained.upgrade().is_none(), "the mixer was released");
}

#[test]
fn rate_probe_returns_when_stream_close_never_finishes() {
    let (done, completed) = mpsc::channel();
    std::thread::spawn(move || done.send(probe_rate(|| Ok(StuckClose))));
    completed
        .recv_timeout(PATIENCE)
        .expect("probe returned")
        .unwrap();
}

#[test]
fn the_stereo_mix_fits_the_channels_of_the_device() {
    for (channels, expected) in [
        (1, vec![0.5, -0.25]),
        (2, vec![0.75, 0.25, -0.5, 0.0]),
        (4, vec![0.75, 0.25, 0.0, 0.0, -0.5, 0.0, 0.0, 0.0]),
    ] {
        let mut mix = [0.75, 0.25, -0.5, 0.0].into_iter();
        let mut fill: FillAudio = Box::new(move |output| {
            for sample in output {
                *sample = mix.next().expect("two frames of the mix");
            }
        });
        let mut output = vec![9.0; expected.len()];
        assert!(fill_channels(&mut fill, &mut output, channels));
        assert_eq!(output, expected, "{channels} channels");
    }
}

#[test]
fn channel_conversion_handles_buffers_larger_than_the_stack_block() {
    let frames = DISCARD_BLOCK;
    let mut next = 0usize;
    let mut fill: FillAudio = Box::new(move |output| {
        for pair in output.as_chunks_mut::<2>().0 {
            pair[0] = next as f32;
            pair[1] = next as f32 + 2.0;
            next += 1;
        }
    });
    let mut output = vec![0.0; frames * 4];
    assert!(fill_channels(&mut fill, &mut output, 4));
    assert_eq!(&output[..4], &[0.0, 2.0, 0.0, 0.0]);
    assert_eq!(&output[output.len() - 4..], &[1023.0, 1025.0, 0.0, 0.0]);
}

#[test]
fn a_mixer_that_panics_is_not_called_again_for_the_same_buffer() {
    let calls = Arc::new(AtomicU64::new(0));
    let counter = calls.clone();
    let mut fill: FillAudio = Box::new(move |output| {
        output.fill(0.5);
        assert!(counter.fetch_add(1, Ordering::Relaxed) == 0, "mixer");
    });
    // Three blocks: the first is filled and the second panics.
    let mut output = vec![9.0; DISCARD_BLOCK / 2 * 3 * 4];
    assert!(!fill_channels(&mut fill, &mut output, 4));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(output.iter().all(|sample| *sample == 0.0));
}

#[test]
fn the_silent_selection_never_asks_the_system_for_a_device() {
    let asked = Arc::new(AtomicBool::new(false));
    let probe = asked.clone();
    let fill: FillAudio = Box::new(|output| output.fill(0.0));
    let output = start_selected::<()>(AudioMode::Silent, 44100, fill, move |_, _, _| {
        probe.store(true, Ordering::Release);
        Ok(())
    });
    output.unwrap().stop().unwrap();
    assert!(!asked.load(Ordering::Acquire), "no device was opened");
    // The same selection function still opens a device when one is asked for.
    let opened = start_selected(AudioMode::Device, 44100, Box::new(|_| {}), |_, _, _| Ok(()));
    opened.unwrap().stop().unwrap();
}

#[test]
fn the_silent_selection_pulls_samples_on_the_clock_and_discards_them() {
    let pulled = Arc::new(AtomicU64::new(0));
    let counter = pulled.clone();
    let fill: FillAudio = Box::new(move |output| {
        counter.fetch_add(output.len() as u64, Ordering::Relaxed);
        output.fill(0.0);
    });
    let output = start(AudioMode::Silent, 44100, fill).expect("silent output");
    let begin = std::time::Instant::now();
    std::thread::sleep(Duration::from_millis(500));
    output.stop().unwrap();
    let elapsed = begin.elapsed().as_secs_f64();
    let samples = pulled.load(Ordering::Relaxed);
    // The pump pulls on the clock at 88200 interleaved samples per second, so
    // the count is expected for the time the output was actually running. The
    // sleep can overshoot on a loaded machine, so the bound follows the
    // measured elapsed time rather than the nominal half second.
    let expected = (elapsed * samples_per_second(44100)) as u64;
    let tolerance = ((elapsed * samples_per_second(44100) * 0.3).round() as u64).max(2_000);
    assert!(
        samples.abs_diff(expected) <= tolerance,
        "silent output pulled {samples} samples in {elapsed:.3} s (expected {expected})"
    );
}

#[test]
fn a_panicking_mixer_in_silent_mode_is_reported_when_the_output_stops() {
    let (called, received) = mpsc::channel::<()>();
    let fill: FillAudio = Box::new(move |_| {
        let _ = called.send(());
        panic!("mixer")
    });
    let output = start(AudioMode::Silent, 44100, fill).expect("silent output");
    received
        .recv_timeout(Duration::from_secs(2))
        .expect("mixer was pulled");
    assert_eq!(output.stop().unwrap_err(), "mixer output callback failed");
}

#[test]
fn no_device_and_failed_open_release_the_callback_before_return_and_allow_retry() {
    for error in [
        "no output audio device found",
        "failed to build output stream",
        "failed to start playback",
    ] {
        let owner = Arc::new(());
        let retained = Arc::downgrade(&owner);
        let fill: FillAudio = Box::new(move |output| {
            let _ = &owner;
            output.fill(0.0);
        });
        let output = start_with::<()>(44100, &Arc::new(Mutex::new(fill)), move |_, _, _| {
            Err(error.to_owned())
        });
        assert!(output.is_none());
        assert!(
            retained.upgrade().is_none(),
            "failed device cannot retain pending callback"
        );
        let output = start_with(44100, &Arc::new(Mutex::new(Box::new(|_| {}))), |_, _, _| {
            Ok(())
        })
        .unwrap();
        output.stop().unwrap();
    }
}

#[test]
fn worker_and_callback_panics_are_reported_after_join() {
    for worker_panics in [false, true] {
        let (shutdown, stop) = mpsc::channel();
        let (released_tx, released) = mpsc::channel();
        let (completed_tx, completed) = mpsc::channel();
        let output = Box::new(CpalOutput {
            shutdown,
            released,
            completed,
            thread: std::thread::spawn(move || {
                let _ = released_tx.send(());
                let _ = completed_tx.send(());
                let _ = stop.recv();
                assert!(!worker_panics, "worker failure");
            }),
            failures: Arc::new(Failures {
                mixer: AtomicBool::new(!worker_panics),
                device_error: AtomicBool::default(),
            }),
            stats: Arc::default(),
        });
        let error = output.stop().unwrap_err();
        assert!(error.contains(if worker_panics {
            "worker panicked"
        } else {
            "callback failed"
        }));
    }
}

struct PendingCallback(Option<std::thread::JoinHandle<()>>);

impl Drop for PendingCallback {
    fn drop(&mut self) {
        let worker = self.0.take().expect("pending callback worker");
        assert!(worker.join().is_ok(), "pending callback worker panicked");
    }
}

#[test]
fn stop_waits_for_a_pending_callback_before_releasing_its_owner() {
    let owner = Arc::new(());
    let retained = Arc::downgrade(&owner);
    let (entered, entry) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let fill: FillAudio = Box::new(move |_| {
        let _ = &owner;
        entered.send(()).unwrap();
        released.recv().unwrap();
    });
    let output = start_with(44100, &Arc::new(Mutex::new(fill)), move |mut fill, _, _| {
        Ok(PendingCallback(Some(std::thread::spawn(move || {
            fill(&mut [0.0; 2]);
        }))))
    })
    .unwrap();
    entry.recv_timeout(PATIENCE).unwrap();
    let (done, completed) = mpsc::channel();
    let stopping = std::thread::spawn(move || {
        done.send(output.stop()).unwrap();
    });
    assert!(matches!(
        completed.recv_timeout(DEVICE_CHECK_PERIOD * 4),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(retained.upgrade().is_some());
    release.send(()).unwrap();
    completed.recv_timeout(PATIENCE).unwrap().unwrap();
    stopping.join().unwrap();
    assert!(retained.upgrade().is_none());
}

#[test]
fn callback_overruns_are_measured_against_the_requested_pcm_duration() {
    let stats = CallbackStats::default();
    stats.record(882, 44100, Duration::from_millis(9));
    stats.record(882, 44100, Duration::from_millis(10));
    stats.record(882, 44100, Duration::from_millis(11));
    assert_eq!(stats.calls.load(Ordering::Relaxed), 3);
    assert_eq!(stats.overruns.load(Ordering::Relaxed), 1);
    assert_eq!(stats.longest_ns.load(Ordering::Relaxed), 11_000_000);
}
