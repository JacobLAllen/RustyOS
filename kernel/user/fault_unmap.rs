//! Phase 8 negative test: mmap a page, unmap it, then read it. The read must
//! page fault because unmap removed the user mapping.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const FAIL_CODE: u64 = 0xbad5;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let page = sys::mmap(0, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE);
    if page <= 0 || sys::unmap(page as u64, sys::PAGE_SIZE) != 0 {
        sys::exit(FAIL_CODE);
    }
    let pointer = page as u64 as *const u8;
    // SAFETY: This read is the test. The page was just unmapped, so the kernel
    // must catch the page fault and stop this process only.
    let _value = unsafe { core::ptr::read_volatile(pointer) };
    sys::exit(FAIL_CODE)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(FAIL_CODE)
}
