#![cfg(test)]
use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
use uqm_engine::graphics::{
    context::LoadedContext, drawable::LoadedDrawable, font::LoadedFont, geometry::Point,
};

struct Fixture {
    context: Option<LoadedContext>,
    screen: Option<LoadedDrawable>,
    font: Option<LoadedFont>,
    input: InputSession,
    _native_input: uqm_engine::test_support::native_session::NativeInput,
    _mount: uqm_engine::test_support::native_session::ContentMount,
    _graphics: uqm_engine::test_support::native_session::Graphics,
    files: uqm_engine::test_support::native_session::FixtureFiles,
}
impl Fixture {
    fn new() -> Self {
        let renderer = uqm_engine::graphics::renderer::Renderer::new();
        let files = uqm_engine::test_support::native_session::FixtureFiles::new();
        files.write_font(32..=127);
        files.write(
            "fixture.rmp",
            "fixture.font = FONTRES:font\nkeys.1.name = STRING:one\nkeys.1.up.1 = STRING:key Up\n",
        );
        let input = InputSession::default();
        let graphics = uqm_engine::test_support::native_session::Graphics::start(&renderer);
        let mount = uqm_engine::test_support::native_session::ContentMount::new(files.path())
            .with_config(files.path());
        mount.load_index("fixture.rmp");
        let native_input = uqm_engine::test_support::native_session::NativeInput::bind(
            &input,
            &mut mount.bindings.borrow_mut(),
            Some(mount.content_directory()),
            mount.config_directory().as_ref(),
        );
        let font = LoadedFont::load(&renderer, &mount.content(), c"fixture.font").unwrap();
        let context = LoadedContext::create(&renderer, c"setup fixture");
        let screen = LoadedDrawable::create(&renderer, 8, 320, 240, 1).unwrap();
        context.lease().set_frame(screen.lease().context_frame(0));
        Self {
            context: Some(context),
            screen: Some(screen),
            font: Some(font),
            input,
            _native_input: native_input,
            _mount: mount,
            _graphics: graphics,
            files,
        }
    }
    fn resources(&self) -> SetupResources {
        use super::super::strings::SetupStrings;
        let rows = table_rows();
        let table = uqm_engine::strings::owned_table::LoadedTextTable::fixture(
            rows.into_iter()
                .map(|row| CString::new(row).unwrap().into_bytes_with_nul())
                .collect(),
        );
        SetupResources {
            context: self.context.as_ref().unwrap().lease(),
            font: self.font.as_ref().unwrap().lease(),
            background: LoadedDrawable::create(
                self.screen.as_ref().unwrap().renderer(),
                8,
                320,
                240,
                4,
            )
            .unwrap(),
            strings: SetupStrings::parse(&table),
        }
    }
    fn _mount_config(&self) -> uqm_engine::io::Dir {
        self._mount.config_directory().expect("fixture config")
    }
    fn configuration<'a>(
        &self,
        settings: &'a mut Settings,
        bindings: &'a mut Bindings,
    ) -> SetupConfiguration<'a> {
        SetupConfiguration {
            input: self.input.clone(),
            runtime: RuntimeSettings::capture(&self.context.as_ref().unwrap().lease()),
            settings,
            bindings,
            directory: self._mount_config(),
            names: templates::input_templates(&self.input),
        }
    }
}
fn table_rows() -> Vec<String> {
    let names = |count| {
        std::iter::repeat_n("A", count)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut rows = vec!["A".into(), names(8), names(24)];
    for count in [
        7, 2, 4, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 3, 3, 2, 6, 6, 6, 2, 2, 2,
    ] {
        rows.push(names(count));
        for _ in 0..count {
            rows.push(names(3));
        }
    }
    rows.push(names(4));
    for _ in 0..4 {
        rows.push(names(3));
    }
    rows.push(names(10));
    for _ in 0..10 {
        rows.push(names(3));
    }
    rows.push(names(4));
    for _ in 0..4 {
        rows.push(names(2));
    }
    rows.extend([names(1), names(1), names(7)]);
    rows
}

struct Driver {
    input: InputSession,
    keys: RefCell<VecDeque<usize>>,
    sleeps: Cell<usize>,
}
impl uqm_engine::input::InputRuntime for Driver {
    fn input(&self) -> &InputSession {
        &self.input
    }
    fn observer(&self) -> Box<dyn uqm_engine::observe::Observer> {
        Box::new(uqm_engine::observe::Unobserved)
    }
    fn sleep(&self, _: &mut Cx<'_>, _: u32) {
        panic!("unexpected sleep")
    }
    fn sleep_until(&self, _: &mut Cx<'_>, _: u32) {
        self.sleeps.set(self.sleeps.get() + 1)
    }
    fn yield_poll(&self, _: &mut Cx<'_>) {
        uqm_engine::test_support::native_session::key_down(&self.input, b'w');
    }
    fn flush(&self) {
        self.input.clear_menu_state()
    }
    fn confirm_exit(&self, _: &mut Cx<'_>) -> bool {
        panic!("unexpected confirmation")
    }
    fn update(&self, _: &mut Cx<'_>) {
        panic!("unexpected update")
    }
    fn battle_input(&self, _: &uqm_engine::battle::input::InputContext) -> u8 {
        panic!("unexpected battle")
    }
    fn run(
        &self,
        cx: &mut Cx<'_>,
        io: &mut Io<'_>,
        reset: bool,
        frame: &mut dyn uqm_engine::input::Frame,
    ) {
        assert!(reset);
        loop {
            let key = self
                .keys
                .borrow_mut()
                .pop_front()
                .expect("setup script exhausted");
            self.input.clear_menu_state();
            let mut pulse = uqm_engine::input::frames::InputState::default();
            if key == usize::MAX {
                uqm_engine::test_support::native_session::text_input(&self.input, "é");
            } else {
                pulse.menu[key] = 1;
            }
            self.input.advance(pulse, pulse, 0);
            if !frame.frame(cx, io) {
                break;
            }
        }
    }
}

#[test]
#[serial_test::serial]
fn root_cancel_applies_and_persists_on_the_actual_input_loop() {
    let fixture = Fixture::new();
    fixture
        .input
        .configuration
        .update_preferences(|preferences| preferences.gamma = 3.0);
    let mut settings = Settings::default();
    let mut bindings = std::mem::take(&mut *fixture._mount.bindings.borrow_mut());
    let driver = Rc::new(Driver {
        input: fixture.input.clone(),
        // One step right on the gamma slider, which this display refuses.
        keys: RefCell::new([9, 6, 6, 6, 8, 10, 10].into()),
        sleeps: Cell::new(0),
    });
    let mut game = uqm_engine::Game::new();
    game.kernel.admit_content(fixture._mount.content());
    game.kernel.install_input_runtime(driver.clone());
    let mut observer = uqm_engine::observe::Unobserved;
    let mut io = Io {
        observer: &mut observer,
    };
    let configuration = fixture.configuration(&mut settings, &mut bindings);
    let resources = fixture.resources();
    game.with_context(|cx| setup_menu(cx, &mut io, configuration, resources));
    assert!(driver.keys.borrow().is_empty());
    assert_eq!(driver.sleeps.get(), 7, "one per key");
    let saved = std::fs::read_to_string(fixture.files.path().join("uqm.cfg")).unwrap();
    // No slider position is exactly 3.0; without an accepted step it must stay.
    assert!(saved.contains("gamma = INT32:3000"), "{saved}");
    let keys = std::fs::read_to_string(fixture.files.path().join("flight.cfg")).unwrap();
    assert!(keys.contains("1.name = STRING:one"));
    assert!(keys.contains("1.up.1 = STRING:key Up"));
    assert_eq!(game.world.activity() & 0x4000, 0);
}

/// Accepts every picture setting and records it.
#[derive(Clone, Default)]
struct PictureDisplay(Rc<RefCell<PictureSettings>>);
#[derive(Default)]
struct PictureSettings {
    gammas: Vec<f32>,
    aspects: Vec<bool>,
    flags: Vec<i32>,
}
impl uqm_engine::host::Display for PictureDisplay {
    fn present(
        &mut self,
        _: &uqm_engine::host::PresentFrame<'_>,
        _: &mut dyn FnMut(
            u64,
            &[uqm_engine::graphics::presentation_diagnostics::PresentationSample],
        ) -> Option<u64>,
    ) -> Option<uqm_engine::graphics::presented_frame::PresentedFrame> {
        None
    }
    fn record(&mut self, _: uqm_engine::graphics::presentation_diagnostics::PresentationSample) {}
    #[cfg(feature = "debug-process")]
    fn native_window(
        &mut self,
        _: bool,
    ) -> (uqm_engine::host::WindowToken, u32, (i32, i32, u32, u32)) {
        unreachable!()
    }
    fn set_gamma(&mut self, gamma: f32) -> bool {
        self.0.borrow_mut().gammas.push(gamma);
        true
    }
    fn set_keep_aspect(&mut self, keep: bool) {
        self.0.borrow_mut().aspects.push(keep);
    }
    fn reconfigure(&mut self, flags: i32, _: i32, _: i32) -> Result<(), String> {
        self.0.borrow_mut().flags.push(flags);
        Ok(())
    }
}

#[test]
#[serial_test::serial]
fn picture_settings_reach_the_display() {
    let fixture = Fixture::new();
    fixture
        .input
        .configuration
        .update_preferences(|preferences| {
            preferences.gamma = 1.0;
            preferences.keep_aspect_ratio = 1;
        });
    let mut settings = Settings::default();
    let mut bindings = std::mem::take(&mut *fixture._mount.bindings.borrow_mut());
    let renderer = fixture.screen.as_ref().unwrap().renderer().clone();
    let display = PictureDisplay::default();
    renderer.uninit_graphics();
    renderer.init_test_display(
        uqm_engine::graphics::state::VideoMode {
            driver: 1,
            flags: 256,
            width: 320,
            height: 240,
        },
        Box::new(display.clone()),
    );
    let configuration = fixture.configuration(&mut settings, &mut bindings);
    let mut session = SetupSession::new(configuration, fixture.resources());
    let mut game = uqm_engine::Game::new();
    let mut observer = uqm_engine::observe::Unobserved;
    let mut io = Io {
        observer: &mut observer,
    };
    game.with_context(|cx| session.act(Action::GammaStep(1), cx, &mut io));
    let previewed = display.0.borrow().gammas.clone();
    assert!(matches!(previewed[..], [gamma] if gamma > 1.0));
    session.menu.choices.scanlines = 1;
    session.menu.choices.keepaspect = 0;
    session.finish();
    drop(session);
    let shown = display.0.borrow();
    assert_eq!(shown.gammas, [previewed[0]; 2], "kept when leaving");
    assert_eq!(shown.aspects, [false]);
    assert_eq!(shown.flags, [256 | 4]);
    assert_eq!(fixture.input.preferences().gamma, previewed[0]);
}

#[test]
#[serial_test::serial]
fn retained_renderer_draws_all_pages_and_native_binding_changes_refresh_owned_values() {
    let mut fixture = Fixture::new();
    let mut settings = Settings::default();
    let mut bindings = std::mem::take(&mut *fixture._mount.bindings.borrow_mut());
    let mut session = SetupSession::new(
        fixture.configuration(&mut settings, &mut bindings),
        fixture.resources(),
    );
    drop(fixture.font.take());
    let mut game = uqm_engine::Game::new();
    game.kernel.admit_content(fixture._mount.content());
    game.kernel.install_input_runtime(Rc::new(Driver {
        input: fixture.input.clone(),
        keys: RefCell::default(),
        sleeps: Cell::new(0),
    }));
    let mut observer = uqm_engine::observe::Unobserved;
    let mut io = Io {
        observer: &mut observer,
    };
    game.with_context(|cx| {
        session.populate_keys();
        assert_eq!(session.controls[0][0], c"Up");
        session.act(Action::Rebind(0), cx, &mut io);
        assert_eq!(session.controls[0][0], c"w");
        assert_eq!(
            session
                .configuration
                .bindings
                .string("keys.1.up.1")
                .as_deref(),
            Some("key w")
        );
        session.act(Action::Clear(0), cx, &mut io);
        assert_eq!(session.controls[0][0], c"");
        assert_eq!(session.configuration.bindings.string("keys.1.up.1"), None);
        for page in 0..8 {
            session.menu.enter(page, true);
            session.draw();
        }
    });
    session.menu.enter(0, true);
    session.draw();
    session.resources.context.flush();
    let frame = fixture.screen.as_ref().unwrap().lease().context_frame(0);
    let title = frame.pixel(Point { x: 160, y: 9 });
    assert_eq!((title.r, title.g, title.b), (255, 255, 255));
    let active = frame.pixel(Point { x: 160, y: 67 });
    assert_eq!((active.r, active.g, active.b), (255, 255, 0));
    let _retained = session.configuration.directory.clone();
    drop(_retained);
}

#[test]
#[serial_test::serial]
fn template_editor_accepts_utf8_preserves_cancel_and_bounds_the_native_name() {
    use uqm_engine::input::frames::{KEY_MENU_EDIT_CANCEL, KEY_MENU_SELECT};
    let fixture = Fixture::new();
    let mut settings = Settings::default();
    let mut bindings = std::mem::take(&mut *fixture._mount.bindings.borrow_mut());
    let mut session = SetupSession::new(
        fixture.configuration(&mut settings, &mut bindings),
        fixture.resources(),
    );
    session.populate_keys();
    session.menu.enter(7, true);
    let driver = Rc::new(Driver {
        input: fixture.input.clone(),
        keys: RefCell::new([usize::MAX, KEY_MENU_SELECT as usize].into()),
        sleeps: Cell::new(0),
    });
    let mut game = uqm_engine::Game::new();
    game.kernel.admit_content(fixture._mount.content());
    game.kernel.install_input_runtime(driver.clone());
    let mut observer = uqm_engine::observe::Unobserved;
    let mut io = Io {
        observer: &mut observer,
    };
    game.with_context(|cx| {
        session.edit(cx, &mut io);
        assert_eq!(session.entry.text, c"oneé");
        assert_eq!(session.names[0], c"oneé");
        *driver.keys.borrow_mut() = [usize::MAX, KEY_MENU_EDIT_CANCEL as usize].into();
        session.edit(cx, &mut io);
        assert_eq!(session.entry.text, c"oneé");
        assert_eq!(templates::input_templates(&fixture.input)[0], c"oneé");
        session.entry.text = CString::new("a".repeat(28)).unwrap();
        *driver.keys.borrow_mut() = [usize::MAX, KEY_MENU_SELECT as usize].into();
        session.edit(cx, &mut io);
        assert_eq!(session.entry.text.to_bytes().len(), 30);
        assert_eq!(session.names[0].to_bytes(), "a".repeat(28).as_bytes());
        assert_eq!(session.names[0].to_str().unwrap(), "a".repeat(28));
    });
    assert_eq!(driver.sleeps.get(), 3);
    assert!(!session.entry.editing);
}

#[test]
#[serial_test::serial]
fn scripted_audio_changes_apply_on_return_and_abort_clears_the_activity_bit() {
    for abort in [false, true] {
        let fixture = Fixture::new();
        let mut settings = Settings::default();
        let mut bindings = std::mem::take(&mut *fixture._mount.bindings.borrow_mut());
        RuntimeSettings::apply(
            &fixture.context.as_ref().unwrap().lease(),
            None,
            Some([0.25, 0.5, 0.75]),
        );
        let keys = if abort {
            vec![0]
        } else {
            vec![6, 6, 9, 8, 10, 10]
        };
        let driver = Rc::new(Driver {
            input: fixture.input.clone(),
            keys: RefCell::new(keys.into()),
            sleeps: Cell::new(0),
        });
        let mut game = uqm_engine::Game::new();
        game.kernel.admit_content(fixture._mount.content());
        game.kernel.install_input_runtime(driver.clone());
        if abort {
            game.world.set_activity(0x4000);
        }
        let mut observer = uqm_engine::observe::Unobserved;
        let mut io = Io {
            observer: &mut observer,
        };
        let configuration = fixture.configuration(&mut settings, &mut bindings);
        let resources = fixture.resources();
        game.with_context(|cx| setup_menu(cx, &mut io, configuration, resources));
        assert_eq!(
            settings.integer("config.musicvol"),
            Some(if abort { 25 } else { 30 })
        );
        assert_eq!(game.world.activity() & 0x4000, 0);
        assert!(driver.keys.borrow().is_empty());
    }
}

/// Counts mode changes and refuses the next one when told to.
#[derive(Clone, Default)]
struct ModeDisplay {
    changes: Rc<Cell<usize>>,
    refuse: Rc<Cell<bool>>,
}
impl uqm_engine::host::Display for ModeDisplay {
    fn present(
        &mut self,
        _: &uqm_engine::host::PresentFrame<'_>,
        _: &mut dyn FnMut(
            u64,
            &[uqm_engine::graphics::presentation_diagnostics::PresentationSample],
        ) -> Option<u64>,
    ) -> Option<uqm_engine::graphics::presented_frame::PresentedFrame> {
        None
    }
    fn record(&mut self, _: uqm_engine::graphics::presentation_diagnostics::PresentationSample) {}
    #[cfg(feature = "debug-process")]
    fn native_window(
        &mut self,
        _: bool,
    ) -> (uqm_engine::host::WindowToken, u32, (i32, i32, u32, u32)) {
        unreachable!()
    }
    fn reconfigure(&mut self, _: i32, _: i32, _: i32) -> Result<(), String> {
        self.changes.set(self.changes.get() + 1);
        if self.refuse.take() {
            return Err("refused".into());
        }
        Ok(())
    }
}

#[test]
#[serial_test::serial]
fn fps_applies_without_a_mode_change_and_survives_a_refused_one() {
    let fixture = Fixture::new();
    let mut bindings = std::mem::take(&mut *fixture._mount.bindings.borrow_mut());
    let renderer = fixture.screen.as_ref().unwrap().renderer().clone();
    // The default mode, then a custom size without a scaler.
    for (flags, width, height) in [(256, 1280, 960), (0, 640, 360)] {
        let mut settings = Settings::default();
        let display = ModeDisplay::default();
        renderer.uninit_graphics();
        renderer.init_test_display(
            uqm_engine::graphics::state::VideoMode {
                driver: 1,
                flags,
                width,
                height,
            },
            Box::new(display.clone()),
        );
        // The last round also asks for fullscreen, which the display refuses.
        for (fps, fullscreen, changes) in [(1, 0, 0), (0, 0, 0), (1, 0, 0), (0, 1, 2)] {
            display.refuse.set(fullscreen == 1);
            let configuration = fixture.configuration(&mut settings, &mut bindings);
            let mut session = SetupSession::new(configuration, fixture.resources());
            assert_eq!(session.menu.choices.fps, 1 - fps);
            session.menu.choices.fps = fps;
            session.menu.choices.fullscreen = fullscreen;
            session.finish();
            drop(session);
            assert_eq!(display.changes.get(), changes);
            let mode = renderer.video_mode();
            assert_eq!(
                (mode.flags, mode.width, mode.height),
                (flags | (fps as i32 * 2), width, height)
            );
            assert_eq!(settings.boolean("config.showfps"), Some(fps == 1));
        }
    }
}
