//! Joysticks without SDL: gilrs reports raw device elements, and the registry
//! turns them into the engine's instance-keyed `HostEvent`s.
//!
//! The engine binds raw axis, hat and button numbers, and users' `flight.cfg`
//! files hold the numbers SDL's joystick API gave their devices. Nothing here
//! remaps into a standard layout or applies a deadzone, but elements are
//! numbered in SDL's order (`SdlOrder`) so those bindings keep pointing at the
//! same physical controls. A device's instance id is new on every plug,
//! distinct from its arrival index and from the engine's persisted slot;
//! events for an instance that is gone are dropped.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use uqm_engine::host::{HostEvent, JoystickDevice, JoystickInfo, Joysticks};

/// A source's own name for one device; stable while that device stays plugged in.
pub(crate) type DeviceKey = usize;

/// Stands for a hat axis the device does not have; no raw code equals it.
const ABSENT: u32 = u32::MAX;

/// A hat is the pair of raw axes a platform reports it as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HatCodes {
    pub x: u32,
    pub y: u32,
}

/// The raw elements one device has, by raw code, in numbering order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawLayout {
    pub name: String,
    pub axes: Vec<u32>,
    pub hats: Vec<HatCodes>,
    pub buttons: Vec<u32>,
    /// Whether the numbering equals what SDL gave this device.
    pub sdl_parity: bool,
}

/// What a device source reports, before the registry names devices and elements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RawEvent {
    Connected {
        key: DeviceKey,
        layout: RawLayout,
    },
    Disconnected {
        key: DeviceKey,
    },
    Axis {
        key: DeviceKey,
        code: u32,
        value: i16,
    },
    Button {
        key: DeviceKey,
        code: u32,
        down: bool,
    },
}

/// Where raw device events come from: gilrs in the game, a script in tests.
pub(crate) trait RawSource: Send {
    fn next_event(&mut self) -> Option<RawEvent>;
}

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

struct Device {
    key: DeviceKey,
    info: JoystickInfo,
    axes: Vec<u32>,
    buttons: Vec<u32>,
    hats: Vec<Hat>,
}

struct Registry {
    source: Box<dyn RawSource>,
    devices: Vec<Device>,
    next_instance: u32,
    /// Events produced while enumerating, delivered by the next `poll`.
    pending: Vec<HostEvent>,
}

impl Registry {
    fn pump(&mut self) {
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

/// The joystick subsystem for one session: enumeration for the engine and
/// event translation for `Platform::poll_input`. Clones share one registry.
#[derive(Clone)]
pub(crate) struct JoystickHost {
    registry: Arc<Mutex<Registry>>,
}

impl JoystickHost {
    pub(crate) fn new(source: Box<dyn RawSource>) -> Self {
        Self {
            registry: Arc::new(Mutex::new(Registry {
                source,
                devices: Vec::new(),
                next_instance: 1,
                pending: Vec::new(),
            })),
        }
    }

    /// The host on the machine's real devices.
    pub(crate) fn gilrs() -> Result<Self, String> {
        Ok(Self::new(Box::new(GilrsSource::new()?)))
    }

    /// A host with no source: for a machine whose joystick backend failed
    /// to start. It reports no devices and never produces events.
    pub(crate) fn gilrs_disabled() -> Self {
        Self::new(Box::new(DisabledSource))
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|_| panic!("joystick registry poisoned"))
    }

    /// Append every joystick event since the last poll.
    pub(crate) fn poll(&mut self, out: &mut Vec<HostEvent>) {
        let mut registry = self.registry();
        registry.pump();
        out.append(&mut registry.pending);
    }
}

/// The engine's joystick port: a fresh gilrs registry. `JoystickHost` clones
/// are cheap and share one registry, so this reports the same devices the
/// window pump polls when both exist.
pub(crate) fn joysticks() -> Result<Box<dyn Joysticks>, String> {
    Ok(Box::new(JoystickHost::gilrs()?))
}

struct Registration {
    info: JoystickInfo,
}

impl JoystickDevice for Registration {
    fn info(&self) -> &JoystickInfo {
        &self.info
    }
}

impl Joysticks for JoystickHost {
    fn names(&self) -> Result<Vec<String>, String> {
        let mut registry = self.registry();
        registry.pump();
        Ok(registry
            .devices
            .iter()
            .map(|device| device.info.name.clone())
            .collect())
    }

    fn open(&self, index: u32) -> Result<Box<dyn JoystickDevice>, String> {
        let mut registry = self.registry();
        registry.pump();
        match registry.devices.get(index as usize) {
            Some(device) => Ok(Box::new(Registration {
                info: device.info.clone(),
            })),
            None => Err(format!("joystick {index} is unavailable")),
        }
    }
}

/// The two raw axes of a hat that Linux evdev reports as `ABS_HAT0X`..`ABS_HAT3Y`.
fn linux_hat_axis(code: u32) -> Option<(u32, bool)> {
    const EV_ABS: u32 = 3;
    const ABS_HAT0X: u32 = 0x10;
    const ABS_HAT3Y: u32 = 0x17;
    let (kind, number) = (code >> 16, code & 0xffff);
    if kind != EV_ABS || !(ABS_HAT0X..=ABS_HAT3Y).contains(&number) {
        return None;
    }
    let offset = number - ABS_HAT0X;
    Some((offset / 2, offset % 2 == 1))
}

/// macOS reports each HID hat switch as two emulated axes: the switch's
/// usage for left and right, the next usage for up and down.
fn macos_hat_axis(code: u32) -> Option<(u32, bool)> {
    const PAGE_GENERIC_DESKTOP: u32 = 1;
    const USAGE_HAT_SWITCH: u32 = 0x39;
    let (page, usage) = (code >> 16, code & 0xffff);
    if page != PAGE_GENERIC_DESKTOP {
        return None;
    }
    match usage {
        USAGE_HAT_SWITCH => Some((0, false)),
        u if u == USAGE_HAT_SWITCH + 1 => Some((0, true)),
        _ => None,
    }
}

/// The SDL joystick driver whose element numbering a layout reproduces,
/// read from SDL 2.26 to 2.32 (`SDL_iokitjoystick.c`, linux `SDL_sysjoystick.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SdlOrder {
    /// IOKit HID: axes, buttons and hats are three lists, each ordered by HID
    /// usage alone (equal usages keep the device's descriptor order, which
    /// gilrs does not report, so usage page breaks ties).
    MacIokit,
    /// evdev: axes by ascending `ABS_` code below `ABS_MAX`, buttons from
    /// `BTN_JOYSTICK` up and then everything below it, hats from the
    /// `ABS_HAT0X` to `ABS_HAT3Y` pairs numbered in the order found.
    LinuxEvdev,
    /// No SDL ordering is known: ascending raw code.
    Raw,
}

impl SdlOrder {
    pub(crate) fn host() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacIokit
        } else if cfg!(target_os = "linux") {
            Self::LinuxEvdev
        } else {
            Self::Raw
        }
    }

    /// Which hat, and which half of it, a raw axis code is on this platform.
    fn hat_axis(self, code: u32) -> Option<(u32, bool)> {
        match self {
            Self::MacIokit => macos_hat_axis(code),
            Self::LinuxEvdev => linux_hat_axis(code),
            Self::Raw => None,
        }
    }

    /// SDL's evdev driver makes a hat of either half alone; IOKit hats arrive
    /// from gilrs as complete pairs, so a lone half there is a real axis.
    fn lone_hat_half_is_a_hat(self) -> bool {
        self == Self::LinuxEvdev
    }

    /// Where an axis sorts, or `None` if SDL does not expose it.
    fn axis_key(self, code: u32) -> Option<(u32, u32)> {
        const ABS_MAX: u32 = 0x3f;
        let (high, low) = (code >> 16, code & 0xffff);
        match self {
            Self::MacIokit => Some((low, high)),
            Self::LinuxEvdev => (low < ABS_MAX).then_some((low, 0)),
            Self::Raw => Some((code, 0)),
        }
    }

    /// Where a button sorts.
    fn button_key(self, code: u32) -> (u32, u32) {
        const BTN_JOYSTICK: u32 = 0x120;
        let (high, low) = (code >> 16, code & 0xffff);
        match self {
            Self::MacIokit => (low, high),
            Self::LinuxEvdev => (u32::from(low < BTN_JOYSTICK), low),
            Self::Raw => (code, 0),
        }
    }
}

/// Whether SDL, on `order`'s platform, numbered this device the way
/// `layout_of` does. On macOS SDL hands PlayStation, Xbox, Switch and a few
/// other pads to its HIDAPI drivers, which present a fixed layout unrelated to
/// the device's HID elements; the vendor and product ids (from SDL's
/// `usb_ids.h` and `controller_type.c`) pick those out.
pub(crate) fn sdl_parity(order: SdlOrder, vendor: Option<u16>, product: Option<u16>) -> bool {
    const SONY: u16 = 0x054c;
    const MICROSOFT: u16 = 0x045e;
    const NINTENDO: u16 = 0x057e;
    const VALVE: u16 = 0x28de;
    match order {
        SdlOrder::Raw => false,
        SdlOrder::LinuxEvdev => true,
        SdlOrder::MacIokit => match vendor.zip(product) {
            Some((vendor, product)) => {
                !(matches!(vendor, SONY | MICROSOFT | NINTENDO | VALVE)
                    || matches!(
                        (vendor, product),
                        (0x18d1, 0x9400) | (0x1949, 0x0419) | (0x0955, 0x7210 | 0x7214)
                    ))
            }
            None => true,
        },
    }
}

/// Number a device's elements the way SDL's joystick API did.
fn layout_of(
    name: String,
    mut axis_codes: Vec<u32>,
    button_codes: Vec<u32>,
    order: SdlOrder,
    sdl_parity: bool,
) -> RawLayout {
    axis_codes.sort_unstable();
    axis_codes.dedup();
    let mut axes: Vec<((u32, u32), u32)> = Vec::new();
    let mut halves: BTreeMap<u32, [Option<u32>; 2]> = BTreeMap::new();
    for code in axis_codes {
        match order.hat_axis(code) {
            Some((hat, is_y)) => halves.entry(hat).or_default()[usize::from(is_y)] = Some(code),
            None => axes.extend(order.axis_key(code).map(|key| (key, code))),
        }
    }
    let mut hats = Vec::new();
    for [x, y] in halves.into_values() {
        match (x, y) {
            (Some(x), Some(y)) => hats.push(HatCodes { x, y }),
            _ if order.lone_hat_half_is_a_hat() => hats.push(HatCodes {
                x: x.unwrap_or(ABSENT),
                y: y.unwrap_or(ABSENT),
            }),
            _ => axes.extend(
                [x, y]
                    .into_iter()
                    .flatten()
                    .filter_map(|code| order.axis_key(code).map(|key| (key, code))),
            ),
        }
    }
    axes.sort_unstable();
    let mut buttons: Vec<((u32, u32), u32)> = button_codes
        .into_iter()
        .map(|code| (order.button_key(code), code))
        .collect();
    buttons.sort_unstable();
    buttons.dedup();
    RawLayout {
        name,
        axes: axes.into_iter().map(|(_, code)| code).collect(),
        hats,
        buttons: buttons.into_iter().map(|(_, code)| code).collect(),
        sdl_parity,
    }
}

/// A source that never reports a device: the joystick backend failed to
/// start, and the game runs without joysticks rather than erroring out.
struct DisabledSource;

impl RawSource for DisabledSource {
    fn next_event(&mut self) -> Option<RawEvent> {
        None
    }
}

fn raw_axis(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

/// gilrs with every remapping and filter off, so codes and travel stay raw.
struct GilrsSource {
    gilrs: gilrs::Gilrs,
    known: Vec<gilrs::GamepadId>,
    queue: std::collections::VecDeque<RawEvent>,
}

impl GilrsSource {
    fn new() -> Result<Self, String> {
        let built = gilrs::GilrsBuilder::new()
            .with_default_filters(false)
            .add_included_mappings(false)
            .add_env_mappings(false)
            .with_force_feedback(false)
            .build();
        let gilrs = match built {
            Ok(gilrs) => gilrs,
            // A target without a device backend has no joysticks, not an error.
            Err(gilrs::Error::NotImplemented(gilrs)) => gilrs,
            Err(error) => return Err(format!("joystick backend: {error}")),
        };
        let mut source = Self {
            gilrs,
            known: Vec::new(),
            queue: std::collections::VecDeque::new(),
        };
        let present: Vec<gilrs::GamepadId> = source.gilrs.gamepads().map(|(id, _)| id).collect();
        for id in present {
            source.connect(id);
        }
        Ok(source)
    }

    fn connect(&mut self, id: gilrs::GamepadId) {
        if self.known.contains(&id) {
            return;
        }
        let gamepad = self.gilrs.gamepad(id);
        let axes = gamepad
            .state()
            .axes()
            .map(|(code, _)| code.into_u32())
            .collect();
        let buttons = gamepad
            .state()
            .buttons()
            .map(|(code, _)| code.into_u32())
            .collect();
        let order = SdlOrder::host();
        let parity = sdl_parity(order, gamepad.vendor_id(), gamepad.product_id());
        let layout = layout_of(gamepad.os_name().to_owned(), axes, buttons, order, parity);
        self.known.push(id);
        self.queue.push_back(RawEvent::Connected {
            key: usize::from(id),
            layout,
        });
    }
}

impl RawSource for GilrsSource {
    fn next_event(&mut self) -> Option<RawEvent> {
        use gilrs::EventType;
        loop {
            if let Some(event) = self.queue.pop_front() {
                return Some(event);
            }
            let event = self.gilrs.next_event()?;
            let key = usize::from(event.id);
            match event.event {
                EventType::Connected => self.connect(event.id),
                EventType::Disconnected => {
                    self.known.retain(|id| *id != event.id);
                    return Some(RawEvent::Disconnected { key });
                }
                EventType::AxisChanged(_, value, code) => {
                    return Some(RawEvent::Axis {
                        key,
                        code: code.into_u32(),
                        value: raw_axis(value),
                    })
                }
                EventType::ButtonPressed(_, code) => {
                    return Some(RawEvent::Button {
                        key,
                        code: code.into_u32(),
                        down: true,
                    })
                }
                EventType::ButtonReleased(_, code) => {
                    return Some(RawEvent::Button {
                        key,
                        code: code.into_u32(),
                        down: false,
                    })
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use uqm_engine::host::{
        AudioOutput, AudioPort, Clock, Display, Files, FillAudio, Net, Platform, System,
    };
    use uqm_engine::input::{frames::*, InputSession};
    use uqm_engine::input_port::sdl_input::{init_input, process_input_event, uninit_input};
    use uqm_engine::resource::settings::Bindings;

    /// A script the test appends to while the host polls it.
    #[derive(Clone, Default)]
    struct Script(Arc<Mutex<VecDeque<RawEvent>>>);

    impl Script {
        fn push(&self, event: RawEvent) {
            self.0
                .lock()
                .unwrap_or_else(|_| panic!("script poisoned"))
                .push_back(event);
        }
    }

    impl RawSource for Script {
        fn next_event(&mut self) -> Option<RawEvent> {
            self.0
                .lock()
                .unwrap_or_else(|_| panic!("script poisoned"))
                .pop_front()
        }
    }

    const AXIS_X: u32 = 0x0001_0030;
    const AXIS_Y: u32 = 0x0001_0031;
    const HAT_X: u32 = 0x0001_0039;
    const HAT_Y: u32 = 0x0001_003a;
    const BUTTON_1: u32 = 0x0009_0001;
    const BUTTON_2: u32 = 0x0009_0002;

    fn pad(name: &str) -> RawLayout {
        RawLayout {
            name: name.into(),
            axes: vec![AXIS_X, AXIS_Y],
            hats: vec![HatCodes { x: HAT_X, y: HAT_Y }],
            buttons: vec![BUTTON_1, BUTTON_2],
            sdl_parity: true,
        }
    }

    fn connect(key: DeviceKey, name: &str) -> RawEvent {
        RawEvent::Connected {
            key,
            layout: pad(name),
        }
    }

    fn poll(host: &mut JoystickHost) -> Vec<HostEvent> {
        let mut out = Vec::new();
        host.poll(&mut out);
        out
    }

    fn started(events: Vec<RawEvent>) -> (JoystickHost, Script) {
        let script = Script::default();
        for event in events {
            script.push(event);
        }
        (JoystickHost::new(Box::new(script.clone())), script)
    }

    #[test]
    fn enumeration_reports_every_device_with_its_raw_element_counts() {
        let (host, _) = started(vec![connect(7, "Left pad"), connect(9, "Right stick")]);
        assert_eq!(host.names().unwrap(), ["Left pad", "Right stick"]);
        let device = host.open(1).unwrap();
        assert_eq!(device.info().name, "Right stick");
        assert_eq!(
            (
                device.info().axes,
                device.info().buttons,
                device.info().hats
            ),
            (2, 2, 1)
        );
        let error = host.open(2).err().unwrap();
        assert_eq!(error, "joystick 2 is unavailable");
    }

    #[test]
    fn arrival_index_instance_and_key_are_three_different_numbers() {
        let (mut host, script) = started(vec![connect(40, "A"), connect(41, "B")]);
        assert_eq!(
            poll(&mut host),
            [
                HostEvent::JoyAdded { index: 0 },
                HostEvent::JoyAdded { index: 1 }
            ]
        );
        let first = host.open(0).unwrap().info().instance;
        let second = host.open(1).unwrap().info().instance;
        assert_ne!(first, second);
        assert!(![40, 41].contains(&first) && ![40, 41].contains(&second));
        // Unplug the first: the second slides to index 0 but keeps its instance.
        script.push(RawEvent::Disconnected { key: 40 });
        assert_eq!(poll(&mut host), [HostEvent::JoyRemoved { instance: first }]);
        assert_eq!(host.open(0).unwrap().info().instance, second);
        // Plugging the same hardware back is a new instance at a new index.
        script.push(connect(40, "A"));
        assert_eq!(poll(&mut host), [HostEvent::JoyAdded { index: 1 }]);
        let replugged = host.open(1).unwrap().info().instance;
        assert!(replugged != first && replugged != second);
    }

    #[test]
    fn axes_buttons_and_hats_report_raw_values_by_element_number() {
        let (mut host, script) = started(vec![connect(1, "Pad")]);
        poll(&mut host);
        let port = host.open(0).unwrap().info().instance;
        for event in [
            // A deflection far below any deadzone still arrives untouched.
            RawEvent::Axis {
                key: 1,
                code: AXIS_Y,
                value: -3,
            },
            RawEvent::Axis {
                key: 1,
                code: AXIS_X,
                value: i16::MAX,
            },
            RawEvent::Button {
                key: 1,
                code: BUTTON_2,
                down: true,
            },
            RawEvent::Button {
                key: 1,
                code: BUTTON_2,
                down: false,
            },
            RawEvent::Button {
                key: 1,
                code: 0x0009_0063,
                down: true,
            },
            RawEvent::Axis {
                key: 1,
                code: 0x0001_0035,
                value: 5,
            },
        ] {
            script.push(event);
        }
        assert_eq!(
            poll(&mut host),
            [
                HostEvent::JoyAxis {
                    port,
                    axis: 1,
                    value: -3
                },
                HostEvent::JoyAxis {
                    port,
                    axis: 0,
                    value: i16::MAX
                },
                HostEvent::JoyButton {
                    port,
                    button: 1,
                    down: true
                },
                HostEvent::JoyButton {
                    port,
                    button: 1,
                    down: false
                },
            ]
        );
    }

    #[test]
    fn hat_axes_become_hat_directions_that_only_report_changes() {
        let (mut host, script) = started(vec![connect(1, "Pad")]);
        poll(&mut host);
        let port = host.open(0).unwrap().info().instance;
        let axis = |code, value| RawEvent::Axis {
            key: 1,
            code,
            value,
        };
        for event in [
            axis(HAT_Y, -i16::MAX),
            axis(HAT_Y, -i16::MAX),
            axis(HAT_X, i16::MAX),
            axis(HAT_Y, 0),
            axis(HAT_X, 0),
            axis(HAT_Y, i16::MAX),
            axis(HAT_X, -i16::MAX),
            axis(HAT_Y, 100),
        ] {
            script.push(event);
        }
        let hat = |state| HostEvent::JoyHat {
            port,
            hat: 0,
            state,
        };
        assert_eq!(
            poll(&mut host),
            [
                hat(1),
                hat(1 | 2),
                hat(2),
                hat(0),
                hat(4),
                hat(4 | 8),
                hat(8),
            ]
        );
    }

    #[test]
    fn events_for_an_unplugged_instance_are_rejected() {
        let (mut host, script) = started(vec![connect(1, "Pad")]);
        poll(&mut host);
        script.push(RawEvent::Disconnected { key: 1 });
        script.push(RawEvent::Axis {
            key: 1,
            code: AXIS_X,
            value: 9000,
        });
        script.push(RawEvent::Button {
            key: 1,
            code: BUTTON_1,
            down: true,
        });
        script.push(RawEvent::Disconnected { key: 1 });
        let events = poll(&mut host);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], HostEvent::JoyRemoved { .. }));
        assert!(host.open(0).is_err());
        assert!(host.names().unwrap().is_empty());
    }

    #[test]
    fn a_duplicate_connect_does_not_register_the_device_twice() {
        let (mut host, _) = started(vec![connect(1, "Pad"), connect(1, "Pad")]);
        assert_eq!(poll(&mut host), [HostEvent::JoyAdded { index: 0 }]);
        assert_eq!(host.names().unwrap().len(), 1);
    }

    /// macOS gilrs codes: HID usage page in the high half, usage in the low.
    fn hid(page: u32, usage: u32) -> u32 {
        (page << 16) | usage
    }
    const GD: u32 = 0x01;
    const SIM: u32 = 0x02;
    const BTN: u32 = 0x09;
    const CONSUMER: u32 = 0x0c;

    /// A Linux evdev code as gilrs reports it: event type high, code low.
    fn abs(code: u32) -> u32 {
        (3 << 16) | code
    }
    fn key(code: u32) -> u32 {
        (1 << 16) | code
    }

    fn mac(axes: Vec<u32>, buttons: Vec<u32>) -> RawLayout {
        layout_of("HID".into(), axes, buttons, SdlOrder::MacIokit, true)
    }

    fn linux(axes: Vec<u32>, buttons: Vec<u32>) -> RawLayout {
        layout_of("evdev".into(), axes, buttons, SdlOrder::LinuxEvdev, true)
    }

    /// SDL's IOKit driver keeps axes, buttons and hats in separate lists, each
    /// ordered by usage alone, so a pad's Start button (usage 0x3d) lands among
    /// its numbered buttons and not ahead of them, as page order would put it.
    #[test]
    fn a_generic_mac_hid_stick_numbers_axes_buttons_and_the_hat_as_sdls_iokit_driver_did() {
        let layout = mac(
            vec![
                hid(SIM, 0xbb),
                hid(GD, 0x3a),
                hid(GD, 0x36),
                hid(GD, 0x35),
                hid(GD, 0x31),
                hid(GD, 0x39),
                hid(GD, 0x30),
            ],
            vec![
                hid(CONSUMER, 0x40),
                hid(GD, 0x3d),
                hid(BTN, 4),
                hid(BTN, 1),
                hid(GD, 0x90),
                hid(BTN, 3),
                hid(BTN, 2),
            ],
        );
        assert_eq!(
            layout.axes,
            [
                hid(GD, 0x30),
                hid(GD, 0x31),
                hid(GD, 0x35),
                hid(GD, 0x36),
                hid(SIM, 0xbb)
            ]
        );
        assert_eq!(
            layout.hats,
            [HatCodes {
                x: hid(GD, 0x39),
                y: hid(GD, 0x3a)
            }]
        );
        assert_eq!(
            layout.buttons,
            [
                hid(BTN, 1),
                hid(BTN, 2),
                hid(BTN, 3),
                hid(BTN, 4),
                hid(GD, 0x3d),
                hid(CONSUMER, 0x40),
                hid(GD, 0x90),
            ]
        );
    }

    /// An evdev gamepad (xpad, Xbox 360): SDL numbers buttons from the gamepad
    /// range up and puts BTN_MISC and key codes after them, axes by ascending
    /// ABS code, and turns the d-pad axes into hat 0.
    #[test]
    fn an_xbox_pad_on_linux_numbers_elements_as_sdls_evdev_driver_did() {
        let layout = linux(
            vec![
                abs(0x11),
                abs(0x05),
                abs(0x00),
                abs(0x10),
                abs(0x03),
                abs(0x02),
                abs(0x04),
                abs(0x01),
            ],
            vec![
                key(0x13e),
                key(0x130),
                key(0x131),
                key(0x133),
                key(0x134),
                key(0x136),
                key(0x137),
                key(0x13a),
                key(0x13b),
                key(0x13c),
                key(0x13d),
            ],
        );
        assert_eq!(
            layout.axes,
            [abs(0), abs(1), abs(2), abs(3), abs(4), abs(5)]
        );
        assert_eq!(
            layout.hats,
            [HatCodes {
                x: abs(0x10),
                y: abs(0x11)
            }]
        );
        let index = |code: u32| layout.buttons.iter().position(|b| *b == key(code)).unwrap();
        // The SDL game controller database's Xbox 360 evdev entry:
        // a:b0 b:b1 x:b2 y:b3 leftshoulder:b4 rightshoulder:b5 back:b6 start:b7
        // guide:b8 leftstick:b9 rightstick:b10.
        assert_eq!(
            [0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13a, 0x13b, 0x13c, 0x13d, 0x13e]
                .map(index),
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
        );
    }

    #[test]
    fn a_linux_joystick_puts_its_joystick_range_buttons_before_misc_and_key_codes() {
        let layout = linux(
            vec![
                abs(0),
                abs(1),
                abs(5),
                abs(6),
                abs(0x10),
                abs(0x11),
                abs(0x12),
                abs(0x13),
            ],
            vec![
                key(0x103),
                key(0x120),
                key(0x13f),
                key(0x121),
                key(0x100),
                key(0x2c0),
                key(0x30),
            ],
        );
        assert_eq!(
            layout.buttons,
            [
                key(0x120),
                key(0x121),
                key(0x13f),
                key(0x2c0),
                key(0x30),
                key(0x100),
                key(0x103)
            ]
        );
        assert_eq!(layout.axes, [abs(0), abs(1), abs(5), abs(6)]);
        assert_eq!(
            layout.hats,
            [
                HatCodes {
                    x: abs(0x10),
                    y: abs(0x11)
                },
                HatCodes {
                    x: abs(0x12),
                    y: abs(0x13)
                }
            ]
        );
    }

    #[test]
    fn linux_hats_count_from_zero_in_the_order_found_and_a_lone_half_is_still_a_hat() {
        // Only hat 1 exists, and only its x half: SDL calls it hat 0.
        let layout = linux(vec![abs(0), abs(0x12)], vec![key(0x120)]);
        assert_eq!(layout.axes, [abs(0)]);
        assert_eq!(layout.hats.len(), 1);
        assert_eq!(layout.hats[0].x, abs(0x12));
        // Axis codes at or beyond ABS_MAX (0x3f) are not axes to SDL.
        let layout = linux(
            vec![abs(0), abs(0x3e), abs(0x3f), abs(0x40)],
            vec![key(0x120)],
        );
        assert_eq!(layout.axes, [abs(0), abs(0x3e)]);
    }

    #[test]
    fn a_lone_mac_hat_half_is_an_ordinary_axis_and_other_platforms_have_no_hats() {
        let layout = mac(vec![hid(GD, 0x30), hid(GD, 0x39)], vec![]);
        assert_eq!(layout.axes, [hid(GD, 0x30), hid(GD, 0x39)]);
        assert!(layout.hats.is_empty());
        let layout = layout_of(
            "Pad".into(),
            vec![hid(GD, 0x39), hid(GD, 0x3a)],
            vec![],
            SdlOrder::Raw,
            false,
        );
        assert_eq!((layout.axes.len(), layout.hats.len()), (2, 0));
    }

    #[test]
    fn duplicate_codes_collapse_and_raw_order_is_ascending() {
        let layout = layout_of(
            "Pad".into(),
            vec![AXIS_Y, AXIS_X, AXIS_X],
            vec![BUTTON_2, BUTTON_1, BUTTON_1],
            SdlOrder::Raw,
            false,
        );
        assert_eq!(layout.axes, [AXIS_X, AXIS_Y]);
        assert_eq!(layout.buttons, [BUTTON_1, BUTTON_2]);
    }

    /// Where SDL ran a device through a driver of its own (HIDAPI), its
    /// numbering is not recoverable from raw HID codes.
    #[test]
    fn only_devices_sdl_read_through_the_generic_driver_have_parity() {
        let mac = SdlOrder::MacIokit;
        // Thrustmaster stick, Logitech Extreme 3D Pro.
        assert!(sdl_parity(mac, Some(0x044f), Some(0xb10a)));
        assert!(sdl_parity(mac, Some(0x046d), Some(0xc215)));
        // DualShock 4, DualSense, Xbox 360, Xbox One, Switch Pro, Stadia.
        for (vendor, product) in [
            (0x054c, 0x09cc),
            (0x054c, 0x0ce6),
            (0x045e, 0x028e),
            (0x045e, 0x02ea),
            (0x057e, 0x2009),
            (0x18d1, 0x9400),
        ] {
            assert!(
                !sdl_parity(mac, Some(vendor), Some(product)),
                "{vendor:04x}:{product:04x}"
            );
        }
        // Unknown identity cannot be matched to a driver: generic ordering.
        assert!(sdl_parity(mac, None, None));
        // evdev is SDL's own order; elsewhere there was no generic ordering.
        assert!(sdl_parity(SdlOrder::LinuxEvdev, Some(0x054c), Some(0x09cc)));
        assert!(!sdl_parity(SdlOrder::Raw, Some(0x044f), Some(0xb10a)));
    }

    #[test]
    fn registered_devices_route_events_by_sdl_element_number() {
        let layout = mac(
            vec![
                hid(GD, 0x36),
                hid(GD, 0x30),
                hid(GD, 0x39),
                hid(GD, 0x3a),
                hid(GD, 0x31),
            ],
            vec![hid(CONSUMER, 0x40), hid(GD, 0x3d), hid(BTN, 2), hid(BTN, 1)],
        );
        let (mut host, script) = started(vec![RawEvent::Connected { key: 1, layout }]);
        poll(&mut host);
        let info = host.open(0).unwrap().info().clone();
        assert_eq!((info.axes, info.buttons, info.hats), (3, 4, 1));
        assert!(info.sdl_order);
        let port = info.instance;
        script.push(RawEvent::Axis {
            key: 1,
            code: hid(GD, 0x36),
            value: 7,
        });
        script.push(RawEvent::Button {
            key: 1,
            code: hid(GD, 0x3d),
            down: true,
        });
        script.push(RawEvent::Button {
            key: 1,
            code: hid(CONSUMER, 0x40),
            down: true,
        });
        script.push(RawEvent::Axis {
            key: 1,
            code: hid(GD, 0x39),
            value: -i16::MAX,
        });
        assert_eq!(
            poll(&mut host),
            [
                HostEvent::JoyAxis {
                    port,
                    axis: 2,
                    value: 7
                },
                HostEvent::JoyButton {
                    port,
                    button: 2,
                    down: true
                },
                HostEvent::JoyButton {
                    port,
                    button: 3,
                    down: true
                },
                HostEvent::JoyHat {
                    port,
                    hat: 0,
                    state: 8
                },
            ]
        );
    }

    #[test]
    fn evdev_and_hid_hat_axes_pair_by_hat_and_direction() {
        let abs = |code: u32| (3 << 16) | code;
        assert_eq!(linux_hat_axis(abs(0x10)), Some((0, false)));
        assert_eq!(linux_hat_axis(abs(0x11)), Some((0, true)));
        assert_eq!(linux_hat_axis(abs(0x16)), Some((3, false)));
        assert_eq!(linux_hat_axis(abs(0x0f)), None);
        assert_eq!(linux_hat_axis(abs(0x18)), None);
        assert_eq!(linux_hat_axis((1 << 16) | 0x10), None);
        assert_eq!(macos_hat_axis(HAT_X), Some((0, false)));
        assert_eq!(macos_hat_axis(HAT_Y), Some((0, true)));
        assert_eq!(macos_hat_axis(AXIS_X), None);
        assert_eq!(macos_hat_axis(0x0009_0039), None);
    }

    #[test]
    fn normalized_travel_maps_to_the_full_signed_range_without_a_deadzone() {
        assert_eq!(raw_axis(1.0), i16::MAX);
        assert_eq!(raw_axis(-1.0), -i16::MAX);
        assert_eq!(raw_axis(0.0), 0);
        assert_eq!(raw_axis(0.0001), 3);
        assert_eq!(raw_axis(7.0), i16::MAX);
    }

    /// Needs the machine's real controllers: `cargo test -- --ignored`.
    #[test]
    #[ignore = "reads the machine's physical joysticks"]
    fn the_gilrs_backend_enumerates_physical_devices_raw() {
        let host = JoystickHost::gilrs().unwrap();
        for index in 0..host.names().unwrap().len() {
            let info = host.open(index as u32).unwrap().info().clone();
            eprintln!("physical joystick {index}: {info:?}");
        }
    }

    /// The OS platform with the scripted joysticks swapped in.
    struct PadPlatform {
        inner: Box<dyn Platform>,
        host: JoystickHost,
    }

    impl Platform for PadPlatform {
        fn clock(&self) -> &dyn Clock {
            self.inner.clock()
        }
        fn audio(&self) -> &dyn AudioPort {
            self.inner.audio()
        }
        fn dispatch(&self) -> &uqm_engine::callback::Dispatch {
            self.inner.dispatch()
        }
        fn poll_input(&self) -> Vec<HostEvent> {
            let mut out = Vec::new();
            self.host.clone().poll(&mut out);
            out
        }
        fn set_text_input(&self, on: bool) {
            self.inner.set_text_input(on);
        }
        fn joysticks(&self) -> Result<Box<dyn Joysticks>, String> {
            Ok(Box::new(self.host.clone()))
        }
        fn system(&self) -> &dyn System {
            self.inner.system()
        }
        fn net(&self) -> Box<dyn Net> {
            self.inner.net()
        }
        fn disk(&self) -> Arc<dyn Files + Send + Sync> {
            self.inner.disk()
        }
        fn audio_output(&self, fill: FillAudio) -> Option<Box<dyn AudioOutput>> {
            self.inner.audio_output(fill)
        }
        fn open_display(
            &self,
            flags: i32,
            position: Option<(i32, i32)>,
            width: i32,
            height: i32,
        ) -> Result<Box<dyn Display>, String> {
            self.inner.open_display(flags, position, width, height)
        }
    }

    fn sample(platform: &dyn Platform, input: &InputSession, tick: u32) -> InputState {
        for event in platform.poll_input() {
            process_input_event(input, platform, &event);
        }
        let before = input.immediate();
        input.begin_input_frame();
        input.advance(before, input.immediate(), tick);
        input.current()
    }

    /// The shipped bindings route axes, hats and buttons by configured slot,
    /// and unplugging a held pad releases what it held.
    #[test]
    fn scripted_devices_route_shipped_bindings_and_release_on_unplug_and_replug() {
        let (host, script) = started(vec![]);
        // Burn instance ids so live instances differ from the persisted slot numbers.
        script.push(connect(5, "Disposable"));
        script.push(RawEvent::Disconnected { key: 5 });
        let platform = PadPlatform {
            inner: crate::host::new(false),
            host,
        };
        crate::install_once_for_tests();
        let files = uqm_engine::io::Vfs::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sc2/content");
        files.mount_dir("/", &root, uqm_engine::io::Placement::Top, false);
        let content = files.open_dir(std::path::Path::new("/"));
        let input = InputSession::default();
        let mut bindings = Bindings::default();
        init_input(&platform, &input, &mut bindings, Some(&content), None).unwrap();
        script.push(connect(6, "Pad"));
        sample(&platform, &input, 0);
        script.push(RawEvent::Axis {
            key: 6,
            code: AXIS_X,
            value: 25000,
        });
        let frame = sample(&platform, &input, 1);
        assert_eq!(frame.key[4][KEY_RIGHT as usize], 1);
        script.push(RawEvent::Axis {
            key: 6,
            code: AXIS_X,
            value: 0,
        });
        assert_eq!(sample(&platform, &input, 2).key[4][KEY_RIGHT as usize], 0);
        script.push(RawEvent::Axis {
            key: 6,
            code: HAT_Y,
            value: -i16::MAX,
        });
        script.push(RawEvent::Button {
            key: 6,
            code: BUTTON_1,
            down: true,
        });
        let held = sample(&platform, &input, 3);
        assert_eq!(held.key[4][KEY_UP as usize], 1);
        assert_eq!(held.key[4][KEY_WEAPON as usize], 1);
        script.push(RawEvent::Disconnected { key: 6 });
        let released = sample(&platform, &input, 4);
        assert_eq!(released.key[4][KEY_UP as usize], 0);
        assert_eq!(released.key[4][KEY_WEAPON as usize], 0);
        // The same hardware plugged back is a fresh instance that still drives slot 0.
        script.push(connect(6, "Pad"));
        assert_eq!(sample(&platform, &input, 5).key[4], [0; FLIGHT_KEYS]);
        script.push(RawEvent::Axis {
            key: 6,
            code: AXIS_X,
            value: 25000,
        });
        assert_eq!(sample(&platform, &input, 6).key[4][KEY_RIGHT as usize], 1);
        uninit_input(&input, &platform);
        // A device present before init enumerates through the same registration path.
        init_input(&platform, &input, &mut bindings, Some(&content), None).unwrap();
        script.push(RawEvent::Axis {
            key: 6,
            code: AXIS_X,
            value: 0,
        });
        sample(&platform, &input, 7);
        script.push(RawEvent::Axis {
            key: 6,
            code: AXIS_X,
            value: 25000,
        });
        assert_eq!(sample(&platform, &input, 8).key[4][KEY_RIGHT as usize], 1);
        uninit_input(&input, &platform);
    }
}
