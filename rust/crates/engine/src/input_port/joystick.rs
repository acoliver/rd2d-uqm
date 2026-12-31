//! Joystick button, axis and hat bindings to control words.

use super::frames::{InputState, Target};
use super::gesture::hat;
use super::keyboard::START_BIT;

// A direct write can supersede one target while the physical input stays held.
#[derive(Debug, Clone)]
struct Binding {
    target: Target,
    contributing: bool,
}

type Bindings = Vec<Binding>;

fn add_unique(bindings: &mut Bindings, target: Target) -> bool {
    if bindings.iter().any(|binding| binding.target == target) {
        return false;
    }
    bindings.push(Binding {
        target,
        contributing: false,
    });
    true
}

fn remove(bindings: &mut Bindings, target: Target, state: &mut InputState) -> bool {
    let Some(index) = bindings.iter().position(|binding| binding.target == target) else {
        return false;
    };
    if bindings.remove(index).contributing {
        *state.slot(target) -= 1;
    }
    true
}

fn set_active(bindings: &mut [Binding], state: &mut InputState, active: bool) {
    for binding in bindings {
        if binding.contributing != active {
            let slot = state.slot(binding.target);
            *slot = if active {
                (*slot + 1) | START_BIT
            } else {
                *slot - 1
            };
            binding.contributing = active;
        }
    }
}

/// An axis with bindings for each direction of travel.
#[derive(Debug, Default, Clone)]
pub struct JoystickAxis {
    neg: Bindings,
    pos: Bindings,
    /// -1 negative, 0 centred, 1 positive.
    polarity: i32,
}

impl JoystickAxis {
    pub fn handle_value(&mut self, value: i16, threshold: i32, state: &mut InputState) {
        let threshold = threshold as i16;
        let next = if value < -threshold {
            -1
        } else if value > threshold {
            1
        } else {
            0
        };
        if self.polarity == next {
            return;
        }
        match self.polarity {
            -1 => set_active(&mut self.neg, state, false),
            1 => set_active(&mut self.pos, state, false),
            _ => (),
        }
        match next {
            -1 => set_active(&mut self.neg, state, true),
            1 => set_active(&mut self.pos, state, true),
            _ => (),
        }
        self.polarity = next;
    }
}

/// A hat with bindings for each of its four directions.
#[derive(Debug, Default, Clone)]
pub struct JoystickHat {
    up: Bindings,
    down: Bindings,
    left: Bindings,
    right: Bindings,
    last: u8,
}

impl JoystickHat {
    fn directions(&mut self) -> [(u8, &mut Bindings); 4] {
        [
            (hat::UP, &mut self.up),
            (hat::DOWN, &mut self.down),
            (hat::LEFT, &mut self.left),
            (hat::RIGHT, &mut self.right),
        ]
    }

    fn direction_mut(&mut self, direction: u8) -> Option<&mut Bindings> {
        match direction {
            hat::UP => Some(&mut self.up),
            hat::DOWN => Some(&mut self.down),
            hat::LEFT => Some(&mut self.left),
            hat::RIGHT => Some(&mut self.right),
            _ => None,
        }
    }

    /// Update the bindings of every direction whose state changed.
    pub fn handle_value(&mut self, value: u8, state: &mut InputState) {
        let last = self.last;
        for (bit, bindings) in self.directions() {
            let now = value & bit != 0;
            if now != (last & bit != 0) {
                set_active(bindings, state, now);
            }
        }
        self.last = value;
    }
}

/// A connected joystick with its bindings.
#[derive(Debug, Clone)]
pub struct Joystick {
    pub name: String,
    /// Axis dead zone.
    threshold: i32,
    axes: Vec<JoystickAxis>,
    buttons: Vec<Bindings>,
    buttons_down: Vec<bool>,
    hats: Vec<JoystickHat>,
}

impl Joystick {
    pub fn new(name: String, num_axes: i32, num_buttons: i32, num_hats: i32) -> Self {
        let count = |n: i32| n.max(0) as usize;
        Self {
            name,
            threshold: 10000,
            axes: vec![JoystickAxis::default(); count(num_axes)],
            buttons: vec![Bindings::new(); count(num_buttons)],
            buttons_down: vec![false; count(num_buttons)],
            hats: vec![JoystickHat::default(); count(num_hats)],
        }
    }

    pub fn threshold(&self) -> i32 {
        self.threshold
    }

    pub fn set_threshold(&mut self, threshold: i32) {
        self.threshold = threshold.clamp(0, 32767);
    }

    fn button_mut(&mut self, button: i32) -> Option<&mut Bindings> {
        usize::try_from(button)
            .ok()
            .and_then(|index| self.buttons.get_mut(index))
    }

    fn axis_mut(&mut self, axis: i32) -> Option<&mut JoystickAxis> {
        usize::try_from(axis)
            .ok()
            .and_then(|index| self.axes.get_mut(index))
    }

    fn hat_mut(&mut self, hat: i32) -> Option<&mut JoystickHat> {
        usize::try_from(hat)
            .ok()
            .and_then(|index| self.hats.get_mut(index))
    }

    pub fn add_button_binding(&mut self, button: i32, target: Target) -> bool {
        self.button_mut(button)
            .is_some_and(|bindings| add_unique(bindings, target))
    }

    pub fn remove_button_binding(
        &mut self,
        button: i32,
        target: Target,
        state: &mut InputState,
    ) -> bool {
        let Ok(index) = usize::try_from(button) else {
            return false;
        };
        let Some(bindings) = self.buttons.get_mut(index) else {
            return false;
        };
        remove(bindings, target, state)
    }

    pub fn add_axis_binding(&mut self, axis: i32, polarity: i32, target: Target) -> bool {
        self.axis_mut(axis).is_some_and(|axis| {
            add_unique(
                if polarity < 0 {
                    &mut axis.neg
                } else {
                    &mut axis.pos
                },
                target,
            )
        })
    }

    pub fn remove_axis_binding(
        &mut self,
        axis: i32,
        polarity: i32,
        target: Target,
        state: &mut InputState,
    ) -> bool {
        let Some(axis) = self.axis_mut(axis) else {
            return false;
        };
        let bindings = if polarity < 0 {
            &mut axis.neg
        } else {
            &mut axis.pos
        };
        remove(bindings, target, state)
    }

    pub fn add_hat_binding(&mut self, hat: i32, direction: u8, target: Target) -> bool {
        self.hat_mut(hat)
            .and_then(|hat| hat.direction_mut(direction))
            .is_some_and(|bindings| add_unique(bindings, target))
    }

    pub fn remove_hat_binding(
        &mut self,
        hat: i32,
        direction: u8,
        target: Target,
        state: &mut InputState,
    ) -> bool {
        let Some(hat) = self.hat_mut(hat) else {
            return false;
        };
        let Some(bindings) = hat.direction_mut(direction) else {
            return false;
        };
        remove(bindings, target, state)
    }

    pub fn handle_button(&mut self, button: i32, pressed: bool, state: &mut InputState) {
        let Ok(index) = usize::try_from(button) else {
            return;
        };
        if let Some(down) = self.buttons_down.get_mut(index) {
            if *down != pressed {
                set_active(&mut self.buttons[index], state, pressed);
                *down = pressed;
            }
        }
    }

    pub fn handle_axis(&mut self, axis: i32, value: i16, state: &mut InputState) {
        let threshold = self.threshold;
        if let Some(axis) = self.axis_mut(axis) {
            axis.handle_value(value, threshold, state);
        }
    }

    pub fn handle_hat(&mut self, hat: i32, value: u8, state: &mut InputState) {
        if let Some(hat) = self.hat_mut(hat) {
            hat.handle_value(value, state);
        }
    }

    fn bindings_mut(&mut self) -> impl Iterator<Item = &mut Binding> {
        let axes = self
            .axes
            .iter_mut()
            .flat_map(|axis| [&mut axis.neg, &mut axis.pos]);
        let hats = self
            .hats
            .iter_mut()
            .flat_map(|hat| hat.directions().map(|(_, bindings)| bindings));
        self.buttons.iter_mut().chain(axes).chain(hats).flatten()
    }

    /// Forget only the overwritten contribution, keeping physical edges intact.
    pub fn reconcile_target(&mut self, target: Target) {
        for binding in self.bindings_mut() {
            if binding.target == target {
                binding.contributing = false;
            }
        }
    }

    /// Take back what this pad holds down, leaving other devices' presses.
    pub fn release_all(&mut self, state: &mut InputState) {
        for binding in self.bindings_mut() {
            set_active(std::slice::from_mut(binding), state, false);
        }
    }

    /// Zero every bound control word. Inputs still held keep their physical
    /// state, so they act again only after a release.
    pub fn reset_all(&mut self, state: &mut InputState) {
        for binding in self.bindings_mut() {
            binding.contributing = false;
            *state.slot(binding.target) = 0;
        }
    }

    pub fn clear_bindings(&mut self) {
        for bindings in &mut self.buttons {
            bindings.clear();
        }
        for axis in &mut self.axes {
            axis.neg.clear();
            axis.pos.clear();
        }
        for hat in &mut self.hats {
            for direction in [hat::UP, hat::DOWN, hat::LEFT, hat::RIGHT] {
                if let Some(bindings) = hat.direction_mut(direction) {
                    bindings.clear();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input_port::keyboard::START_BIT;

    const A: Target = Target::Menu(0);
    const B: Target = Target::Menu(1);

    fn pad(axes: i32, buttons: i32, hats: i32) -> Joystick {
        Joystick::new("Pad".into(), axes, buttons, hats)
    }

    #[test]
    fn bindings_are_bounded_by_the_pad_and_unique() {
        let mut pad = pad(2, 3, 1);
        let mut state = InputState::default();
        assert!(pad.add_button_binding(2, A));
        assert!(!pad.add_button_binding(2, A));
        assert!(!pad.add_button_binding(3, A));
        assert!(!pad.add_button_binding(-1, A));
        assert!(pad.add_axis_binding(1, -1, A));
        assert!(pad.add_axis_binding(1, 1, A));
        assert!(!pad.add_axis_binding(2, 1, A));
        assert!(pad.add_hat_binding(0, hat::UP, A));
        assert!(!pad.add_hat_binding(0, hat::RIGHT | hat::UP, A));
        assert!(pad.remove_button_binding(2, A, &mut state));
        assert!(!pad.remove_button_binding(2, A, &mut state));
        assert!(pad.remove_axis_binding(1, -1, A, &mut state));
        assert!(pad.remove_hat_binding(0, hat::UP, A, &mut state));
    }

    #[test]
    fn buttons_follow_the_press() {
        let mut pad = pad(0, 3, 0);
        let mut state = InputState::default();
        pad.add_button_binding(2, A);
        pad.handle_button(2, true, &mut state);
        assert_eq!(state.menu[0], START_BIT | 1);
        pad.handle_button(2, false, &mut state);
        assert_eq!(state.menu[0], START_BIT);
        pad.handle_button(9, true, &mut state);
        assert_eq!(state.menu[0], START_BIT);
    }

    #[test]
    fn an_axis_switches_sides_through_the_dead_zone() {
        let mut pad = pad(1, 0, 0);
        let mut state = InputState::default();
        pad.add_axis_binding(0, -1, A);
        pad.add_axis_binding(0, 1, B);
        pad.handle_axis(0, -15000, &mut state);
        assert_eq!(state.menu[..2], [START_BIT | 1, 0]);
        pad.handle_axis(0, 5000, &mut state);
        assert_eq!(state.menu[..2], [START_BIT, 0]);
        pad.handle_axis(0, 15000, &mut state);
        assert_eq!(state.menu[..2], [START_BIT, START_BIT | 1]);
        pad.handle_axis(0, -15000, &mut state);
        assert_eq!(state.menu[..2], [START_BIT | 1, START_BIT]);
    }

    #[test]
    fn the_threshold_is_clamped_and_moves_the_dead_zone() {
        let mut pad = pad(1, 0, 0);
        let mut state = InputState::default();
        pad.add_axis_binding(0, 1, A);
        pad.set_threshold(-5);
        assert_eq!(pad.threshold(), 0);
        pad.set_threshold(99_999);
        assert_eq!(pad.threshold(), 32767);
        pad.set_threshold(20_000);
        pad.handle_axis(0, 15_000, &mut state);
        assert_eq!(state.menu[0], 0);
        pad.handle_axis(0, 25_000, &mut state);
        assert_eq!(state.menu[0], START_BIT | 1);
    }

    #[test]
    fn a_hat_updates_only_the_directions_that_changed() {
        let mut pad = pad(0, 0, 1);
        let mut state = InputState::default();
        pad.add_hat_binding(0, hat::UP, A);
        pad.add_hat_binding(0, hat::RIGHT, B);
        pad.handle_hat(0, hat::UP | hat::RIGHT, &mut state);
        assert_eq!(state.menu[..2], [START_BIT | 1; 2]);
        pad.handle_hat(0, hat::RIGHT, &mut state);
        assert_eq!(state.menu[..2], [START_BIT, START_BIT | 1]);
        pad.handle_hat(0, 0, &mut state);
        assert_eq!(state.menu[..2], [START_BIT; 2]);
    }

    #[test]
    fn after_a_reset_held_controls_act_again_only_once_released() {
        let mut pad = pad(1, 1, 1);
        let mut state = InputState::default();
        pad.add_button_binding(0, A);
        pad.add_axis_binding(0, 1, B);
        pad.add_hat_binding(0, hat::UP, Target::Menu(2));
        let hold = |pad: &mut Joystick, state: &mut InputState| {
            pad.handle_button(0, true, state);
            pad.handle_axis(0, 30_000, state);
            pad.handle_hat(0, hat::UP, state);
        };
        hold(&mut pad, &mut state);
        assert_eq!(state.menu[..3], [START_BIT | 1; 3]);

        pad.reset_all(&mut state);
        assert_eq!(state.menu[..3], [0; 3]);
        pad.handle_axis(0, 31_000, &mut state);
        pad.handle_hat(0, hat::UP | hat::LEFT, &mut state);
        assert_eq!(state.menu[1..3], [0; 2], "still held from before the reset");

        pad.handle_button(0, false, &mut state);
        pad.handle_axis(0, 0, &mut state);
        pad.handle_hat(0, 0, &mut state);
        assert_eq!(state.menu[..3], [0; 3], "a late release counts nothing");
        hold(&mut pad, &mut state);
        assert_eq!(state.menu[..3], [START_BIT | 1; 3]);
    }

    #[test]
    fn reset_zeroes_every_bound_word_whatever_wrote_it() {
        let mut pad = pad(1, 1, 1);
        let mut state = InputState::default();
        pad.add_button_binding(0, A);
        pad.add_axis_binding(0, -1, B);
        pad.add_hat_binding(0, hat::DOWN, Target::Menu(2));
        state.menu[..4].fill(1);
        pad.reset_all(&mut state);
        assert_eq!(state.menu[..4], [0, 0, 0, 1], "only the last is unbound");
    }

    #[test]
    fn clearing_forgets_every_binding() {
        let mut pad = pad(1, 1, 1);
        let mut state = InputState::default();
        pad.add_button_binding(0, A);
        pad.add_axis_binding(0, 1, A);
        pad.add_hat_binding(0, hat::UP, A);
        pad.clear_bindings();
        pad.handle_button(0, true, &mut state);
        pad.handle_axis(0, 30_000, &mut state);
        pad.handle_hat(0, hat::UP, &mut state);
        assert_eq!(state, InputState::default());
    }
}
