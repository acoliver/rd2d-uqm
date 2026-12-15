//! Saved joystick bindings and the element numbering they were saved under.
//!
//! `flight.cfg` names joystick elements by number and by slot, not by device.
//! A host that numbers a device differently than the SDL build that wrote the
//! file would leave those bindings on arbitrary controls, and which control a
//! number meant for that device cannot be recovered. The slot's joystick
//! bindings are therefore reset to the shipped ones, once, and the config is
//! stamped so later sessions keep whatever the user binds afterwards.

use std::ffi::CString;

use super::frames::TEMPLATES;
use super::gesture::Gesture;
use super::sdl_input::{flight_key, ALTERNATES, FLIGHT_NAMES};
use crate::{io::Dir, resource::settings::Bindings};

const STAMP_KEY: &str = "keys.joystick_order";
const STAMP: &str = "sdl";

fn joystick_port(gesture: Gesture) -> Option<u32> {
    match gesture {
        Gesture::JoyAxis { port, .. }
        | Gesture::JoyButton { port, .. }
        | Gesture::JoyHat { port, .. } => Some(port),
        Gesture::Key(_) => None,
    }
}

/// Reset the joystick bindings of each of `slots` (devices numbered unlike
/// SDL did) to the shipped ones when `bindings` was loaded from a saved
/// config that predates the stamp, then stamp it.
pub(super) fn reset_saved_joysticks(
    bindings: &mut Bindings,
    content: Option<&Dir>,
    saved_config: bool,
    slots: &[u32],
) {
    if bindings.has_key(STAMP_KEY) {
        return;
    }
    if saved_config && !slots.is_empty() {
        let mut shipped = Bindings::default();
        if let Some(content) = content {
            shipped.load_index(content, c"uqm.key", Some(c"keys."));
        }
        for template in 0..TEMPLATES {
            for name in FLIGHT_NAMES {
                for alternate in 0..ALTERNATES {
                    let key: CString = flight_key(template, name, alternate);
                    let key = key
                        .to_str()
                        .unwrap_or_else(|_| panic!("control resource keys are ASCII"));
                    let saved = bindings.string(key).and_then(|spec| Gesture::parse(&spec));
                    if !saved
                        .and_then(joystick_port)
                        .is_some_and(|port| slots.contains(&port))
                    {
                        continue;
                    }
                    match shipped.string(key) {
                        Some(spec) => bindings.put_string(key, &spec),
                        None => {
                            bindings.remove(key);
                        }
                    }
                }
            }
        }
    }
    bindings.put_string(STAMP_KEY, STAMP);
}
