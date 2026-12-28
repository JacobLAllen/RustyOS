//! User-mode negative test: execute a privileged instruction and expect a
//! general-protection fault that kills this process only.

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
    // SAFETY: This privileged instruction is the test. Ring 3 cannot disable
    // interrupts, so the kernel must catch the general-protection fault.
    unsafe {
        asm!("cli", options(nomem, nostack, preserves_flags));
    }
    exit(0xbad2)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(0xbad0)
}
