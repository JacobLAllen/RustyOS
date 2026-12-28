//! Phase 8 child program: yields once and exits with 0x8201.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const EXIT_CODE: u64 = 0x8201;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    if sys::getpid() <= 0 {
        sys::exit(0x82ff);
    }
    let _ = sys::yield_now();
    sys::exit(EXIT_CODE)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(0x82ff)
}
