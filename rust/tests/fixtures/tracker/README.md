# Tracker reference fixtures

These small MODs and stereo float32 little-endian PCM files were decoded by the workstation's external libopenmpt 0.8.4, not by UQM's player. Production does not link this library. The library file SHA-256 was `dc914b304c7fde2ebcdb36d49ab561bd911ac829e4a41c05816cbb0f695ae53a`.

`generate_reference.py` constructs the modules and uses Python ctypes with `/opt/homebrew/lib/libopenmpt.dylib`. It enables linear interpolation, disables volume ramping and Amiga hardware emulation, selects stop-at-end playback and 50 percent stereo separation. At 200 percent libopenmpt pans these fixtures hard left and right; 50 percent gives the quarter width C's MikMod uses for a MOD without pan commands. `pcm-low.f32le` is the `pcm` module at 22050 Hz with nearest-neighbor interpolation, for low quality. After the last sample of a voice that does not loop, libopenmpt and UQM hold that sample, while MikMod interpolates towards zero. MikMod also rounds the sample position down at low quality, where libopenmpt and UQM round to the nearest. The fixtures contain no pan commands and no loops inside a sample; the unit tests in `tracker.rs` cover those. The comparison is with libopenmpt, so its tolerances say nothing about how close UQM is to MikMod, which mixes with whole-number volumes and ramps large volume and pan changes.

Run from the workspace root:

```sh
python3 rust/tests/fixtures/tracker/generate_reference.py
cd rust
cargo +1.97.1 test --test tracker_reference -- --nocapture
```

`reference.json` records each MOD's SHA-256, requested PCM prefix frame count, full externally rendered frame count, rendered duration, and libopenmpt's estimated duration. The tempo estimate differs from actual rendering: a row's BPM change applies after its first tick, and fractional tick frames are truncated independently. UQM's length contract follows rendered frames. Test tolerances are one i16 quantization step for peak gain, 0.0005 mean absolute float error for interpolated PCM and 0.003 for nearest-neighbor PCM. The non-looping fixture also verifies the sample-end mixer-offset decay at explicit external reference points within one i16 quantization step.

The fixtures exercise speed and BPM changes, pattern break, backward order jump, finite E6x loops, EEx row delay, arpeggio, slides, volume changes, note quantization including shipped short periods, sustained period 907, empty one-word instruments, gain and non-looping sample termination. They do not establish full ProTracker waveform parity.

`shipped-durations.json` records external duration measurements for all 63 installed UQM 0.8.0 modules. The optional integration tests read the existing content files rather than duplicating them here. Execute them with `cargo +1.97.1 test --test tracker_reference -- --ignored --nocapture`. Comparison PCM and direct-exit logs are written under `tmp/issue34-final-20261008/continuation-commfix/decoder/`.
