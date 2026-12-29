//! Phase 8 exec target program.
//!
//! Runs after exec replaces exec_start or spawn_exec_child. The old fixed
//! mapping must be gone and the new mmap must be zero-filled, proving that
//! exec used a fresh address space and memory layout.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const EXIT_CODE: u64 = 0x810d;
const FAIL_CODE: u64 = 0x81fe;
const MESSAGE: &[u8] = b"exec ok\n";
const OLD_PAGE: u64 = 0x4e00_0000;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let initial = sys::brk(0);
    if initial <= 0x400000 || initial as u64 & (sys::PAGE_SIZE - 1) != 0 {
        sys::exit(FAIL_CODE);
    }
    let page = sys::mmap(OLD_PAGE, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE);
    if page != OLD_PAGE as i64 {
        sys::exit(FAIL_CODE);
    }
    // SAFETY: The fixed mapping is fresh and writable, and it must be zeroed.
    unsafe {
        let pointer = OLD_PAGE as *const u8;
        if core::ptr::read_volatile(pointer) != 0 {
            sys::exit(FAIL_CODE);
        }
        core::ptr::write_volatile(OLD_PAGE as *mut u8, 0x3c);
        if core::ptr::read_volatile(pointer) != 0x3c {
            sys::exit(FAIL_CODE);
        }
    }
    if sys::write(1, MESSAGE) != MESSAGE.len() as i64 {
        sys::exit(FAIL_CODE);
    }
    sys::exit(EXIT_CODE)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(FAIL_CODE)
}
