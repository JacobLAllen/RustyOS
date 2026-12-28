//! Full-screen panic screen drawn on the framebuffer.
//!
//! Both the fatal CPU exception path and the Rust panic handler draw this
//! screen before printing the final serial panic marker and halting. The
//! drawing code uses only the framebuffer, bitmap font, and console state, so
//! it works from an interrupt handler or the double-fault IST stack without
//! allocation.

use core::fmt;

use crate::console;
use crate::graphics;

const PANIC_TOP: u32 = 0x1C0B10;
const PANIC_BOTTOM: u32 = 0x110609;
const PANIC_CONSOLE_BG: u32 = 0x160A0D;
const PANIC_FG: u32 = 0xFDE8E8;
const PANIC_MUTED: u32 = 0xF2A6A6;
const PANIC_SOFT: u32 = 0xF5C2C2;
const PANIC_TITLE: u32 = 0xFFE9E9;
const PANIC_RED: u32 = 0xE5484D;
const PANIC_RED_DARK: u32 = 0x7A1F24;
const PANIC_RULE: u32 = 0xB23A3F;
const TITLE_SCALE: u32 = 5;

/// Registers and fault details shown on the fatal exception screen.
pub struct ExceptionDetails<'a> {
    pub vector: u64,
    pub name: &'a str,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub cr2: u64,
    pub rsp: u64,
    /// General-purpose registers in serial register-dump order: rax, rbx,
    /// rcx, rdx, rsi, rdi, rbp, rsp, r8..r15.
    pub registers: [u64; 16],
}

/// Result of drawing a panic screen, used for the boot marker.
pub struct PanicScreenInfo {
    pub ok: bool,
    pub width: u32,
    pub height: u32,
    pub title: bool,
    pub details: bool,
    pub registers: bool,
}

fn empty_info() -> PanicScreenInfo {
    PanicScreenInfo {
        ok: false,
        width: 0,
        height: 0,
        title: false,
        details: false,
        registers: false,
    }
}

fn margin_x(width: i32) -> i32 {
    (width / 20).max(32)
}

fn margin_y(height: i32) -> i32 {
    // Keep the console below the title, rule, and subtitle at any resolution.
    (height * 205 / 1000).max(156)
}

fn draw_frame() -> Option<(i32, i32, bool)> {
    if !graphics::is_ready() {
        return None;
    }
    let width = graphics::width() as i32;
    let height = graphics::height() as i32;
    graphics::fill_rect_vgradient(0, 0, width, height, PANIC_TOP, PANIC_BOTTOM);
    graphics::fill_rect(0, 0, width, 12, PANIC_RED);
    graphics::fill_rect(0, 12, width, 4, PANIC_RED_DARK);
    const TITLE: &str = "KERNEL PANIC";
    graphics::draw_text_centered(width / 2, 52, TITLE, TITLE_SCALE, PANIC_TITLE);
    let title_width = graphics::text_width(TITLE, TITLE_SCALE);
    let title = graphics::count_color(
        width / 2 - title_width / 2,
        52,
        title_width,
        (7 * TITLE_SCALE) as i32,
        PANIC_TITLE,
    ) > 0;
    graphics::fill_rect(width / 2 - 140, 108, 280, 2, PANIC_RULE);
    graphics::draw_text_centered(
        width / 2,
        122,
        "RustyOS custom kernel stopped safely",
        2,
        PANIC_MUTED,
    );
    Some((width, height, title))
}

fn start_console(width: u32, height: u32) -> Option<()> {
    let margin_x = margin_x(width as i32) as u32;
    let margin_y = margin_y(height as i32) as u32;
    let bottom_margin = height * 6 / 100;
    if console::configure(
        margin_x,
        margin_y,
        bottom_margin,
        PANIC_CONSOLE_BG,
        PANIC_FG,
    ) {
        Some(())
    } else {
        None
    }
}

/// Draw the panic screen for an unrecoverable CPU exception.
pub fn show_exception(details: &ExceptionDetails<'_>) -> PanicScreenInfo {
    let Some((width, height, title)) = draw_frame() else {
        return empty_info();
    };
    let width = width as u32;
    let height = height as u32;
    let Some(()) = start_console(width, height) else {
        return PanicScreenInfo {
            ok: false,
            width,
            height,
            title,
            details: false,
            registers: false,
        };
    };
    let console_x = margin_x(width as i32);
    let console_y = margin_y(height as i32);
    let console_w = width as i32 - 2 * console_x;
    let cell_h = console::CELL_HEIGHT as i32;
    console::set_fg(PANIC_SOFT);
    console::write_line("The custom kernel hit an unrecoverable CPU fault and stopped.");
    console::put_char(b'\n');
    console::set_fg(PANIC_TITLE);
    console::write_fmt(format_args!(
        "vector={} name={} error=0x{:x}",
        details.vector, details.name, details.error
    ));
    console::put_char(b'\n');
    console::set_fg(PANIC_FG);
    console::write_fmt(format_args!(
        "rip=0x{:x} cs=0x{:x} rflags=0x{:x}",
        details.rip, details.cs, details.rflags
    ));
    console::put_char(b'\n');
    console::write_fmt(format_args!(
        "cr2=0x{:x} rsp=0x{:x}",
        details.cr2, details.rsp
    ));
    console::put_char(b'\n');
    console::put_char(b'\n');
    console::set_fg(PANIC_SOFT);
    console::write_line("Registers:");
    let details_ok = graphics::count_color(console_x, console_y, console_w, 7 * cell_h, PANIC_SOFT)
        > 0
        && graphics::count_color(console_x, console_y, console_w, 7 * cell_h, PANIC_TITLE) > 0
        && graphics::count_color(console_x, console_y, console_w, 7 * cell_h, PANIC_FG) > 0;
    console::set_fg(PANIC_FG);
    let names = [
        "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12",
        "r13", "r14", "r15",
    ];
    for group in 0..4 {
        let base = group * 4;
        console::write_fmt(format_args!(
            "{}={:#x} {}={:#x} {}={:#x} {}={:#x}",
            names[base],
            details.registers[base],
            names[base + 1],
            details.registers[base + 1],
            names[base + 2],
            details.registers[base + 2],
            names[base + 3],
            details.registers[base + 3]
        ));
        console::put_char(b'\n');
    }
    let registers_ok = graphics::count_color(
        console_x,
        console_y + 7 * cell_h,
        console_w,
        4 * cell_h,
        PANIC_FG,
    ) > 0;
    console::put_char(b'\n');
    console::set_fg(PANIC_MUTED);
    console::write_line("No recovery path. Restart the VM or report this screen.");
    console::write_line("Diagnostics were also sent to the COM1 serial port.");
    let ok = title && details_ok && registers_ok;
    PanicScreenInfo {
        ok,
        width,
        height,
        title,
        details: details_ok,
        registers: registers_ok,
    }
}

/// Draw the panic screen for a Rust panic with the panic message.
pub fn show_panic(message: fmt::Arguments<'_>) -> PanicScreenInfo {
    let Some((width, height, title)) = draw_frame() else {
        return empty_info();
    };
    let width = width as u32;
    let height = height as u32;
    let Some(()) = start_console(width, height) else {
        return PanicScreenInfo {
            ok: false,
            width,
            height,
            title,
            details: false,
            registers: false,
        };
    };
    let console_x = margin_x(width as i32);
    let console_y = margin_y(height as i32);
    let console_w = width as i32 - 2 * console_x;
    let cell_h = console::CELL_HEIGHT as i32;
    console::set_fg(PANIC_SOFT);
    console::write_line("The custom kernel hit an internal error and stopped.");
    console::put_char(b'\n');
    console::set_fg(PANIC_TITLE);
    console::write_str("panic: ");
    console::write_fmt(message);
    console::put_char(b'\n');
    console::put_char(b'\n');
    let details_ok = graphics::count_color(console_x, console_y, console_w, 3 * cell_h, PANIC_SOFT)
        > 0
        && graphics::count_color(console_x, console_y, console_w, 3 * cell_h, PANIC_TITLE) > 0;
    console::set_fg(PANIC_MUTED);
    console::write_line("No recovery path. Restart the VM or report this screen.");
    console::write_line("Diagnostics were also sent to the COM1 serial port.");
    PanicScreenInfo {
        ok: title && details_ok,
        width,
        height,
        title,
        details: details_ok,
        registers: false,
    }
}
