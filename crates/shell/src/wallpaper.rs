//! Original procedural wallpapers for the RustyOS desktop.

use design_tokens::tokens::brand;
use design_tokens::Color;
use glass_render::{Canvas, RectF};

use crate::settings::WallpaperStyle;

/// Render one opaque wallpaper at any size. The same function draws the
/// full-screen background and the Gallery thumbnails.
pub fn render_wallpaper(style: WallpaperStyle, width: u32, height: u32) -> Canvas {
    let w = width as f32;
    let h = height as f32;
    let mut canvas = Canvas::new(width, height, Color::hex(0x050B16));
    match style {
        WallpaperStyle::Aurora => draw_aurora(&mut canvas, w, h),
        WallpaperStyle::Dune => draw_dune(&mut canvas, w, h),
        WallpaperStyle::Tide => draw_tide(&mut canvas, w, h),
        WallpaperStyle::Orchid => draw_orchid(&mut canvas, w, h),
    }
    canvas
}

fn draw_aurora(canvas: &mut Canvas, w: f32, h: f32) {
    let bounds = RectF::new(0.0, 0.0, w, h);
    canvas.fill_rect_gradient(bounds, Color::hex(0x050B16), Color::hex(0x0E2238));
    canvas.fill_radial_glow(
        bounds,
        w * 0.16,
        h * 0.18,
        w * 0.56,
        brand::COPPER.with_alpha(70),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.86,
        h * 0.74,
        w * 0.6,
        brand::ICE.with_alpha(78),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.56,
        h * 0.04,
        w * 0.44,
        Color::hex(0x2DD4BF).with_alpha(44),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.44,
        h * 0.94,
        w * 0.42,
        Color::hex(0x4F46E5).with_alpha(60),
    );
    // Sweeping aurora ribbons: three large translucent rings.
    let ring = Color::hex(0x9BDCFF).with_alpha(16);
    canvas.stroke_circle(w * 0.2, h * 0.62, h * 0.6, 1.4, ring);
    canvas.stroke_circle(
        w * 0.2,
        h * 0.62,
        h * 0.44,
        1.2,
        Color::hex(0x9BDCFF).with_alpha(12),
    );
    canvas.stroke_circle(
        w * 0.84,
        h * 0.22,
        h * 0.5,
        1.4,
        Color::hex(0xFFB38A).with_alpha(16),
    );
    canvas.stroke_circle(
        w * 0.84,
        h * 0.22,
        h * 0.34,
        1.0,
        Color::WHITE.with_alpha(12),
    );
    // Sparse stars in the upper sky.
    let mut seed = 0x9E37_79B9u32;
    for _ in 0..90 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (seed >> 8) as f32 / 16_777_216.0 * w;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let y = (seed >> 8) as f32 / 16_777_216.0 * h * 0.72;
        let brightness = 120 + ((seed >> 16) % 110) as u8;
        canvas.fill_circle(x, y, 1.1, Color::WHITE.with_alpha(brightness));
    }
}

fn draw_dune(canvas: &mut Canvas, w: f32, h: f32) {
    let bounds = RectF::new(0.0, 0.0, w, h);
    canvas.fill_rect_gradient(bounds, Color::hex(0x170C1E), Color::hex(0x8A3D46));
    canvas.fill_radial_glow(
        bounds,
        w * 0.74,
        h * 0.3,
        w * 0.52,
        Color::hex(0xFFC27A).with_alpha(138),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.16,
        h * 0.7,
        w * 0.45,
        Color::hex(0xD8556A).with_alpha(64),
    );
    // A soft sun low over the dunes.
    canvas.fill_radial_glow(
        RectF::new(w * 0.5, h * 0.06, w * 0.48, h * 0.58),
        w * 0.74,
        h * 0.34,
        h * 0.32,
        Color::hex(0xFFE2B0).with_alpha(120),
    );
    canvas.fill_circle(
        w * 0.74,
        h * 0.34,
        h * 0.085,
        Color::hex(0xFFE7C2).with_alpha(225),
    );
    // Layered dune silhouettes.
    canvas.fill_circle(w * 0.12, h * 1.36, w * 0.56, Color::hex(0x5A2438));
    canvas.fill_circle(w * 0.86, h * 1.3, w * 0.6, Color::hex(0x3A172C));
    canvas.fill_circle(w * 0.46, h * 1.42, w * 0.62, Color::hex(0x241020));
    let rim = Color::hex(0xFFB26B).with_alpha(34);
    canvas.stroke_circle(w * 0.12, h * 1.36, w * 0.56, 2.0, rim);
    canvas.stroke_circle(
        w * 0.86,
        h * 1.3,
        w * 0.6,
        2.0,
        Color::hex(0xE08A6A).with_alpha(26),
    );
    // Thin horizon lines.
    canvas.stroke_circle(
        w * 0.74,
        h * 0.34,
        h * 0.13,
        1.0,
        Color::WHITE.with_alpha(34),
    );
}

fn draw_tide(canvas: &mut Canvas, w: f32, h: f32) {
    let bounds = RectF::new(0.0, 0.0, w, h);
    canvas.fill_rect_gradient(bounds, Color::hex(0x03121E), Color::hex(0x0A435F));
    canvas.fill_radial_glow(
        bounds,
        w * 0.26,
        h * 0.2,
        w * 0.54,
        Color::hex(0x22D3EE).with_alpha(72),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.8,
        h * 0.66,
        w * 0.52,
        Color::hex(0x2563EB).with_alpha(84),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.55,
        h * 0.95,
        w * 0.5,
        Color::hex(0x14B8A6).with_alpha(46),
    );
    // Ripple rings around a bright point.
    let cx = w * 0.68;
    let cy = h * 0.36;
    for (index, scale) in [0.08_f32, 0.14, 0.21, 0.29, 0.38].iter().enumerate() {
        let alpha = 54u8.saturating_sub(index as u8 * 8);
        canvas.stroke_circle(
            cx,
            cy,
            h * scale,
            1.2,
            Color::hex(0xB6F1FF).with_alpha(alpha),
        );
    }
    canvas.fill_circle(cx, cy, h * 0.027, Color::hex(0xE4FBFF).with_alpha(220));
    // Waves at the bottom.
    canvas.fill_circle(w * 0.18, h * 1.34, w * 0.62, Color::hex(0x06283C));
    canvas.fill_circle(w * 0.84, h * 1.43, w * 0.7, Color::hex(0x041C2C));
    canvas.stroke_circle(
        w * 0.18,
        h * 1.34,
        w * 0.62,
        2.0,
        Color::hex(0x5EEAD4).with_alpha(24),
    );
    canvas.stroke_circle(
        w * 0.84,
        h * 1.43,
        w * 0.7,
        2.0,
        Color::hex(0x93C5FD).with_alpha(18),
    );
    // Thin crest line near the horizon.
    canvas.fill_rect(
        RectF::new(0.0, h * 0.52, w, 1.0),
        Color::hex(0x9CE8F7).with_alpha(16),
    );
}

fn draw_orchid(canvas: &mut Canvas, w: f32, h: f32) {
    let bounds = RectF::new(0.0, 0.0, w, h);
    canvas.fill_rect_gradient(bounds, Color::hex(0x130A26), Color::hex(0x3D1657));
    canvas.fill_radial_glow(
        bounds,
        w * 0.2,
        h * 0.76,
        w * 0.52,
        Color::hex(0xF45C9A).with_alpha(78),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.84,
        h * 0.2,
        w * 0.54,
        Color::hex(0x8B5CF6).with_alpha(86),
    );
    canvas.fill_radial_glow(
        bounds,
        w * 0.52,
        h * 0.52,
        w * 0.34,
        brand::COPPER.with_alpha(38),
    );
    // Floating glass petals: translucent superellipses.
    let center = (w * 0.72, h * 0.42);
    for (index, (dx, dy, rx, ry, alpha)) in [
        (-0.06f32, 0.04f32, 0.2f32, 0.26f32, 24u8),
        (0.05, -0.05, 0.17, 0.22, 22),
        (0.0, 0.02, 0.1, 0.13, 30),
    ]
    .iter()
    .enumerate()
    {
        let color = if index % 2 == 0 {
            Color::hex(0xF9A8D4)
        } else {
            Color::hex(0xC4B5FD)
        };
        canvas.fill_superellipse(
            center.0 + w * dx,
            center.1 + h * dy,
            h * rx,
            h * ry,
            3.2,
            color.with_alpha(*alpha),
            color.with_alpha(*alpha / 3),
        );
        canvas.stroke_superellipse(
            center.0 + w * dx,
            center.1 + h * dy,
            h * rx,
            h * ry,
            3.2,
            1.0,
            Color::WHITE.with_alpha(30),
            Color::WHITE.with_alpha(8),
        );
    }
    // Fine orbital rings.
    canvas.stroke_circle(
        w * 0.16,
        h * 0.28,
        h * 0.34,
        1.2,
        Color::WHITE.with_alpha(14),
    );
    canvas.stroke_circle(
        w * 0.16,
        h * 0.28,
        h * 0.23,
        1.0,
        Color::hex(0xFBCFE8).with_alpha(22),
    );
    let mut seed = 0x1234_5679u32;
    for _ in 0..44 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (seed >> 8) as f32 / 16_777_216.0 * w;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let y = (seed >> 8) as f32 / 16_777_216.0 * h;
        canvas.fill_circle(
            x,
            y,
            1.0,
            Color::WHITE.with_alpha(80 + ((seed >> 16) % 100) as u8),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpapers_are_nonempty_and_distinct() {
        let mut seen = Vec::new();
        for style in WallpaperStyle::ALL {
            let canvas = render_wallpaper(style, 320, 200);
            assert!(canvas.is_visually_nonempty());
            assert_eq!(canvas.pixel(0, 0).a, 255);
            assert!(!seen.contains(&canvas.checksum()));
            seen.push(canvas.checksum());
        }
    }
}
