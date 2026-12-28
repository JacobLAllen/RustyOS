//! User-mode negative test: write to a read-only data page and expect a page
//! fault that kills this process only.

#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

#[used]
static RODATA: [u8; 8] = *b"RODATA!!";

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
    let pointer = core::ptr::addr_of!(RODATA) as *mut u8;
    // SAFETY: The write is the test. RODATA lives in a read-only user page,
    // so the kernel must catch the protection fault.
    unsafe {
        core::ptr::write_volatile(pointer, b'X');
    }
    exit(0xbad4)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(0xbad0)
}
