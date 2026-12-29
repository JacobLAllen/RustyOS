//! Shared RustyFS program store format constants and rules.
//!
//! This file is compiled into both the freestanding kernel
//! (`crate::store_format`) and the host build script (`kernel/build.rs`), so
//! the packer and the kernel validation use one set of constants, program
//! names, name rules, and CRC-32 code.

/// Magic that starts every RustyFS store image.
pub const MAGIC: [u8; 8] = *b"RUSTYFS\0";
/// Store format version.
pub const VERSION: u32 = 1;
/// Header size in bytes.
pub const HEADER_SIZE: usize = 32;
/// Directory entry size in bytes.
pub const ENTRY_SIZE: usize = 64;
/// NUL-padded name field size in bytes.
pub const NAME_BYTES: usize = 32;
/// Directory entry kind for program files.
pub const KIND_PROGRAM: u32 = 1;
/// Maximum number of files in one store.
pub const MAX_FILES: u32 = 64;
/// Maximum size of one file in bytes.
pub const MAX_FILE_SIZE: u32 = 4 * 1024 * 1024;
/// Maximum size of one store image in bytes.
pub const MAX_STORE_BYTES: u64 = 64 * 1024 * 1024;

/// Program files in the store, in sorted directory order.
pub const PROGRAM_NAMES: [&str; 16] = [
    "exec_start",
    "exec_target",
    "fault_kernel",
    "fault_mprotect",
    "fault_priv",
    "fault_read",
    "fault_unmap",
    "fault_write",
    "fstest",
    "hello",
    "memtest",
    "spawn_exec_child",
    "spawn_exec_parent",
    "spawn_parent",
    "wait_child",
    "wait_slow",
];

/// IEEE 802.3 CRC-32 with the reflected polynomial 0xedb88320.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// True when `name` is a valid 1..=31-byte lowercase ASCII file name.
pub fn valid_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() >= NAME_BYTES {
        return false;
    }
    for (index, &byte) in name.iter().enumerate() {
        let ok = if index == 0 {
            byte.is_ascii_lowercase() || byte.is_ascii_digit()
        } else {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-' | b'.')
        };
        if !ok {
            return false;
        }
    }
    true
}
