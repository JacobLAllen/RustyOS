//! Ring-3 self-test program for the RustyOS custom kernel.
//!
//! It checks the small system call interface, reads and writes its own data
//! and BSS segments, uses the user stack, and exits with 0x700d on success.

#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

const SYS_EXIT: u64 = 0;
const SYS_WRITE: u64 = 1;
const SYS_YIELD: u64 = 2;
const SYS_SLEEP: u64 = 3;
const SYS_GETPID: u64 = 4;

const ERR_FAULT: i64 = -1;
const ERR_BAD_FD: i64 = -2;
const ERR_TOO_LONG: i64 = -3;
const ERR_NO_SYSCALL: i64 = -4;

const MESSAGE: [u8; 18] = *b"hello from ring 3\n";
const EXIT_CODE: u64 = 0x700d;
const FAIL_CODE: u64 = 0x70ff;

static mut DATA_VALUE: u32 = 11;
static mut BSS_VALUE: [u8; 16] = [0; 16];

#[inline(never)]
unsafe fn syscall(number: u64, a1: u64, a2: u64, a3: u64) -> i64 {
    let result: i64;
    // SAFETY: Vector 128 is the kernel system call gate. The kernel preserves
    // all registers except RAX, which carries the return value.
    asm!(
        "int 0x80",
        inlateout("rax") (number as i64) => result,
        in("rdi") a1,
        in("rsi") a2,
        in("rdx") a3,
        options(nostack)
    );
    result
}

fn exit(code: u64) -> ! {
    // SAFETY: The exit system call does not return to the caller.
    unsafe {
        asm!(
            "int 0x80",
            in("rax") SYS_EXIT,
            in("rdi") code,
            options(noreturn)
        );
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut ok = true;
    // SAFETY: The kernel validates every user pointer and returns an error
    // instead of faulting. The pointers below point to mapped user pages
    // except for the deliberate bad pointer test at 0x1000.
    unsafe {
        let pid = syscall(SYS_GETPID, 0, 0, 0);
        if pid <= 0 {
            ok = false;
        }
        let written = syscall(SYS_WRITE, 1, MESSAGE.as_ptr() as u64, MESSAGE.len() as u64);
        if written != MESSAGE.len() as i64 {
            ok = false;
        }
        let bad_pointer = syscall(SYS_WRITE, 1, 0x1000, 4);
        if bad_pointer != ERR_FAULT {
            ok = false;
        }
        let bad_fd = syscall(SYS_WRITE, 9, MESSAGE.as_ptr() as u64, 4);
        if bad_fd != ERR_BAD_FD {
            ok = false;
        }
        let zero_length = syscall(SYS_WRITE, 1, 0, 0);
        if zero_length != 0 {
            ok = false;
        }
        let too_long = syscall(SYS_WRITE, 1, MESSAGE.as_ptr() as u64, 300);
        if too_long != ERR_TOO_LONG {
            ok = false;
        }
        let unknown = syscall(99, 0, 0, 0);
        if unknown != ERR_NO_SYSCALL {
            ok = false;
        }
        if syscall(SYS_YIELD, 0, 0, 0) != 0 {
            ok = false;
        }
        if syscall(SYS_SLEEP, 2, 0, 0) != 0 {
            ok = false;
        }

        // Touch initialized data and zeroed BSS to prove both mappings work.
        let data = core::ptr::addr_of_mut!(DATA_VALUE);
        core::ptr::write_volatile(data, 0x1234_5678);
        if core::ptr::read_volatile(core::ptr::addr_of!(DATA_VALUE)) != 0x1234_5678 {
            ok = false;
        }
        let bss = core::ptr::addr_of_mut!(BSS_VALUE) as *mut u8;
        let mut index = 0usize;
        let mut sum = 0u32;
        while index < 16 {
            if core::ptr::read_volatile(bss.add(index)) != 0 {
                ok = false;
            }
            core::ptr::write_volatile(bss.add(index), (index as u8).wrapping_add(1));
            sum += core::ptr::read_volatile(bss.add(index)) as u32;
            index += 1;
        }
        if sum != 136 {
            ok = false;
        }

        // Use a local array on the user stack.
        let mut local = [0u8; 48];
        let local_ptr = local.as_mut_ptr();
        let mut slot = 0usize;
        while slot < 48 {
            core::ptr::write_volatile(local_ptr.add(slot), slot as u8);
            slot += 1;
        }
        if core::ptr::read_volatile(local_ptr.add(47)) != 47 {
            ok = false;
        }
    }
    if ok {
        exit(EXIT_CODE)
    } else {
        exit(FAIL_CODE)
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(FAIL_CODE)
}
