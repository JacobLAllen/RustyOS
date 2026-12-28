//! Phase 8 spawn and wait test parent program.
//!
//! Spawns two child ELF files, checks spawn and wait errors, blocks in wait
//! for a slow child, reaps both children, and checks both exit statuses.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const EXIT_CODE: u64 = 0x8a5e;
const FAIL_CODE: u64 = 0x8aff;
const SLOW_STATUS: u64 = 0x8202;
const FAST_STATUS: u64 = 0x8201;
const MESSAGE: &[u8] = b"spawn wait ok\n";

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut ok = true;
    let own_pid = sys::getpid();
    if own_pid <= 0 {
        sys::exit(FAIL_CODE);
    }
    if sys::spawn(b"missing") != sys::ERR_NOT_FOUND {
        ok = false;
    }
    if sys::spawn(b"") != sys::ERR_INVALID {
        ok = false;
    }
    let slow = sys::spawn(b"wait_slow");
    let fast = sys::spawn(b"wait_child");
    if slow <= 0 || fast <= 0 || slow == fast {
        sys::exit(FAIL_CODE);
    }
    let mut status: u64 = 0;
    let status_pointer = &mut status as *mut u64;

    // A bad status pointer fails before the child is reaped.
    if sys::wait(slow as u64, 0x1000 as *mut u64) != sys::ERR_FAULT {
        ok = false;
    }
    if sys::wait(9999, status_pointer) != sys::ERR_NOT_FOUND {
        ok = false;
    }
    if sys::wait(own_pid as u64, status_pointer) != sys::ERR_NOT_FOUND {
        ok = false;
    }
    if sys::wait(slow as u64, status_pointer) != slow || status != SLOW_STATUS {
        ok = false;
    }
    status = 0;
    if sys::wait(fast as u64, status_pointer) != fast || status != FAST_STATUS {
        ok = false;
    }
    if sys::wait(slow as u64, status_pointer) != sys::ERR_NOT_FOUND {
        ok = false;
    }
    // Leave one unwaited child. The kernel must reap it when this parent exits.
    let orphan = sys::spawn(b"wait_child");
    if orphan <= 0 || orphan == slow || orphan == fast {
        ok = false;
    }
    if sys::spawn(b"missing") != sys::ERR_NOT_FOUND {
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
