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

/// Write one 16-bit word to an x86 I/O port.
///
/// # Safety
///
/// `port` must be a valid 16-bit I/O port for the current machine.
pub unsafe fn outw(port: u16, value: u16) {
    // SAFETY: The caller guarantees a valid x86 16-bit I/O port.
    unsafe {
        core::arch::asm!(
            "out dx, ax",
            in("dx") port,
            in("ax") value,
            options(nomem, nostack, preserves_flags)
        );
    }
}

/// Read one 16-bit word from an x86 I/O port.
///
/// # Safety
///
/// `port` must be a valid 16-bit I/O port for the current machine.
pub unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    // SAFETY: The caller guarantees a valid x86 16-bit I/O port.
    unsafe {
        core::arch::asm!(
            "in ax, dx",
            out("ax") value,
            in("dx") port,
            options(nomem, nostack, preserves_flags)
        );
    }
    value
}

/// Write one 32-bit word to an x86 I/O port.
///
/// # Safety
///
/// `port` must be a valid 16-bit I/O port for the current machine.
pub unsafe fn outl(port: u16, value: u32) {
    // SAFETY: The caller guarantees a valid x86 I/O port.
    unsafe {
        core::arch::asm!(
            "out dx, eax",
            in("dx") port,
            in("eax") value,
            options(nomem, nostack, preserves_flags)
        );
    }
}

/// Read one 32-bit word from an x86 I/O port.
///
/// # Safety
///
/// `port` must be a valid 16-bit I/O port for the current machine.
pub unsafe fn inl(port: u16) -> u32 {
    let value: u32;
    // SAFETY: The caller guarantees a valid x86 I/O port.
    unsafe {
        core::arch::asm!(
            "in eax, dx",
            out("eax") value,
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
