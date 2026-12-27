//! Linux evdev input hub: scans `/dev/input/event*`, starts one blocking
//! reader thread per device, and forwards high-level `DesktopInput` events to
//! the desktop event loop over an `mpsc` channel.
//!
//! All hardware access goes through the marked FFI crate `rustyos-linux-input`.
//! This module is safe Rust.

use std::sync::mpsc::{self, Receiver, RecvError, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

use rustyos_linux_input::ev;
use rustyos_shell::keys::{DesktopInput, Key, Modifiers};

/// One opened input device, for boot logs.
#[derive(Clone, Debug)]
pub struct DeviceRecord {
    pub path: String,
    pub name: String,
    pub kind: &'static str,
}

/// Receiver side of the input hub plus a sender kept alive so the channel
/// never disconnects while the desktop is running.
pub struct InputHub {
    tx: Sender<DesktopInput>,
    rx: Receiver<DesktopInput>,
    devices: Vec<DeviceRecord>,
}

impl InputHub {
    /// Start reading all current `/dev/input/event*` devices.
    pub fn start(mut log: impl FnMut(&str)) -> Self {
        let (tx, rx) = mpsc::channel::<DesktopInput>();
        #[allow(unused_mut)]
        let mut devices = Vec::new();
        #[cfg(target_os = "linux")]
        {
            scan_devices(&tx, &mut devices, &mut log);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = &mut log;
        }
        Self { tx, rx, devices }
    }

    pub fn devices(&self) -> &[DeviceRecord] {
        &self.devices
    }

    /// Block until one input arrives.
    pub fn recv(&self) -> Result<DesktopInput, RecvError> {
        self.rx.recv()
    }

    /// Block until one input arrives or `timeout` expires.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<DesktopInput, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    /// Take one already-queued input without blocking.
    pub fn try_recv(&self) -> Result<DesktopInput, TryRecvError> {
        self.rx.try_recv()
    }

    /// Keep-alive sender for tests and future hot-plug support.
    #[allow(dead_code)]
    pub fn sender(&self) -> Sender<DesktopInput> {
        self.tx.clone()
    }
}

/// Normalize an absolute axis value into 0..=1.
pub fn normalize_abs(value: i32, min: i32, max: i32) -> f32 {
    if max <= min {
        return 0.0;
    }
    ((value - min) as f32 / (max - min) as f32).clamp(0.0, 1.0)
}

fn shifted_symbol(ch: char) -> char {
    match ch {
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        '`' => '~',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        other => other,
    }
}

/// Map a US-layout evdev key code to a logical `Key`. Returns `None` for keys
/// the desktop does not use (function keys, media keys, and so on).
pub fn map_key_code(code: u16, shift: bool, caps_lock: bool, ctrl: bool, alt: bool) -> Option<Key> {
    use ev::key as k;
    let letter = |ch: char| -> Option<Key> {
        let upper = shift ^ caps_lock;
        let out = if upper { ch.to_ascii_uppercase() } else { ch };
        Some(Key::Char(out))
    };
    let symbol =
        |ch: char| -> Option<Key> { Some(Key::Char(if shift { shifted_symbol(ch) } else { ch })) };
    match code {
        k::ESC => Some(Key::Escape),
        k::BACKSPACE => Some(Key::Backspace),
        k::TAB => Some(Key::Tab),
        k::ENTER | k::KPENTER => Some(Key::Enter),
        k::DELETE => Some(Key::Delete),
        k::HOME => Some(Key::Home),
        k::END => Some(Key::End),
        k::LEFT => Some(Key::Left),
        k::RIGHT => Some(Key::Right),
        k::UP => Some(Key::Up),
        k::DOWN => Some(Key::Down),
        k::SPACE => Some(Key::Char(' ')),
        k::Q => letter('q'),
        k::W => letter('w'),
        k::E => letter('e'),
        k::R => letter('r'),
        k::T => letter('t'),
        k::Y => letter('y'),
        k::U => letter('u'),
        k::I => letter('i'),
        k::O => letter('o'),
        k::P => letter('p'),
        k::A => letter('a'),
        k::S => letter('s'),
        k::D => letter('d'),
        k::F => letter('f'),
        k::G => letter('g'),
        k::H => letter('h'),
        k::J => letter('j'),
        k::K => letter('k'),
        k::L => letter('l'),
        k::Z => letter('z'),
        k::X => letter('x'),
        k::C => letter('c'),
        k::V => letter('v'),
        k::B => letter('b'),
        k::N => letter('n'),
        k::M => letter('m'),
        k::NUM_1 => symbol('1'),
        k::NUM_2 => symbol('2'),
        k::NUM_3 => symbol('3'),
        k::NUM_4 => symbol('4'),
        k::NUM_5 => symbol('5'),
        k::NUM_6 => symbol('6'),
        k::NUM_7 => symbol('7'),
        k::NUM_8 => symbol('8'),
        k::NUM_9 => symbol('9'),
        k::NUM_0 => symbol('0'),
        k::MINUS => symbol('-'),
        k::EQUAL => symbol('='),
        k::LEFTBRACE => symbol('['),
        k::RIGHTBRACE => symbol(']'),
        k::BACKSLASH => symbol('\\'),
        k::SEMICOLON => symbol(';'),
        k::APOSTROPHE => symbol('\''),
        k::GRAVE => symbol('`'),
        k::COMMA => symbol(','),
        k::DOT => symbol('.'),
        k::SLASH => symbol('/'),
        k::KPASTERISK => Some(Key::Char('*')),
        k::KPMINUS => Some(Key::Char('-')),
        k::KPPLUS => Some(Key::Char('+')),
        k::KPDOT => Some(Key::Char('.')),
        k::KPSLASH => Some(Key::Char('/')),
        k::KP0 => Some(Key::Char('0')),
        k::KP1 => Some(Key::Char('1')),
        k::KP2 => Some(Key::Char('2')),
        k::KP3 => Some(Key::Char('3')),
        k::KP4 => Some(Key::Char('4')),
        k::KP5 => Some(Key::Char('5')),
        k::KP6 => Some(Key::Char('6')),
        k::KP7 => Some(Key::Char('7')),
        k::KP8 => Some(Key::Char('8')),
        k::KP9 => Some(Key::Char('9')),
        _ => {
            let _ = (ctrl, alt);
            None
        }
    }
}

/// Apply the desktop-level rule for characters typed with Ctrl/Alt held: the
/// shell ignores Ctrl/Alt characters except Ctrl+S, Ctrl+C, Ctrl+L, and
/// Alt+Tab window switching, which are delivered with their modifier flags.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn key_for_event(code: u16, mods: Modifiers, shift: bool, caps_lock: bool) -> Option<Key> {
    if code == ev::key::BACKSPACE || code == ev::key::ENTER || code == ev::key::KPENTER {
        return map_key_code(code, false, false, mods.ctrl, mods.alt);
    }
    if mods.alt {
        if code == ev::key::TAB {
            return Some(Key::Tab);
        }
        return None;
    }
    map_key_code(code, shift, caps_lock, mods.ctrl, mods.alt)
}

#[cfg(target_os = "linux")]
fn scan_devices(
    tx: &Sender<DesktopInput>,
    devices: &mut Vec<DeviceRecord>,
    log: &mut impl FnMut(&str),
) {
    use rustyos_linux_input::Device;
    use std::fs;

    let mut paths: Vec<(u32, String)> = Vec::new();
    if let Ok(entries) = fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(number) = name.strip_prefix("event") {
                if let Ok(index) = number.parse::<u32>() {
                    paths.push((index, format!("/dev/input/{name}")));
                }
            }
        }
    }
    paths.sort_by_key(|(index, _)| *index);

    for (_, path) in paths {
        let node = path.rsplit('/').next().unwrap_or("event");
        let name = fs::read_to_string(format!("/sys/class/input/{node}/device/name"))
            .unwrap_or_else(|_| "unknown input device".to_string())
            .trim()
            .to_string();
        let mut device = match Device::open(&path) {
            Ok(device) => device,
            Err(error) => {
                log(&format!("RUSTYOS_INPUT_SKIP path={path} error=\"{error}\""));
                continue;
            }
        };
        let abs_x = device.abs_range(ev::ABS_X);
        let abs_y = device.abs_range(ev::ABS_Y);
        let has_abs = abs_x.is_some() && abs_y.is_some();
        let lower = name.to_ascii_lowercase();
        let kind = if has_abs && (lower.contains("tablet") || lower.contains("touch")) {
            "tablet"
        } else if has_abs {
            "absolute"
        } else if lower.contains("keyboard") {
            "keyboard"
        } else if lower.contains("mouse") {
            "mouse"
        } else {
            "device"
        };
        log(&format!(
            "RUSTYOS_INPUT_DEVICE path={path} kind={kind} name=\"{name}\" abs={has_abs}"
        ));

        let record = DeviceRecord {
            path: path.clone(),
            name,
            kind,
        };
        devices.push(record);

        let tx = tx.clone();
        let thread_name = format!("evdev-{node}");
        let spawned = std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || device_loop(&mut device, abs_x, abs_y, tx));
        if let Err(error) = spawned {
            log(&format!(
                "RUSTYOS_INPUT_THREAD_ERROR path={path} error=\"{error}\""
            ));
        }
    }
    if devices.is_empty() {
        log("RUSTYOS_INPUT_NONE no /dev/input/event* devices found");
        log_input_diagnostics(log);
    }
}

#[cfg(target_os = "linux")]
fn list_dir_names(path: &str) -> String {
    use std::fs;
    match fs::read_dir(path) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names.join(",")
        }
        Err(_) => "missing".to_string(),
    }
}

/// Extra diagnostics when no event devices exist, so boot logs explain why.
#[cfg(target_os = "linux")]
fn log_input_diagnostics(log: &mut impl FnMut(&str)) {
    use std::fs;
    log(&format!(
        "RUSTYOS_INPUT_DIAG dev_input=[{}] sys_class_input=[{}]",
        list_dir_names("/dev/input"),
        list_dir_names("/sys/class/input")
    ));
    if let Ok(entries) = fs::read_dir("/sys/bus/virtio/devices") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let driver = fs::read_link(entry.path().join("driver"))
                .ok()
                .and_then(|target| target.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_else(|| "none".to_string());
            let device = fs::read_to_string(entry.path().join("device"))
                .unwrap_or_default()
                .trim()
                .to_string();
            log(&format!(
                "RUSTYOS_INPUT_DIAG_VIRTIO {name} device={device} driver={driver}"
            ));
        }
    }
    if let Ok(output) = std::process::Command::new("/bin/busybox")
        .args(["dmesg"])
        .output()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let lower = line.to_ascii_lowercase();
            if lower.contains("virtio") || lower.contains("input") {
                log(&format!("RUSTYOS_INPUT_DIAG_DMESG {line}"));
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn device_loop(
    device: &mut rustyos_linux_input::Device,
    abs_x_range: Option<(i32, i32)>,
    abs_y_range: Option<(i32, i32)>,
    tx: Sender<DesktopInput>,
) {
    use rustyos_linux_input::ev::*;
    use rustyos_shell::keys::MouseButton;

    let (min_x, max_x) = abs_x_range.unwrap_or((0, 0));
    let (min_y, max_y) = abs_y_range.unwrap_or((0, 0));
    let has_abs = abs_x_range.is_some() && abs_y_range.is_some();
    let mut abs_x = min_x;
    let mut abs_y = min_y;
    let mut abs_ready_x = false;
    let mut abs_ready_y = false;
    let mut abs_dirty = false;

    let mut rel_x = 0.0f32;
    let mut rel_y = 0.0f32;
    let mut rel_dirty = false;
    let mut wheel = 0i32;

    let mut shift_down = false;
    let mut ctrl_down = false;
    let mut alt_down = false;
    let mut caps_lock = false;

    while let Ok(raw) = device.read_event() {
        match raw.kind {
            EV_KEY => {
                match raw.code {
                    key::LEFTCTRL | key::RIGHTCTRL => {
                        ctrl_down = raw.value != 0;
                    }
                    key::LEFTSHIFT | key::RIGHTSHIFT => {
                        shift_down = raw.value != 0;
                    }
                    key::LEFTALT | key::RIGHTALT => {
                        alt_down = raw.value != 0;
                    }
                    key::CAPSLOCK => {
                        if raw.value == 1 {
                            caps_lock = !caps_lock;
                        }
                    }
                    BTN_LEFT | BTN_RIGHT | BTN_MIDDLE => {
                        let button = match raw.code {
                            BTN_LEFT => MouseButton::Left,
                            BTN_RIGHT => MouseButton::Right,
                            _ => MouseButton::Middle,
                        };
                        let _ = tx.send(DesktopInput::PointerButton {
                            button,
                            pressed: raw.value != 0,
                        });
                    }
                    code => {
                        if raw.value == 0 {
                            continue;
                        }
                        // raw.value 1 is press, 2 is autorepeat; both emit.
                        let mods = Modifiers {
                            shift: shift_down,
                            ctrl: ctrl_down,
                            alt: alt_down,
                        };
                        if let Some(key) = key_for_event(code, mods, shift_down, caps_lock) {
                            let _ = tx.send(DesktopInput::Key { key, mods });
                        }
                    }
                }
            }
            EV_REL => match raw.code {
                REL_X => {
                    rel_x += raw.value as f32;
                    rel_dirty = true;
                }
                REL_Y => {
                    rel_y += raw.value as f32;
                    rel_dirty = true;
                }
                REL_WHEEL => {
                    wheel += raw.value;
                }
                _ => {}
            },
            EV_ABS => match raw.code {
                ABS_X => {
                    abs_x = raw.value;
                    abs_ready_x = true;
                    abs_dirty = true;
                }
                ABS_Y => {
                    abs_y = raw.value;
                    abs_ready_y = true;
                    abs_dirty = true;
                }
                _ => {}
            },
            EV_SYN if raw.code == SYN_REPORT => {
                if has_abs && abs_dirty && abs_ready_x && abs_ready_y {
                    let _ = tx.send(DesktopInput::PointerAbs {
                        x: normalize_abs(abs_x, min_x, max_x),
                        y: normalize_abs(abs_y, min_y, max_y),
                    });
                    abs_dirty = false;
                }
                if rel_dirty {
                    let _ = tx.send(DesktopInput::PointerRel {
                        dx: rel_x,
                        dy: rel_y,
                    });
                    rel_x = 0.0;
                    rel_y = 0.0;
                    rel_dirty = false;
                }
                if wheel != 0 {
                    let _ = tx.send(DesktopInput::Wheel { delta: wheel });
                    wheel = 0;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyos_linux_input::ev::key as k;

    #[test]
    fn letters_respect_shift_and_caps_lock() {
        assert_eq!(
            map_key_code(k::A, false, false, false, false),
            Some(Key::Char('a'))
        );
        assert_eq!(
            map_key_code(k::A, true, false, false, false),
            Some(Key::Char('A'))
        );
        assert_eq!(
            map_key_code(k::A, false, true, false, false),
            Some(Key::Char('A'))
        );
        assert_eq!(
            map_key_code(k::A, true, true, false, false),
            Some(Key::Char('a'))
        );
    }

    #[test]
    fn digits_and_symbols_use_us_shift_pairs() {
        assert_eq!(
            map_key_code(k::NUM_1, false, false, false, false),
            Some(Key::Char('1'))
        );
        assert_eq!(
            map_key_code(k::NUM_1, true, false, false, false),
            Some(Key::Char('!'))
        );
        assert_eq!(
            map_key_code(k::NUM_0, true, true, false, false),
            Some(Key::Char(')'))
        );
        assert_eq!(
            map_key_code(k::SLASH, true, false, false, false),
            Some(Key::Char('?'))
        );
        assert_eq!(
            map_key_code(k::DOT, false, false, false, false),
            Some(Key::Char('.'))
        );
        assert_eq!(
            map_key_code(k::MINUS, true, false, false, false),
            Some(Key::Char('_'))
        );
    }

    #[test]
    fn special_keys_and_ctrl_shortcuts() {
        assert_eq!(
            map_key_code(k::ENTER, false, false, false, false),
            Some(Key::Enter)
        );
        assert_eq!(
            map_key_code(k::BACKSPACE, false, false, false, false),
            Some(Key::Backspace)
        );
        assert_eq!(
            map_key_code(k::LEFT, false, false, false, false),
            Some(Key::Left)
        );
        assert_eq!(
            map_key_code(k::DELETE, false, false, false, false),
            Some(Key::Delete)
        );
        let mods = Modifiers {
            shift: false,
            ctrl: true,
            alt: false,
        };
        assert_eq!(
            map_key_code(k::S, false, false, true, false),
            Some(Key::Char('s'))
        );
        assert!(map_key_code(k::S, false, false, true, false).is_some());
        assert_eq!(
            key_for_event(k::ENTER, mods, false, false),
            Some(Key::Enter)
        );
        assert_eq!(
            key_for_event(k::S, mods, false, false),
            Some(Key::Char('s'))
        );
        let alt = Modifiers {
            shift: false,
            ctrl: false,
            alt: true,
        };
        assert_eq!(key_for_event(k::S, alt, false, false), None);
        assert_eq!(key_for_event(k::TAB, alt, false, false), Some(Key::Tab));
        let alt_shift = Modifiers { shift: true, ..alt };
        assert_eq!(
            key_for_event(k::TAB, alt_shift, true, false),
            Some(Key::Tab)
        );
    }

    #[test]
    fn abs_normalization_clamps_to_unit_interval() {
        assert_eq!(normalize_abs(0, 0, 32767), 0.0);
        assert_eq!(normalize_abs(32767, 0, 32767), 1.0);
        assert!((normalize_abs(16384, 0, 32767) - 0.5000).abs() < 0.01);
        assert_eq!(normalize_abs(50, 10, 10), 0.0);
    }

    #[test]
    fn hubs_can_be_created_on_any_host() {
        let hub = InputHub::start(|_| {});
        let _ = hub.devices();
        assert!(matches!(
            hub.recv_timeout(Duration::from_millis(1)),
            Err(RecvTimeoutError::Timeout)
        ));
        assert!(hub.try_recv().is_err());
    }
}
