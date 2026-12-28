//! User-mode negative test: read an unmapped low address and expect a page
//! fault that kills this process only.

#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

fn exit(code: u64) -> ! {
    // SAFETY: The exit system call does not return.
    unsafe {
        asm!(
            "int 0x80",
            in("rax") 0u64,
            in("rdi") code,
            options(noreturn)
        );
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let pointer = 0x1000 as *const u64;
    // SAFETY: This read is the test. Address 0x1000 is not mapped, so the
    // kernel must catch the page fault and stop this process.
    let _value = unsafe { core::ptr::read_volatile(pointer) };
    exit(0xbad1)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(0xbad0)
}
