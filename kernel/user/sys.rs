//! Shared ring-3 system call wrappers for the phase 8 test programs.
//!
//! System call ABI: `rax` carries the call number and result, and `rdi`,
//! `rsi`, and `rdx` carry up to three arguments. Vector 128 is the
//! `int 0x80` gate installed by the kernel.

#![allow(dead_code)]

use core::arch::asm;

pub const SYS_EXIT: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_YIELD: u64 = 2;
pub const SYS_SLEEP: u64 = 3;
pub const SYS_GETPID: u64 = 4;
pub const SYS_MMAP: u64 = 5;
pub const SYS_BRK: u64 = 6;
pub const SYS_UNMAP: u64 = 7;
pub const SYS_MPROTECT: u64 = 8;
pub const SYS_SPAWN: u64 = 9;
pub const SYS_EXEC: u64 = 10;
pub const SYS_WAIT: u64 = 11;

pub const ERR_FAULT: i64 = -1;
pub const ERR_TOO_LONG: i64 = -3;
pub const ERR_NO_SYSCALL: i64 = -4;
pub const ERR_INVALID: i64 = -5;
pub const ERR_NOMEM: i64 = -6;
pub const ERR_NOT_FOUND: i64 = -7;
pub const ERR_BAD_RANGE: i64 = -8;
pub const ERR_PERM: i64 = -9;

pub const PROT_READ: u64 = 1;
pub const PROT_WRITE: u64 = 2;
pub const PROT_EXEC: u64 = 4;

pub const PAGE_SIZE: u64 = 4096;
pub const MAX_BRK_PAGES: u64 = 1024;
pub const MAX_MMAP_PAGES: u64 = 1024;
pub const USER_MMAP_BASE: u64 = 0x4000_0000;
pub const USER_MMAP_LIMIT: u64 = 0x5000_0000;

#[inline(never)]
pub unsafe fn syscall(number: u64, a1: u64, a2: u64, a3: u64) -> i64 {
    let result: i64;
    // SAFETY: Vector 128 is the kernel system call gate. The kernel preserves
    // all registers except RAX, which carries the return value.
    unsafe {
        asm!(
            "int 0x80",
            inlateout("rax") (number as i64) => result,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            options(nostack)
        );
    }
    result
}

pub fn exit(code: u64) -> ! {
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

pub fn getpid() -> i64 {
    // SAFETY: The kernel validates the call and preserves all registers.
    unsafe { syscall(SYS_GETPID, 0, 0, 0) }
}

pub fn write(fd: u64, bytes: &[u8]) -> i64 {
    // SAFETY: The kernel copies the slice from this process's memory and
    // returns an error for bad pointers.
    unsafe { syscall(SYS_WRITE, fd, bytes.as_ptr() as u64, bytes.len() as u64) }
}

pub fn yield_now() -> i64 {
    // SAFETY: The kernel validates the call and preserves all registers.
    unsafe { syscall(SYS_YIELD, 0, 0, 0) }
}

pub fn sleep(ticks: u64) -> i64 {
    // SAFETY: The kernel validates the call and preserves all registers.
    unsafe { syscall(SYS_SLEEP, ticks, 0, 0) }
}

pub fn brk(address: u64) -> i64 {
    // SAFETY: The kernel validates the new break and returns an error code.
    unsafe { syscall(SYS_BRK, address, 0, 0) }
}

pub fn mmap(address: u64, length: u64, prot: u64) -> i64 {
    // SAFETY: The kernel validates the fixed hint, length, and protection.
    unsafe { syscall(SYS_MMAP, address, length, prot) }
}

pub fn unmap(address: u64, length: u64) -> i64 {
    // SAFETY: The kernel validates the range and frees mapped pages.
    unsafe { syscall(SYS_UNMAP, address, length, 0) }
}

pub fn mprotect(address: u64, length: u64, prot: u64) -> i64 {
    // SAFETY: The kernel validates the range and protection.
    unsafe { syscall(SYS_MPROTECT, address, length, prot) }
}

pub fn spawn(name: &[u8]) -> i64 {
    // SAFETY: The kernel copies the name from this process and returns a PID
    // or an error code.
    unsafe { syscall(SYS_SPAWN, name.as_ptr() as u64, name.len() as u64, 0) }
}

pub fn exec(name: &[u8]) -> i64 {
    // SAFETY: On success this call replaces the current image and returns to
    // the new program entry, never to this instruction.
    unsafe { syscall(SYS_EXEC, name.as_ptr() as u64, name.len() as u64, 0) }
}

pub fn wait(pid: u64, status: *mut u64) -> i64 {
    // SAFETY: The kernel checks that `status` is a writable user address when
    // it is nonzero.
    unsafe { syscall(SYS_WAIT, pid, status as u64, 0) }
}
