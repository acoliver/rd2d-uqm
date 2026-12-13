use super::*;
use crate::io::fixture::TempMount;
use std::path::Path;
use std::sync::Arc;

#[test]
fn blit_observation_counts_partially_visible_frames_only() {
    use crate::graphics::canvas::{Canvas, PixelFormat};

    let frame = super::super::VideoFrame {
        width: 2,
        height: 2,
        data: vec![0; 4],
        timestamp: 0.0,
    };
    let canvas = Canvas::new(PixelFormat::Rgbx, 4, 3);

    for (x, y) in [(0, 0), (-1, -1), (3, 2)] {
        assert!(frame_intersects_canvas(&frame, x, y, &canvas));
    }
    for (x, y) in [(-2, 0), (0, -2), (4, 0), (0, 3)] {
        assert!(!frame_intersects_canvas(&frame, x, y, &canvas));
    }
}

/// Run `test` in a child process: each owns the process platform, the
/// content mount, the screen and the one movie slot.
fn in_child(test: &str, body: impl FnOnce(&crate::graphics::renderer::Renderer)) {
    in_child_with_graphics(test, false, body);
}

fn in_child_with_graphics(
    test: &str,
    display: bool,
    body: impl FnOnce(&crate::graphics::renderer::Renderer),
) {
    const CHILD: &str = "UQM_ENGINE_VIDEO_PLAYBACK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    crate::host::install_test(true);
    let renderer = crate::graphics::renderer::Renderer::new();
    if display {
        renderer
            .init_graphics(
                crate::host::platform(),
                1,
                0,
                crate::graphics::present::GraphicsOptions::default(),
                320,
                240,
            )
            .unwrap();
    } else {
        renderer.init_headless(crate::graphics::state::VideoMode::default());
    }
    body(&renderer);
    stop_player();
    crate::sound::audio_device::shutdown().unwrap();
    if display {
        renderer.uninit_graphics();
    } else {
        renderer.uninit_headless();
    }
}

fn addon(path: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .join("../sc2/content/addons/3dovideo")
            .join(path),
    )
    .unwrap()
}

fn logo_content() -> (TempMount, crate::resource::Content) {
    let mount = TempMount::new();
    for extension in ["duk", "frm", "hdr", "tbl"] {
        let name = format!("logo.{extension}");
        mount.write(&name, &addon(&format!("logo/{name}")));
    }
    mount.write(
        "video.rmp",
        b"fixture.video = 3DOVID:logo.duk
fixture.absent = 3DOVID:missing.duk
fixture.unsuffixed = 3DOVID:logo
fixture.other = 3DOVID:logo.mpg
fixture.broken = 3DOVID:broken.duk
",
    );
    mount.write("broken.duk", b"bad");
    let content = mount.content(c"video.rmp");
    (mount, content)
}

fn started() -> bool {
    super::super::movie::active().is_some_and(|movie| movie.borrow().playing())
}

fn active_audio() -> u32 {
    super::super::movie::active().map_or(0, |movie| movie.borrow().embedded_audio)
}

#[test]
fn a_movie_plays_reports_and_stops_on_drop() {
    in_child(
        "video::legacy::tests::a_movie_plays_reports_and_stops_on_drop",
        |renderer| {
            let (_mount, content) = logo_content();
            assert!(LoadedVideo::load(&content, c"fixture.unknown").is_err());
            let descriptor =
                LoadedVideo::load(&content, c"fixture.video").expect("logo descriptor");
            let playback = descriptor.play().expect("logo playback");
            drop(descriptor);
            assert!(started());
            assert!(playback.is_playing());
            assert_eq!(playback.position(), 0);
            playback.seek(100);
            assert!(playback.process_frame(renderer));
            drop(playback);
            assert!(!started());
            assert!(super::super::movie::active().is_none());
        },
    );
}

#[test]
fn missing_unsupported_and_corrupt_movies_do_not_start() {
    in_child(
        "video::legacy::tests::missing_unsupported_and_corrupt_movies_do_not_start",
        |_| {
            let (_mount, content) = logo_content();
            for resource in [
                c"fixture.absent",
                c"fixture.unsuffixed",
                c"fixture.other",
                c"fixture.broken",
            ] {
                let descriptor = LoadedVideo::load(&content, resource).expect("descriptor");
                assert!(descriptor.play().is_err(), "{resource:?}");
                assert!(!started());
            }
        },
    );
}

#[test]
fn starting_a_movie_stops_the_one_playing_and_stopping_the_player_ends_it() {
    in_child(
        "video::legacy::tests::starting_a_movie_stops_the_one_playing_and_stopping_the_player_ends_it",
        |renderer| {
            let (_mount, content) = logo_content();
            let descriptor = LoadedVideo::load(&content, c"fixture.video").expect("logo descriptor");
            let first = descriptor.play().expect("first playback");
            let second = descriptor.play().expect("second playback");
            assert!(second.is_playing());
            assert!(!second.naturally_completed());
            drop(first);
            assert!(second.is_playing());
            assert!(second.process_frame(renderer));
            assert!(!second.naturally_completed(), "still playing after one frame");
            drop(second);
            let third = descriptor.play().expect("third playback");
            let audio = active_audio();
            assert!(audio_device::is_playing(audio));
            stop_player();
            assert!(!audio_device::is_playing(audio));
            assert!(!third.process_frame(renderer));
            assert!(!third.is_playing());
            assert_eq!(third.position(), 0);
            assert!(
                !third.naturally_completed(),
                "a stopped movie did not finish naturally"
            );
        },
    );
}

#[test]
fn a_truncated_frame_table_completes_naturally_once_past_its_last_frame() {
    in_child(
        "video::legacy::tests::a_truncated_frame_table_completes_naturally_once_past_its_last_frame",
        |renderer| {
            let mount = TempMount::new();
            for extension in ["duk", "hdr", "tbl"] {
                let name = format!("logo.{extension}");
                mount.write(&name, &addon(&format!("logo/{name}")));
            }
            // A four-byte frame table declares exactly one frame, so the
            // wall-clock deadline is short and deterministic.
            mount.write("logo.frm", &[0, 0, 0, 0]);
            mount.write("video.rmp", b"fixture.video = 3DOVID:logo.duk
");
            let content = mount.content(c"video.rmp");
            let descriptor =
                LoadedVideo::load(&content, c"fixture.video").expect("one-frame descriptor");
            let playback = descriptor.play().expect("one-frame playback");
            assert!(playback.is_playing());
            assert!(!playback.naturally_completed());

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let mut processed = false;
            while playback.is_playing() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
                playback.process_frame(renderer);
                processed = true;
            }
            assert!(processed, "process_frame must run at least once");
            assert!(!playback.is_playing(), "the one-frame movie must end");
            assert!(
                playback.naturally_completed(),
                "running past the last frame finishes the movie"
            );
        },
    );
}

#[test]
fn a_table_admitted_bad_picture_after_the_first_blit_does_not_complete_naturally() {
    in_child(
        "video::legacy::tests::a_table_admitted_bad_picture_after_the_first_blit_does_not_complete_naturally",
        |renderer| {
            use crate::video::{VideoError, decoder::DukVideoDecoder};
            use std::time::{Duration, Instant};

            struct PlaybackLog(std::sync::Mutex<Option<String>>);
            impl log::Log for PlaybackLog {
                fn enabled(&self, _: &log::Metadata<'_>) -> bool {
                    true
                }
                fn log(&self, record: &log::Record<'_>) {
                    let message = record.args().to_string();
                    if message.starts_with("video blit_first ") {
                        eprintln!("{message}");
                    }
                    if let Some(terminal) = message.strip_prefix("video terminal reason=") {
                        eprintln!("{message}");
                        *self.0.lock().unwrap() = terminal.split_whitespace().next().map(str::to_owned);
                    }
                }
                fn flush(&self) {}
            }
            static LOGGER: PlaybackLog = PlaybackLog(std::sync::Mutex::new(None));
            log::set_logger(&LOGGER).unwrap();
            log::set_max_level(log::LevelFilter::Debug);

            let frm = addon("logo/logo.frm");
            let hdr = addon("logo/logo.hdr");
            let tbl = addon("logo/logo.tbl");
            let duk = addon("logo/logo.duk");
            assert!(frm.len() >= 8 && frm.len().is_multiple_of(4));
            assert_eq!(&frm[..4], &[0; 4]);
            let mut bad_duk = duk.clone();
            for entry in frm[4..].as_chunks::<4>().0 {
                let offset = u32::from_be_bytes(*entry) as usize;
                assert!(offset > 0);
                // Leave the frame offsets and audio sizes intact: play() predecodes audio.
                bad_duk[offset + 4..offset + 8].fill(0);
            }

            for (table, pictures, natural) in [
                (&frm[..4], duk.as_slice(), true),
                (frm.as_slice(), bad_duk.as_slice(), false),
            ] {
                let mut decoder = DukVideoDecoder::open_from_data(&hdr, &tbl, table, pictures)
                    .expect("frame table opens");
                let first = decoder.decode_frame(0).expect("valid first picture");
                assert_eq!(first.timestamp, 0.0);
                if natural {
                    assert!(matches!(decoder.decode_frame(1), Err(VideoError::Eof)));
                } else {
                    assert!(decoder.frame_count() > 1);
                    assert!(matches!(
                        decoder.decode_frame(1),
                        Err(VideoError::BadFile(reason)) if reason == "Frame data too short"
                    ));
                }

                let mount = TempMount::new();
                mount.write("logo.frm", table);
                mount.write("logo.duk", pictures);
                mount.write("logo.hdr", &hdr);
                mount.write("logo.tbl", &tbl);
                mount.write("video.rmp", b"fixture.video = 3DOVID:logo.duk\n");
                let content = mount.content(c"video.rmp");
                let descriptor = LoadedVideo::load(&content, c"fixture.video").unwrap();
                let playback = descriptor.play().expect("playback must start despite later corruption");
                assert!(playback.process_frame(renderer), "frame zero must play");
                assert_eq!(playback.blitted_frames.get(), 1);
                assert_eq!(playback.last_visible_seconds.get(), Some(0.0));
                assert!(!playback.naturally_completed());

                let deadline = Instant::now() + Duration::from_secs(30);
                while playback.is_playing() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                    playback.process_frame(renderer);
                }
                assert!(!playback.is_playing(), "playback must reach a terminal state");
                assert_eq!(playback.blitted_frames.get(), 1, "no second picture blits");
                assert_eq!(playback.naturally_completed(), natural);
                assert_eq!(
                    LOGGER.0.lock().unwrap().take().as_deref(),
                    Some(if natural { "finished" } else { "decode_error" }),
                );
            }
        },
    );
}

#[test]
fn dropping_a_replaced_movie_keeps_the_replacement_playing() {
    in_child(
        "video::legacy::tests::dropping_a_replaced_movie_keeps_the_replacement_playing",
        |renderer| {
            let (_mount, content) = logo_content();
            let descriptor =
                LoadedVideo::load(&content, c"fixture.video").expect("logo descriptor");
            let first = descriptor.play().expect("first playback");
            let first_audio = active_audio();
            assert_ne!(first_audio, 0, "the first movie has embedded audio");
            assert!(first.is_playing());
            assert!(audio_device::is_playing(first_audio));

            let second = descriptor.play().expect("replacement playback");
            let second_audio = active_audio();
            assert_ne!(second_audio, 0, "the replacement has embedded audio");
            assert_ne!(first_audio, second_audio);
            assert!(!audio_device::is_playing(first_audio));
            assert!(second.is_playing());
            assert!(audio_device::is_playing(second_audio));

            drop(first);

            assert!(second.is_playing(), "dropping A must not stop B's picture");
            assert!(
                audio_device::is_playing(second_audio),
                "dropping A must not stop B's embedded audio"
            );
            assert_eq!(active_audio(), second_audio);
            assert!(second.process_frame(renderer));
            assert!(!audio_device::is_playing(first_audio));

            drop(second);
            assert!(!started());
            assert!(super::super::movie::active().is_none());
            assert!(!audio_device::is_playing(second_audio));
        },
    );
}

#[test]
#[cfg(feature = "audio_heart")]
fn reconfigure_screen_close_and_session_shutdown_stop_embedded_audio() {
    in_child_with_graphics(
        "video::legacy::tests::reconfigure_screen_close_and_session_shutdown_stop_embedded_audio",
        true,
        |renderer| {
            use crate::configuration::runtime::{DisplaySettings, RuntimeSettings};
            use crate::graphics::context::ContextLease;

            let mut audio = crate::sound::audio_init::init_audio(crate::host::platform()).unwrap();
            let mut kernel = crate::kernel::Kernel::new();
            kernel.renderer = renderer.clone();
            assert!(kernel.open_screen());
            let (_mount, content) = logo_content();
            let descriptor = LoadedVideo::load(&content, c"fixture.video").unwrap();
            for boundary in 0..3 {
                let playback = descriptor.play().unwrap();
                let embedded = active_audio();
                assert_ne!(embedded, 0);
                assert!(audio_device::is_playing(embedded));
                match boundary {
                    0 => RuntimeSettings::apply(
                        &ContextLease::require(&kernel.renderer, kernel.screen_context),
                        Some(DisplaySettings {
                            driver: 1,
                            flags: 0,
                            width: 640,
                            height: 480,
                        }),
                        None,
                    ),
                    1 => kernel.close_screen(),
                    _ => audio.finish().unwrap(),
                }
                assert!(!playback.is_playing(), "boundary={boundary}");
                assert!(!playback.process_frame(renderer), "boundary={boundary}");
                assert!(!audio_device::is_playing(embedded), "boundary={boundary}");
                assert!(super::super::movie::active().is_none());
                drop(playback);
            }
            let mode = kernel.renderer.video_mode();
            assert_eq!((mode.width, mode.height), (640, 480));
        },
    );
}

#[test]
fn shipped_spin_retains_video_and_both_audio_tracks_after_descriptor_drop() {
    in_child(
        "video::legacy::tests::shipped_spin_retains_video_and_both_audio_tracks_after_descriptor_drop",
        |renderer| {
            let directory = TempMount::new();
            let ships = "addons/3dovideo/ships";
            std::fs::create_dir_all(directory.path_of(ships)).unwrap();
            for name in [
                "ship00.duk",
                "ship00.frm",
                "ship00.hdr",
                "ship00.tbl",
                "ship00.aif",
                "spin.aif",
            ] {
                directory.write(&format!("{ships}/{name}"), &addon(&format!("ships/{name}")));
            }
            directory.write("3dovideo.rmp", &addon("3dovideo.rmp"));
            assert!(crate::sound::audio_device::start());
            let content = directory.content(c"3dovideo.rmp");
            let descriptor =
                LoadedVideo::load(&content, c"slides.spins.00").expect("shipped spin descriptor");
            let playback = descriptor.play().expect("shipped spin playback");
            let music = Arc::downgrade(&playback.movie.borrow().audio.as_ref().expect("spin.aif").playback().0);
            let speech =
                Arc::downgrade(&playback.movie.borrow().speech.as_ref().expect("ship00.aif").playback().0);
            drop(descriptor);
            assert!(playback.is_playing());
            assert!(music.upgrade().is_some());
            assert!(speech.upgrade().is_some());
            assert!(playback.process_frame(renderer));
            drop(playback);
            assert!(music.upgrade().is_none());
            assert!(speech.upgrade().is_none());
            assert!(!started());
        },
    );
}
