//! Phase 8 negative test: mmap a writable page, mprotect it read-only, then
//! write it. The write must page fault with the present and write bits set.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const FAIL_CODE: u64 = 0xbad6;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let page = sys::mmap(0, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE);
    if page <= 0 {
        sys::exit(FAIL_CODE);
    }
    let address = page as u64;
    // SAFETY: The page is mapped writable before mprotect.
    unsafe {
        core::ptr::write_volatile(address as *mut u8, 0x42);
    }
    if sys::mprotect(address, sys::PAGE_SIZE, sys::PROT_READ) != 0 {
        sys::exit(FAIL_CODE);
    }
    // SAFETY: This write is the test. The page is now read-only, so the kernel
    // must catch the protection page fault and stop this process only.
    unsafe {
        core::ptr::write_volatile(address as *mut u8, 0x43);
    }
    sys::exit(FAIL_CODE)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(FAIL_CODE)
}
