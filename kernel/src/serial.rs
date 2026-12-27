//! COM1 serial port output for the custom kernel bring-up.

use core::fmt;

const COM1: u16 = 0x3f8;

/// Write one byte to an x86 I/O port.
///
/// SAFETY: The caller must use a valid port for an 8-bit `out` instruction.
unsafe fn outb(port: u16, value: u8) {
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
/// SAFETY: The caller must use a valid port for an 8-bit `in` instruction.
unsafe fn inb(port: u16) -> u8 {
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

/// Initialize the COM1 UART for 8N1 output at 38400 baud.
pub fn init() {
    // SAFETY: COM1 uses the standard 0x3f8..=0x3ff UART register range on
    // x86-64 PCs and QEMU's ISA serial device.
    unsafe {
        outb(COM1 + 1, 0x00); // Disable interrupts.
        outb(COM1 + 3, 0x80); // Enable DLAB.
        outb(COM1, 0x03); // 38400 baud divisor low byte.
        outb(COM1 + 1, 0x00); // Divisor high byte.
        outb(COM1 + 3, 0x03); // 8 bits, no parity, one stop bit.
        outb(COM1 + 2, 0xc7); // Enable FIFO, clear queues.
        outb(COM1 + 4, 0x0b); // IRQs enabled, RTS/DSR set.
    }
}

fn write_byte(byte: u8) {
    // SAFETY: COM1 is initialized by `init`; the line status register at
    // COM1+5 and transmit register at COM1 are valid 8-bit UART ports.
    unsafe {
        for _ in 0..100_000 {
            if inb(COM1 + 5) & 0x20 != 0 {
                break;
            }
            core::hint::spin_loop();
        }
        outb(COM1, byte);
    }
}

/// Serial output writer. Newlines are sent as CRLF for terminal logs.
pub struct Serial;

impl fmt::Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            match byte {
                b'\n' => {
                    write_byte(b'\r');
                    write_byte(b'\n');
                }
                _ => write_byte(byte),
            }
        }
        Ok(())
    }
}
