//! Command-line option parsing for UQM — replaces C `parseOptions()`.
//!
//! Uses clap for parsing and returns the application-owned startup configuration.
//!
//! @plan Port parseOptions to Rust

use clap::Command;
use std::os::raw::c_int;

// ===========================================================================
//  C constants (mirrored from C headers)
// ===========================================================================

// TFB_GFXFLAGS_SCALE_* (gfx_common.h)
const TFB_GFXFLAGS_SCALE_XBRZ3: c_int = 1 << 8;
const TFB_GFXFLAGS_SCALE_XBRZ4: c_int = 1 << 9;
const TFB_GFXFLAGS_SCALE_HQXX: c_int = 1 << 7;
// audio_DRIVER_* (audiocore.h); the setup menu reads these values back.
const AUDIO_DRIVER_MIXSDL: c_int = 0;
const AUDIO_DRIVER_NOSOUND: c_int = 1;
// audio_QUALITY_* (audiocore.h)
const AUDIO_QUALITY_HIGH: c_int = 1 << 0;
const AUDIO_QUALITY_MEDIUM: c_int = 1 << 1;
const AUDIO_QUALITY_LOW: c_int = 1 << 2;
// TFB_SCALE_* (gfx_common.h)
use uqm_engine::graphics::{
    canvas::scale::TFB_SCALE_BILINEAR, canvas::scale::TFB_SCALE_STEP,
    canvas::scale::TFB_SCALE_TRILINEAR,
};
// OPT_PC / OPT_3DO (options.h)
const OPT_PC: c_int = 2;
const OPT_3DO: c_int = 1;

pub const DEFAULT_RESOLUTION_WIDTH: c_int = 1280;
pub const DEFAULT_RESOLUTION_HEIGHT: c_int = 960;
// ===========================================================================
//  Parsed options — accessible from C via FFI
// ===========================================================================

/// Run mode mirroring C's `runMode_normal/usage/version`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum RunMode {
    Normal = 0,
    Usage = 1,
    Version = 2,
    CheckContent = 3,
}

/// The full set of parsed options, equivalent to C's `options_struct`.
#[derive(Debug, Clone)]
pub struct ParsedOptions {
    pub log_file: Option<String>,
    pub run_mode: RunMode,
    pub config_dir: Option<String>,
    pub content_dir: Option<String>,
    pub addon_dir: Option<String>,
    pub addons: Vec<String>,
    pub graphics_backend: Option<String>,

    // Bool options
    pub opengl: bool,
    pub fullscreen: bool,
    pub scanlines: bool,
    pub show_fps: bool,
    pub keep_aspect_ratio: bool,
    pub use_3do_music: bool,
    pub use_remix_music: bool,
    pub use_speech: bool,
    pub subtitles: bool,
    pub stereo_sfx: bool,
    pub safe_mode: bool,

    // Int options
    pub scaler: c_int,
    pub sound_driver: c_int,
    pub sound_quality: c_int,
    pub which_coarse_scan: c_int,
    pub which_menu: c_int,
    pub which_fonts: c_int,
    pub which_intro: c_int,
    pub which_shield: c_int,
    pub smooth_scroll: c_int,
    pub melee_scale: c_int,

    // Float options
    pub gamma: f32,
    pub music_volume_scale: f32,
    pub sfx_volume_scale: f32,
    pub speech_volume_scale: f32,

    // Resolution
    pub resolution_width: c_int,
    pub resolution_height: c_int,
    /// Width and height read from the config file, which apply only together.
    pub saved_resolution: [Option<c_int>; 2],

    /// Player control templates from config file (None = use C defaults).
    pub player1_control: Option<c_int>,
    pub player2_control: Option<c_int>,

    /// Hosts, ports and input delay that network play starts with.
    pub netplay: uqm_modes::supermelee::netplay::netconnection::Options,

    /// Non-zero if parsing failed.
    pub parse_error: bool,

    /// Automation options (--automation-script, --automation-output).
    /// None when not supplied. When both are Some, automation is active.
    pub automation_script: Option<String>,
    pub automation_output: Option<String>,
    pub native_window_proof: Option<String>,
    pub replay: Option<String>,
    pub replay_summary: Option<String>,
    /// Compose frames in memory instead of opening a window. Only a replay or
    /// an automation script may ask for it; native evidence never may.
    pub headless_display: bool,
}

impl ParsedOptions {
    /// The audio selection the platform is built with: `--sound=none` (or the
    /// `audiodriver` setting) opens no sound device of any kind.
    pub fn audio_mode(&self) -> uqm_engine::host::AudioMode {
        if self.sound_driver == AUDIO_DRIVER_NOSOUND {
            uqm_engine::host::AudioMode::Silent
        } else {
            uqm_engine::host::AudioMode::Device
        }
    }
}

impl Default for ParsedOptions {
    fn default() -> Self {
        Self {
            log_file: None,
            run_mode: RunMode::Normal,
            config_dir: None,
            content_dir: None,
            addon_dir: None,
            addons: Vec::new(),
            graphics_backend: None,
            opengl: false,
            fullscreen: false,
            scanlines: false,
            show_fps: false,
            keep_aspect_ratio: true,
            use_3do_music: true,
            use_remix_music: true,
            use_speech: true,
            subtitles: true,
            stereo_sfx: true,
            safe_mode: false,
            scaler: TFB_GFXFLAGS_SCALE_XBRZ3,
            sound_driver: AUDIO_DRIVER_MIXSDL,
            sound_quality: AUDIO_QUALITY_HIGH,
            which_coarse_scan: OPT_3DO,
            which_menu: OPT_PC,
            which_fonts: OPT_PC,
            which_intro: OPT_3DO,
            which_shield: OPT_3DO,
            smooth_scroll: OPT_3DO,
            melee_scale: TFB_SCALE_TRILINEAR,
            gamma: 1.0,
            music_volume_scale: 1.0,
            sfx_volume_scale: 1.0,
            speech_volume_scale: 1.0,
            resolution_width: DEFAULT_RESOLUTION_WIDTH,
            resolution_height: DEFAULT_RESOLUTION_HEIGHT,
            saved_resolution: [None; 2],
            player1_control: None,
            player2_control: None,
            netplay: Default::default(),
            parse_error: false,
            automation_script: None,
            automation_output: None,
            native_window_proof: None,
            replay: None,
            replay_summary: None,
            headless_display: false,
        }
    }
}

// ===========================================================================
//  Clap command definition
// ===========================================================================

mod arguments;

pub fn build_command() -> Command {
    arguments::build(
        Command::new("uqm")
            .about("The Ur-Quan Masters")
            .disable_help_flag(true)
            .disable_version_flag(true),
    )
}

// ===========================================================================
//  Parsing logic
// ===========================================================================

/// Parse command-line arguments and store the result globally.
///
/// Returns the parsed [`ParsedOptions`]. Also stores them for C FFI access.
///
/// On macOS, filters out the `-psn_XXXX` argument that Finder injects.
/// If no content directory is specified, searches common locations.
///
/// Priority: CLI args > config file (`uqm.cfg`) > compiled defaults.
/// `--safe` skips the config file.
pub fn parse(args: &[String]) -> ParsedOptions {
    // The arguments decide whether and where to read the config file, and
    // apply again on top of it.
    let mut opts = ParsedOptions::default();
    parse_args_into(args, &mut opts);
    if !opts.parse_error && opts.run_mode == RunMode::Normal && !opts.safe_mode {
        opts = load_config_defaults(opts.config_dir.as_deref());
        parse_args_into(args, &mut opts);
    }

    if !opts.parse_error && opts.run_mode == RunMode::Normal && opts.content_dir.is_none() {
        opts.content_dir = super::content::locate(None)
            .ok()
            .map(|path| path.to_string_lossy().into_owned());
    }
    opts
}

/// Load config file values from `{config_dir}/uqm.cfg`.
///
/// The config file format is `key = TYPE:value` where TYPE is
/// BOOLEAN, INT32, or STRING. These values provide defaults that
/// CLI args can override.
fn load_config_defaults(explicit_dir: Option<&str>) -> ParsedOptions {
    let mut opts = ParsedOptions::default();

    let config_dir = match super::dir_prep::config_path(explicit_dir) {
        Ok(path) => path,
        Err(_) => return opts,
    };
    let cfg_path = config_dir.join("uqm.cfg");

    let content = match std::fs::read_to_string(&cfg_path) {
        Ok(c) => c,
        Err(_) => return opts, // no config file is fine
    };

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            apply_config_value(&mut opts, key.trim(), val.trim());
        }
    }
    tracing::debug!("Loaded config from {}", cfg_path.display());
    opts
}

/// Apply a single config file key=value pair to ParsedOptions.
fn apply_config_value(opts: &mut ParsedOptions, key: &str, raw_val: &str) {
    // raw_val is "TYPE:value" e.g. "BOOLEAN:true", "INT32:960", "STRING:mixsdl"
    let Some((vtype, vstr)) = raw_val.split_once(':') else {
        return;
    };

    match vtype {
        "BOOLEAN" => apply_boolean_config(opts, key, vstr),
        "INT32" => apply_int32_config(opts, key, vstr),
        "STRING" => apply_string_config(opts, key, vstr),
        _ => {}
    }
}

fn apply_boolean_config(opts: &mut ParsedOptions, key: &str, vstr: &str) {
    let enabled = vstr == "true";
    let (pc_when_on, three_do_when_on) = if enabled {
        (OPT_PC, OPT_3DO)
    } else {
        (OPT_3DO, OPT_PC)
    };
    match key {
        // alwaysgl only applies when true
        "alwaysgl" if enabled => opts.opengl = true,
        "usegl" => opts.opengl = enabled,
        "fullscreen" => opts.fullscreen = enabled,
        "scanlines" => opts.scanlines = enabled,
        "showfps" => opts.show_fps = enabled,
        "keepaspectratio" => opts.keep_aspect_ratio = enabled,
        "subtitles" => opts.subtitles = enabled,
        "textmenu" => opts.which_menu = pc_when_on,
        "textgradients" => opts.which_fonts = pc_when_on,
        "iconicscan" => opts.which_coarse_scan = three_do_when_on,
        "smoothscroll" => opts.smooth_scroll = three_do_when_on,
        "pulseshield" => opts.which_shield = three_do_when_on,
        "3domovies" => opts.which_intro = three_do_when_on,
        "3domusic" => opts.use_3do_music = enabled,
        "remixmusic" => opts.use_remix_music = enabled,
        "speech" => opts.use_speech = enabled,
        "smoothmelee" => {
            opts.melee_scale = if enabled {
                TFB_SCALE_TRILINEAR
            } else {
                TFB_SCALE_STEP
            }
        }
        "positionalsfx" => opts.stereo_sfx = enabled,
        _ => {} // unknown key, skip
    }
}

fn apply_int32_config(opts: &mut ParsedOptions, key: &str, vstr: &str) {
    let Ok(value) = vstr.parse::<i32>() else {
        return;
    };
    match key {
        "reswidth" => opts.saved_resolution[0] = Some(value),
        "resheight" => opts.saved_resolution[1] = Some(value),
        "gamma" => {
            opts.gamma = if (30..=9900).contains(&value) {
                value as f32 / 1000.0
            } else {
                ParsedOptions::default().gamma
            };
        }
        "musicvol" => opts.music_volume_scale = value.clamp(0, 100) as f32 / 100.0,
        "sfxvol" => opts.sfx_volume_scale = value.clamp(0, 100) as f32 / 100.0,
        "speechvol" => opts.speech_volume_scale = value.clamp(0, 100) as f32 / 100.0,
        "player1control" => opts.player1_control = Some(value),
        "player2control" => opts.player2_control = Some(value),
        _ => {} // unknown key, skip
    }
    if let [Some(width), Some(height)] = opts.saved_resolution {
        opts.resolution_width = width;
        opts.resolution_height = height;
    }
}

fn apply_string_config(opts: &mut ParsedOptions, key: &str, vstr: &str) {
    match key {
        "scaler" => {
            opts.scaler = match vstr {
                "hq" => TFB_GFXFLAGS_SCALE_HQXX,
                "xbrz3" => TFB_GFXFLAGS_SCALE_XBRZ3,
                "xbrz4" => TFB_GFXFLAGS_SCALE_XBRZ4,
                "none" | "no" => 0,
                _ => opts.scaler,
            };
        }
        "audiodriver" => {
            opts.sound_driver = match vstr {
                "mixsdl" => AUDIO_DRIVER_MIXSDL,
                "none" | "nosound" => AUDIO_DRIVER_NOSOUND,
                _ => opts.sound_driver,
            };
        }
        "audioquality" => {
            opts.sound_quality = match vstr {
                "low" => AUDIO_QUALITY_LOW,
                "medium" => AUDIO_QUALITY_MEDIUM,
                "high" => AUDIO_QUALITY_HIGH,
                _ => opts.sound_quality,
            };
        }
        _ => {} // unknown key, skip
    }
}

fn parse_args_into(args: &[String], opts: &mut ParsedOptions) {
    // macOS: Finder injects -psn_XXXXXX on double-click launch.
    if args.len() >= 2 && args[1].starts_with("-psn_") {
        return;
    }

    let cmd = build_command();
    let matches = match cmd.try_get_matches_from(args) {
        Ok(m) => m,
        Err(_) => {
            opts.parse_error = true;
            return;
        }
    };

    if matches.get_flag("help") {
        opts.run_mode = RunMode::Usage;
        return;
    }
    if matches.get_flag("version") {
        opts.run_mode = RunMode::Version;
        return;
    }

    if matches.get_flag("check-content") {
        opts.run_mode = RunMode::CheckContent;
    }
    apply_display_arguments(&matches, opts);
    apply_path_arguments(&matches, opts);
    if !apply_enum_arguments(&matches, opts) {
        return;
    }
    apply_choice_arguments(&matches, opts);
    apply_scalar_arguments(&matches, opts);
    apply_network_arguments(&matches, opts);
}

fn apply_display_arguments(matches: &clap::ArgMatches, opts: &mut ParsedOptions) {
    // Resolution: WIDTHxHEIGHT
    if let Some(res) = matches.get_one::<String>("res") {
        if let Some((w, h)) = parse_resolution(res) {
            opts.resolution_width = w;
            opts.resolution_height = h;
        }
    }

    // Bool flags
    if matches.get_flag("fullscreen") {
        opts.fullscreen = true;
    }
    if matches.get_flag("windowed") {
        opts.fullscreen = false;
    }
    if matches.get_flag("opengl") {
        opts.opengl = true;
    }
    if matches.get_flag("nogl") {
        opts.opengl = false;
    }
    if matches.get_flag("scanlines") {
        opts.scanlines = true;
    }
    if matches.get_flag("fps") {
        opts.show_fps = true;
    }
    if matches.get_flag("keepaspectratio") {
        opts.keep_aspect_ratio = true;
    }
    if matches.get_flag("nosubtitles") {
        opts.subtitles = false;
    }
    if matches.get_flag("stereosfx") {
        opts.stereo_sfx = true;
    }
    if matches.get_flag("safe") {
        opts.safe_mode = true;
    }
}

fn apply_path_arguments(matches: &clap::ArgMatches, opts: &mut ParsedOptions) {
    // String options
    if let Some(v) = matches.get_one::<String>("configdir") {
        opts.config_dir = Some(v.clone());
    }
    if let Some(v) = matches.get_one::<String>("contentdir") {
        opts.content_dir = Some(v.clone());
    }
    if let Some(v) = matches.get_one::<String>("addondir") {
        opts.addon_dir = Some(v.clone());
    }
    if let Some(v) = matches.get_one::<String>("logfile") {
        opts.log_file = Some(v.clone());
    }
    if let Some(v) = matches.get_one::<String>("renderer") {
        opts.graphics_backend = Some(v.clone());
    }

    opts.replay = matches.get_one::<String>("replay").cloned();
    opts.replay_summary = matches.get_one::<String>("replay-summary").cloned();

    // Automation options
    if let Some(v) = matches.get_one::<String>("automation-script") {
        opts.automation_script = Some(v.clone());
    }
    if let Some(v) = matches.get_one::<String>("automation-output") {
        opts.automation_output = Some(v.clone());
    }
    #[cfg(feature = "debug-process")]
    if let Some(v) = matches.get_one::<String>("native-window-proof") {
        opts.native_window_proof = Some(v.clone());
    }

    opts.headless_display = matches.get_flag("headless-display");
    if opts.headless_display
        && (opts.replay.is_none() && opts.automation_script.is_none()
            || opts.native_window_proof.is_some())
    {
        // A window-less run is for scripted runs only, and native evidence
        // needs a real window, so neither an interactive launch nor a
        // native proof may ask for it.
        opts.parse_error = true;
        return;
    }

    // Addons (can be specified multiple times)
    if let Some(addons) = matches.get_many::<String>("addon") {
        opts.addons = addons.cloned().collect();
    }
}

/// Apply enumerated selections. Returns false when a value is unrecognized,
/// which stops argument parsing exactly as the combined parser did.
fn apply_enum_arguments(matches: &clap::ArgMatches, opts: &mut ParsedOptions) -> bool {
    // List/enum options
    if let Some(v) = matches.get_one::<String>("scale") {
        opts.scaler = match v.as_str() {
            "xbrz3" => TFB_GFXFLAGS_SCALE_XBRZ3,
            "xbrz4" => TFB_GFXFLAGS_SCALE_XBRZ4,
            "hq" => TFB_GFXFLAGS_SCALE_HQXX,
            "none" | "no" => 0,
            _ => {
                opts.parse_error = true;
                return false;
            }
        };
    }
    if let Some(v) = matches.get_one::<String>("meleezoom") {
        opts.melee_scale = match v.as_str() {
            "smooth" | "3do" => TFB_SCALE_TRILINEAR,
            "step" | "pc" => TFB_SCALE_STEP,
            "bilinear" => TFB_SCALE_BILINEAR,
            _ => {
                opts.parse_error = true;
                return false;
            }
        };
    }
    if let Some(v) = matches.get_one::<String>("audioquality") {
        opts.sound_quality = match v.as_str() {
            "low" => AUDIO_QUALITY_LOW,
            "medium" => AUDIO_QUALITY_MEDIUM,
            "high" => AUDIO_QUALITY_HIGH,
            _ => {
                opts.parse_error = true;
                return false;
            }
        };
    }
    if let Some(v) = matches.get_one::<String>("sound") {
        opts.sound_driver = match v.as_str() {
            "mixsdl" => AUDIO_DRIVER_MIXSDL,
            "none" | "nosound" => AUDIO_DRIVER_NOSOUND,
            _ => {
                opts.parse_error = true;
                return false;
            }
        };
    }
    true
}

fn apply_choice_arguments(matches: &clap::ArgMatches, opts: &mut ParsedOptions) {
    // 3do/pc choice options
    if let Some(v) = matches.get_one::<String>("intro") {
        opts.which_intro = parse_choice(v, opts);
    }
    if let Some(v) = matches.get_one::<String>("cscan") {
        opts.which_coarse_scan = parse_choice(v, opts);
    }
    if let Some(v) = matches.get_one::<String>("menu") {
        opts.which_menu = parse_choice(v, opts);
    }
    if let Some(v) = matches.get_one::<String>("font") {
        opts.which_fonts = parse_choice(v, opts);
    }
    if let Some(v) = matches.get_one::<String>("shield") {
        opts.which_shield = parse_choice(v, opts);
    }
    if let Some(v) = matches.get_one::<String>("scroll") {
        opts.smooth_scroll = parse_choice(v, opts);
    }
}

fn apply_scalar_arguments(matches: &clap::ArgMatches, opts: &mut ParsedOptions) {
    // Volume options (0-100 → 0.0-1.0 scale)
    if let Some(v) = matches.get_one::<String>("musicvol") {
        opts.music_volume_scale = parse_volume(v).unwrap_or_else(|| {
            opts.parse_error = true;
            1.0
        });
    }
    if let Some(v) = matches.get_one::<String>("sfxvol") {
        opts.sfx_volume_scale = parse_volume(v).unwrap_or_else(|| {
            opts.parse_error = true;
            1.0
        });
    }
    if let Some(v) = matches.get_one::<String>("speechvol") {
        opts.speech_volume_scale = parse_volume(v).unwrap_or_else(|| {
            opts.parse_error = true;
            1.0
        });
    }

    // Gamma
    if let Some(v) = matches.get_one::<String>("gamma") {
        opts.gamma = v.parse().unwrap_or_else(|_| {
            opts.parse_error = true;
            1.0
        });
    }
}

fn apply_network_arguments(matches: &clap::ArgMatches, opts: &mut ParsedOptions) {
    use uqm_modes::supermelee::netplay::MAX_INPUT_DELAY;
    let names = [("nethost1", "netport1"), ("nethost2", "netport2")];
    for (peer, (host, port)) in opts.netplay.peer.iter_mut().zip(names) {
        if let Some(host) = matches.get_one::<String>(host) {
            peer.server = false;
            peer.host.clone_from(host);
        }
        if let Some(port) = matches.get_one::<String>(port) {
            peer.port.clone_from(port);
        }
    }
    if let Some(v) = matches.get_one::<String>("netdelay") {
        match v.parse() {
            Ok(delay) if delay <= MAX_INPUT_DELAY => opts.netplay.input_delay = delay,
            _ => opts.parse_error = true,
        }
    }
}

fn parse_resolution(s: &str) -> Option<(c_int, c_int)> {
    let (w, h) = s.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn parse_volume(s: &str) -> Option<f32> {
    let v: i32 = s.parse().ok()?;
    if !(0..=100).contains(&v) {
        return None;
    }
    Some(v as f32 / 100.0)
}

/// Parse a "3do"/"pc" choice value, setting parse_error on invalid input.
fn parse_choice(v: &str, opts: &mut ParsedOptions) -> c_int {
    match v {
        "3do" => OPT_3DO,
        "pc" => OPT_PC,
        _ => {
            opts.parse_error = true;
            OPT_PC
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> ParsedOptions {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        // Bypass config file loading for unit tests
        let mut opts = ParsedOptions::default();
        parse_args_into(&owned, &mut opts);
        opts
    }

    #[test]
    fn test_defaults() {
        let opts = parse(&["uqm"]);
        assert_eq!(opts.run_mode, RunMode::Normal);
        assert!(!opts.opengl);
        assert!(!opts.fullscreen);
        assert!(opts.keep_aspect_ratio);
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_XBRZ3);
        assert_eq!(opts.sound_driver, AUDIO_DRIVER_MIXSDL);
        assert_eq!(DEFAULT_RESOLUTION_WIDTH, 1280);
        assert_eq!(DEFAULT_RESOLUTION_HEIGHT, 960);
        assert_eq!(opts.resolution_width, DEFAULT_RESOLUTION_WIDTH);
        assert_eq!(opts.resolution_height, DEFAULT_RESOLUTION_HEIGHT);
    }

    #[test]
    fn test_help() {
        let opts = parse(&["uqm", "-h"]);
        assert_eq!(opts.run_mode, RunMode::Usage);
    }

    #[test]
    fn help_describes_desktop_rendering_and_sound() {
        let help = build_command()
            .render_long_help()
            .to_string()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for option in [
            "--opengl Legacy flag",
            "--nogl Legacy flag",
            "--renderer <NAME> Legacy option",
        ] {
            assert!(help.contains(&format!(
                "{option}; desktop rendering always uses Real Disunity"
            )));
        }
        assert!(help.contains("--sound <DRIVER> Device audio (mixsdl) or silence (none, nosound)"));
        assert!(!help.contains("openal"));
    }

    #[test]
    fn test_version() {
        let opts = parse(&["uqm", "-v"]);
        assert_eq!(opts.run_mode, RunMode::Version);
    }

    #[test]
    fn test_resolution() {
        let opts = parse(&["uqm", "-r", "1920x1080"]);
        assert_eq!(opts.resolution_width, 1920);
        assert_eq!(opts.resolution_height, 1080);
    }

    #[test]
    fn test_resolution_long() {
        let opts = parse(&["uqm", "--res=640x480"]);
        assert_eq!(opts.resolution_width, 640);
        assert_eq!(opts.resolution_height, 480);
    }

    #[test]
    fn test_opengl_short() {
        let opts = parse(&["uqm", "-o"]);
        assert!(opts.opengl);
    }

    #[test]
    fn test_opengl_long() {
        let opts = parse(&["uqm", "--opengl"]);
        assert!(opts.opengl);
    }

    #[test]
    fn test_nogl() {
        let opts = parse(&["uqm", "-x"]);
        assert!(!opts.opengl);
    }

    #[test]
    fn scaler_options_use_graphics_flag_bits_without_enabling_fullscreen() {
        for (name, expected) in [
            ("xbrz3", 1 << 8),
            ("xbrz4", 1 << 9),
            ("hq", 1 << 7),
            ("none", 0),
        ] {
            let opts = parse(&["uqm", "--scale", name]);
            assert_eq!(opts.scaler, expected, "{name}");
            assert_eq!(
                opts.scaler & 7,
                0,
                "scaler must not enable fullscreen, FPS or scanlines"
            );
        }
        assert_eq!(ParsedOptions::default().scaler, 1 << 8);
    }

    #[test]
    fn test_fullscreen_windowed() {
        let opts = parse(&["uqm", "-f"]);
        assert!(opts.fullscreen);
        let opts = parse(&["uqm", "-w"]);
        assert!(!opts.fullscreen);
    }

    #[test]
    fn test_scale_xbrz4() {
        let opts = parse(&["uqm", "-c", "xbrz4"]);
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_XBRZ4);
    }

    #[test]
    fn test_scale_hq() {
        let opts = parse(&["uqm", "-c", "hq"]);
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_HQXX);
    }

    #[test]
    fn test_scale_none() {
        let opts = parse(&["uqm", "-c", "none"]);
        assert_eq!(opts.scaler, 0);
    }

    #[test]
    fn melee_zoom_matches_graphics_scale_modes() {
        assert_eq!(parse(&["uqm"]).melee_scale, TFB_SCALE_TRILINEAR);
        for (name, mode) in [
            ("step", TFB_SCALE_STEP),
            ("pc", TFB_SCALE_STEP),
            ("smooth", TFB_SCALE_TRILINEAR),
            ("3do", TFB_SCALE_TRILINEAR),
            ("bilinear", TFB_SCALE_BILINEAR),
        ] {
            let opts = parse(&["uqm", "--meleezoom", name]);
            assert!(!opts.parse_error, "{name}");
            assert_eq!(opts.melee_scale, mode, "{name}");
        }
        for (value, mode) in [("false", TFB_SCALE_STEP), ("true", TFB_SCALE_TRILINEAR)] {
            let mut opts = ParsedOptions::default();
            apply_config_value(&mut opts, "smoothmelee", &format!("BOOLEAN:{value}"));
            assert_eq!(opts.melee_scale, mode, "smoothmelee={value}");
        }
    }

    #[test]
    fn test_melee_zoom() {
        let opts = parse(&["uqm", "-b", "step"]);
        assert_eq!(opts.melee_scale, TFB_SCALE_STEP);
        let opts = parse(&["uqm", "-b", "smooth"]);
        assert_eq!(opts.melee_scale, TFB_SCALE_TRILINEAR);
    }

    #[test]
    fn test_volumes() {
        let opts = parse(&["uqm", "-M", "50", "-S", "75", "-T", "100"]);
        assert!((opts.music_volume_scale - 0.5).abs() < 0.001);
        assert!((opts.sfx_volume_scale - 0.75).abs() < 0.001);
        assert!((opts.speech_volume_scale - 1.0).abs() < 0.001);
    }

    #[test]
    fn test_audio_quality() {
        let opts = parse(&["uqm", "-q", "low"]);
        assert_eq!(opts.sound_quality, AUDIO_QUALITY_LOW);
    }

    #[test]
    fn test_sound_driver() {
        let opts = parse(&["uqm", "--sound", "none"]);
        assert_eq!(opts.sound_driver, AUDIO_DRIVER_NOSOUND);
    }

    #[test]
    fn sound_none_selects_the_silent_platform_and_the_default_a_device() {
        use uqm_engine::host::AudioMode;
        for args in [
            &["uqm", "--sound", "none"][..],
            &["uqm", "--sound=nosound"][..],
        ] {
            assert_eq!(parse(args).audio_mode(), AudioMode::Silent, "{args:?}");
        }
        assert_eq!(parse(&["uqm"]).audio_mode(), AudioMode::Device);
        assert_eq!(
            parse(&["uqm", "--sound", "mixsdl"]).audio_mode(),
            AudioMode::Device
        );
        // The SDL environment variable no longer selects anything.
        std::env::set_var("SDL_AUDIODRIVER", "dummy");
        assert_eq!(parse(&["uqm"]).audio_mode(), AudioMode::Device);
        std::env::remove_var("SDL_AUDIODRIVER");
    }

    #[test]
    fn test_choice_3do_pc() {
        let opts = parse(&["uqm", "-i", "3do"]);
        assert_eq!(opts.which_intro, OPT_3DO);
        let opts = parse(&["uqm", "--menu", "pc"]);
        assert_eq!(opts.which_menu, OPT_PC);
    }

    #[test]
    fn test_content_dir() {
        let opts = parse(&["uqm", "-n", "/path/to/content"]);
        assert_eq!(opts.content_dir.as_deref(), Some("/path/to/content"));
    }

    #[test]
    fn test_multiple_addons() {
        let opts = parse(&["uqm", "--addon", "mod1", "--addon", "mod2"]);
        assert_eq!(opts.addons.len(), 2);
        assert_eq!(opts.addons[0], "mod1");
        assert_eq!(opts.addons[1], "mod2");
    }

    #[test]
    fn test_safe_mode() {
        let opts = parse(&["uqm", "--safe"]);
        assert!(opts.safe_mode);
    }

    #[test]
    fn test_gamma() {
        let opts = parse(&["uqm", "-g", "1.5"]);
        assert!((opts.gamma - 1.5).abs() < 0.001);
    }

    #[test]
    fn test_logfile() {
        let opts = parse(&["uqm", "-l", "debug.log"]);
        assert_eq!(opts.log_file.as_deref(), Some("debug.log"));
    }

    #[test]
    fn test_macos_psn_filter() {
        let mut opts = ParsedOptions::default();
        parse_args_into(&["uqm".to_string(), "-psn_0_123456".to_string()], &mut opts);
        assert_eq!(opts.run_mode, RunMode::Normal);
        assert!(!opts.parse_error);
    }

    #[test]
    fn test_nosubtitles() {
        let opts = parse(&["uqm", "-u"]);
        assert!(!opts.subtitles);
    }

    #[test]
    fn test_stereosfx() {
        let opts = parse(&["uqm", "--stereosfx"]);
        assert!(opts.stereo_sfx);
    }

    #[test]
    fn test_invalid_scale() {
        let opts = parse(&["uqm", "-c", "bogus"]);
        assert!(opts.parse_error);
    }

    #[test]
    fn network_play_options_are_accepted_and_listed_in_the_help() {
        let help = build_command().render_long_help().to_string();
        for (option, value) in [
            ("--nethost1", "a.example"),
            ("--netport1", "4000"),
            ("--nethost2", "b.example"),
            ("--netport2", "4001"),
            ("--netdelay", "35"),
        ] {
            assert!(!parse(&["uqm", option, value]).parse_error, "{option}");
            assert!(help.contains(option), "{option}");
        }
    }

    #[test]
    fn network_play_options_set_their_own_peer_and_leave_the_other_defaults() {
        let peers = |args: &[&str]| {
            parse(args)
                .netplay
                .peer
                .map(|peer| (peer.server, peer.host, peer.port))
        };
        let peer = |server, host: &str, port: &str| (server, host.to_string(), port.to_string());
        let default = peer(true, "localhost", "21837");
        assert_eq!(peers(&["uqm"]), [default.clone(), default.clone()]);
        assert_eq!(
            peers(&["uqm", "--nethost1=a.example", "--netport2=4001"]),
            [
                peer(false, "a.example", "21837"),
                peer(true, "localhost", "4001")
            ]
        );
        assert_eq!(
            peers(&["uqm", "--netport1=4000", "--nethost2=b.example"]),
            [
                peer(true, "localhost", "4000"),
                peer(false, "b.example", "21837")
            ]
        );
    }

    #[test]
    fn a_network_delay_outside_its_range_is_an_error() {
        assert_eq!(parse(&["uqm"]).netplay.input_delay, 2);
        for (value, delay) in [("0", 0), ("35", 35)] {
            let opts = parse(&["uqm", &format!("--netdelay={value}")]);
            assert!(!opts.parse_error, "{value}");
            assert_eq!(opts.netplay.input_delay, delay);
        }
        for value in ["36", "-1", "", "2x"] {
            let opts = parse(&["uqm", &format!("--netdelay={value}")]);
            assert!(opts.parse_error, "{value:?}");
            assert_eq!(opts.netplay.input_delay, 2, "{value:?}");
        }
    }

    #[test]
    fn check_content_is_an_early_exit_mode_with_an_optional_explicit_path() {
        let opts = parse(&["uqm", "--check-content", "--contentdir=custom"]);
        assert_eq!(opts.run_mode, RunMode::CheckContent);
        assert_eq!(opts.content_dir.as_deref(), Some("custom"));
        assert!(!opts.parse_error);
    }

    #[test]
    fn test_config_file_parsing() {
        let mut opts = ParsedOptions::default();
        // Verify config key parsing matches the real uqm.cfg format
        apply_config_value(&mut opts, "reswidth", "INT32:1920");
        apply_config_value(&mut opts, "resheight", "INT32:1200");
        assert_eq!(opts.resolution_width, 1920);
        assert_eq!(opts.resolution_height, 1200);
        apply_config_value(&mut opts, "fullscreen", "BOOLEAN:true");
        assert!(opts.fullscreen);
        apply_config_value(&mut opts, "usegl", "BOOLEAN:true");
        assert!(opts.opengl);
        apply_config_value(&mut opts, "scaler", "STRING:xbrz4");
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_XBRZ4);
        apply_config_value(&mut opts, "gamma", "INT32:1500");
        assert!((opts.gamma - 1.5).abs() < 0.01);
        apply_config_value(&mut opts, "musicvol", "INT32:50");
        assert!((opts.music_volume_scale - 0.5).abs() < 0.01);
        apply_config_value(&mut opts, "textmenu", "BOOLEAN:false");
        assert_eq!(opts.which_menu, OPT_3DO);
        apply_config_value(&mut opts, "smoothmelee", "BOOLEAN:true");
        assert_eq!(opts.melee_scale, TFB_SCALE_TRILINEAR);
    }

    #[cfg(feature = "debug-process")]
    #[test]
    fn native_window_proof_option_is_parsed() {
        let opts = parse(&[
            "uqm",
            "--automation-script=/tmp/script.json",
            "--native-window-proof=/tmp/native-proof.json",
        ]);
        assert_eq!(opts.automation_script.as_deref(), Some("/tmp/script.json"));
        assert_eq!(
            opts.native_window_proof.as_deref(),
            Some("/tmp/native-proof.json")
        );
    }

    #[test]
    fn test_config_file_priority() {
        // Config values should NOT override CLI values when using parse_and_store.
        // Simulate: config says xbrz4, CLI says hq → hq wins.
        let mut opts = ParsedOptions::default();
        apply_config_value(&mut opts, "scaler", "STRING:xbrz4");
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_XBRZ4);
        // Now CLI override
        parse_args_into(
            &["uqm".to_string(), "-c".to_string(), "hq".to_string()],
            &mut opts,
        );
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_HQXX);
    }
}

#[cfg(test)]
mod config_file_tests {
    use super::*;
    use serial_test::serial;

    fn applied(lines: &[(&str, &str)]) -> ParsedOptions {
        let mut opts = ParsedOptions::default();
        for (key, raw) in lines {
            apply_config_value(&mut opts, key, raw);
        }
        opts
    }

    #[test]
    fn boolean_settings_switch_the_matching_option() {
        let opts = applied(&[
            ("usegl", "BOOLEAN:true"),
            ("fullscreen", "BOOLEAN:true"),
            ("scanlines", "BOOLEAN:true"),
            ("showfps", "BOOLEAN:true"),
            ("keepaspectratio", "BOOLEAN:false"),
            ("subtitles", "BOOLEAN:false"),
            ("3domusic", "BOOLEAN:false"),
            ("remixmusic", "BOOLEAN:false"),
            ("speech", "BOOLEAN:false"),
            ("positionalsfx", "BOOLEAN:false"),
        ]);

        assert!(opts.opengl && opts.fullscreen && opts.scanlines && opts.show_fps);
        assert!(!opts.keep_aspect_ratio && !opts.subtitles);
        assert!(!opts.use_3do_music && !opts.use_remix_music && !opts.use_speech);
        assert!(!opts.stereo_sfx);
    }

    #[test]
    fn the_menu_style_settings_choose_between_pc_and_3do() {
        let on = applied(&[
            ("textmenu", "BOOLEAN:true"),
            ("textgradients", "BOOLEAN:true"),
            ("iconicscan", "BOOLEAN:true"),
            ("smoothscroll", "BOOLEAN:true"),
            ("pulseshield", "BOOLEAN:true"),
            ("3domovies", "BOOLEAN:true"),
            ("smoothmelee", "BOOLEAN:true"),
        ]);
        assert_eq!((on.which_menu, on.which_fonts), (OPT_PC, OPT_PC));
        assert_eq!(on.which_coarse_scan, OPT_3DO);
        assert_eq!((on.smooth_scroll, on.which_shield), (OPT_3DO, OPT_3DO));
        assert_eq!(on.which_intro, OPT_3DO);
        assert_eq!(on.melee_scale, TFB_SCALE_TRILINEAR);

        let off = applied(&[
            ("textmenu", "BOOLEAN:false"),
            ("textgradients", "BOOLEAN:false"),
            ("iconicscan", "BOOLEAN:false"),
            ("smoothscroll", "BOOLEAN:false"),
            ("pulseshield", "BOOLEAN:false"),
            ("3domovies", "BOOLEAN:false"),
            ("smoothmelee", "BOOLEAN:false"),
        ]);
        assert_eq!((off.which_menu, off.which_fonts), (OPT_3DO, OPT_3DO));
        assert_eq!(off.which_coarse_scan, OPT_PC);
        assert_eq!((off.smooth_scroll, off.which_shield), (OPT_PC, OPT_PC));
        assert_eq!(off.which_intro, OPT_PC);
        assert_eq!(off.melee_scale, TFB_SCALE_STEP);
    }

    #[test]
    fn alwaysgl_can_only_turn_opengl_on() {
        let mut opts = ParsedOptions::default();
        apply_config_value(&mut opts, "alwaysgl", "BOOLEAN:false");
        assert!(!opts.opengl);
        apply_config_value(&mut opts, "alwaysgl", "BOOLEAN:true");
        assert!(opts.opengl);
        apply_config_value(&mut opts, "alwaysgl", "BOOLEAN:false");
        assert!(opts.opengl, "false never switches it back off");
        apply_config_value(&mut opts, "usegl", "BOOLEAN:false");
        assert!(!opts.opengl, "usegl is the setting that can");
    }

    #[test]
    fn integer_settings_are_stored_and_percentages_scaled() {
        let opts = applied(&[
            ("reswidth", "INT32:960"),
            ("resheight", "INT32:720"),
            ("gamma", "INT32:1250"),
            ("musicvol", "INT32:40"),
            ("sfxvol", "INT32:60"),
            ("speechvol", "INT32:80"),
            ("player1control", "INT32:3"),
            ("player2control", "INT32:5"),
        ]);

        assert_eq!((opts.resolution_width, opts.resolution_height), (960, 720));
        assert!((opts.gamma - 1.25).abs() < 1e-6);
        assert!((opts.music_volume_scale - 0.4).abs() < 1e-6);
        assert!((opts.sfx_volume_scale - 0.6).abs() < 1e-6);
        assert!((opts.speech_volume_scale - 0.8).abs() < 1e-6);
        assert_eq!(
            (opts.player1_control, opts.player2_control),
            (Some(3), Some(5))
        );
    }

    #[test]
    fn saved_volumes_are_limited_to_the_slider_range() {
        for (saved, expected) in [(-1, 0.0), (0, 0.0), (100, 1.0), (101, 1.0), (i32::MAX, 1.0)] {
            let value = format!("INT32:{saved}");
            let opts = applied(&[
                ("musicvol", &value),
                ("sfxvol", &value),
                ("speechvol", &value),
            ]);
            assert_eq!(
                [
                    opts.music_volume_scale,
                    opts.sfx_volume_scale,
                    opts.speech_volume_scale
                ],
                [expected; 3],
                "{saved}"
            );
        }
    }

    #[test]
    fn a_saved_gamma_outside_the_usable_range_is_ignored() {
        for (saved, expected) in [
            (i32::MIN, 1.0),
            (0, 1.0),
            (29, 1.0),
            (30, 0.03),
            (9900, 9.9),
            (9901, 1.0),
        ] {
            let opts = applied(&[("gamma", &format!("INT32:{saved}"))]);
            assert_eq!(opts.gamma, expected, "{saved}");
        }
        let opts = applied(&[("gamma", "INT32:1500"), ("gamma", "INT32:29")]);
        assert_eq!(opts.gamma, 1.0, "the last entry decides");
    }

    #[test]
    fn a_saved_width_or_height_alone_is_ignored() {
        for key in ["reswidth", "resheight"] {
            let opts = applied(&[(key, "INT32:1920")]);
            assert_eq!(
                (opts.resolution_width, opts.resolution_height),
                (DEFAULT_RESOLUTION_WIDTH, DEFAULT_RESOLUTION_HEIGHT),
                "{key}"
            );
        }
    }

    #[test]
    fn string_settings_choose_scaler_driver_and_quality() {
        let opts = applied(&[
            ("scaler", "STRING:xbrz4"),
            ("audiodriver", "STRING:none"),
            ("audioquality", "STRING:low"),
        ]);
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_XBRZ4);
        assert_eq!(opts.sound_driver, AUDIO_DRIVER_NOSOUND);
        assert_eq!(opts.sound_quality, AUDIO_QUALITY_LOW);

        for (value, expected) in [
            ("hq", TFB_GFXFLAGS_SCALE_HQXX),
            ("xbrz3", TFB_GFXFLAGS_SCALE_XBRZ3),
            ("none", 0),
            // The name the setup menu saves.
            ("no", 0),
        ] {
            let opts = applied(&[("scaler", &format!("STRING:{value}"))]);
            assert_eq!(opts.scaler, expected, "scaler {value}");
        }
        assert_eq!(
            applied(&[("audiodriver", "STRING:mixsdl")]).sound_driver,
            AUDIO_DRIVER_MIXSDL
        );
        assert_eq!(
            applied(&[("audioquality", "STRING:medium")]).sound_quality,
            AUDIO_QUALITY_MEDIUM
        );
        assert_eq!(
            applied(&[("audioquality", "STRING:high")]).sound_quality,
            AUDIO_QUALITY_HIGH
        );
    }

    #[test]
    fn unrecognised_string_values_keep_the_current_choice() {
        let opts = applied(&[
            ("scaler", "STRING:warp"),
            ("audiodriver", "STRING:openal"),
            ("audioquality", "STRING:ultra"),
        ]);
        let defaults = ParsedOptions::default();
        assert_eq!(opts.scaler, defaults.scaler);
        assert_eq!(opts.sound_driver, defaults.sound_driver);
        assert_eq!(opts.sound_quality, defaults.sound_quality);
    }

    #[test]
    fn the_setup_menu_shows_the_sound_settings_startup_loaded() {
        use uqm_engine::configuration::runtime::{AudioSettings, DisplaySettings};
        use uqm_modes::front_end::setupmenu::{get_global_options, GammaRange};

        // Menu positions: driver none, mixsdl; quality low, medium, high.
        for (driver, quality, expected) in [
            ("none", "low", (0, 0)),
            ("nosound", "low", (0, 0)),
            ("mixsdl", "medium", (1, 1)),
            ("mixsdl", "high", (1, 2)),
        ] {
            let parsed = applied(&[
                ("audiodriver", &format!("STRING:{driver}")),
                ("audioquality", &format!("STRING:{quality}")),
            ]);
            let shown = get_global_options(
                &uqm_engine::input::InputSession::default(),
                DisplaySettings::default(),
                AudioSettings {
                    driver: parsed.sound_driver,
                    flags: parsed.sound_quality,
                    ..Default::default()
                },
                None,
                &mut GammaRange::new(0.4, 2.5),
            );
            assert_eq!(
                (shown.adriver, shown.aquality),
                expected,
                "{driver} {quality}"
            );
        }
    }

    #[test]
    fn malformed_or_unknown_entries_change_nothing() {
        let opts = applied(&[
            ("fullscreen", "true"),
            ("fullscreen", "FLOAT:true"),
            ("resheight", "INT32:1200"),
            ("reswidth", "INT32:wide"),
            ("reswidth", "INT32:"),
            ("nosuchkey", "BOOLEAN:true"),
            ("nosuchkey", "INT32:7"),
            ("nosuchkey", "STRING:x"),
        ]);
        let defaults = ParsedOptions::default();
        assert_eq!(opts.fullscreen, defaults.fullscreen);
        assert_eq!(opts.resolution_width, defaults.resolution_width);
        assert_eq!(opts.resolution_height, defaults.resolution_height);
        assert_eq!(opts.player1_control, None);
    }

    struct ConfigDir {
        _dir: tempfile::TempDir,
        previous: Option<std::ffi::OsString>,
    }

    impl ConfigDir {
        fn with_file(contents: Option<&str>) -> Self {
            let dir = tempfile::TempDir::new().unwrap();
            if let Some(text) = contents {
                std::fs::write(dir.path().join("uqm.cfg"), text).unwrap();
            }
            let previous = std::env::var_os("UQM_CONFIG_DIR");
            std::env::set_var("UQM_CONFIG_DIR", dir.path());
            Self {
                _dir: dir,
                previous,
            }
        }
    }

    impl Drop for ConfigDir {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => std::env::set_var("UQM_CONFIG_DIR", value),
                None => std::env::remove_var("UQM_CONFIG_DIR"),
            }
        }
    }

    #[test]
    #[serial]
    fn the_config_file_supplies_defaults_and_skips_comments_and_blanks() {
        let _config = ConfigDir::with_file(Some(
            "# written by the options menu\n\
             \n\
             fullscreen = BOOLEAN:true\n\
               reswidth = INT32:1024  \n\
             resheight=INT32:768\n\
             this line has no equals sign\n\
             scaler = STRING:hq\n",
        ));

        let opts = load_config_defaults(None);

        assert!(opts.fullscreen);
        assert_eq!((opts.resolution_width, opts.resolution_height), (1024, 768));
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_HQXX);
        assert!(opts.subtitles, "unlisted settings keep their defaults");
    }

    #[test]
    #[serial]
    fn explicit_config_directory_controls_the_loaded_defaults() {
        let _user_config =
            ConfigDir::with_file(Some("reswidth = INT32:1024\nresheight = INT32:768\n"));
        let explicit = tempfile::tempdir().unwrap();
        std::fs::write(
            explicit.path().join("uqm.cfg"),
            "reswidth = INT32:800\nresheight = INT32:600\n",
        )
        .unwrap();
        let opts = load_config_defaults(Some(explicit.path().to_str().unwrap()));
        assert_eq!(opts.resolution_width, 800);
    }

    #[test]
    #[serial]
    fn safe_mode_ignores_the_config_file_but_keeps_other_arguments() {
        let _config = ConfigDir::with_file(Some(
            "fullscreen = BOOLEAN:true\nreswidth = INT32:1024\nresheight = INT32:768\n",
        ));
        let parse = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
            super::parse(&args)
        };

        let saved = parse(&["uqm", "--scanlines"]);
        assert!(saved.fullscreen && saved.scanlines);
        assert_eq!(saved.resolution_width, 1024);

        let safe = parse(&["uqm", "--safe", "--scanlines"]);
        assert!(!safe.fullscreen);
        assert_eq!(safe.resolution_width, DEFAULT_RESOLUTION_WIDTH);
        assert!(safe.safe_mode && safe.scanlines);
    }

    #[test]
    #[serial]
    fn a_missing_config_file_leaves_the_defaults() {
        let _config = ConfigDir::with_file(None);

        let opts = load_config_defaults(None);

        assert!(!opts.fullscreen);
        assert_eq!(opts.resolution_width, DEFAULT_RESOLUTION_WIDTH);
        assert!(!opts.parse_error);
    }

    #[test]
    #[serial]
    fn command_line_arguments_override_the_config_file_and_reach_the_c_getters() {
        let _config = ConfigDir::with_file(Some(
            "fullscreen = BOOLEAN:true\n\
             reswidth = INT32:1024\n\
             resheight = INT32:768\n\
             player1control = INT32:4\n\
             gamma = INT32:1500\n",
        ));
        let config_path = _config._dir.path().to_str().unwrap();
        let args: Vec<String> = [
            "uqm",
            "--res=800x600",
            "--windowed",
            "--scanlines",
            "--fps",
            "--nosubtitles",
            "--addon",
            "first",
            "--addon",
            "second",
            "--logfile",
            "run.log",
            "--configdir",
            config_path,
            "--addondir",
            "/addons",
            "--contentdir",
            "/content",
            "--renderer",
            "sdl2",
            "--scale=xbrz4",
            "--sound=nosound",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        let opts = super::parse(&args);

        assert!(!opts.fullscreen, "the command line beats the file");
        assert_eq!((opts.resolution_width, opts.resolution_height), (800, 600));
        assert_eq!(opts.player1_control, Some(4), "file-only settings survive");
        assert!((opts.gamma - 1.5).abs() < 1e-6);
        assert_eq!(opts.run_mode as c_int, RunMode::Normal as c_int);
        assert_eq!(i32::from(opts.parse_error), 0);
        assert_eq!(i32::from(opts.fullscreen), 0);
        assert_eq!(i32::from(opts.scanlines), 1);
        assert_eq!(i32::from(opts.show_fps), 1);
        assert_eq!(i32::from(opts.subtitles), 0);
        assert_eq!(i32::from(opts.safe_mode), 0);
        assert_eq!(i32::from(opts.opengl), 0);
        assert_eq!(i32::from(opts.keep_aspect_ratio), 1);
        assert_eq!(i32::from(opts.use_3do_music), 1);
        assert_eq!(i32::from(opts.use_remix_music), 1);
        assert_eq!(i32::from(opts.use_speech), 1);
        assert_eq!(i32::from(opts.stereo_sfx), 1);
        assert_eq!(opts.resolution_width, 800);
        assert_eq!(opts.resolution_height, 600);
        assert_eq!(opts.scaler, TFB_GFXFLAGS_SCALE_XBRZ4);
        assert_eq!(opts.sound_driver, AUDIO_DRIVER_NOSOUND);
        assert_eq!(opts.sound_quality, AUDIO_QUALITY_HIGH);
        assert_eq!(opts.which_coarse_scan, OPT_3DO);
        assert_eq!(opts.which_menu, OPT_PC);
        assert_eq!(opts.which_fonts, OPT_PC);
        assert_eq!(opts.which_intro, OPT_3DO);
        assert_eq!(opts.which_shield, OPT_3DO);
        assert_eq!(opts.smooth_scroll, OPT_3DO);
        assert_eq!(opts.melee_scale, TFB_SCALE_TRILINEAR);
        assert_eq!(opts.player1_control.unwrap(), 4);
        assert_eq!(opts.player2_control.unwrap_or(-1), -1, "unset reads as -1");
        assert!((opts.gamma - 1.5).abs() < 1e-6);
        assert_eq!(opts.music_volume_scale, 1.0);
        assert_eq!(opts.sfx_volume_scale, 1.0);
        assert_eq!(opts.speech_volume_scale, 1.0);

        assert_eq!(opts.log_file.as_deref(), Some("run.log"));
        assert_eq!(opts.config_dir.as_deref(), Some(config_path));
        assert_eq!(opts.addon_dir.as_deref(), Some("/addons"));
        assert_eq!(opts.content_dir.as_deref(), Some("/content"));
        assert_eq!(opts.graphics_backend.as_deref(), Some("sdl2"));
        assert_eq!(opts.addons, ["first", "second"]);
    }

    fn parse(args: &[&str]) -> ParsedOptions {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut opts = ParsedOptions::default();
        parse_args_into(&owned, &mut opts);
        opts
    }

    #[test]
    fn unrecognised_enumerated_values_are_a_parse_error_that_stops_parsing() {
        for bad in [
            ["uqm", "--meleezoom", "huge"],
            ["uqm", "--audioquality", "ultra"],
            ["uqm", "--sound", "openal"],
            ["uqm", "--scale", "scale2x"],
        ] {
            let opts = parse(&[bad[0], bad[1], bad[2], "--musicvol", "10", "--intro", "pc"]);
            assert!(opts.parse_error, "{bad:?}");
            assert_eq!(
                opts.music_volume_scale, 1.0,
                "{bad:?}: later arguments are not applied"
            );
            assert_eq!(opts.which_intro, OPT_3DO, "{bad:?}");
        }
    }

    #[test]
    fn enumerated_aliases_map_to_their_values() {
        assert_eq!(parse(&["uqm", "--scale", "no"]).scaler, 0);
        assert_eq!(
            parse(&["uqm", "--meleezoom", "3do"]).melee_scale,
            TFB_SCALE_TRILINEAR
        );
        assert_eq!(
            parse(&["uqm", "--meleezoom", "pc"]).melee_scale,
            TFB_SCALE_STEP
        );
        assert_eq!(
            parse(&["uqm", "--meleezoom", "bilinear"]).melee_scale,
            TFB_SCALE_BILINEAR
        );
        assert_eq!(
            parse(&["uqm", "--audioquality", "medium"]).sound_quality,
            AUDIO_QUALITY_MEDIUM
        );
        assert_eq!(
            parse(&["uqm", "--audioquality", "high"]).sound_quality,
            AUDIO_QUALITY_HIGH
        );
        assert_eq!(
            parse(&["uqm", "--sound", "mixsdl"]).sound_driver,
            AUDIO_DRIVER_MIXSDL
        );
        assert_eq!(
            parse(&["uqm", "--sound", "nosound"]).sound_driver,
            AUDIO_DRIVER_NOSOUND
        );
    }

    #[test]
    fn every_three_do_or_pc_choice_has_its_own_option() {
        let opts = parse(&[
            "uqm", "--intro", "pc", "--cscan", "pc", "--menu", "3do", "--font", "3do", "--shield",
            "pc", "--scroll", "pc",
        ]);

        assert_eq!(opts.which_intro, OPT_PC);
        assert_eq!(opts.which_coarse_scan, OPT_PC);
        assert_eq!(opts.which_menu, OPT_3DO);
        assert_eq!(opts.which_fonts, OPT_3DO);
        assert_eq!(opts.which_shield, OPT_PC);
        assert_eq!(opts.smooth_scroll, OPT_PC);
        assert!(!opts.parse_error);
    }

    #[test]
    fn a_bad_choice_is_flagged_and_falls_back_to_pc() {
        let opts = parse(&["uqm", "--menu", "amiga"]);

        assert!(opts.parse_error);
        assert_eq!(opts.which_menu, OPT_PC);
    }

    #[test]
    fn out_of_range_or_non_numeric_volumes_and_gamma_are_parse_errors() {
        for args in [
            ["uqm", "--musicvol", "101"],
            ["uqm", "--sfxvol", "-1"],
            ["uqm", "--speechvol", "loud"],
            ["uqm", "--gamma", "bright"],
        ] {
            let opts = parse(&args);
            assert!(opts.parse_error, "{args:?}");
        }
        let edge = parse(&["uqm", "--musicvol", "0", "--sfxvol", "100"]);
        assert_eq!(edge.music_volume_scale, 0.0);
        assert_eq!(edge.sfx_volume_scale, 1.0);
        assert!(!edge.parse_error);
    }

    #[test]
    fn malformed_resolutions_are_ignored() {
        for res in ["640", "axb", "640x", "x480", "640x480x2"] {
            let opts = parse(&["uqm", "--res", res]);
            assert_eq!(
                (opts.resolution_width, opts.resolution_height),
                (DEFAULT_RESOLUTION_WIDTH, DEFAULT_RESOLUTION_HEIGHT),
                "{res}"
            );
        }
    }

    #[test]
    fn unknown_flags_are_a_parse_error() {
        let opts = parse(&["uqm", "--warp-drive"]);

        assert!(opts.parse_error);
    }

    #[test]
    fn display_and_path_flags_are_applied() {
        let opts = parse(&[
            "uqm",
            "--keepaspectratio",
            "--stereosfx",
            "--automation-script",
            "run.json",
            "--automation-output",
            "out",
            "--configdir",
            "/c",
        ]);

        assert!(opts.keep_aspect_ratio && opts.stereo_sfx);
        assert_eq!(opts.automation_script.as_deref(), Some("run.json"));
        assert_eq!(opts.automation_output.as_deref(), Some("out"));
        assert_eq!(opts.config_dir.as_deref(), Some("/c"));
    }

    #[cfg(feature = "debug-process")]
    #[test]
    fn the_native_window_proof_path_is_kept() {
        let opts = parse(&["uqm", "--native-window-proof", "proof.json"]);

        assert_eq!(opts.native_window_proof.as_deref(), Some("proof.json"));
    }
}

#[cfg(test)]
mod headless {
    use super::*;

    fn parsed(arguments: &[&str]) -> ParsedOptions {
        let args = arguments
            .iter()
            .map(|argument| (*argument).to_string())
            .collect::<Vec<_>>();
        let mut parsed = ParsedOptions::default();
        parse_args_into(&args, &mut parsed);
        parsed
    }

    #[test]
    fn a_replay_or_an_automation_script_may_run_without_a_window() {
        for arguments in [
            vec!["uqm", "--headless-display", "--replay", "super-melee-v1"],
            vec![
                "uqm",
                "--headless-display",
                "--automation-script",
                "script.json",
            ],
        ] {
            let options = parsed(&arguments);
            assert!(!options.parse_error, "{arguments:?}");
            assert!(options.headless_display, "{arguments:?}");
        }
        assert!(!parsed(&["uqm", "--replay", "super-melee-v1"]).headless_display);
    }

    #[test]
    fn an_interactive_launch_cannot_ask_for_a_headless_display() {
        assert!(parsed(&["uqm", "--headless-display"]).parse_error);
    }

    #[cfg(feature = "debug-process")]
    #[test]
    fn native_window_evidence_cannot_run_headless() {
        let options = parsed(&[
            "uqm",
            "--headless-display",
            "--automation-script",
            "script.json",
            "--native-window-proof",
            "proof.json",
        ]);
        assert!(options.parse_error);
    }
}

#[cfg(test)]
mod replay {
    use super::*;

    #[test]
    fn replay_scenario_and_summary_are_parsed_by_the_live_parser() {
        let args = [
            "uqm",
            "--replay",
            "super-melee-v1",
            "--replay-summary",
            "summary.json",
        ]
        .map(String::from);
        let mut parsed = ParsedOptions::default();
        parse_args_into(&args, &mut parsed);
        assert!(!parsed.parse_error);
        assert_eq!(parsed.replay.as_deref(), Some("super-melee-v1"));
        assert_eq!(parsed.replay_summary.as_deref(), Some("summary.json"));
    }

    #[test]
    fn summary_requires_replay_and_replay_conflicts_with_live_automation() {
        assert!(build_command()
            .try_get_matches_from(["uqm", "--replay-summary", "x"])
            .is_err());
        assert!(build_command()
            .try_get_matches_from([
                "uqm",
                "--replay",
                "super-melee-v1",
                "--automation-script",
                "script.json"
            ])
            .is_err());
    }
}
