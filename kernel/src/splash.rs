//! RustyOS boot splash screen drawn directly on the framebuffer.
//!
//! Colors come from the RustyOS design tokens: the dark splash gradient,
//! copper logo mark, ice accents, wordmark, progress bar, and a footer. The
//! background pass uses integer-only math so the splash renders quickly under
//! QEMU TCG.

use crate::graphics;

const SPLASH_FROM_R: u8 = 0x06;
const SPLASH_FROM_G: u8 = 0x10;
const SPLASH_FROM_B: u8 = 0x1D;
const SPLASH_TO_R: u8 = 0x10;
const SPLASH_TO_G: u8 = 0x26;
const SPLASH_TO_B: u8 = 0x3C;
const GLOW_WARM: u32 = 0xC2603A;
const GLOW_COOL: u32 = 0x2563EB;
const PROGRESS_LEFT: u32 = 0xEA9167;
const ICE: u32 = 0x7DD3FC;
const TEXT_PRIMARY: u32 = 0xF4F7FB;
const TEXT_SECONDARY: u32 = 0xB8C2D1;
const TEXT_TERTIARY: u32 = 0x94A1B5;

/// Result of one splash draw.
pub struct SplashInfo {
    pub drawn: bool,
    pub progress: u32,
    pub stage: &'static str,
    pub width: u32,
    pub height: u32,
    pub logo: bool,
    pub wordmark: bool,
    pub bar: bool,
    pub footer: bool,
}

struct Glow {
    x: i64,
    y: i64,
    radius_squared: i64,
    gain: i64,
    red: i32,
    green: i32,
    blue: i32,
}

fn make_glow(x: i64, y: i64, radius: i64, rgb: u32, alpha: i64) -> Glow {
    let radius_squared = radius * radius;
    let gain = if radius_squared > 0 {
        (alpha << 16) / radius_squared
    } else {
        0
    };
    Glow {
        x,
        y,
        radius_squared,
        gain,
        red: i32::from(((rgb >> 16) & 0xff) as u8),
        green: i32::from(((rgb >> 8) & 0xff) as u8),
        blue: i32::from((rgb & 0xff) as u8),
    }
}

fn mark_size(height: i32) -> i32 {
    (height * 135 / 1000).clamp(84, 112)
}

fn mark_center_y(height: i32) -> i32 {
    height * 30 / 100
}

fn lerp(start: u8, end: u8, t: u8) -> i32 {
    let start = i32::from(start);
    let end = i32::from(end);
    start + ((end - start) * i32::from(t)) / 255
}

fn draw_background(width: i32, height: i32) {
    let size = mark_size(height);
    let center_y = mark_center_y(height);
    let glows = [
        make_glow(
            i64::from(width) * 16 / 100,
            i64::from(height) * 16 / 100,
            i64::from(width) * 48 / 100,
            GLOW_WARM,
            64,
        ),
        make_glow(
            i64::from(width) * 86 / 100,
            i64::from(height) * 82 / 100,
            i64::from(width) * 52 / 100,
            GLOW_COOL,
            92,
        ),
        make_glow(
            i64::from(width) / 2,
            i64::from(center_y),
            i64::from(size) * 2,
            GLOW_WARM,
            56,
        ),
    ];
    let mut cached_y = u32::MAX;
    let mut base_red = 0i32;
    let mut base_green = 0i32;
    let mut base_blue = 0i32;
    graphics::paint(|x, y| {
        if y != cached_y {
            cached_y = y;
            let t = if height > 1 {
                ((y * 255) / (height as u32 - 1)) as u8
            } else {
                0
            };
            base_red = lerp(SPLASH_FROM_R, SPLASH_TO_R, t);
            base_green = lerp(SPLASH_FROM_G, SPLASH_TO_G, t);
            base_blue = lerp(SPLASH_FROM_B, SPLASH_TO_B, t);
        }
        let mut red = base_red;
        let mut green = base_green;
        let mut blue = base_blue;
        for glow in &glows {
            let dx = i64::from(x) - glow.x;
            let dy = i64::from(y) - glow.y;
            let distance_squared = dx * dx + dy * dy;
            if distance_squared >= glow.radius_squared {
                continue;
            }
            let mut alpha = ((glow.radius_squared - distance_squared) * glow.gain) >> 16;
            if alpha > 255 {
                alpha = 255;
            }
            let alpha = alpha as i32;
            red += ((glow.red - red) * alpha) >> 8;
            green += ((glow.green - green) * alpha) >> 8;
            blue += ((glow.blue - blue) * alpha) >> 8;
        }
        let red = red.clamp(0, 255) as u32;
        let green = green.clamp(0, 255) as u32;
        let blue = blue.clamp(0, 255) as u32;
        (red << 16) | (green << 8) | blue
    });
}

fn draw_logo(width: i32, height: i32) -> bool {
    let size = mark_size(height);
    let center_x = width / 2;
    let center_y = mark_center_y(height);
    let x = center_x - size / 2;
    let y = center_y - size / 2;
    let radius = size * 225 / 1000;
    // Light rim, then the copper body from a lightened copper top to a
    // darkened deep copper bottom.
    graphics::fill_rounded_rect_vgradient(
        x - 2,
        y - 2,
        size + 4,
        size + 4,
        radius + 2,
        0xF6C4A6,
        0xE0A17E,
    );
    graphics::fill_rounded_rect_vgradient(x, y, size, size, radius, 0xEC9A74, 0xA75332);
    // Subtle glass sheen band near the top.
    graphics::fill_rounded_rect_vgradient(
        x + size * 14 / 100,
        y + size * 8 / 100,
        size * 72 / 100,
        (size * 5 / 100).max(3),
        (size * 2 / 100).max(2),
        0xF8D2BC,
        0xE7A27C,
    );
    let scale = ((size as u32) * 8 / 108).max(4);
    let glyph_width = 5 * scale as i32;
    let glyph_height = 7 * scale as i32;
    graphics::draw_text(
        center_x - glyph_width / 2,
        center_y - glyph_height / 2,
        "R",
        scale,
        0xFFFFFF,
    );
    let dot_x = center_x + size * 215 / 1000;
    let dot_y = center_y - size * 215 / 1000;
    let dot_radius = (size * 52 / 1000).max(4);
    graphics::fill_circle(dot_x, dot_y, dot_radius, ICE);
    let body_top = graphics::count_color(x, y, size, size, 0xEC9A74) > 0;
    let body_bottom = graphics::count_color(x, y, size, size, 0xA75332) > 0;
    let letter = graphics::count_color(
        center_x - glyph_width / 2,
        center_y - glyph_height / 2,
        glyph_width,
        glyph_height,
        0xFFFFFF,
    ) > 0;
    let dot = graphics::count_color(
        dot_x - dot_radius,
        dot_y - dot_radius,
        dot_radius * 2,
        dot_radius * 2,
        ICE,
    ) > 0;
    body_top && body_bottom && letter && dot
}

fn draw_wordmark(width: i32, height: i32) -> bool {
    let size = mark_size(height);
    let center_y = mark_center_y(height);
    let scale = 8u32;
    let word_top = center_y + size / 2 + height * 58 / 1000;
    const WORDMARK: &str = "RustyOS";
    graphics::draw_text_centered(width / 2, word_top, WORDMARK, scale, TEXT_PRIMARY);
    let word_width = graphics::text_width(WORDMARK, scale);
    let word = graphics::count_color(
        width / 2 - word_width / 2,
        word_top,
        word_width,
        (7 * scale) as i32,
        TEXT_PRIMARY,
    ) > 0;
    let caption_top = word_top + (7 * scale) as i32 + height * 26 / 1000;
    const CAPTION: &str = "CUSTOM KERNEL  |  RUSTYOS";
    graphics::draw_text_centered(width / 2, caption_top, CAPTION, 2, ICE);
    let caption_width = graphics::text_width(CAPTION, 2);
    let caption = graphics::count_color(
        width / 2 - caption_width / 2,
        caption_top,
        caption_width,
        14,
        ICE,
    ) > 0;
    word && caption
}

fn draw_progress(width: i32, height: i32, progress: u32, stage: &str) -> bool {
    let progress_y = height * 745 / 1000;
    let track_width = (width * 30 / 100).clamp(260, 380);
    let track_height = 10i32;
    let track_x = (width - track_width) / 2;
    let stage_top = progress_y - 32;
    graphics::draw_text_centered(width / 2, stage_top, stage, 2, TEXT_SECONDARY);
    let stage_width = graphics::text_width(stage, 2);
    let stage_drawn = graphics::count_color(
        width / 2 - stage_width / 2,
        stage_top,
        stage_width,
        14,
        TEXT_SECONDARY,
    ) > 0;
    graphics::fill_rounded_rect_vgradient(
        track_x,
        progress_y,
        track_width,
        track_height,
        track_height / 2,
        0x243A50,
        0x1C2F43,
    );
    let bar_drawn = if progress > 0 {
        let fill_width = ((track_width * progress.min(100) as i32) / 100).max(track_height);
        graphics::fill_rounded_rect_hgradient(
            track_x,
            progress_y,
            fill_width,
            track_height,
            track_height / 2,
            PROGRESS_LEFT,
            ICE,
        );
        let dot_x = track_x + fill_width - track_height / 2;
        let dot_y = progress_y + track_height / 2;
        graphics::fill_circle(dot_x, dot_y, 2, 0xFFFFFF);
        graphics::count_color(track_x, progress_y, fill_width, track_height, PROGRESS_LEFT) > 0
            && graphics::pixel_matches(dot_x, dot_y, 0xFFFFFF)
    } else {
        graphics::count_color(track_x, progress_y, track_width, track_height, 0x243A50) > 0
    };
    stage_drawn && bar_drawn
}

fn draw_footer(width: i32, height: i32) -> bool {
    const FOOTER: &str = "Built in Rust  |  Experimental kernel";
    let footer_top = height - 46;
    graphics::draw_text_centered(width / 2, footer_top, FOOTER, 2, TEXT_TERTIARY);
    let footer_width = graphics::text_width(FOOTER, 2);
    graphics::count_color(
        width / 2 - footer_width / 2,
        footer_top,
        footer_width,
        14,
        TEXT_TERTIARY,
    ) > 0
}

/// Draw the full splash screen with the given progress (0..=100) and stage.
pub fn draw(progress: u32, stage: &'static str) -> SplashInfo {
    let progress = progress.min(100);
    if !graphics::is_ready() {
        return SplashInfo {
            drawn: false,
            progress,
            stage,
            width: 0,
            height: 0,
            logo: false,
            wordmark: false,
            bar: false,
            footer: false,
        };
    }
    let width = graphics::width() as i32;
    let height = graphics::height() as i32;
    draw_background(width, height);
    let logo = draw_logo(width, height);
    let wordmark = draw_wordmark(width, height);
    let bar = draw_progress(width, height, progress, stage);
    let footer = draw_footer(width, height);
    SplashInfo {
        drawn: logo && wordmark && bar && footer,
        progress,
        stage,
        width: width as u32,
        height: height as u32,
        logo,
        wordmark,
        bar,
        footer,
    }
}
