//! The plugged-in devices, and how their raw events become `HostEvent`s.

use uqm_engine::host::{HostEvent, JoystickInfo};

use super::{DeviceKey, HatCodes, RawEvent, RawLayout, RawSource};

const HAT_UP: u8 = 1;
const HAT_RIGHT: u8 = 2;
const HAT_DOWN: u8 = 4;
const HAT_LEFT: u8 = 8;
/// Half of full travel: the point at which a hat's emulated axis counts as pressed.
const HAT_PRESS: i16 = 16384;

struct Hat {
    codes: HatCodes,
    x: i8,
    y: i8,
}

impl Hat {
    fn direction(&self) -> u8 {
        let vertical = match self.y {
            -1 => HAT_UP,
            1 => HAT_DOWN,
            _ => 0,
        };
        let horizontal = match self.x {
            -1 => HAT_LEFT,
            1 => HAT_RIGHT,
            _ => 0,
        };
        vertical | horizontal
    }
}

pub(super) struct Device {
    key: DeviceKey,
    pub(super) info: JoystickInfo,
    axes: Vec<u32>,
    buttons: Vec<u32>,
    hats: Vec<Hat>,
}

pub(super) struct Registry {
    source: Box<dyn RawSource>,
    pub(super) devices: Vec<Device>,
    next_instance: u32,
    /// Events produced while enumerating, delivered by the next `poll`.
    pub(super) pending: Vec<HostEvent>,
}

impl Registry {
    pub(super) fn new(source: Box<dyn RawSource>) -> Self {
        Self {
            source,
            devices: Vec::new(),
            next_instance: 1,
            pending: Vec::new(),
        }
    }

    pub(super) fn pump(&mut self) {
        while let Some(event) = self.source.next_event() {
            let mut out = std::mem::take(&mut self.pending);
            self.apply(event, &mut out);
            self.pending = out;
        }
    }

    fn apply(&mut self, event: RawEvent, out: &mut Vec<HostEvent>) {
        match event {
            RawEvent::Connected { key, layout } => self.connect(key, layout, out),
            RawEvent::Disconnected { key } => self.disconnect(key, out),
            RawEvent::Axis { key, code, value } => self.axis(key, code, value, out),
            RawEvent::Button { key, code, down } => self.button(key, code, down, out),
        }
    }

    fn connect(&mut self, key: DeviceKey, layout: RawLayout, out: &mut Vec<HostEvent>) {
        if self.devices.iter().any(|device| device.key == key) {
            return;
        }
        let instance = self.next_instance;
        self.next_instance += 1;
        let info = JoystickInfo {
            instance,
            name: layout.name,
            axes: layout.axes.len() as i32,
            buttons: layout.buttons.len() as i32,
            hats: layout.hats.len() as i32,
            sdl_order: layout.sdl_parity,
        };
        self.devices.push(Device {
            key,
            info,
            axes: layout.axes,
            buttons: layout.buttons,
            hats: layout
                .hats
                .into_iter()
                .map(|codes| Hat { codes, x: 0, y: 0 })
                .collect(),
        });
        out.push(HostEvent::JoyAdded {
            index: (self.devices.len() - 1) as u32,
        });
    }

    fn disconnect(&mut self, key: DeviceKey, out: &mut Vec<HostEvent>) {
        if let Some(at) = self.devices.iter().position(|device| device.key == key) {
            let device = self.devices.remove(at);
            out.push(HostEvent::JoyRemoved {
                instance: device.info.instance,
            });
        }
    }

    fn axis(&mut self, key: DeviceKey, code: u32, value: i16, out: &mut Vec<HostEvent>) {
        let Some(device) = self.devices.iter_mut().find(|device| device.key == key) else {
            return;
        };
        let port = device.info.instance;
        if let Some(axis) = device.axes.iter().position(|axis| *axis == code) {
            out.push(HostEvent::JoyAxis {
                port,
                axis: axis as i32,
                value,
            });
            return;
        }
        for (index, hat) in device.hats.iter_mut().enumerate() {
            if apply_hat_axis(hat, code, value, port, index, out) {
                return;
            }
        }
    }

    fn button(&self, key: DeviceKey, code: u32, down: bool, out: &mut Vec<HostEvent>) {
        let Some(device) = self.devices.iter().find(|device| device.key == key) else {
            return;
        };
        if let Some(button) = device.buttons.iter().position(|button| *button == code) {
            out.push(HostEvent::JoyButton {
                port: device.info.instance,
                button: button as i32,
                down,
            });
        }
    }
}

/// Apply one axis value to a hat, reporting a `JoyHat` only when its
/// direction changed. Returns whether `code` is one of this hat's axes.
fn apply_hat_axis(
    hat: &mut Hat,
    code: u32,
    value: i16,
    port: u32,
    index: usize,
    out: &mut Vec<HostEvent>,
) -> bool {
    let before = hat.direction();
    let position = hat_position(value);
    if code == hat.codes.x {
        hat.x = position;
    } else if code == hat.codes.y {
        hat.y = position;
    } else {
        return false;
    }
    let state = hat.direction();
    if state != before {
        out.push(HostEvent::JoyHat {
            port,
            hat: index as i32,
            state,
        });
    }
    true
}

/// A hat half's emulated axis position: pressed, released or between.
fn hat_position(value: i16) -> i8 {
    match value {
        v if v >= HAT_PRESS => 1,
        v if v <= -HAT_PRESS => -1,
        _ => 0,
    }
}
