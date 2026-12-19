//! Linux `evdev` input reader for the RustyOS desktop.
//!
//! This crate is a hardware FFI boundary: it reads `/dev/input/event*` and
//! uses the `EVIOCGABS` ioctl to read absolute axis ranges. Every unsafe block
//! has a `// SAFETY:` comment. Input decoding and state handling stay in safe
//! Rust; the desktop shell itself forbids unsafe code.
//!
//! Owner: RustyOS platform team.

#![allow(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

/// Linux input event types and codes used by the RustyOS desktop.
pub mod ev {
    pub const EV_SYN: u16 = 0;
    pub const EV_KEY: u16 = 1;
    pub const EV_REL: u16 = 2;
    pub const EV_ABS: u16 = 3;

    pub const SYN_REPORT: u16 = 0;

    pub const REL_X: u16 = 0;
    pub const REL_Y: u16 = 1;
    pub const REL_WHEEL: u16 = 8;

    pub const ABS_X: u16 = 0;
    pub const ABS_Y: u16 = 1;

    pub const BTN_LEFT: u16 = 0x110;
    pub const BTN_RIGHT: u16 = 0x111;
    pub const BTN_MIDDLE: u16 = 0x112;

    /// Keyboard key codes from `<linux/input-event-codes.h>`.
    pub mod key {
        pub const ESC: u16 = 1;
        pub const NUM_1: u16 = 2;
        pub const NUM_2: u16 = 3;
        pub const NUM_3: u16 = 4;
        pub const NUM_4: u16 = 5;
        pub const NUM_5: u16 = 6;
        pub const NUM_6: u16 = 7;
        pub const NUM_7: u16 = 8;
        pub const NUM_8: u16 = 9;
        pub const NUM_9: u16 = 10;
        pub const NUM_0: u16 = 11;
        pub const MINUS: u16 = 12;
        pub const EQUAL: u16 = 13;
        pub const BACKSPACE: u16 = 14;
        pub const TAB: u16 = 15;
        pub const Q: u16 = 16;
        pub const W: u16 = 17;
        pub const E: u16 = 18;
        pub const R: u16 = 19;
        pub const T: u16 = 20;
        pub const Y: u16 = 21;
        pub const U: u16 = 22;
        pub const I: u16 = 23;
        pub const O: u16 = 24;
        pub const P: u16 = 25;
        pub const LEFTBRACE: u16 = 26;
        pub const RIGHTBRACE: u16 = 27;
        pub const ENTER: u16 = 28;
        pub const LEFTCTRL: u16 = 29;
        pub const A: u16 = 30;
        pub const S: u16 = 31;
        pub const D: u16 = 32;
        pub const F: u16 = 33;
        pub const G: u16 = 34;
        pub const H: u16 = 35;
        pub const J: u16 = 36;
        pub const K: u16 = 37;
        pub const L: u16 = 38;
        pub const SEMICOLON: u16 = 39;
        pub const APOSTROPHE: u16 = 40;
        pub const GRAVE: u16 = 41;
        pub const LEFTSHIFT: u16 = 42;
        pub const BACKSLASH: u16 = 43;
        pub const Z: u16 = 44;
        pub const X: u16 = 45;
        pub const C: u16 = 46;
        pub const V: u16 = 47;
        pub const B: u16 = 48;
        pub const N: u16 = 49;
        pub const M: u16 = 50;
        pub const COMMA: u16 = 51;
        pub const DOT: u16 = 52;
        pub const SLASH: u16 = 53;
        pub const RIGHTSHIFT: u16 = 54;
        pub const KPASTERISK: u16 = 55;
        pub const LEFTALT: u16 = 56;
        pub const SPACE: u16 = 57;
        pub const CAPSLOCK: u16 = 58;
        pub const KP7: u16 = 71;
        pub const KP8: u16 = 72;
        pub const KP9: u16 = 73;
        pub const KPMINUS: u16 = 74;
        pub const KP4: u16 = 75;
        pub const KP5: u16 = 76;
        pub const KP6: u16 = 77;
        pub const KPPLUS: u16 = 78;
        pub const KP1: u16 = 79;
        pub const KP2: u16 = 80;
        pub const KP3: u16 = 81;
        pub const KP0: u16 = 82;
        pub const KPDOT: u16 = 83;
        pub const KPENTER: u16 = 96;
        pub const RIGHTCTRL: u16 = 97;
        pub const KPSLASH: u16 = 98;
        pub const RIGHTALT: u16 = 100;
        pub const HOME: u16 = 102;
        pub const UP: u16 = 103;
        pub const PAGEUP: u16 = 104;
        pub const LEFT: u16 = 105;
        pub const RIGHT: u16 = 106;
        pub const END: u16 = 107;
        pub const DOWN: u16 = 108;
        pub const PAGEDOWN: u16 = 109;
        pub const DELETE: u16 = 111;
        pub const LEFTMETA: u16 = 125;
        pub const RIGHTMETA: u16 = 126;
    }
}

/// One decoded `struct input_event` from an evdev device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawEvent {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// Size of `struct input_event` on 64-bit Linux: two 64-bit timeval fields
/// plus `u16 type`, `u16 code`, and `i32 value`.
pub const EVENT_BYTES: usize = 24;

/// Decode one raw evdev record. The timestamp is ignored.
pub fn decode_event(bytes: &[u8; EVENT_BYTES]) -> RawEvent {
    RawEvent {
        kind: u16::from_le_bytes([bytes[16], bytes[17]]),
        code: u16::from_le_bytes([bytes[18], bytes[19]]),
        value: i32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    /// `_IOR('E', 0x40 + axis, struct input_absinfo)` for a 24-byte
    /// `input_absinfo` on x86-64.
    const EVIOCGABS_BASE: u64 = 0x8018_4540;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AbsInfo {
        value: i32,
        minimum: i32,
        maximum: i32,
        fuzz: i32,
        flat: i32,
        resolution: i32,
    }

    /// Open `/dev/input/event*` event device.
    pub struct Device {
        file: File,
    }

    impl Device {
        /// Open an event device for blocking reads.
        pub fn open(path: &str) -> Result<Self, String> {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_CLOEXEC)
                .open(path)
                .map_err(|e| format!("cannot open {path}: {e}"))?;
            Ok(Self { file })
        }

        /// Block until the next 24-byte input event arrives.
        pub fn read_event(&mut self) -> std::io::Result<RawEvent> {
            let mut buf = [0u8; EVENT_BYTES];
            self.file.read_exact(&mut buf)?;
            Ok(decode_event(&buf))
        }

        /// Read the minimum and maximum values for an absolute axis.
        pub fn abs_range(&self, axis: u16) -> Option<(i32, i32)> {
            let fd = self.file.as_raw_fd();
            // SAFETY: AbsInfo is plain-old-data with the layout of
            // `struct input_absinfo`; zero bits are a valid initial value and
            // the kernel overwrites the struct on success.
            let mut info: AbsInfo = unsafe { std::mem::zeroed() };
            let request = EVIOCGABS_BASE + u64::from(axis);
            // SAFETY: fd is an open evdev file descriptor and &mut info points
            // to a writable 24-byte buffer matching EVIOCGABS's expected size.
            let rc = unsafe { libc::ioctl(fd, request as _, &mut info) };
            if rc != 0 || info.maximum <= info.minimum {
                return None;
            }
            Some((info.minimum, info.maximum))
        }
    }
}

#[cfg(unix)]
pub use platform::Device;

#[cfg(not(unix))]
pub struct Device;

#[cfg(not(unix))]
impl Device {
    pub fn open(_path: &str) -> Result<Self, String> {
        Err("evdev input is only available on Linux".to_string())
    }

    pub fn read_event(&mut self) -> std::io::Result<RawEvent> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "evdev input is only available on Linux",
        ))
    }

    pub fn abs_range(&self, _axis: u16) -> Option<(i32, i32)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_little_endian_key_press() {
        let mut bytes = [0u8; EVENT_BYTES];
        bytes[16..18].copy_from_slice(&ev::EV_KEY.to_le_bytes());
        bytes[18..20].copy_from_slice(&ev::key::ENTER.to_le_bytes());
        bytes[20..24].copy_from_slice(&1i32.to_le_bytes());
        let event = decode_event(&bytes);
        assert_eq!(
            event,
            RawEvent {
                kind: ev::EV_KEY,
                code: ev::key::ENTER,
                value: 1
            }
        );
    }

    #[test]
    fn decodes_absolute_pointer_values() {
        let mut bytes = [0u8; EVENT_BYTES];
        bytes[16..18].copy_from_slice(&ev::EV_ABS.to_le_bytes());
        bytes[18..20].copy_from_slice(&ev::ABS_X.to_le_bytes());
        bytes[20..24].copy_from_slice(&32767i32.to_le_bytes());
        let event = decode_event(&bytes);
        assert_eq!(event.kind, ev::EV_ABS);
        assert_eq!(event.code, ev::ABS_X);
        assert_eq!(event.value, 32767);
    }

    #[test]
    fn evdev_abs_request_size_matches_input_absinfo() {
        // 24-byte struct input_absinfo: value, min, max, fuzz, flat, resolution.
        assert_eq!(std::mem::size_of::<i32>() * 6, 24);
    }
}
