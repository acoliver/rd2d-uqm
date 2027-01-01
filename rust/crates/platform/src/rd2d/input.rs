//! winit keyboard, text and mouse events in the engine's terms.
//!
//! Key codes are the SDL keycode values `input_port::keynames` and the saved
//! `menu.key`/`flight.cfg` bindings use. Position-sensitive distinctions (keypad
//! against main-row digits, left against right modifiers) come from the
//! physical key; layout-sensitive names come from the key without modifiers.

use uqm_engine::host::HostEvent;
use uqm_engine::input_port::keynames::sdl2_keys as sdl;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, WindowEvent};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::Window;

/// The parts of a winit key event the adapter reads. `KeyEvent` cannot be
/// built outside winit, so the adapter works on this copy of its fields.
#[derive(Clone, Debug)]
pub(crate) struct KeyInput {
    /// The key as the layout and modifiers produced it.
    pub logical: Key,
    /// The key as the layout produces it with no modifiers held.
    pub base: Key,
    pub physical: PhysicalKey,
    pub location: KeyLocation,
    pub state: ElementState,
    pub repeat: bool,
    /// Text the key press produced.
    pub text: Option<String>,
}

impl KeyInput {
    fn from_event(event: &KeyEvent) -> Self {
        Self {
            logical: event.logical_key.clone(),
            base: event.key_without_modifiers(),
            physical: event.physical_key,
            location: event.location,
            state: event.state,
            repeat: event.repeat,
            text: event.text.as_ref().map(|text| text.to_string()),
        }
    }
}

/// A held key remembered from its down edge, so the up edge reports the same
/// code even if the layout or modifiers changed meanwhile.
#[derive(Clone, Copy, Debug)]
struct HeldKey {
    physical: PhysicalKey,
    key: i32,
    numlock: bool,
}

pub(crate) struct InputAdapter {
    held: Vec<HeldKey>,
    held_buttons: Vec<MouseButton>,
    text_mode: bool,
    /// An IME session is open; committed text then arrives only as `Ime::Commit`.
    ime_enabled: bool,
    modifiers: ModifiersState,
}

impl InputAdapter {
    pub(crate) fn new() -> Self {
        Self {
            held: Vec::new(),
            held_buttons: Vec::new(),
            text_mode: false,
            ime_enabled: false,
            modifiers: ModifiersState::empty(),
        }
    }

    /// Translate one winit window event into zero or more existing HostEvents.
    /// Window lifecycle events (resize, scale, close, redraw, occlusion, moved)
    /// are not handled here.
    pub(crate) fn on_window_event(&mut self, event: &WindowEvent, out: &mut Vec<HostEvent>) {
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                self.on_key(&KeyInput::from_event(event), out)
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Ime(ime) => self.on_ime(ime, out),
            WindowEvent::MouseInput { state, button, .. } => {
                self.on_mouse_button(*state, *button, out)
            }
            WindowEvent::Focused(false) => self.on_focus_lost(out),
            _ => {}
        }
    }

    pub(crate) fn on_key(&mut self, input: &KeyInput, out: &mut Vec<HostEvent>) {
        let remembered = self
            .held
            .iter()
            .position(|held| held.physical == input.physical);
        if input.state == ElementState::Pressed {
            let Some((key, numlock)) = remembered
                .map(|at| (self.held[at].key, self.held[at].numlock))
                .or_else(|| translate_key(input))
            else {
                return;
            };
            if remembered.is_none() && !input.repeat {
                // After a layout switch two physical keys can share a code. Press
                // it afresh, in case the controls were reset under the first key.
                if self.holds(key) {
                    out.push(HostEvent::KeyUp { key, numlock });
                }
                self.held.push(HeldKey {
                    physical: input.physical,
                    key,
                    numlock,
                });
            }
            out.push(HostEvent::KeyDown {
                key,
                numlock,
                repeat: input.repeat,
            });
            self.key_text(input, out);
        } else {
            let (key, numlock) = match remembered {
                Some(at) => {
                    let held = self.held.remove(at);
                    (held.key, held.numlock)
                }
                None => match translate_key(input) {
                    Some(translated) => translated,
                    None => return,
                },
            };
            // The code stays down until the last key producing it goes up.
            if !self.holds(key) {
                out.push(HostEvent::KeyUp { key, numlock });
            }
        }
    }

    fn holds(&self, key: i32) -> bool {
        self.held.iter().any(|held| held.key == key)
    }

    /// Ordinary key text, when no IME session will commit it instead.
    fn key_text(&self, input: &KeyInput, out: &mut Vec<HostEvent>) {
        if !self.text_mode
            || self.ime_enabled
            || self.modifiers.control_key()
            || self.modifiers.super_key()
        {
            return;
        }
        let Some(text) = &input.text else { return };
        let text: String = text.chars().filter(|c| is_text(*c)).collect();
        if !text.is_empty() {
            out.push(HostEvent::TextInput(text));
        }
    }

    pub(crate) fn on_ime(&mut self, ime: &Ime, out: &mut Vec<HostEvent>) {
        match ime {
            Ime::Enabled => self.ime_enabled = true,
            Ime::Disabled => self.ime_enabled = false,
            // Composition in progress is not text the game may read.
            Ime::Preedit(..) => {}
            Ime::Commit(text) => {
                if self.text_mode && !text.is_empty() {
                    out.push(HostEvent::TextInput(text.clone()));
                }
            }
        }
    }

    pub(crate) fn on_mouse_button(
        &mut self,
        state: ElementState,
        button: MouseButton,
        out: &mut Vec<HostEvent>,
    ) {
        let down = state == ElementState::Pressed;
        if down {
            if !self.held_buttons.contains(&button) {
                self.held_buttons.push(button);
            }
        } else {
            self.held_buttons.retain(|held| *held != button);
        }
        out.push(HostEvent::MouseButton { down });
    }

    /// Focus lost: release held native keys and buttons without touching scripted input.
    pub(crate) fn on_focus_lost(&mut self, out: &mut Vec<HostEvent>) {
        for held in self.held.drain(..) {
            out.push(HostEvent::KeyUp {
                key: held.key,
                numlock: held.numlock,
            });
        }
        if !self.held_buttons.is_empty() {
            self.held_buttons.clear();
            out.push(HostEvent::MouseButton { down: false });
        }
        self.modifiers = ModifiersState::empty();
    }

    /// Mirror of `Platform::set_text_input`: character mode on or off, with
    /// the window's IME following it.
    pub(crate) fn set_text_input(&mut self, window: &Window, enabled: bool) {
        self.set_text_mode(enabled);
        window.set_ime_allowed(enabled);
    }

    fn set_text_mode(&mut self, enabled: bool) {
        self.text_mode = enabled;
        if !enabled {
            self.ime_enabled = false;
        }
    }
}

/// Text the game reads: printable characters, not control or private-use
/// codes some platforms attach to editing keys.
fn is_text(c: char) -> bool {
    !c.is_control() && !('\u{e000}'..='\u{f8ff}').contains(&c)
}

/// The engine's key code and keypad-text state for a key event; `None` for
/// keys the engine has no name for.
fn translate_key(input: &KeyInput) -> Option<(i32, bool)> {
    if let PhysicalKey::Code(code) = input.physical {
        if let Some(key) = keypad_key(code) {
            // A keypad key that produces a character is the NumLock-on case;
            // one that produces End, ArrowDown and the like is NumLock off.
            let numlock =
                input.location == KeyLocation::Numpad && matches!(input.logical, Key::Character(_));
            return Some((key, numlock));
        }
        if let Some(key) = modifier_key(code) {
            return Some((key, false));
        }
    }
    let key = match &input.base {
        Key::Named(named) => named_key(*named)?,
        Key::Character(text) => {
            let c = text.chars().next()?.to_lowercase().next()?;
            i32::try_from(u32::from(c)).ok()?
        }
        _ => return None,
    };
    Some((key, false))
}

fn keypad_key(code: KeyCode) -> Option<i32> {
    Some(match code {
        KeyCode::Numpad0 => sdl::SDLK_KP_0,
        KeyCode::Numpad1 => sdl::SDLK_KP_1,
        KeyCode::Numpad2 => sdl::SDLK_KP_2,
        KeyCode::Numpad3 => sdl::SDLK_KP_3,
        KeyCode::Numpad4 => sdl::SDLK_KP_4,
        KeyCode::Numpad5 => sdl::SDLK_KP_5,
        KeyCode::Numpad6 => sdl::SDLK_KP_6,
        KeyCode::Numpad7 => sdl::SDLK_KP_7,
        KeyCode::Numpad8 => sdl::SDLK_KP_8,
        KeyCode::Numpad9 => sdl::SDLK_KP_9,
        KeyCode::NumpadDecimal => sdl::SDLK_KP_PERIOD,
        KeyCode::NumpadDivide => sdl::SDLK_KP_DIVIDE,
        KeyCode::NumpadMultiply => sdl::SDLK_KP_MULTIPLY,
        KeyCode::NumpadSubtract => sdl::SDLK_KP_MINUS,
        KeyCode::NumpadAdd => sdl::SDLK_KP_PLUS,
        KeyCode::NumpadEnter => sdl::SDLK_KP_ENTER,
        KeyCode::NumpadEqual => sdl::SDLK_KP_EQUALS,
        _ => return None,
    })
}

/// Left and right modifiers are separate keys; only the physical key tells them apart.
fn modifier_key(code: KeyCode) -> Option<i32> {
    Some(match code {
        KeyCode::ShiftLeft => sdl::SDLK_LSHIFT,
        KeyCode::ShiftRight => sdl::SDLK_RSHIFT,
        KeyCode::ControlLeft => sdl::SDLK_LCTRL,
        KeyCode::ControlRight => sdl::SDLK_RCTRL,
        KeyCode::AltLeft => sdl::SDLK_LALT,
        KeyCode::AltRight => sdl::SDLK_RALT,
        _ => return None,
    })
}

fn named_key(named: NamedKey) -> Option<i32> {
    function_key(named).or_else(|| other_named_key(named))
}

fn function_key(named: NamedKey) -> Option<i32> {
    Some(match named {
        NamedKey::F1 => sdl::SDLK_F1,
        NamedKey::F2 => sdl::SDLK_F2,
        NamedKey::F3 => sdl::SDLK_F3,
        NamedKey::F4 => sdl::SDLK_F4,
        NamedKey::F5 => sdl::SDLK_F5,
        NamedKey::F6 => sdl::SDLK_F6,
        NamedKey::F7 => sdl::SDLK_F7,
        NamedKey::F8 => sdl::SDLK_F8,
        NamedKey::F9 => sdl::SDLK_F9,
        NamedKey::F10 => sdl::SDLK_F10,
        NamedKey::F11 => sdl::SDLK_F11,
        NamedKey::F12 => sdl::SDLK_F12,
        NamedKey::F13 => sdl::SDLK_F13,
        NamedKey::F14 => sdl::SDLK_F14,
        NamedKey::F15 => sdl::SDLK_F15,
        _ => return None,
    })
}

fn other_named_key(named: NamedKey) -> Option<i32> {
    Some(match named {
        NamedKey::Backspace => sdl::SDLK_BACKSPACE,
        NamedKey::Tab => sdl::SDLK_TAB,
        NamedKey::Clear => sdl::SDLK_CLEAR,
        NamedKey::Enter => sdl::SDLK_RETURN,
        NamedKey::Pause => sdl::SDLK_PAUSE,
        NamedKey::Escape => sdl::SDLK_ESCAPE,
        NamedKey::Space => sdl::SDLK_SPACE,
        NamedKey::Delete => sdl::SDLK_DELETE,
        NamedKey::ArrowUp => sdl::SDLK_UP,
        NamedKey::ArrowDown => sdl::SDLK_DOWN,
        NamedKey::ArrowLeft => sdl::SDLK_LEFT,
        NamedKey::ArrowRight => sdl::SDLK_RIGHT,
        NamedKey::Insert => sdl::SDLK_INSERT,
        NamedKey::Home => sdl::SDLK_HOME,
        NamedKey::End => sdl::SDLK_END,
        NamedKey::PageUp => sdl::SDLK_PAGEUP,
        NamedKey::PageDown => sdl::SDLK_PAGEDOWN,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uqm_engine::input_port::key_name;
    use winit::event::DeviceId;

    #[test]
    fn named_keys_map_to_their_sdl_constants() {
        let cases = [
            (NamedKey::Backspace, sdl::SDLK_BACKSPACE),
            (NamedKey::Tab, sdl::SDLK_TAB),
            (NamedKey::Clear, sdl::SDLK_CLEAR),
            (NamedKey::Enter, sdl::SDLK_RETURN),
            (NamedKey::Pause, sdl::SDLK_PAUSE),
            (NamedKey::Escape, sdl::SDLK_ESCAPE),
            (NamedKey::Space, sdl::SDLK_SPACE),
            (NamedKey::Delete, sdl::SDLK_DELETE),
            (NamedKey::ArrowUp, sdl::SDLK_UP),
            (NamedKey::ArrowDown, sdl::SDLK_DOWN),
            (NamedKey::ArrowLeft, sdl::SDLK_LEFT),
            (NamedKey::ArrowRight, sdl::SDLK_RIGHT),
            (NamedKey::Insert, sdl::SDLK_INSERT),
            (NamedKey::Home, sdl::SDLK_HOME),
            (NamedKey::End, sdl::SDLK_END),
            (NamedKey::PageUp, sdl::SDLK_PAGEUP),
            (NamedKey::PageDown, sdl::SDLK_PAGEDOWN),
            (NamedKey::F1, sdl::SDLK_F1),
            (NamedKey::F2, sdl::SDLK_F2),
            (NamedKey::F3, sdl::SDLK_F3),
            (NamedKey::F4, sdl::SDLK_F4),
            (NamedKey::F5, sdl::SDLK_F5),
            (NamedKey::F6, sdl::SDLK_F6),
            (NamedKey::F7, sdl::SDLK_F7),
            (NamedKey::F8, sdl::SDLK_F8),
            (NamedKey::F9, sdl::SDLK_F9),
            (NamedKey::F10, sdl::SDLK_F10),
            (NamedKey::F11, sdl::SDLK_F11),
            (NamedKey::F12, sdl::SDLK_F12),
            (NamedKey::F13, sdl::SDLK_F13),
            (NamedKey::F14, sdl::SDLK_F14),
            (NamedKey::F15, sdl::SDLK_F15),
        ];
        for (key, expected) in cases {
            assert_eq!(named_key(key), Some(expected), "{key:?}");
        }
        assert_eq!(named_key(NamedKey::MediaPlayPause), None);
    }

    fn key(
        logical: Key,
        physical: KeyCode,
        location: KeyLocation,
        state: ElementState,
        text: Option<&str>,
    ) -> KeyInput {
        KeyInput {
            base: logical.clone(),
            logical,
            physical: PhysicalKey::Code(physical),
            location,
            state,
            repeat: false,
            text: text.map(str::to_owned),
        }
    }

    fn ch(text: &str) -> Key {
        Key::Character(text.into())
    }

    fn named(key: NamedKey) -> Key {
        Key::Named(key)
    }

    fn press(logical: Key, physical: KeyCode, text: Option<&str>) -> KeyInput {
        key(
            logical,
            physical,
            KeyLocation::Standard,
            ElementState::Pressed,
            text,
        )
    }

    fn release(logical: Key, physical: KeyCode) -> KeyInput {
        key(
            logical,
            physical,
            KeyLocation::Standard,
            ElementState::Released,
            None,
        )
    }

    fn keypad(logical: Key, physical: KeyCode, state: ElementState) -> KeyInput {
        key(logical, physical, KeyLocation::Numpad, state, None)
    }

    fn feed(adapter: &mut InputAdapter, inputs: &[KeyInput]) -> Vec<HostEvent> {
        let mut out = Vec::new();
        for input in inputs {
            adapter.on_key(input, &mut out);
        }
        out
    }

    fn text_events(out: &[HostEvent]) -> Vec<&HostEvent> {
        out.iter()
            .filter(|event| matches!(event, HostEvent::TextInput(_)))
            .collect()
    }

    fn mouse(state: ElementState, button: MouseButton) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button,
        }
    }

    #[test]
    fn key_down_repeat_and_up_report_the_same_code() {
        let mut adapter = InputAdapter::new();
        let mut repeated = press(ch("a"), KeyCode::KeyA, None);
        repeated.repeat = true;
        let out = feed(
            &mut adapter,
            &[
                press(ch("a"), KeyCode::KeyA, None),
                repeated,
                release(ch("a"), KeyCode::KeyA),
            ],
        );
        let down = |repeat| HostEvent::KeyDown {
            key: 97,
            numlock: false,
            repeat,
        };
        assert_eq!(
            out,
            vec![
                down(false),
                down(true),
                HostEvent::KeyUp {
                    key: 97,
                    numlock: false
                },
            ]
        );
    }

    #[test]
    fn the_up_edge_uses_the_code_stored_at_the_down_edge() {
        let mut adapter = InputAdapter::new();
        // Shift lands between down and up, so the up edge reports another symbol.
        let out = feed(
            &mut adapter,
            &[
                press(ch("a"), KeyCode::KeyA, None),
                release(ch("A"), KeyCode::KeyA),
            ],
        );
        assert_eq!(
            out[1],
            HostEvent::KeyUp {
                key: 97,
                numlock: false
            }
        );
        // A layout change after the down edge cannot strand the held key either.
        let out = feed(
            &mut adapter,
            &[
                press(ch("q"), KeyCode::KeyA, None),
                release(ch("w"), KeyCode::KeyA),
            ],
        );
        assert_eq!(
            out[1],
            HostEvent::KeyUp {
                key: 113,
                numlock: false
            }
        );
    }

    #[test]
    fn shifted_symbols_report_the_unmodified_key() {
        let mut adapter = InputAdapter::new();
        let mut shifted = press(ch("!"), KeyCode::Digit1, Some("!"));
        shifted.base = ch("1");
        let mut capital = press(ch("A"), KeyCode::KeyA, Some("A"));
        capital.base = ch("a");
        let out = feed(&mut adapter, &[shifted, capital]);
        let keys: Vec<i32> = out
            .iter()
            .map(|event| match event {
                HostEvent::KeyDown { key, .. } => *key,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(keys, [49, 97]);
    }

    #[test]
    fn keypad_digits_come_from_physical_location_not_the_character() {
        let mut adapter = InputAdapter::new();
        let out = feed(
            &mut adapter,
            &[
                press(ch("1"), KeyCode::Digit1, Some("1")),
                keypad(ch("1"), KeyCode::Numpad1, ElementState::Pressed),
                keypad(
                    named(NamedKey::End),
                    KeyCode::Numpad1,
                    ElementState::Released,
                ),
                keypad(
                    named(NamedKey::ArrowDown),
                    KeyCode::Numpad2,
                    ElementState::Pressed,
                ),
                keypad(ch("."), KeyCode::NumpadDecimal, ElementState::Pressed),
                keypad(
                    named(NamedKey::Enter),
                    KeyCode::NumpadEnter,
                    ElementState::Pressed,
                ),
            ],
        );
        let down = |key, numlock| HostEvent::KeyDown {
            key,
            numlock,
            repeat: false,
        };
        assert_eq!(
            out,
            vec![
                down(sdl::SDLK_1, false),
                down(sdl::SDLK_KP_1, true),
                // The up edge matches the down edge though the logical key changed.
                HostEvent::KeyUp {
                    key: sdl::SDLK_KP_1,
                    numlock: true
                },
                down(sdl::SDLK_KP_2, false),
                down(sdl::SDLK_KP_PERIOD, true),
                down(sdl::SDLK_KP_ENTER, false),
            ]
        );
    }

    #[test]
    fn logical_names_match_the_engine_key_names_on_us_and_azerty_layouts() {
        let cases = [
            (press(ch("a"), KeyCode::KeyA, None), "a"),
            // AZERTY: the physical A key types "q"; the name follows the symbol.
            (press(ch("q"), KeyCode::KeyA, None), "q"),
            (press(ch("&"), KeyCode::Digit1, None), "&"),
            (press(named(NamedKey::Space), KeyCode::Space, None), "Space"),
            (
                press(named(NamedKey::Enter), KeyCode::Enter, None),
                "Return",
            ),
            (
                press(named(NamedKey::Escape), KeyCode::Escape, None),
                "Escape",
            ),
            (
                press(named(NamedKey::Backspace), KeyCode::Backspace, None),
                "Backspace",
            ),
            (press(named(NamedKey::Tab), KeyCode::Tab, None), "Tab"),
            (
                press(named(NamedKey::ArrowUp), KeyCode::ArrowUp, None),
                "Up",
            ),
            (
                press(named(NamedKey::ArrowLeft), KeyCode::ArrowLeft, None),
                "Left",
            ),
            (press(named(NamedKey::F5), KeyCode::F5, None), "F5"),
            (
                press(named(NamedKey::PageDown), KeyCode::PageDown, None),
                "PageDown",
            ),
            (
                press(named(NamedKey::Shift), KeyCode::ShiftRight, None),
                "RightShift",
            ),
            (
                press(named(NamedKey::Shift), KeyCode::ShiftLeft, None),
                "LeftShift",
            ),
            (
                press(named(NamedKey::Control), KeyCode::ControlLeft, None),
                "LeftControl",
            ),
            (
                press(named(NamedKey::Alt), KeyCode::AltRight, None),
                "RightAlt",
            ),
        ];
        for (input, expected) in cases {
            let (code, _) = translate_key(&input).unwrap_or_else(|| panic!("{input:?}"));
            assert_eq!(key_name(code), expected, "{input:?}");
        }
        // Keys the engine has no name for produce no event.
        let mut adapter = InputAdapter::new();
        let unnamed = press(
            named(NamedKey::MediaPlayPause),
            KeyCode::MediaPlayPause,
            None,
        );
        assert!(feed(&mut adapter, &[unnamed]).is_empty());
    }

    #[test]
    fn typed_text_is_committed_once_and_only_in_text_mode() {
        let mut adapter = InputAdapter::new();
        let out = feed(&mut adapter, &[press(ch("a"), KeyCode::KeyA, Some("a"))]);
        assert!(text_events(&out).is_empty());
        adapter.set_text_mode(true);
        let out = feed(
            &mut adapter,
            &[
                press(ch("é"), KeyCode::KeyE, Some("é")),
                press(named(NamedKey::Enter), KeyCode::Enter, Some("\r")),
                press(
                    named(NamedKey::Backspace),
                    KeyCode::Backspace,
                    Some("\u{8}"),
                ),
                press(named(NamedKey::ArrowUp), KeyCode::ArrowUp, Some("\u{f700}")),
            ],
        );
        assert_eq!(text_events(&out), [&HostEvent::TextInput("é".into())]);
    }

    #[test]
    fn control_chords_type_no_text() {
        let mut adapter = InputAdapter::new();
        adapter.set_text_mode(true);
        adapter.modifiers = ModifiersState::CONTROL;
        let out = feed(&mut adapter, &[press(ch("a"), KeyCode::KeyA, Some("a"))]);
        assert!(text_events(&out).is_empty());
    }

    #[test]
    fn ime_commit_delivers_multibyte_text_once_and_preedit_is_ignored() {
        let mut adapter = InputAdapter::new();
        adapter.set_text_mode(true);
        let mut out = Vec::new();
        adapter.on_window_event(&WindowEvent::Ime(Ime::Enabled), &mut out);
        adapter.on_window_event(
            &WindowEvent::Ime(Ime::Preedit("にほ".into(), Some((0, 6)))),
            &mut out,
        );
        // With an IME session open, the key text is the IME's to commit.
        adapter.on_key(&press(ch("n"), KeyCode::KeyN, Some("n")), &mut out);
        adapter.on_window_event(
            &WindowEvent::Ime(Ime::Preedit(String::new(), None)),
            &mut out,
        );
        adapter.on_window_event(&WindowEvent::Ime(Ime::Commit("日本".into())), &mut out);
        assert_eq!(text_events(&out), [&HostEvent::TextInput("日本".into())]);
        // Leaving text mode closes the session; ordinary key text resumes next time.
        adapter.set_text_mode(false);
        adapter.set_text_mode(true);
        let mut out = Vec::new();
        adapter.on_key(&press(ch("z"), KeyCode::KeyZ, Some("z")), &mut out);
        assert!(out.contains(&HostEvent::TextInput("z".into())));
    }

    #[test]
    fn a_commit_outside_text_mode_is_dropped() {
        let mut adapter = InputAdapter::new();
        let mut out = Vec::new();
        adapter.on_window_event(&WindowEvent::Ime(Ime::Commit("x".into())), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn focus_loss_releases_held_keys_and_the_mouse_button_once() {
        let mut adapter = InputAdapter::new();
        let mut out = Vec::new();
        adapter.on_key(&press(ch("a"), KeyCode::KeyA, None), &mut out);
        adapter.on_key(
            &press(named(NamedKey::ArrowUp), KeyCode::ArrowUp, None),
            &mut out,
        );
        adapter.on_key(
            &keypad(ch("4"), KeyCode::Numpad4, ElementState::Pressed),
            &mut out,
        );
        adapter.on_window_event(&mouse(ElementState::Pressed, MouseButton::Left), &mut out);
        out.clear();
        adapter.on_window_event(&WindowEvent::Focused(false), &mut out);
        assert_eq!(
            out,
            vec![
                HostEvent::KeyUp {
                    key: 97,
                    numlock: false
                },
                HostEvent::KeyUp {
                    key: sdl::SDLK_UP,
                    numlock: false
                },
                HostEvent::KeyUp {
                    key: sdl::SDLK_KP_4,
                    numlock: true
                },
                HostEvent::MouseButton { down: false },
            ]
        );
        // Nothing stays held, so a second loss and a regain say nothing.
        out.clear();
        adapter.on_window_event(&WindowEvent::Focused(false), &mut out);
        adapter.on_window_event(&WindowEvent::Focused(true), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn held_flight_bindings_respect_rebind_and_clear() {
        use uqm_engine::host::AudioMode;
        use uqm_engine::input::InputSession;
        use uqm_engine::input_port::sdl_input::{
            init_input, process_input_event, rebind_input_state, remove_input_state, uninit_input,
        };
        use uqm_engine::resource::settings::Bindings;

        let platform = crate::host::new_headless_with(false, AudioMode::Silent);
        let input = InputSession::default();
        let mut bindings = Bindings::default();
        bindings.put_string("keys.1.up.1", "key Up");
        bindings.put_string("keys.1.up.2", "key w");
        bindings.put_string("keys.2.up.1", "key i");
        init_input(&*platform, &input, &mut bindings, None, None).unwrap();
        input.controls().set_player_control(1, 1);

        let mut adapter = InputAdapter::new();
        let mut events = Vec::new();
        let mut deliver = |adapter: &mut InputAdapter, key: &KeyInput| {
            adapter.on_key(key, &mut events);
            for event in events.drain(..) {
                process_input_event(&input, &*platform, &event);
            }
        };
        let arrow = press(named(NamedKey::ArrowUp), KeyCode::ArrowUp, None);
        let arrow_up = release(named(NamedKey::ArrowUp), KeyCode::ArrowUp);
        let other = press(ch("w"), KeyCode::KeyW, None);
        let other_up = release(ch("w"), KeyCode::KeyW);
        let second = press(ch("i"), KeyCode::KeyI, None);
        let second_up = release(ch("i"), KeyCode::KeyI);
        let fresh = press(named(NamedKey::Space), KeyCode::Space, None);
        let fresh_up = release(named(NamedKey::Space), KeyCode::Space);
        let sample = |tick| {
            let before = input.immediate();
            input.begin_input_frame();
            input.advance(before, input.immediate(), tick);
            [0, 1].map(|player| input.controls().current_battle_input(player))
        };
        let thrust = 1 << 2;
        let flush = || {
            input.reset_controls();
            input.controls().clear_menu_state();
        };

        // Setup flushes around the prompt, but the adapter still owns the releases.
        deliver(&mut adapter, &arrow);
        assert_eq!(sample(1), [thrust, 0]);
        flush();
        let mut prompt = Some(&fresh);
        assert!(rebind_input_state(&input, &mut bindings, 0, 0, 0, || {
            deliver(
                &mut adapter,
                prompt.take().expect("prompt key was not accepted"),
            );
            true
        }));
        flush();
        assert_eq!(bindings.string("keys.1.up.1").as_deref(), Some("key Space"));
        assert_eq!(sample(2), [0, 0]);
        deliver(&mut adapter, &other);
        deliver(&mut adapter, &second);
        assert_eq!(sample(3), [thrust, thrust]);
        deliver(&mut adapter, &arrow_up);
        let old_release = sample(4);
        deliver(&mut adapter, &fresh_up);
        let prompt_release = sample(5);
        deliver(&mut adapter, &other_up);
        assert_eq!(sample(6), [0, thrust]);

        // Clear only the first alternate while both physical keys are held.
        deliver(&mut adapter, &fresh);
        assert_eq!(sample(7), [thrust, thrust]);
        deliver(&mut adapter, &other);
        assert_eq!(sample(8), [thrust, thrust]);
        assert_eq!(input.immediate().key[0][0], 2);
        remove_input_state(&input, &mut bindings, 0, 0, 0);
        assert_eq!(bindings.string("keys.1.up.1"), None);
        deliver(&mut adapter, &fresh_up);
        let cleared_release = sample(9);
        deliver(&mut adapter, &other_up);
        let last_release = sample(10);
        deliver(&mut adapter, &second_up);
        let idle = sample(11);
        uninit_input(&input, &*platform);
        assert_eq!(
            [
                old_release,
                prompt_release,
                cleared_release,
                last_release,
                idle
            ],
            [
                [thrust, thrust],
                [thrust, thrust],
                [thrust, thrust],
                [0, thrust],
                [0, 0]
            ]
        );
    }

    #[test]
    fn a_shared_code_stays_down_until_its_last_key_goes_up() {
        for order in [
            [KeyCode::KeyA, KeyCode::KeyQ],
            [KeyCode::KeyQ, KeyCode::KeyA],
        ] {
            let mut adapter = InputAdapter::new();
            feed(&mut adapter, &[press(ch("a"), KeyCode::KeyA, None)]);
            // A repeat from a key whose press was missed neither ends nor extends it.
            let mut repeat = press(ch("a"), KeyCode::KeyQ, None);
            repeat.repeat = true;
            let out = feed(&mut adapter, &[repeat]);
            assert!(matches!(out[..], [HostEvent::KeyDown { repeat: true, .. }]));
            let out = feed(&mut adapter, &[release(ch("a"), KeyCode::KeyA)]);
            assert!(matches!(out[..], [HostEvent::KeyUp { key: 97, .. }]));
            feed(&mut adapter, &[release(ch("a"), KeyCode::KeyQ)]);

            feed(&mut adapter, &[press(ch("a"), KeyCode::KeyA, None)]);
            let out = feed(&mut adapter, &[press(ch("a"), KeyCode::KeyQ, None)]);
            assert!(matches!(
                out[..],
                [
                    HostEvent::KeyUp { key: 97, .. },
                    HostEvent::KeyDown {
                        key: 97,
                        repeat: false,
                        ..
                    }
                ]
            ));
            assert!(feed(&mut adapter, &[release(ch("a"), order[0])]).is_empty());
            let out = feed(&mut adapter, &[release(ch("a"), order[1])]);
            assert!(matches!(out[..], [HostEvent::KeyUp { key: 97, .. }]));
        }
    }

    #[test]
    fn late_release_after_setup_flush_keeps_same_logical_key_held() {
        use uqm_engine::host::AudioMode;
        use uqm_engine::input::InputSession;
        use uqm_engine::input_port::sdl_input::{init_input, process_input_event, uninit_input};
        use uqm_engine::resource::settings::Bindings;

        let platform = crate::host::new_headless_with(false, AudioMode::Silent);
        let input = InputSession::default();
        let mut bindings = Bindings::default();
        bindings.put_string("keys.1.up.1", "key a");
        init_input(&*platform, &input, &mut bindings, None, None).unwrap();

        let mut adapter = InputAdapter::new();
        let mut events = Vec::new();
        let mut deliver = |key: &KeyInput| {
            adapter.on_key(key, &mut events);
            for event in events.drain(..) {
                process_input_event(&input, &*platform, &event);
            }
        };
        // Model a layout switch from QWERTY to AZERTY while the first key stays down.
        let first = press(ch("a"), KeyCode::KeyA, None);
        let first_up = release(ch("q"), KeyCode::KeyA);
        let second = press(ch("a"), KeyCode::KeyQ, None);
        let second_up = release(ch("a"), KeyCode::KeyQ);
        let sample = |tick| {
            let before = input.immediate();
            input.begin_input_frame();
            input.advance(before, input.immediate(), tick);
            input.controls().current_battle_input(0)
        };
        let thrust = 1 << 2;

        deliver(&first);
        assert_eq!(sample(1), thrust);
        input.reset_controls();
        input.controls().clear_menu_state();
        deliver(&second);
        assert_eq!(sample(2), thrust);

        deliver(&first_up);
        let after_old_release = sample(3);
        deliver(&second_up);
        let after_new_release = sample(4);
        uninit_input(&input, &*platform);
        assert_eq!([after_old_release, after_new_release], [thrust, 0]);
    }

    #[test]
    fn the_mouse_reports_button_edges_and_nothing_else() {
        let mut adapter = InputAdapter::new();
        let mut out = Vec::new();
        adapter.on_window_event(&mouse(ElementState::Pressed, MouseButton::Left), &mut out);
        adapter.on_window_event(&mouse(ElementState::Pressed, MouseButton::Right), &mut out);
        adapter.on_window_event(&mouse(ElementState::Released, MouseButton::Left), &mut out);
        adapter.on_window_event(
            &WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(3.0, 4.0),
            },
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                HostEvent::MouseButton { down: true },
                HostEvent::MouseButton { down: true },
                HostEvent::MouseButton { down: false },
            ]
        );
        // The right button is still held, so focus loss clears the latch.
        out.clear();
        adapter.on_focus_lost(&mut out);
        assert_eq!(out, vec![HostEvent::MouseButton { down: false }]);
    }

    #[test]
    fn window_lifecycle_events_are_not_input() {
        let mut adapter = InputAdapter::new();
        let mut out = Vec::new();
        for event in [
            WindowEvent::CloseRequested,
            WindowEvent::RedrawRequested,
            WindowEvent::Occluded(true),
            WindowEvent::Focused(true),
            WindowEvent::Resized(winit::dpi::PhysicalSize::new(640, 480)),
        ] {
            adapter.on_window_event(&event, &mut out);
        }
        assert!(out.is_empty());
    }
}
