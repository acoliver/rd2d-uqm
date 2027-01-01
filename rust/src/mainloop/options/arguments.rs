use clap::{Arg, ArgAction, Command};

/// The check-content and base display options.
fn add_base_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("check-content")
                .long("check-content")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("res")
                .short('r')
                .long("res")
                .value_name("WIDTHxHEIGHT")
                .help("Resolution (default 1280x960)"),
        )
        .arg(
            Arg::new("fullscreen")
                .short('f')
                .long("fullscreen")
                .action(ArgAction::SetTrue)
                .help("Fullscreen mode"),
        )
        .arg(
            Arg::new("windowed")
                .short('w')
                .long("windowed")
                .action(ArgAction::SetTrue)
                .help("Windowed mode (default)"),
        )
        .arg(
            Arg::new("opengl")
                .short('o')
                .long("opengl")
                .action(ArgAction::SetTrue)
                .help("Legacy flag; desktop rendering always uses Real Disunity"),
        )
        .arg(
            Arg::new("nogl")
                .short('x')
                .long("nogl")
                .action(ArgAction::SetTrue)
                .help("Legacy flag; desktop rendering always uses Real Disunity"),
        )
}

/// The scaler, zoom and display-effect short options.
fn add_display_effects(command: Command) -> Command {
    command
        .arg(
            Arg::new("scale")
                .short('c')
                .long("scale")
                .value_name("MODE")
                .help(
                    "Scaler: hq (xBR 2x), xbrz3 (xBR 3x), xbrz4 (xBR 4x), or none (default xbrz3)",
                ),
        )
        .arg(
            Arg::new("meleezoom")
                .short('b')
                .long("meleezoom")
                .value_name("MODE")
                .help("Melee zoom: step (pc) or smooth (3do)"),
        )
        .arg(
            Arg::new("scanlines")
                .short('s')
                .long("scanlines")
                .action(ArgAction::SetTrue)
                .help("Enable scanlines"),
        )
        .arg(
            Arg::new("fps")
                .short('p')
                .long("fps")
                .action(ArgAction::SetTrue)
                .help("Show FPS counter"),
        )
}

/// The directory, volume and quality short options.
fn add_short_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("configdir")
                .short('C')
                .long("configdir")
                .value_name("DIR"),
        )
        .arg(
            Arg::new("contentdir")
                .short('n')
                .long("contentdir")
                .value_name("DIR"),
        )
        .arg(
            Arg::new("musicvol")
                .short('M')
                .long("musicvol")
                .value_name("0-100"),
        )
        .arg(
            Arg::new("sfxvol")
                .short('S')
                .long("sfxvol")
                .value_name("0-100"),
        )
        .arg(
            Arg::new("speechvol")
                .short('T')
                .long("speechvol")
                .value_name("0-100"),
        )
        .arg(
            Arg::new("audioquality")
                .short('q')
                .long("audioquality")
                .value_name("QUALITY")
                .help("high, medium, or low"),
        )
        .arg(
            Arg::new("nosubtitles")
                .short('u')
                .long("nosubtitles")
                .action(ArgAction::SetTrue),
        )
}

/// The gamma, logfile, intro, help, version and aspect-ratio short options.
fn add_misc_short_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("gamma")
                .short('g')
                .long("gamma")
                .value_name("VALUE"),
        )
        .arg(
            Arg::new("logfile")
                .short('l')
                .long("logfile")
                .value_name("FILE"),
        )
        .arg(
            Arg::new("intro")
                .short('i')
                .long("intro")
                .value_name("VERSION")
                .help("3do or pc"),
        )
        .arg(
            Arg::new("help")
                .short('h')
                .long("help")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("version")
                .short('v')
                .long("version")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("keepaspectratio")
                .short('k')
                .long("keepaspectratio")
                .action(ArgAction::SetTrue)
                .help("Keep aspect ratio (default on)"),
        )
}

/// The long-only display and audio flavour options.
fn add_long_display_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("cscan")
                .long("cscan")
                .value_name("VERSION")
                .help("3do or pc"),
        )
        .arg(
            Arg::new("menu")
                .long("menu")
                .value_name("TYPE")
                .help("3do or pc"),
        )
        .arg(
            Arg::new("font")
                .long("font")
                .value_name("TYPE")
                .help("3do or pc"),
        )
        .arg(
            Arg::new("shield")
                .long("shield")
                .value_name("TYPE")
                .help("3do or pc"),
        )
        .arg(
            Arg::new("scroll")
                .long("scroll")
                .value_name("TYPE")
                .help("3do or pc"),
        )
        .arg(
            Arg::new("sound")
                .long("sound")
                .value_name("DRIVER")
                .help("Device audio (mixsdl) or silence (none, nosound)"),
        )
        .arg(
            Arg::new("stereosfx")
                .long("stereosfx")
                .action(ArgAction::SetTrue),
        )
}

/// The addon, safe-mode, renderer, replay and headless-display options.
fn add_replay_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("addon")
                .long("addon")
                .value_name("ADDON")
                .action(ArgAction::Append),
        )
        .arg(Arg::new("addondir").long("addondir").value_name("DIR"))
        .arg(
            Arg::new("safe")
                .long("safe")
                .action(ArgAction::SetTrue)
                .help("Start in safe mode"),
        )
        .arg(
            Arg::new("renderer")
                .long("renderer")
                .value_name("NAME")
                .help("Legacy option; desktop rendering always uses Real Disunity"),
        )
        .arg(
            Arg::new("replay")
                .long("replay")
                .value_name("SCENARIO")
                .conflicts_with("automation-script")
                .help("Run a scenario using deterministic time, audio and input"),
        )
        .arg(
            Arg::new("replay-summary")
                .long("replay-summary")
                .value_name("FILE")
                .requires("replay")
                .help("Write the deterministic replay summary"),
        )
        .arg(
            Arg::new("headless-display")
                .long("headless-display")
                .action(ArgAction::SetTrue)
                .help("Run a replay or automation script without opening a window"),
        )
}

/// The network play host, port and input delay options.
fn add_network_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("nethost1")
                .long("nethost1")
                .value_name("HOSTNAME")
                .help("Server to connect to for player 1 (bottom)"),
        )
        .arg(
            Arg::new("netport1")
                .long("netport1")
                .value_name("PORT")
                .help("Port to connect to or listen on for player 1 (bottom)"),
        )
        .arg(
            Arg::new("nethost2")
                .long("nethost2")
                .value_name("HOSTNAME")
                .help("Server to connect to for player 2 (top)"),
        )
        .arg(
            Arg::new("netport2")
                .long("netport2")
                .value_name("PORT")
                .help("Port to connect to or listen on for player 2 (top)"),
        )
        .arg(
            Arg::new("netdelay")
                .long("netdelay")
                .value_name("FRAMES")
                .help("Frames to delay network input, 0 to 35"),
        )
}

/// The automation script and output options.
fn add_automation_options(command: Command) -> Command {
    command
        .arg(
            Arg::new("automation-script")
                .long("automation-script")
                .value_name("FILE")
                .help("Path to automation script JSON"),
        )
        .arg(
            Arg::new("automation-output")
                .long("automation-output")
                .value_name("DIR")
                .help("Path to automation output directory"),
        )
}

/// The native-window-proof option, only with the debug-process feature.
fn add_native_window_proof(command: Command) -> Command {
    #[cfg(feature = "debug-process")]
    {
        command.arg(
            Arg::new("native-window-proof")
                .long("native-window-proof")
                .value_name("FILE")
                .help("Path to proof-only native-window configuration"),
        )
    }
    #[cfg(not(feature = "debug-process"))]
    command
}

pub(super) fn build(command: Command) -> Command {
    add_native_window_proof(add_automation_options(add_network_options(
        add_replay_options(add_long_display_options(add_misc_short_options(
            add_short_options(add_display_effects(add_base_options(command))),
        ))),
    )))
}
