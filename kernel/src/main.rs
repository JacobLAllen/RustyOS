//! RustyOS custom kernel bring-up.
//!
//! This is a separate experimental kernel loaded by Limine using the Limine
//! boot protocol. It initializes the COM1 serial port, checks the base
//! revision tag, reads the bootloader, framebuffer, memory map, and HHDM
//! responses, prints startup markers to serial, and halts. It does not
//! replace the working Linux-based RustyOS image.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

mod limine;
mod serial;

use core::fmt::Write as _;
use core::panic::PanicInfo;

use serial::Serial;

const MAX_STRING_BYTES: usize = 128;

macro_rules! kprintln {
    ($($arg:tt)*) => {{
        let _ = core::writeln!(Serial, $($arg)*);
    }};
}

fn write_cstr(writer: &mut Serial, pointer: *const u8) {
    if pointer.is_null() {
        let _ = writer.write_str("<null>");
        return;
    }
    for index in 0..MAX_STRING_BYTES {
        // SAFETY: Limine response strings are NUL-terminated ASCII strings in
        // mapped bootloader-reclaimable memory; we read at most 128 bytes.
        let byte = unsafe { core::ptr::read_volatile(pointer.add(index)) };
        if byte == 0 {
            break;
        }
        let ch = if (0x20..=0x7e).contains(&byte) {
            byte as char
        } else {
            '?'
        };
        let _ = writer.write_char(ch);
    }
}

fn cstr_nonempty(pointer: *const u8) -> bool {
    if pointer.is_null() {
        return false;
    }
    // SAFETY: Limine response strings are NUL-terminated in mapped memory.
    unsafe { core::ptr::read_volatile(pointer) != 0 }
}

fn cstr_equals(pointer: *const u8, expected: &[u8]) -> bool {
    if pointer.is_null() {
        return false;
    }
    for (index, &want) in expected.iter().enumerate() {
        // SAFETY: The string is NUL-terminated in mapped memory. `expected`
        // is a short ASCII literal; reading past it stops at the NUL check.
        let byte = unsafe { core::ptr::read_volatile(pointer.add(index)) };
        if byte != want {
            return false;
        }
    }
    // SAFETY: The NUL byte after the expected prefix is within the string.
    unsafe { core::ptr::read_volatile(pointer.add(expected.len())) == 0 }
}

fn check_base_revision() -> bool {
    let ok = limine::base_revision_supported();
    kprintln!(
        "RUSTYOS_KERNEL_BASE_REVISION requested={} ok={}",
        limine::REQUESTED_BASE_REVISION,
        ok
    );
    ok
}

fn check_bootloader() -> bool {
    let (name, version) = match limine::bootloader_strings() {
        Ok(strings) => strings,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_BOOTLOADER ok=false reason={reason}");
            return false;
        }
    };
    let ok = cstr_equals(name, b"Limine") && cstr_nonempty(version);
    let mut writer = Serial;
    let _ = writer.write_str(if ok {
        "RUSTYOS_KERNEL_BOOTLOADER ok=true name="
    } else {
        "RUSTYOS_KERNEL_BOOTLOADER ok=false name="
    });
    write_cstr(&mut writer, name);
    let _ = writer.write_str(" version=");
    write_cstr(&mut writer, version);
    let _ = writer.write_char('\n');
    ok
}

fn check_framebuffer() -> bool {
    let info = match limine::framebuffer_info() {
        Ok(info) => info,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_FRAMEBUFFER ok=false reason={reason}");
            return false;
        }
    };
    let ok = !info.address.is_null()
        && info.count >= 1
        && info.width > 0
        && info.height > 0
        && info.pitch > 0
        && info.bpp >= 24;
    kprintln!(
        "RUSTYOS_KERNEL_FRAMEBUFFER ok={} count={} width={} height={} bpp={} pitch={}",
        ok,
        info.count,
        info.width,
        info.height,
        info.bpp,
        info.pitch
    );
    ok
}

fn check_memmap() -> bool {
    let summary = match limine::memmap_summary() {
        Ok(summary) => summary,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_MEMMAP ok=false reason={reason}");
            return false;
        }
    };
    let ok = summary.usable_bytes > 0;
    kprintln!(
        "RUSTYOS_KERNEL_MEMMAP ok={} entries={} usable_bytes={}",
        ok,
        summary.entries,
        summary.usable_bytes
    );
    ok
}

fn check_hhdm() -> bool {
    let offset = match limine::hhdm_offset() {
        Ok(offset) => offset,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_HHDM ok=false reason={reason}");
            return false;
        }
    };
    let ok = offset != 0;
    kprintln!("RUSTYOS_KERNEL_HHDM ok={} offset=0x{:x}", ok, offset);
    ok
}

fn halt() -> ! {
    kprintln!("RUSTYOS_KERNEL_HALT");
    loop {
        // SAFETY: `hlt` is a privileged ring-0 instruction and is safe here
        // after boot handoff. The kernel has no interrupts set up yet, so this
        // stops the CPU until QEMU is terminated by the test harness.
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack, preserves_flags));
        }
    }
}

fn kernel_main() -> ! {
    serial::init();
    kprintln!("RUSTYOS_KERNEL_START");
    let base_ok = check_base_revision();
    let bootloader_ok = check_bootloader();
    let framebuffer_ok = check_framebuffer();
    let memmap_ok = check_memmap();
    let hhdm_ok = check_hhdm();
    let ok = base_ok && bootloader_ok && framebuffer_ok && memmap_ok && hhdm_ok;
    kprintln!("RUSTYOS_KERNEL_BOOT ok={}", ok);
    halt();
}

/// Limine enters this symbol with a valid bootloader stack and `rsp` aligned
/// for a normal System V call.
///
/// SAFETY: Limine guarantees the machine state documented by the Limine boot
/// protocol (x86-64, ring 0, interrupts disabled, valid stack).
#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start() -> ! {
    kernel_main()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    kprintln!("RUSTYOS_KERNEL_PANIC {}", info.message());
    loop {
        // SAFETY: Stop the CPU after an unrecoverable kernel panic.
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack, preserves_flags));
        }
    }
}
