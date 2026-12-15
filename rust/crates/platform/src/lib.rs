//! The OS platform: system services, files, display, audio, network and
//! paths behind the engine's host ports. The game installs it at start-up.

//! Unsafe code is allowed only in the modules that xtask quality's
//! `UNSAFE_ALLOWED` lists: `rd2d`, `macos`, `qos` and `os`.

use std::path::PathBuf;

pub mod audio_output;
mod compose;
pub mod headless;
pub mod host;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod net;
pub mod os;
#[cfg(target_os = "macos")]
pub mod qos;
pub mod rd2d;
pub mod rodio_device;
pub mod system;

/// Build and install the process platform: the replay clock and audio for a
/// replay, the OS clock and rodio otherwise.
pub fn install(replay: bool) {
    install_with(replay, uqm_engine::host::AudioMode::Device);
}

/// As `install`, with the audio selection made explicitly: `Silent` opens no
/// sound device of either kind.
pub fn install_with(replay: bool, audio: uqm_engine::host::AudioMode) {
    uqm_engine::host::install_platform(host::new_with(replay, audio));
}

/// Install the live platform once for tests that read the process clock.
#[cfg(test)]
pub(crate) fn install_once_for_tests() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| install(false));
}

/// Like [`install`], with no window: the explicit display policy for a
/// scripted run that is not native evidence. A replay is headless already.
pub fn install_headless(replay: bool) {
    install_headless_with(replay, uqm_engine::host::AudioMode::Device);
}

/// As [`install_headless`], with the audio selection made explicitly.
pub fn install_headless_with(replay: bool, audio: uqm_engine::host::AudioMode) {
    uqm_engine::host::install_platform(host::new_headless_with(replay, audio));
}

/// Keep upstream's per-user location; packaged content never changes this path.
pub fn default_config_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|home| PathBuf::from(home).join("AppData/Roaming"))
            })
            .unwrap_or_else(|| panic!("Windows must provide APPDATA or USERPROFILE"))
            .join("uqm")
    }
    #[cfg(unix)]
    {
        let Some(home) = std::env::home_dir() else {
            panic!("OS home directory unavailable");
        };
        home.join(".uqm/")
    }
}
