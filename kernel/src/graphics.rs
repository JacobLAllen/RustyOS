//! Framebuffer graphics primitives for the custom kernel.
//!
//! The display is initialized from the Limine framebuffer response after the
//! kernel switches to its own page tables. Every framebuffer page must be
//! mapped writable non-executable through the HHDM. Pixels are packed from
//! 8-bit RGB channels using the bootloader-reported channel sizes and shifts.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::font;
use crate::limine::FramebufferInfo;
use crate::paging::PageTables;

/// Background color used by the text console.
pub const CONSOLE_BG: u32 = 0x081522;

const PAGE_SIZE: u64 = 4096;
const MAX_DIMENSION: u64 = 16384;

static READY: AtomicBool = AtomicBool::new(false);
static ADDRESS: AtomicU64 = AtomicU64::new(0);
static WIDTH: AtomicU32 = AtomicU32::new(0);
static HEIGHT: AtomicU32 = AtomicU32::new(0);
static PITCH: AtomicU64 = AtomicU64::new(0);
static BYTES_PER_PIXEL: AtomicU32 = AtomicU32::new(0);
static PACK_RED: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
static PACK_GREEN: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];
static PACK_BLUE: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];

/// Validated display geometry and pixel format reported after initialization.
pub struct DisplayInfo {
    pub width: u32,
    pub height: u32,
    pub bpp: u16,
    pub pitch: u64,
    pub bytes: u64,
    pub address: u64,
    pub pages: u64,
    pub memory_model: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
    pub readback: bool,
}

fn channel_mask(size: u8, shift: u8) -> Result<u32, &'static str> {
    if size == 0 || size > 8 || shift >= 32 {
        return Err("bad-channel");
    }
    let base = (1u32 << size) - 1;
    base.checked_shl(u32::from(shift))
        .filter(|mask| *mask != 0)
        .ok_or("bad-channel")
}

fn fill_pack_table(table: &[AtomicU32; 256], size: u8, shift: u8) {
    let max = ((1u32 << size) - 1) as u64;
    for value in 0u32..=255 {
        let scaled = ((u64::from(value) * max + 127) / 255) as u32;
        table[value as usize].store(scaled << u32::from(shift), Ordering::Relaxed);
    }
}

fn verify_mapping(
    info: &FramebufferInfo,
    tables: &PageTables,
    bytes: u64,
) -> Result<u64, &'static str> {
    let address = info.address as u64;
    let start = address & !(PAGE_SIZE - 1);
    let raw_end = address.checked_add(bytes).ok_or("size-overflow")?;
    let end = raw_end.checked_add(PAGE_SIZE - 1).ok_or("size-overflow")? & !(PAGE_SIZE - 1);
    let pages = (end - start) / PAGE_SIZE;
    let mut previous_physical = 0u64;
    for index in 0..pages {
        let virtual_address = start + index * PAGE_SIZE;
        let leaf = tables
            .leaf_info(virtual_address)
            .ok_or("framebuffer-not-mapped")?;
        if !leaf.writable() {
            return Err("framebuffer-not-writable");
        }
        if !leaf.non_executable() {
            return Err("framebuffer-not-nx");
        }
        let physical = leaf.physical & !(PAGE_SIZE - 1);
        if index > 0 && physical != previous_physical + PAGE_SIZE {
            return Err("framebuffer-not-contiguous");
        }
        previous_physical = physical;
    }
    Ok(pages)
}

/// True when the display has been initialized and is ready for drawing.
pub fn is_ready() -> bool {
    READY.load(Ordering::Acquire)
}

/// Display width in pixels.
pub fn width() -> u32 {
    WIDTH.load(Ordering::Relaxed)
}

/// Display height in pixels.
pub fn height() -> u32 {
    HEIGHT.load(Ordering::Relaxed)
}

/// Validate the Limine framebuffer, verify its page mappings, configure the
/// pixel format, and check a pixel readback.
pub fn init(info: &FramebufferInfo, tables: &PageTables) -> Result<DisplayInfo, &'static str> {
    if READY.load(Ordering::Acquire) {
        return Err("already-initialized");
    }
    let address = info.address as u64;
    if address == 0 {
        return Err("null-framebuffer");
    }
    if info.bpp != 24 && info.bpp != 32 {
        return Err("unsupported-bpp");
    }
    if info.memory_model != 1 {
        return Err("unsupported-memory-model");
    }
    if info.width < 640
        || info.height < 480
        || info.width > MAX_DIMENSION
        || info.height > MAX_DIMENSION
    {
        return Err("bad-geometry");
    }
    let bytes_per_pixel = u64::from(info.bpp / 8);
    let minimum_pitch = info
        .width
        .checked_mul(bytes_per_pixel)
        .ok_or("size-overflow")?;
    if info.pitch < minimum_pitch {
        return Err("bad-pitch");
    }
    let bytes = info.pitch.checked_mul(info.height).ok_or("size-overflow")?;
    address.checked_add(bytes).ok_or("size-overflow")?;

    let red_mask = channel_mask(info.red_size, info.red_shift)?;
    let green_mask = channel_mask(info.green_size, info.green_shift)?;
    let blue_mask = channel_mask(info.blue_size, info.blue_shift)?;
    if red_mask & green_mask != 0 || red_mask & blue_mask != 0 || green_mask & blue_mask != 0 {
        return Err("overlapping-channels");
    }
    let pixel_mask = if info.bpp == 32 {
        u32::MAX
    } else {
        0x00ff_ffff
    };
    if (red_mask | green_mask | blue_mask) & !pixel_mask != 0 {
        return Err("channel-out-of-range");
    }
    for (size, shift) in [
        (info.red_size, info.red_shift),
        (info.green_size, info.green_shift),
        (info.blue_size, info.blue_shift),
    ] {
        if u16::from(size) + u16::from(shift) > info.bpp {
            return Err("channel-out-of-range");
        }
    }

    let pages = verify_mapping(info, tables, bytes)?;

    fill_pack_table(&PACK_RED, info.red_size, info.red_shift);
    fill_pack_table(&PACK_GREEN, info.green_size, info.green_shift);
    fill_pack_table(&PACK_BLUE, info.blue_size, info.blue_shift);
    ADDRESS.store(address, Ordering::SeqCst);
    WIDTH.store(info.width as u32, Ordering::SeqCst);
    HEIGHT.store(info.height as u32, Ordering::SeqCst);
    PITCH.store(info.pitch, Ordering::SeqCst);
    BYTES_PER_PIXEL.store(bytes_per_pixel as u32, Ordering::SeqCst);
    if !test_readback(info.width as u32, info.height as u32) {
        ADDRESS.store(0, Ordering::SeqCst);
        WIDTH.store(0, Ordering::SeqCst);
        HEIGHT.store(0, Ordering::SeqCst);
        PITCH.store(0, Ordering::SeqCst);
        BYTES_PER_PIXEL.store(0, Ordering::SeqCst);
        return Err("readback-failed");
    }
    READY.store(true, Ordering::Release);
    Ok(DisplayInfo {
        width: info.width as u32,
        height: info.height as u32,
        bpp: info.bpp,
        pitch: info.pitch,
        bytes,
        address,
        pages,
        memory_model: info.memory_model,
        red_size: info.red_size,
        red_shift: info.red_shift,
        green_size: info.green_size,
        green_shift: info.green_shift,
        blue_size: info.blue_size,
        blue_shift: info.blue_shift,
        readback: true,
    })
}

fn split_rgb(rgb: u32) -> (u8, u8, u8) {
    (
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    )
}

/// Pack one 0xRRGGBB color into the display pixel format.
pub fn pack_rgb(rgb: u32) -> u32 {
    let (red, green, blue) = split_rgb(rgb);
    PACK_RED[red as usize].load(Ordering::Relaxed)
        | PACK_GREEN[green as usize].load(Ordering::Relaxed)
        | PACK_BLUE[blue as usize].load(Ordering::Relaxed)
}

fn pixel_offset(x: u32, y: u32) -> Option<usize> {
    if x >= WIDTH.load(Ordering::Relaxed) || y >= HEIGHT.load(Ordering::Relaxed) {
        return None;
    }
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed) as usize;
    Some(y as usize * stride + x as usize * bytes_per_pixel)
}

/// Write one packed pixel at a byte offset inside the framebuffer.
///
/// # Safety
///
/// `offset` must address a complete pixel inside the validated framebuffer.
unsafe fn write_at(base: *mut u8, bytes_per_pixel: u32, offset: usize, value: u32) {
    if bytes_per_pixel == 4 {
        // SAFETY: The caller guarantees a valid 4-byte pixel slot.
        unsafe {
            core::ptr::write(base.add(offset).cast::<u32>(), value);
        }
    } else {
        // SAFETY: The caller guarantees a valid 3-byte pixel slot.
        unsafe {
            core::ptr::write(base.add(offset), (value & 0xff) as u8);
            core::ptr::write(base.add(offset + 1), ((value >> 8) & 0xff) as u8);
            core::ptr::write(base.add(offset + 2), ((value >> 16) & 0xff) as u8);
        }
    }
}

fn read_pixel_volatile(x: u32, y: u32) -> Option<u32> {
    let offset = pixel_offset(x, y)?;
    let base = ADDRESS.load(Ordering::Relaxed) as *const u8;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    // SAFETY: `pixel_offset` bounds-checks the pixel and the framebuffer was
    // validated page by page during initialization.
    unsafe {
        if bytes_per_pixel == 4 {
            Some(core::ptr::read_volatile(base.add(offset).cast::<u32>()))
        } else {
            let low = u32::from(core::ptr::read_volatile(base.add(offset)));
            let mid = u32::from(core::ptr::read_volatile(base.add(offset + 1)));
            let high = u32::from(core::ptr::read_volatile(base.add(offset + 2)));
            Some(low | (mid << 8) | (high << 16))
        }
    }
}

fn write_pixel_volatile(x: u32, y: u32, value: u32) -> bool {
    let Some(offset) = pixel_offset(x, y) else {
        return false;
    };
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    // SAFETY: `pixel_offset` bounds-checks the pixel and the framebuffer was
    // validated page by page during initialization.
    unsafe {
        if bytes_per_pixel == 4 {
            core::ptr::write_volatile(base.add(offset).cast::<u32>(), value);
        } else {
            core::ptr::write_volatile(base.add(offset), (value & 0xff) as u8);
            core::ptr::write_volatile(base.add(offset + 1), ((value >> 8) & 0xff) as u8);
            core::ptr::write_volatile(base.add(offset + 2), ((value >> 16) & 0xff) as u8);
        }
    }
    true
}

fn test_readback(width: u32, height: u32) -> bool {
    let points = [
        (0u32, 0u32),
        (width - 1, 0),
        (width / 2, height / 2),
        (width - 1, height - 1),
    ];
    let colors = [0x123456u32, 0xabcdef, 0x00ff80, 0xfedcba];
    let mut ok = true;
    for (index, &(x, y)) in points.iter().enumerate() {
        let Some(original) = read_pixel_volatile(x, y) else {
            return false;
        };
        let expected = pack_rgb(colors[index]);
        if !write_pixel_volatile(x, y, expected) {
            return false;
        }
        let readback = read_pixel_volatile(x, y);
        if readback != Some(expected) {
            ok = false;
        }
        write_pixel_volatile(x, y, original);
    }
    ok
}

/// True when the pixel at `(x, y)` matches the given 0xRRGGBB color.
pub fn pixel_matches(x: i32, y: i32, rgb: u32) -> bool {
    if x < 0 || y < 0 {
        return false;
    }
    read_pixel_volatile(x as u32, y as u32) == Some(pack_rgb(rgb))
}

/// Count pixels equal to the given 0xRRGGBB color inside a rectangle.
pub fn count_color(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> u32 {
    if !is_ready() || w <= 0 || h <= 0 {
        return 0;
    }
    let screen_w = WIDTH.load(Ordering::Relaxed) as i32;
    let screen_h = HEIGHT.load(Ordering::Relaxed) as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = x.saturating_add(w).min(screen_w);
    let y1 = y.saturating_add(h).min(screen_h);
    let expected = pack_rgb(rgb);
    let mut count = 0u32;
    for py in y0..y1 {
        for px in x0..x1 {
            if read_pixel_volatile(px as u32, py as u32) == Some(expected) {
                count += 1;
            }
        }
    }
    count
}

fn lerp8(start: u8, end: u8, t: u8) -> u8 {
    let start = i32::from(start);
    let end = i32::from(end);
    let value = start + ((end - start) * i32::from(t)) / 255;
    value.clamp(0, 255) as u8
}

fn lerp_rgb(top: u32, bottom: u32, t: u8) -> u32 {
    let (tr, tg, tb) = split_rgb(top);
    let (br, bg, bb) = split_rgb(bottom);
    (u32::from(lerp8(tr, br, t)) << 16)
        | (u32::from(lerp8(tg, bg, t)) << 8)
        | u32::from(lerp8(tb, bb, t))
}

/// Fill a clipped rectangle with one solid color.
pub fn fill_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) {
    if !is_ready() || w <= 0 || h <= 0 {
        return;
    }
    let screen_w = WIDTH.load(Ordering::Relaxed) as i32;
    let screen_h = HEIGHT.load(Ordering::Relaxed) as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = x.saturating_add(w).min(screen_w);
    let y1 = y.saturating_add(h).min(screen_h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let value = pack_rgb(rgb);
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    for py in y0..y1 {
        let row = py as usize * stride;
        for px in x0..x1 {
            let offset = row + px as usize * bytes_per_pixel as usize;
            // SAFETY: The clipped coordinates stay inside the validated
            // framebuffer, so each offset is a complete pixel slot.
            unsafe {
                write_at(base, bytes_per_pixel, offset, value);
            }
        }
    }
}

/// Fill a clipped rectangle with a vertical color gradient.
pub fn fill_rect_vgradient(x: i32, y: i32, w: i32, h: i32, top: u32, bottom: u32) {
    if !is_ready() || w <= 0 || h <= 0 {
        return;
    }
    let screen_w = WIDTH.load(Ordering::Relaxed) as i32;
    let screen_h = HEIGHT.load(Ordering::Relaxed) as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = x.saturating_add(w).min(screen_w);
    let y1 = y.saturating_add(h).min(screen_h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    for py in y0..y1 {
        let t = if h > 1 {
            (((py - y) * 255) / (h - 1)).clamp(0, 255) as u8
        } else {
            0
        };
        let value = pack_rgb(lerp_rgb(top, bottom, t));
        let row = py as usize * stride;
        for px in x0..x1 {
            let offset = row + px as usize * bytes_per_pixel as usize;
            // SAFETY: Clipped coordinates stay inside the framebuffer.
            unsafe {
                write_at(base, bytes_per_pixel, offset, value);
            }
        }
    }
}

fn inside_rounded(lx: i64, ly: i64, w: i64, h: i64, radius: i64) -> bool {
    if radius <= 0 {
        return true;
    }
    let dx = if lx < radius {
        2 * radius - 2 * lx - 1
    } else if lx >= w - radius {
        2 * (lx - (w - radius)) + 1
    } else {
        0
    };
    let dy = if ly < radius {
        2 * radius - 2 * ly - 1
    } else if ly >= h - radius {
        2 * (ly - (h - radius)) + 1
    } else {
        0
    };
    if dx == 0 || dy == 0 {
        return true;
    }
    dx * dx + dy * dy <= (2 * radius) * (2 * radius)
}

/// Fill a clipped rounded rectangle with a vertical color gradient.
pub fn fill_rounded_rect_vgradient(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    top: u32,
    bottom: u32,
) {
    if !is_ready() || w <= 0 || h <= 0 {
        return;
    }
    let screen_w = WIDTH.load(Ordering::Relaxed) as i32;
    let screen_h = HEIGHT.load(Ordering::Relaxed) as i32;
    let radius = i64::from(radius.clamp(0, w.min(h) / 2));
    let width = i64::from(w);
    let height = i64::from(h);
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    for ly in 0..h {
        let py = y + ly;
        if py < 0 || py >= screen_h {
            continue;
        }
        let t = if h > 1 {
            ((ly * 255) / (h - 1)).clamp(0, 255) as u8
        } else {
            0
        };
        let value = pack_rgb(lerp_rgb(top, bottom, t));
        for lx in 0..w {
            let px = x + lx;
            if px < 0 || px >= screen_w {
                continue;
            }
            if !inside_rounded(i64::from(lx), i64::from(ly), width, height, radius) {
                continue;
            }
            let offset = py as usize * stride + px as usize * bytes_per_pixel as usize;
            // SAFETY: Bounds were checked against the current display.
            unsafe {
                write_at(base, bytes_per_pixel, offset, value);
            }
        }
    }
}

/// Fill a clipped rounded rectangle with a horizontal color gradient.
pub fn fill_rounded_rect_hgradient(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    left: u32,
    right: u32,
) {
    if !is_ready() || w <= 0 || h <= 0 {
        return;
    }
    let screen_w = WIDTH.load(Ordering::Relaxed) as i32;
    let screen_h = HEIGHT.load(Ordering::Relaxed) as i32;
    let radius = i64::from(radius.clamp(0, w.min(h) / 2));
    let width = i64::from(w);
    let height = i64::from(h);
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    for ly in 0..h {
        let py = y + ly;
        if py < 0 || py >= screen_h {
            continue;
        }
        for lx in 0..w {
            let px = x + lx;
            if px < 0 || px >= screen_w {
                continue;
            }
            if !inside_rounded(i64::from(lx), i64::from(ly), width, height, radius) {
                continue;
            }
            let t = if w > 1 {
                ((lx * 255) / (w - 1)).clamp(0, 255) as u8
            } else {
                0
            };
            let value = pack_rgb(lerp_rgb(left, right, t));
            let offset = py as usize * stride + px as usize * bytes_per_pixel as usize;
            // SAFETY: Bounds were checked against the current display.
            unsafe {
                write_at(base, bytes_per_pixel, offset, value);
            }
        }
    }
}

/// Fill a circle using integer pixel centers.
pub fn fill_circle(cx: i32, cy: i32, radius: i32, rgb: u32) {
    if !is_ready() || radius < 0 {
        return;
    }
    let value = pack_rgb(rgb);
    let limit = i64::from(radius) * i64::from(radius);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy) > limit {
                continue;
            }
            let px = cx + dx;
            let py = cy + dy;
            if px < 0 || py < 0 {
                continue;
            }
            let Some(offset) = pixel_offset(px as u32, py as u32) else {
                continue;
            };
            let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
            let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
            // SAFETY: `pixel_offset` bounds-checked the pixel.
            unsafe {
                write_at(base, bytes_per_pixel, offset, value);
            }
        }
    }
}

/// Paint the whole display with RGB colors from a callback.
pub fn paint<F: FnMut(u32, u32) -> u32>(mut color: F) {
    if !is_ready() {
        return;
    }
    let screen_w = WIDTH.load(Ordering::Relaxed);
    let screen_h = HEIGHT.load(Ordering::Relaxed);
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let bytes_per_pixel = BYTES_PER_PIXEL.load(Ordering::Relaxed);
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    for y in 0..screen_h {
        let row = y as usize * stride;
        for x in 0..screen_w {
            let value = pack_rgb(color(x, y));
            let offset = row + x as usize * bytes_per_pixel as usize;
            // SAFETY: The loops cover only the validated framebuffer.
            unsafe {
                write_at(base, bytes_per_pixel, offset, value);
            }
        }
    }
}

/// Width in pixels of one line of text at the given integer scale.
pub fn text_width(text: &str, scale: u32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let units = text.len() as u32 * font::ADVANCE - (font::ADVANCE - font::GLYPH_WIDTH);
    (units * scale) as i32
}

/// Draw one character cell at `(x, y)` with integer pixel scaling.
pub fn draw_glyph(x: i32, y: i32, byte: u8, scale: u32, rgb: u32) {
    if scale == 0 {
        return;
    }
    let Some(glyph) = font::glyph(byte) else {
        return;
    };
    let block = scale as i32;
    for (row, bits) in glyph.iter().enumerate() {
        for column in 0..font::GLYPH_WIDTH {
            if bits & (1 << (font::GLYPH_WIDTH - 1 - column)) == 0 {
                continue;
            }
            let px = x + (column * scale) as i32;
            let py = y + (row as u32 * scale) as i32;
            fill_rect(px, py, block, block, rgb);
        }
    }
}

/// Draw text with the built-in bitmap font. Non-ASCII bytes draw as `?`.
pub fn draw_text(mut x: i32, y: i32, text: &str, scale: u32, rgb: u32) {
    let advance = (font::ADVANCE * scale) as i32;
    for byte in text.bytes() {
        let byte = if (font::FIRST_BYTE..=font::LAST_BYTE).contains(&byte) {
            byte
        } else {
            b'?'
        };
        draw_glyph(x, y, byte, scale, rgb);
        x += advance;
    }
}

/// Draw text centered horizontally around `center_x`.
pub fn draw_text_centered(center_x: i32, y: i32, text: &str, scale: u32, rgb: u32) {
    let x = center_x - text_width(text, scale) / 2;
    draw_text(x, y, text, scale, rgb);
}

/// Scroll the rows in `[top_y, bottom_y)` up by `shift` pixels and fill the
/// vacated bottom rows with `bg_rgb`.
pub fn scroll_up(top_y: i32, bottom_y: i32, shift: i32, bg_rgb: u32) {
    if !is_ready() || shift <= 0 {
        return;
    }
    let screen_h = HEIGHT.load(Ordering::Relaxed) as i32;
    let top = top_y.clamp(0, screen_h);
    let bottom = bottom_y.clamp(top, screen_h);
    let shift = shift.min(bottom - top);
    if shift <= 0 {
        return;
    }
    let stride = PITCH.load(Ordering::Relaxed) as usize;
    let base = ADDRESS.load(Ordering::Relaxed) as *mut u8;
    let rows = bottom - top - shift;
    if rows > 0 {
        for index in 0..rows {
            let dest = (top + index) as usize * stride;
            let src = (top + index + shift) as usize * stride;
            // SAFETY: Both rows lie inside the validated framebuffer and are
            // distinct. Copying from the lower row upward never overwrites a
            // source row before it is read.
            unsafe {
                core::ptr::copy_nonoverlapping(base.add(src), base.add(dest), stride);
            }
        }
    }
    fill_rect(
        0,
        bottom - shift,
        WIDTH.load(Ordering::Relaxed) as i32,
        shift,
        bg_rgb,
    );
}
