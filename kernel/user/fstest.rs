//! Phase 10 ring-3 file-system system call test program.
//!
//! Exercises create, read, write, remove, stat, list, and sync through the
//! system call gate. Produces deterministic call, success, error, and byte
//! counts for the kernel marker. Exits with 0x900d on success and 0x90ff on
//! failure.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const EXIT_CODE: u64 = 0x900d;
const FAIL_CODE: u64 = 0x90ff;
const NOTE: [u8; 18] = *b"written by ring 3\n";
const TEMP_HEAD: [u8; 9] = *b"temp data";
const TEMP_TAIL: [u8; 10] = *b" plus tail";

fn zeroed_name() -> [u8; 32] {
    [0u8; 32]
}

fn name_matches(name: &[u8; 32], expected: &[u8]) -> bool {
    if name[..expected.len()] != *expected {
        return false;
    }
    name[expected.len()..].iter().all(|&byte| byte == 0)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut ok = true;

    // create: 3 calls, 2 successes, 1 exists error.
    if sys::fs_create(b"syscall_note") != 0 {
        ok = false;
    }
    if sys::fs_create(b"syscall_note") != sys::ERR_EXISTS {
        ok = false;
    }
    if sys::fs_create(b"syscall_temp") != 0 {
        ok = false;
    }

    // write: 6 calls, 3 successes (37 bytes), 3 errors.
    if sys::fs_write(b"syscall_note", 0, &NOTE) != NOTE.len() as i64 {
        ok = false;
    }
    if sys::fs_write(b"syscall_temp", 0, &TEMP_HEAD) != TEMP_HEAD.len() as i64 {
        ok = false;
    }
    if sys::fs_write(b"syscall_temp", 9, &TEMP_TAIL) != TEMP_TAIL.len() as i64 {
        ok = false;
    }
    if sys::fs_write(b"syscall_note", 100, b"x") != sys::ERR_BAD_RANGE {
        ok = false;
    }
    if sys::fs_write(b"missing", 0, b"x") != sys::ERR_NOT_FOUND {
        ok = false;
    }
    // SAFETY: The kernel checks the length before copying from the pointer,
    // so this call returns ERR_TOO_LONG without reading memory.
    let too_long = unsafe {
        sys::syscall5(
            sys::SYS_FS_WRITE,
            b"syscall_temp".as_ptr() as u64,
            12,
            0,
            TEMP_HEAD.as_ptr() as u64,
            65_537,
        )
    };
    if too_long != sys::ERR_TOO_LONG {
        ok = false;
    }

    // read: 7 calls, 5 successes (60 bytes), 2 errors including 1 fault.
    let mut buffer = [0u8; 32];
    if sys::fs_read(b"syscall_note", 0, &mut buffer) != 18
        || buffer[..18] != NOTE
    {
        ok = false;
    }
    if sys::fs_read(b"syscall_note", 0, &mut buffer) != 18
        || buffer[..18] != NOTE
    {
        ok = false;
    }
    if sys::fs_read(b"syscall_note", 11, &mut buffer[..7]) != 7
        || buffer[..7] != *b"ring 3\n"
    {
        ok = false;
    }
    if sys::fs_read(b"syscall_temp", 9, &mut buffer[..10]) != 10
        || buffer[..10] != TEMP_TAIL
    {
        ok = false;
    }
    if sys::fs_read(b"syscall_temp", 0, &mut buffer[..7]) != 7
        || buffer[..7] != *b"temp da"
    {
        ok = false;
    }
    if sys::fs_read(b"syscall_note", 19, &mut buffer) != sys::ERR_BAD_RANGE {
        ok = false;
    }
    // SAFETY: 0x10 is an unmapped user address; the kernel must reject the
    // output buffer with ERR_FAULT before writing.
    let bad_read = unsafe {
        sys::syscall5(
            sys::SYS_FS_READ,
            b"syscall_temp".as_ptr() as u64,
            12,
            0,
            0x10,
            4,
        )
    };
    if bad_read != sys::ERR_FAULT {
        ok = false;
    }

    // stat: 2 calls, 1 success, 1 not-found error.
    let mut stat = [0u64; 2];
    if sys::fs_stat(b"syscall_note", stat.as_mut_ptr()) != 0
        || stat[0] != 18
        || stat[1] != 1
    {
        ok = false;
    }
    if sys::fs_stat(b"missing", stat.as_mut_ptr()) != sys::ERR_NOT_FOUND {
        ok = false;
    }

    // list: 4 calls, 3 successes, 1 fault error.
    let mut name = zeroed_name();
    let mut size = 0u64;
    // SAFETY: 0x10 is an unmapped user address; the kernel must reject the
    // output name buffer with ERR_FAULT.
    let bad_list = unsafe {
        sys::syscall5(
            sys::SYS_FS_LIST,
            0,
            0x10,
            core::ptr::addr_of_mut!(size) as u64,
            0,
            0,
        )
    };
    if bad_list != sys::ERR_FAULT {
        ok = false;
    }
    if sys::fs_list(0, &mut name, &mut size) != 1
        || !name_matches(&name, b"boot_count")
        || size < 1
    {
        ok = false;
    }
    if sys::fs_list(1, &mut name, &mut size) != 1
        || !name_matches(&name, b"syscall_note")
        || size != 18
    {
        ok = false;
    }
    if sys::fs_list(2, &mut name, &mut size) != 1
        || !name_matches(&name, b"syscall_temp")
        || size != 19
    {
        ok = false;
    }

    // remove: 2 calls, 1 success, 1 not-found error.
    if sys::fs_remove(b"syscall_temp") != 0 {
        ok = false;
    }
    if sys::fs_remove(b"syscall_temp") != sys::ERR_NOT_FOUND {
        ok = false;
    }
    // sync: 1 call, 1 success.
    if sys::fs_sync() != 0 {
        ok = false;
    }
    if ok {
        sys::exit(EXIT_CODE)
    } else {
        sys::exit(FAIL_CODE)
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(FAIL_CODE)
}
