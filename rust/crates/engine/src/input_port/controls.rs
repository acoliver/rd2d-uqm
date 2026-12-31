//! Controller storage retained by the native input runtime and its observers.

use super::frames::{
    InputFrames, InputState, FLIGHT_KEYS, KEY_DOWN, KEY_ESCAPE, KEY_LEFT, KEY_RIGHT, KEY_SPECIAL,
    KEY_UP, KEY_WEAPON, TEMPLATES,
};
use super::vcontrol::VControl;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct ControllerState {
    /// The live control words and the bindings that write them.
    vcontrol: VControl,
    frames: InputFrames,
    player_controls: [u32; 2],
    paused: bool,
    exit_requested: bool,
    menu_sounds: (u16, u16),
    injection_rejected: bool,
}

/// `BATTLE_INPUT_STATE` bits of the flight keys, in the order of `controls.h`.
fn battle_input(keys: &[i32; FLIGHT_KEYS]) -> u8 {
    [
        (KEY_UP, 2),
        (KEY_LEFT, 0),
        (KEY_RIGHT, 1),
        (KEY_WEAPON, 3),
        (KEY_SPECIAL, 4),
        (KEY_ESCAPE, 5),
        (KEY_DOWN, 6),
    ]
    .into_iter()
    .fold(0, |flags, (key, bit)| {
        flags | (u8::from(keys[key as usize] != 0) << bit)
    })
}

/// Clones retain the same allocation; access stays on the provider's owner thread.
#[derive(Clone)]
pub struct InputControls {
    state: Arc<Mutex<ControllerState>>,
    owner: u64,
}

impl Default for InputControls {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(ControllerState::default())),
            owner: crate::host::thread_number(),
        }
    }
}

impl InputControls {
    fn state(&self) -> MutexGuard<'_, ControllerState> {
        assert_eq!(
            self.owner,
            crate::host::thread_number(),
            "input used off its owner thread"
        );
        self.state
            .lock()
            .unwrap_or_else(|_| panic!("input state poisoned"))
    }

    /// Run `f` on this runtime's bindings and control words.
    pub fn vcontrol<R>(&self, f: impl FnOnce(&mut VControl) -> R) -> R {
        f(&mut self.state().vcontrol)
    }

    pub(super) fn retire(&self) {
        let mut state = self.state();
        let player_controls = state.player_controls;
        *state = ControllerState {
            player_controls,
            ..Default::default()
        };
    }

    pub fn immediate(&self) -> InputState {
        *self.state().vcontrol.state()
    }

    pub fn current(&self) -> InputState {
        self.state().frames.current
    }

    pub fn pulsed(&self) -> InputState {
        self.state().frames.pulsed
    }

    pub fn advance(&self, before: InputState, after: InputState, now: u32) {
        self.state().frames.advance(before, after, now);
    }

    pub fn clear_menu_state(&self) {
        self.state().frames.clear_menu_state();
    }

    pub fn reset_repeat(&self, now: u32) {
        self.state().frames.reset_repeat(now);
    }

    pub fn configure_repeat(&self, minimum: u32, maximum: u32, step: u32, gestalt: bool, now: u32) {
        self.state()
            .frames
            .configure_repeat(minimum, maximum, step, gestalt, now);
    }

    /// `SetDefaultMenuRepeatDelay`: the first repeat after half a second, then
    /// one every twelfth of a second.
    pub fn set_default_menu_repeat(&self, now: u32) {
        self.configure_repeat(840 / 12, 840 / 2, 840 / 12, false, now);
    }

    /// One player's held flight keys as battle input flags.
    pub fn current_battle_input(&self, player: u16) -> u8 {
        assert!(player < 2, "invalid local player");
        let state = self.state();
        let template = state.player_controls[usize::from(player)] as usize;
        battle_input(&state.frames.current.key[template])
    }

    /// One player's newly pressed flight keys as battle input flags.
    pub fn pulsed_battle_input(&self, player: u16) -> u8 {
        assert!(player < 2, "invalid local player");
        let state = self.state();
        let template = state.player_controls[usize::from(player)] as usize;
        battle_input(&state.frames.pulsed.key[template])
    }

    pub fn repeat_config(&self) -> (u32, u32, u32, bool) {
        self.state().frames.repeat_config()
    }

    pub fn set_menu_key(&self, index: usize, pressed: bool) {
        self.state()
            .vcontrol
            .set_target(super::frames::Target::Menu(index), pressed);
    }

    pub fn clear_menu_pulse(&self, index: usize) {
        self.state().frames.pulsed.menu[index] = 0;
    }

    pub fn set_player_key(&self, player: usize, key: usize, pressed: bool) {
        let mut state = self.state();
        let template = state.player_controls[player] as usize;
        state
            .vcontrol
            .set_target(super::frames::Target::Flight { template, key }, pressed);
    }

    pub fn player_controls(&self) -> [u32; 2] {
        self.state().player_controls
    }

    pub fn set_player_control(&self, player: usize, template: u32) {
        assert!((template as usize) < TEMPLATES, "invalid control template");
        self.state().player_controls[player] = template;
    }

    pub fn paused(&self) -> bool {
        self.state().paused
    }

    pub fn set_paused(&self, paused: bool) {
        self.state().paused = paused;
    }

    pub fn exit_requested(&self) -> bool {
        self.state().exit_requested
    }

    pub fn set_exit_requested(&self, requested: bool) {
        self.state().exit_requested = requested;
    }

    pub fn menu_sounds(&self) -> (u16, u16) {
        self.state().menu_sounds
    }

    pub fn set_menu_sounds(&self, first: u16, second: u16) {
        self.state().menu_sounds = (first, second);
    }

    pub fn reject_injection(&self) {
        self.state().injection_rejected = true;
    }

    pub fn injection_rejected(&self) -> bool {
        self.state().injection_rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battle_input_maps_the_players_template_keys_to_battle_flags() {
        let controls = InputControls::default();
        controls.set_player_control(1, 2);
        let mut state = InputState::default();
        state.key[2][KEY_UP as usize] = 1;
        state.key[2][KEY_WEAPON as usize] = 1;
        state.key[2][KEY_DOWN as usize] = 1;
        state.key[0][KEY_LEFT as usize] = 1;
        controls.advance(state, state, 0);
        assert_eq!(
            controls.current_battle_input(1),
            (1 << 2) | (1 << 3) | (1 << 6)
        );
        assert_eq!(controls.current_battle_input(0), 1 << 0);
        // The first frame with the keys down pulses all of them.
        assert_eq!(
            controls.pulsed_battle_input(1),
            (1 << 2) | (1 << 3) | (1 << 6)
        );
    }

    #[test]
    fn battle_samples_distinguish_held_and_new_keys_in_the_same_frame() {
        let controls = InputControls::default();
        controls.set_default_menu_repeat(0);
        controls.set_player_control(0, 2);
        let mut state = InputState::default();
        state.key[2][KEY_UP as usize] = 1;
        controls.advance(state, state, 1);
        state.key[2][KEY_WEAPON as usize] = 1;
        controls.advance(state, state, 2);

        assert_eq!(controls.current_battle_input(0), (1 << 2) | (1 << 3));
        assert_eq!(controls.pulsed_battle_input(0), 1 << 3);
    }

    #[test]
    fn default_menu_repeat_is_a_half_second_delay_then_a_twelfth() {
        let controls = InputControls::default();
        controls.set_default_menu_repeat(0);
        assert_eq!(controls.repeat_config(), (70, 420, 70, false));
    }

    #[test]
    fn direct_input_releases_reconcile_held_keyboard_ownership() {
        let controls = InputControls::default();
        controls.vcontrol(|vcontrol| {
            vcontrol.add_key_binding(32, super::super::frames::Target::Menu(0));
            vcontrol.add_key_binding(32, super::super::frames::Target::Menu(1));
            vcontrol.add_key_binding(65, super::super::frames::Target::Menu(0));
            vcontrol.handle_key_down(32);
        });

        controls.set_menu_key(0, false);
        controls.vcontrol(|vcontrol| {
            vcontrol.begin_frame();
            vcontrol.handle_key_up(32);
            assert_eq!(vcontrol.state().menu[0], 0);
            assert_eq!(vcontrol.state().menu[1], 0);
            vcontrol.handle_key_down(65);
            assert_eq!(vcontrol.state().menu[0], 0x101);
            vcontrol.handle_key_up(65);
            assert_eq!(vcontrol.state().menu[0], 0x100);
        });
    }

    #[test]
    fn direct_flight_write_detaches_only_the_overwritten_pad_target() {
        use super::super::{frames::Target, gesture::Gesture};
        let controls = InputControls::default();
        controls.set_player_control(1, 2);
        let flight = Target::Flight {
            template: 2,
            key: 0,
        };
        let button = Gesture::JoyButton { port: 0, button: 0 };
        controls.vcontrol(|vc| {
            vc.init_joystick(0, "Pad".into(), 0, 1, 0).unwrap();
            assert!(vc.bind(button, flight));
            assert!(vc.bind(button, Target::Menu(0)));
            vc.add_key_binding(32, flight);
            vc.handle_joy_button(0, 0, true);
            assert_eq!(vc.state().key[2][0], 0x101);
        });
        controls.set_player_key(1, 0, false);
        controls.vcontrol(|vc| {
            assert_eq!(vc.state().key[2][0], 0);
            assert_eq!(vc.state().menu[0], 0x101);
            vc.handle_key_down(32);
            vc.handle_joy_button(0, 0, false);
            vc.begin_frame();
            assert_eq!(vc.state().menu[0], 0);
            assert_eq!(vc.state().key[2][0], 1);
            vc.handle_key_up(32);
            assert_eq!(vc.state().key[2][0], 0);
        });
    }
}
