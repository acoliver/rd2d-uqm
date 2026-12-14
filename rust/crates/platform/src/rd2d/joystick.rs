//! Joysticks without SDL: gilrs reports raw device elements, and the registry
//! turns them into the engine's instance-keyed `HostEvent`s.
//!
//! The engine binds raw axis, hat and button numbers, so nothing here remaps,
//! applies a deadzone or merges a pad into a standard layout. Elements are
//! numbered by ascending raw code within each kind on each device. A device's
//! instance id is new on every plug, distinct from its arrival index and from
//! the engine's persisted slot; events for an instance that is gone are dropped.

use std::sync::{Arc, Mutex, MutexGuard};

use uqm_engine::host::{HostEvent, JoystickDevice, JoystickInfo, Joysticks};

/// A source's own name for one device; stable while that device stays plugged in.
pub(crate) type DeviceKey = usize;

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
            RawEvent::Connected { key, layout } => {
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
            RawEvent::Disconnected { key } => {
                if let Some(at) = self.devices.iter().position(|device| device.key == key) {
                    let device = self.devices.remove(at);
                    out.push(HostEvent::JoyRemoved {
                        instance: device.info.instance,
                    });
                }
            }
            RawEvent::Axis { key, code, value } => {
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
                    let before = hat.direction();
                    let position = match value {
                        v if v >= HAT_PRESS => 1,
                        v if v <= -HAT_PRESS => -1,
                        _ => 0,
                    };
                    if code == hat.codes.x {
                        hat.x = position;
                    } else if code == hat.codes.y {
                        hat.y = position;
                    } else {
                        continue;
                    }
                    let state = hat.direction();
                    if state != before {
                        out.push(HostEvent::JoyHat {
                            port,
                            hat: index as i32,
                            state,
                        });
                    }
                    return;
                }
            }
            RawEvent::Button { key, code, down } => {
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

/// Which hat, and which half of it, a raw axis code is on this platform.
fn hat_axis(code: u32) -> Option<(u32, bool)> {
    if cfg!(target_os = "macos") {
        macos_hat_axis(code)
    } else if cfg!(target_os = "linux") {
        linux_hat_axis(code)
    } else {
        None
    }
}

/// Number a device's elements: hats from paired hat axes, the rest in code order.
fn layout_of(
    name: String,
    mut axis_codes: Vec<u32>,
    mut buttons: Vec<u32>,
    classify: fn(u32) -> Option<(u32, bool)>,
) -> RawLayout {
    axis_codes.sort_unstable();
    axis_codes.dedup();
    buttons.sort_unstable();
    buttons.dedup();
    let mut hats = Vec::new();
    let mut axes = Vec::new();
    let mut hat_numbers: Vec<u32> = axis_codes
        .iter()
        .filter_map(|code| classify(*code).map(|(hat, _)| hat))
        .collect();
    hat_numbers.sort_unstable();
    hat_numbers.dedup();
    let pair = |hat: u32| {
        let find = |wanted_y: bool| {
            axis_codes
                .iter()
                .copied()
                .find(|code| classify(*code) == Some((hat, wanted_y)))
        };
        Some(HatCodes {
            x: find(false)?,
            y: find(true)?,
        })
    };
    let paired: Vec<HatCodes> = hat_numbers.iter().filter_map(|hat| pair(*hat)).collect();
    for code in &axis_codes {
        if paired.iter().any(|hat| hat.x == *code || hat.y == *code) {
            continue;
        }
        axes.push(*code);
    }
    hats.extend(paired);
    RawLayout {
        name,
        axes,
        hats,
        buttons,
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
        let layout = layout_of(gamepad.os_name().to_owned(), axes, buttons, hat_axis);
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

    #[test]
    fn layouts_number_elements_by_raw_code_and_pair_platform_hat_axes() {
        let layout = layout_of(
            "Pad".into(),
            vec![HAT_Y, AXIS_Y, HAT_X, AXIS_X, AXIS_X],
            vec![BUTTON_2, BUTTON_1],
            macos_hat_axis,
        );
        assert_eq!(layout.axes, [AXIS_X, AXIS_Y]);
        assert_eq!(layout.hats, [HatCodes { x: HAT_X, y: HAT_Y }]);
        assert_eq!(layout.buttons, [BUTTON_1, BUTTON_2]);
        // A lone half of a hat is an ordinary axis, not a hat.
        let layout = layout_of("Pad".into(), vec![AXIS_X, HAT_X], vec![], macos_hat_axis);
        assert_eq!(layout.axes, [AXIS_X, HAT_X]);
        assert!(layout.hats.is_empty());
        // Windows has no generic joystick backend: nothing is a hat.
        let layout = layout_of("Pad".into(), vec![HAT_X, HAT_Y], vec![], |_| None);
        assert_eq!((layout.axes.len(), layout.hats.len()), (2, 0));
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
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| crate::install(false));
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
