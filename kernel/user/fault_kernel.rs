//! User-mode negative test: read a kernel address and expect a page fault
//! because supervisor pages are not accessible from ring 3.

#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

const KERNEL_ADDRESS: u64 = 0xffff_ffff_8000_0000;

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
    let pointer = KERNEL_ADDRESS as *const u64;
    // SAFETY: The read is the test. The kernel image page is supervisor-only,
    // so user access must fault.
    let _value = unsafe { core::ptr::read_volatile(pointer) };
    exit(0xbad3)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(0xbad0)
}
