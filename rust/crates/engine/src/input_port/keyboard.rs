//! Keyboard bindings from keycodes to control words.

use std::collections::HashMap;

use super::frames::{InputState, Target};

/// Control words count presses in their low byte and carry a start bit set by
/// the press that began the frame.
pub const START_BIT: i32 = 0x100;
pub const COUNT_MASK: i32 = 0xFF;

#[derive(Debug, Clone)]
struct Binding {
    target: Target,
    // A late key-up after a setup flush must not release another alternate.
    presses: i32,
}

#[derive(Debug, Default, Clone)]
pub struct KeyboardBindings {
    bindings: HashMap<i32, Vec<Binding>>,
}

impl KeyboardBindings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `keycode` to `target`; `false` when that exact binding exists.
    pub fn add_binding(&mut self, keycode: i32, target: Target) -> bool {
        let targets = self.bindings.entry(keycode).or_default();
        if targets.iter().any(|binding| binding.target == target) {
            return false;
        }
        targets.push(Binding { target, presses: 0 });
        true
    }

    pub fn remove_binding(&mut self, keycode: i32, target: Target, state: &mut InputState) -> bool {
        let Some(targets) = self.bindings.get_mut(&keycode) else {
            return false;
        };
        let Some(index) = targets.iter().position(|binding| binding.target == target) else {
            return false;
        };
        *state.slot(target) -= targets.remove(index).presses;
        if targets.is_empty() {
            self.bindings.remove(&keycode);
        }
        true
    }

    pub fn clear(&mut self) {
        self.bindings.clear();
    }

    /// Unlike teardown, live clearing must release each held contribution.
    pub fn release_and_clear(&mut self, state: &mut InputState) {
        for binding in self.bindings.values().flatten() {
            *state.slot(binding.target) -= binding.presses;
        }
        self.bindings.clear();
    }

    pub fn has_bindings(&self, keycode: i32) -> bool {
        self.bindings.contains_key(&keycode)
    }

    pub fn binding_count(&self) -> usize {
        self.bindings.values().map(Vec::len).sum()
    }

    pub fn reset_states(&mut self, state: &mut InputState) {
        for binding in self.bindings.values_mut().flatten() {
            binding.presses = 0;
            *state.slot(binding.target) = 0;
        }
    }

    /// Forget held ownership for one target without changing other targets.
    pub fn reconcile_target(&mut self, target: Target) {
        for binding in self.bindings.values_mut().flatten() {
            if binding.target == target {
                binding.presses = 0;
            }
        }
    }

    /// Count the press and mark it as the frame's start.
    pub fn handle_key_down(&mut self, keycode: i32, state: &mut InputState) {
        for binding in self.bindings.get_mut(&keycode).into_iter().flatten() {
            let slot = state.slot(binding.target);
            if *slot & COUNT_MASK < COUNT_MASK {
                binding.presses += 1;
                *slot = (*slot + 1) | START_BIT;
            }
        }
    }

    /// Count the release, keeping the start bit.
    pub fn handle_key_up(&mut self, keycode: i32, state: &mut InputState) {
        for binding in self.bindings.get_mut(&keycode).into_iter().flatten() {
            if binding.presses > 0 {
                binding.presses -= 1;
                *state.slot(binding.target) -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: Target = Target::Menu(0);
    const B: Target = Target::Menu(1);

    #[test]
    fn bindings_are_unique_per_key_and_target() {
        let mut bindings = KeyboardBindings::new();
        assert!(bindings.add_binding(32, A));
        assert!(!bindings.add_binding(32, A));
        assert!(bindings.add_binding(32, B));
        assert_eq!(bindings.binding_count(), 2);
        assert!(bindings.has_bindings(32));
    }

    #[test]
    fn removing_one_target_keeps_the_others() {
        let mut bindings = KeyboardBindings::new();
        let mut state = InputState::default();
        bindings.add_binding(32, A);
        bindings.add_binding(32, B);
        assert!(bindings.remove_binding(32, A, &mut state));
        assert!(!bindings.remove_binding(32, A, &mut state));
        assert!(bindings.has_bindings(32));
        assert!(bindings.remove_binding(32, B, &mut state));
        assert!(!bindings.has_bindings(32));
    }

    #[test]
    fn clear_forgets_every_key() {
        let mut bindings = KeyboardBindings::new();
        bindings.add_binding(32, A);
        bindings.add_binding(65, B);
        bindings.clear();
        assert_eq!(bindings.binding_count(), 0);
        assert!(!bindings.has_bindings(65));
    }

    #[test]
    fn press_counts_and_sets_the_start_bit_and_release_keeps_it() {
        let mut bindings = KeyboardBindings::new();
        let mut state = InputState::default();
        bindings.add_binding(32, A);
        bindings.add_binding(32, B);
        bindings.handle_key_down(32, &mut state);
        assert_eq!(state.menu[..2], [START_BIT | 1; 2]);
        bindings.handle_key_up(32, &mut state);
        assert_eq!(state.menu[..2], [START_BIT; 2]);
        bindings.handle_key_up(32, &mut state);
        assert_eq!(state.menu[0], START_BIT, "the count never goes below zero");
    }

    #[test]
    fn unbound_keys_change_nothing() {
        let mut bindings = KeyboardBindings::new();
        let mut state = InputState::default();
        bindings.handle_key_down(32, &mut state);
        bindings.handle_key_up(32, &mut state);
        assert_eq!(state, InputState::default());
    }
}
