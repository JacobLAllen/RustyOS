//! Small shared drawing helpers for the desktop shell.

use design_tokens::{Color, Material, Theme};
use glass_render::{Canvas, FontWeight, Fonts, RectF};

use crate::settings::WallpaperStyle;
use crate::wallpaper::render_wallpaper;

/// Subtle rounded card used inside app content.
pub fn draw_card(canvas: &mut Canvas, rect: RectF, radius: f32, theme: &Theme) {
    let opaque = theme.uses_opaque_surfaces();
    let surface = theme.surface(Material::GlassClear);
    let fill = surface.effective_fill(opaque);
    canvas.fill_round_rect_gradient(rect, radius, fill.lighten(0.035), fill.darken(0.03));
    canvas.stroke_round_rect(
        rect.inset(0.5),
        (radius - 0.5).max(0.0),
        1.0,
        surface.border.with_alpha(surface.border.a.max(60)),
    );
}

/// Rounded button with an active (accent) or inactive (subtle) state.
#[allow(clippy::too_many_arguments)]
pub fn draw_button(
    canvas: &mut Canvas,
    rect: RectF,
    label: &str,
    active: bool,
    theme: &Theme,
    fonts: &Fonts,
    font_size: f32,
) {
    let p = &theme.palette;
    let opaque = theme.uses_opaque_surfaces();
    let radius = 8.0;
    if active {
        let top = p.accent.lighten(0.12);
        let bottom = p.accent.darken(0.08);
        canvas.fill_round_rect_gradient(rect, radius, top, bottom);
        canvas.stroke_round_rect(
            rect.inset(0.5),
            radius - 0.5,
            1.0,
            p.accent.lighten(0.35).with_alpha(180),
        );
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            label,
            rect.center_x(),
            rect.center_y(),
            font_size,
            p.text_on_accent,
        );
    } else {
        // `p.fill` is a translucent ink tint; forcing its alpha to 255 gives a
        // dark slab that hides dark text in the light theme. Use the opaque
        // material fallback instead so inactive labels stay readable.
        let fill = if opaque {
            theme.surface(Material::GlassClear).effective_fill(true)
        } else {
            p.fill_subtle.mix(p.fill, 0.5)
        };
        canvas.fill_round_rect_gradient(rect, radius, fill.lighten(0.04), fill.darken(0.02));
        canvas.stroke_round_rect(rect.inset(0.5), radius - 0.5, 1.0, p.separator);
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            label,
            rect.center_x(),
            rect.center_y(),
            font_size,
            p.text_primary,
        );
    }
}

/// iOS-style toggle switch; clickable rect is `rect`.
pub fn draw_toggle(canvas: &mut Canvas, rect: RectF, on: bool, theme: &Theme) {
    let p = &theme.palette;
    let radius = rect.h * 0.5;
    let track = if on {
        p.accent.with_alpha(235)
    } else {
        p.fill_strong
    };
    canvas.fill_round_rect_gradient(rect, radius, track.lighten(0.05), track.darken(0.05));
    canvas.stroke_round_rect(rect.inset(0.5), (radius - 0.5).max(0.0), 1.0, p.separator);
    let knob_r = rect.h * 0.5 - 2.6;
    let knob_x = if on {
        rect.right() - knob_r - 2.6
    } else {
        rect.x + knob_r + 2.6
    };
    canvas.fill_circle_gradient(
        knob_x,
        rect.center_y(),
        knob_r,
        Color::WHITE,
        Color::hex(0xE7ECF3),
    );
    canvas.stroke_circle(
        knob_x,
        rect.center_y(),
        knob_r,
        1.0,
        Color::BLACK.with_alpha(28),
    );
}

/// Truncate from the right with an ASCII ellipsis so text stays inside a
/// fixed width.
pub fn truncate_to_width(
    fonts: &Fonts,
    weight: FontWeight,
    text: &str,
    px: f32,
    max_width: f32,
) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if fonts.width(weight, text, px) <= max_width {
        return text.to_string();
    }
    let ellipsis = "...";
    let ellipsis_w = fonts.width(weight, ellipsis, px);
    let mut kept: Vec<char> = text.chars().collect();
    while !kept.is_empty()
        && fonts.width(weight, &kept.iter().collect::<String>(), px) + ellipsis_w > max_width
    {
        kept.pop();
    }
    let mut out: String = kept.into_iter().collect();
    out.push_str(ellipsis);
    out
}

/// Keep the tail of a long string (used for long terminal input lines).
pub fn truncate_tail_to_width(
    fonts: &Fonts,
    weight: FontWeight,
    text: &str,
    px: f32,
    max_width: f32,
) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if fonts.width(weight, text, px) <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut start = chars.len();
    while start > 0 {
        let candidate: String = chars[start - 1..].iter().collect();
        if fonts.width(weight, &candidate, px) > max_width {
            break;
        }
        start -= 1;
    }
    chars[start..].iter().collect()
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Draw a mini wallpaper preview into an existing canvas rectangle.
pub fn draw_wallpaper_thumb(canvas: &mut Canvas, rect: RectF, style: WallpaperStyle) {
    let w = rect.w.round().max(1.0) as u32;
    let h = rect.h.round().max(1.0) as u32;
    let thumb = render_wallpaper(style, w, h);
    canvas.blit_layer(&thumb, rect.x.round() as i32, rect.y.round() as i32);
}
