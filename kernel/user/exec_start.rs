//! Phase 8 exec test source program.
//!
//! Allocates heap and fixed mapped memory, proves that a failed exec leaves
//! the old address space intact, then execs "exec_target". On success the
//! kernel starts the new image and this program never resumes.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const FAIL_CODE: u64 = 0x81ff;
const OLD_PAGE: u64 = 0x4e00_0000;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let initial = sys::brk(0);
    if initial <= 0 {
        sys::exit(FAIL_CODE);
    }
    let grown = initial + 2 * sys::PAGE_SIZE as i64;
    if sys::brk(grown as u64) != grown {
        sys::exit(FAIL_CODE);
    }
    let heap_byte = grown as u64 - 1;
    // SAFETY: The last byte below the new break is mapped writable.
    unsafe {
        core::ptr::write_volatile(heap_byte as *mut u8, 0x5a);
    }
    if sys::mmap(OLD_PAGE, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE)
        != OLD_PAGE as i64
    {
        sys::exit(FAIL_CODE);
    }
    // SAFETY: The fixed mapping is mapped writable.
    unsafe {
        core::ptr::write_volatile(OLD_PAGE as *mut u8, 0xa5);
    }
    if sys::exec(b"missing") != sys::ERR_NOT_FOUND {
        sys::exit(FAIL_CODE);
    }
    // A failed exec must not disturb the old heap or fixed mapping.
    // SAFETY: Both addresses are still mapped after the failed exec.
    unsafe {
        if core::ptr::read_volatile(heap_byte as *const u8) != 0x5a
            || core::ptr::read_volatile(OLD_PAGE as *const u8) != 0xa5
        {
            sys::exit(FAIL_CODE);
        }
    }
    if sys::brk(0) != grown {
        sys::exit(FAIL_CODE);
    }
    let _result = sys::exec(b"exec_target");
    // A successful exec never returns to this instruction.
    sys::exit(FAIL_CODE)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(FAIL_CODE)
}
