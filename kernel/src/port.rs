//! x86-64 port I/O helpers shared by serial and interrupt hardware setup.

/// Write one byte to an x86 I/O port.
///
/// # Safety
///
/// `port` must be a valid 8-bit I/O port for the current machine.
pub unsafe fn outb(port: u16, value: u8) {
    // SAFETY: The caller guarantees a valid x86 8-bit I/O port.
    unsafe {
        core::arch::asm!(
            "out dx, al",
            in("dx") port,
            in("al") value,
            options(nomem, nostack, preserves_flags)
        );
    }
}

/// Read one byte from an x86 I/O port.
///
/// # Safety
///
/// `port` must be a valid 8-bit I/O port for the current machine.
pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    // SAFETY: The caller guarantees a valid x86 8-bit I/O port.
    unsafe {
        core::arch::asm!(
            "in al, dx",
            out("al") value,
            in("dx") port,
            options(nomem, nostack, preserves_flags)
        );
    }
    value
}

/// Short delay after slow legacy I/O writes.
pub fn io_wait() {
    // SAFETY: Port 0x80 is the standard POST port used for ISA I/O delays.
    unsafe {
        outb(0x80, 0);
    }
}
