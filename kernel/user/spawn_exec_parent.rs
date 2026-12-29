//! Phase 8 spawn-exec regression parent program.
//!
//! Spawns a child that builds old mappings and calls exec, blocks in wait for
//! the child, checks the exec target exit status, confirms the child is reaped,
//! and exits with 0x8b0e.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const EXIT_CODE: u64 = 0x8b0e;
const FAIL_CODE: u64 = 0x8bff;
const CHILD_STATUS: u64 = 0x810d;
const MESSAGE: &[u8] = b"spawn exec ok\n";

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut ok = true;
    let own_pid = sys::getpid();
    if own_pid <= 0 {
        sys::exit(FAIL_CODE);
    }
    let child = sys::spawn(b"spawn_exec_child");
    if child <= 0 || child == own_pid {
        sys::exit(FAIL_CODE);
    }
    let mut status: u64 = 0;
    let status_pointer = &mut status as *mut u64;
    if sys::wait(child as u64, status_pointer) != child || status != CHILD_STATUS {
        ok = false;
    }
    if sys::wait(child as u64, status_pointer) != sys::ERR_NOT_FOUND {
        ok = false;
    }
    if sys::write(1, MESSAGE) != MESSAGE.len() as i64 {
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
