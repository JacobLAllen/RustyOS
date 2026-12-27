//! Original RustyOS icon set, drawn procedurally.
//!
//! No Apple assets or trademarks are used. Every icon is built from simple
//! vector primitives on a continuous-curvature squircle tile.

use design_tokens::tokens::{icon_style, radii};
use design_tokens::{Color, Theme};

use crate::{Canvas, RectF};

/// App icons shown in the Dock and launcher grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppIcon {
    Files,
    Terminal,
    Notes,
    Settings,
    Photos,
    Music,
    Calculator,
    Gallery,
    Activity,
    Calendar,
    Installer,
    Reminders,
    Clock,
    Preview,
    Trash,
}

impl AppIcon {
    pub fn base_color(self, theme: &Theme) -> Color {
        match self {
            AppIcon::Files => theme.icons.files,
            AppIcon::Terminal => theme.icons.terminal,
            AppIcon::Notes => theme.icons.notes,
            AppIcon::Settings => theme.icons.settings,
            AppIcon::Photos => theme.icons.photos,
            AppIcon::Music => theme.icons.music,
            AppIcon::Calculator => theme.icons.calculator,
            AppIcon::Gallery => theme.icons.photos,
            AppIcon::Activity => theme.icons.activity,
            AppIcon::Calendar => theme.icons.calendar,
            AppIcon::Installer => theme.icons.installer,
            AppIcon::Reminders => theme.icons.reminders,
            AppIcon::Clock => theme.icons.clock,
            AppIcon::Preview => theme.icons.preview,
            AppIcon::Trash => theme.icons.trash,
        }
    }
}

/// Small line and solid glyphs used by the shell chrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Home,
    Desktop,
    Document,
    Download,
    Apps,
    Disk,
    Network,
    Search,
    ControlCenter,
    Wifi,
    Battery,
    Check,
    Palette,
    Layers,
    Chip,
    ChevronLeft,
    ChevronRight,
    Folder,
    Plus,
    Minus,
    Close,
    ArrowUp,
}

/// Draw an app icon centered at `(center_x, center_y)` with a square tile of
/// `size` logical pixels.
pub fn draw_app_icon(
    canvas: &mut Canvas,
    center_x: f32,
    center_y: f32,
    size: f32,
    icon: AppIcon,
    theme: &Theme,
) {
    let base = icon.base_color(theme);
    let rx = size * 0.5;
    let ry = size * 0.5;
    let top = base.lighten(icon_style::GRADIENT_LIGHTEN);
    let bottom = base.darken(icon_style::GRADIENT_DARKEN);

    // Soft contact shadow under the tile.
    let tile_rect = RectF::new(center_x - rx, center_y - ry, size, size);
    canvas.shadow_round_rect(
        tile_rect,
        radii::ICON_CORNER_FRACTION * size,
        theme.surface(design_tokens::Material::GlassRegular).contact,
        0.55,
    );

    canvas.fill_superellipse(
        center_x,
        center_y,
        rx,
        ry,
        radii::ICON_SQUIRCLE_EXPONENT,
        top,
        bottom,
    );
    // Soft glass sheen across the upper half of the tile.
    let sheen = Color::WHITE.with_alpha((icon_style::SPECULAR_TOP * 90.0).round() as u8);
    canvas.fill_superellipse(
        center_x,
        center_y - size * 0.16,
        rx * 0.84,
        ry * 0.52,
        radii::ICON_SQUIRCLE_EXPONENT,
        sheen,
        Color::TRANSPARENT,
    );
    // Rim highlight, brighter toward the top-left.
    canvas.stroke_superellipse(
        center_x,
        center_y,
        rx - 0.6,
        ry - 0.6,
        radii::ICON_SQUIRCLE_EXPONENT,
        1.0,
        Color::WHITE.with_alpha(140),
        Color::WHITE.with_alpha(34),
    );

    let glyph = if base.relative_luminance() > icon_style::DARK_GLYPH_LUMINANCE {
        theme.palette.icon_glyph_dark
    } else {
        theme.palette.icon_glyph
    };
    draw_app_glyph(canvas, center_x, center_y, size, icon, glyph, base);
}

fn draw_app_glyph(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    s: f32,
    icon: AppIcon,
    ink: Color,
    tile: Color,
) {
    match icon {
        AppIcon::Files => {
            // Folder with a raised tab.
            let tab = RectF::new(cx - s * 0.23, cy - s * 0.17, s * 0.24, s * 0.13);
            canvas.fill_round_rect(tab, s * 0.045, ink);
            let body = RectF::new(cx - s * 0.23, cy - s * 0.1, s * 0.46, s * 0.29);
            canvas.fill_round_rect_gradient(body, s * 0.055, ink, ink.darken(0.06));
            // Small highlight line across the folder.
            canvas.draw_line(
                cx - s * 0.17,
                cy - s * 0.02,
                cx + s * 0.17,
                cy - s * 0.02,
                s * 0.026,
                tile.lighten(0.45).with_alpha(150),
            );
        }
        AppIcon::Terminal => {
            let t = s * 0.062;
            canvas.draw_line(cx - s * 0.21, cy - s * 0.13, cx - s * 0.06, cy, t, ink);
            canvas.draw_line(cx - s * 0.06, cy, cx - s * 0.21, cy + s * 0.13, t, ink);
            canvas.draw_line(
                cx - s * 0.01,
                cy + s * 0.13,
                cx + s * 0.2,
                cy + s * 0.13,
                t,
                ink,
            );
        }
        AppIcon::Notes => {
            let t = s * 0.052;
            canvas.fill_round_rect(
                RectF::new(cx - s * 0.24, cy - s * 0.22, s * 0.48, s * 0.035),
                s * 0.018,
                ink.with_alpha(170),
            );
            canvas.draw_line(
                cx - s * 0.21,
                cy - s * 0.06,
                cx + s * 0.21,
                cy - s * 0.06,
                t,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.21,
                cy + s * 0.08,
                cx + s * 0.14,
                cy + s * 0.08,
                t,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.21,
                cy + s * 0.21,
                cx + s * 0.04,
                cy + s * 0.21,
                t,
                ink,
            );
        }
        AppIcon::Settings => {
            let teeth = 8;
            let t = s * 0.072;
            for i in 0..teeth {
                let angle = (i as f32 / teeth as f32) * std::f32::consts::TAU;
                let (sin, cos) = angle.sin_cos();
                canvas.draw_line(
                    cx + cos * s * 0.16,
                    cy + sin * s * 0.16,
                    cx + cos * s * 0.27,
                    cy + sin * s * 0.27,
                    t,
                    ink,
                );
            }
            canvas.stroke_circle(cx, cy, s * 0.17, s * 0.075, ink);
            canvas.fill_circle(cx, cy, s * 0.055, ink);
        }
        AppIcon::Photos => {
            // Six-petal rosette in the spirit of a gallery flower.
            let petal = s * 0.078;
            let orbit = s * 0.115;
            for i in 0..6 {
                let angle = (i as f32 / 6.0) * std::f32::consts::TAU + 0.26;
                let (sin, cos) = angle.sin_cos();
                canvas.fill_circle(
                    cx + cos * orbit,
                    cy + sin * orbit,
                    petal,
                    ink.with_alpha(228),
                );
            }
            canvas.fill_circle(cx, cy, s * 0.06, tile.lighten(0.12));
            canvas.fill_circle(cx, cy, s * 0.028, Color::WHITE.with_alpha(220));
        }
        AppIcon::Music => {
            let stem = s * 0.04;
            canvas.draw_line(
                cx - s * 0.11,
                cy - s * 0.17,
                cx - s * 0.11,
                cy + s * 0.12,
                stem,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.13,
                cy - s * 0.22,
                cx + s * 0.13,
                cy + s * 0.07,
                stem,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.11,
                cy - s * 0.17,
                cx + s * 0.13,
                cy - s * 0.22,
                s * 0.062,
                ink,
            );
            canvas.fill_circle(cx - s * 0.17, cy + s * 0.14, s * 0.072, ink);
            canvas.fill_circle(cx + s * 0.07, cy + s * 0.09, s * 0.072, ink);
        }
        AppIcon::Calculator => {
            let body = RectF::new(cx - s * 0.22, cy - s * 0.27, s * 0.44, s * 0.54);
            canvas.stroke_round_rect(body, s * 0.075, s * 0.05, ink);
            let display = RectF::new(cx - s * 0.15, cy - s * 0.19, s * 0.3, s * 0.12);
            canvas.fill_round_rect(display, s * 0.03, ink);
            for dy in [-0.0f32, 0.13] {
                for dx in [-0.11f32, 0.0, 0.11] {
                    canvas.fill_circle(cx + s * dx, cy + s * (0.06 + dy), s * 0.034, ink);
                }
            }
        }
        AppIcon::Gallery => {
            let frame = RectF::new(cx - s * 0.26, cy - s * 0.2, s * 0.52, s * 0.42);
            canvas.stroke_round_rect(frame, s * 0.065, s * 0.05, ink);
            canvas.fill_circle(cx + s * 0.12, cy - s * 0.07, s * 0.055, ink);
            canvas.draw_line(
                cx - s * 0.19,
                cy + s * 0.15,
                cx - s * 0.05,
                cy - s * 0.01,
                s * 0.045,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.05,
                cy - s * 0.01,
                cx + s * 0.06,
                cy + s * 0.09,
                s * 0.045,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.06,
                cy + s * 0.09,
                cx + s * 0.17,
                cy + s * 0.02,
                s * 0.045,
                ink,
            );
        }
        AppIcon::Activity => {
            // Heartbeat pulse across the tile.
            let pulse = s * 0.05;
            let mid = cy + s * 0.01;
            canvas.draw_line(cx - s * 0.28, mid, cx - s * 0.14, mid, pulse, ink);
            canvas.draw_line(
                cx - s * 0.14,
                mid,
                cx - s * 0.07,
                mid - s * 0.16,
                pulse,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.07,
                mid - s * 0.16,
                cx + s * 0.01,
                mid + s * 0.17,
                pulse,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.01,
                mid + s * 0.17,
                cx + s * 0.09,
                mid - s * 0.06,
                pulse,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.09,
                mid - s * 0.06,
                cx + s * 0.15,
                mid,
                pulse,
                ink,
            );
            canvas.draw_line(cx + s * 0.15, mid, cx + s * 0.28, mid, pulse, ink);
        }
        AppIcon::Calendar => {
            // Calendar page with two binding rings and a date grid.
            let body = RectF::new(cx - s * 0.24, cy - s * 0.2, s * 0.48, s * 0.44);
            canvas.stroke_round_rect(body, s * 0.07, s * 0.05, ink);
            canvas.fill_rect(
                RectF::new(cx - s * 0.22, cy - s * 0.2, s * 0.44, s * 0.095),
                ink,
            );
            for dx in [-0.1f32, 0.1] {
                canvas.draw_line(
                    cx + s * dx,
                    cy - s * 0.28,
                    cx + s * dx,
                    cy - s * 0.16,
                    s * 0.045,
                    ink,
                );
            }
            for row in 0..2 {
                for col in 0..3 {
                    canvas.fill_circle(
                        cx + s * (-0.12 + col as f32 * 0.12),
                        cy + s * (-0.01 + row as f32 * 0.12),
                        s * 0.032,
                        ink,
                    );
                }
            }
        }
        AppIcon::Installer => {
            // Package tray with a downward install arrow.
            let tray = RectF::new(cx - s * 0.25, cy + s * 0.02, s * 0.5, s * 0.26);
            canvas.stroke_round_rect(tray, s * 0.06, s * 0.055, ink);
            canvas.draw_line(cx, cy - s * 0.27, cx, cy + s * 0.08, s * 0.055, ink);
            canvas.draw_line(
                cx - s * 0.12,
                cy - s * 0.05,
                cx,
                cy + s * 0.08,
                s * 0.055,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.12,
                cy - s * 0.05,
                cx,
                cy + s * 0.08,
                s * 0.055,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.11,
                cy + s * 0.19,
                cx + s * 0.11,
                cy + s * 0.19,
                s * 0.04,
                ink,
            );
        }
        AppIcon::Reminders => {
            // Checklist with bullets and three task lines.
            let row = s * 0.15;
            for index in 0..3 {
                let row_y = cy + (index as f32 - 1.0) * row;
                let bullet_x = cx - s * 0.17;
                canvas.stroke_circle(bullet_x, row_y, s * 0.055, s * 0.03, ink);
                canvas.draw_line(cx - s * 0.05, row_y, cx + s * 0.21, row_y, s * 0.046, ink);
            }
            canvas.fill_circle(cx - s * 0.17, cy - row, s * 0.036, ink);
        }
        AppIcon::Clock => {
            // Round clock face with hour and minute hands.
            canvas.stroke_circle(cx, cy, s * 0.27, s * 0.052, ink);
            canvas.draw_line(cx, cy, cx, cy - s * 0.17, s * 0.052, ink);
            canvas.draw_line(cx, cy, cx + s * 0.13, cy + s * 0.08, s * 0.046, ink);
            canvas.fill_circle(cx, cy, s * 0.04, ink);
        }
        AppIcon::Preview => {
            // Magnifying glass with a small picture peak inside the lens.
            canvas.stroke_circle(cx - s * 0.04, cy - s * 0.04, s * 0.2, s * 0.05, ink);
            canvas.draw_line(
                cx + s * 0.1,
                cy + s * 0.1,
                cx + s * 0.27,
                cy + s * 0.27,
                s * 0.062,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.15,
                cy + s * 0.03,
                cx - s * 0.06,
                cy - s * 0.08,
                s * 0.04,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.06,
                cy - s * 0.08,
                cx + s * 0.01,
                cy - s * 0.01,
                s * 0.04,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.01,
                cy - s * 0.01,
                cx + s * 0.07,
                cy - s * 0.05,
                s * 0.04,
                ink,
            );
        }
        AppIcon::Trash => {
            let t = s * 0.048;
            canvas.draw_line(
                cx - s * 0.21,
                cy - s * 0.15,
                cx + s * 0.21,
                cy - s * 0.15,
                t,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.08,
                cy - s * 0.15,
                cx - s * 0.08,
                cy - s * 0.22,
                t,
                ink,
            );
            canvas.draw_line(
                cx + s * 0.08,
                cy - s * 0.15,
                cx + s * 0.08,
                cy - s * 0.22,
                t,
                ink,
            );
            canvas.draw_line(
                cx - s * 0.08,
                cy - s * 0.22,
                cx + s * 0.08,
                cy - s * 0.22,
                t,
                ink,
            );
            let body = RectF::new(cx - s * 0.16, cy - s * 0.1, s * 0.32, s * 0.32);
            canvas.stroke_round_rect(body, s * 0.06, t, ink);
            canvas.draw_line(
                cx - s * 0.055,
                cy - s * 0.02,
                cx - s * 0.055,
                cy + s * 0.15,
                t * 0.62,
                ink.with_alpha(190),
            );
            canvas.draw_line(
                cx + s * 0.055,
                cy - s * 0.02,
                cx + s * 0.055,
                cy + s * 0.15,
                t * 0.62,
                ink.with_alpha(190),
            );
        }
    }
}

/// Draw a small shell glyph centered at `(cx, cy)` inside a `size` box.
pub fn draw_glyph(canvas: &mut Canvas, glyph: Glyph, cx: f32, cy: f32, size: f32, color: Color) {
    let s = size;
    let t = (s * 0.105).max(1.15);
    match glyph {
        Glyph::Home => {
            let roof = [
                (cx - s * 0.42, cy - s * 0.02),
                (cx, cy - s * 0.4),
                (cx + s * 0.42, cy - s * 0.02),
            ];
            canvas.draw_line(roof[0].0, roof[0].1, roof[1].0, roof[1].1, t, color);
            canvas.draw_line(roof[1].0, roof[1].1, roof[2].0, roof[2].1, t, color);
            let body = RectF::new(cx - s * 0.3, cy - s * 0.06, s * 0.6, s * 0.42);
            canvas.stroke_round_rect(body, s * 0.09, t, color);
            let door = RectF::new(cx - s * 0.07, cy + s * 0.12, s * 0.14, s * 0.24);
            canvas.fill_round_rect(door, s * 0.03, color);
        }
        Glyph::Desktop => {
            let screen = RectF::new(cx - s * 0.42, cy - s * 0.36, s * 0.84, s * 0.56);
            canvas.stroke_round_rect(screen, s * 0.1, t, color);
            canvas.draw_line(cx, cy + s * 0.2, cx, cy + s * 0.36, t, color);
            canvas.draw_line(
                cx - s * 0.22,
                cy + s * 0.38,
                cx + s * 0.22,
                cy + s * 0.38,
                t,
                color,
            );
        }
        Glyph::Document => {
            let body = RectF::new(cx - s * 0.3, cy - s * 0.4, s * 0.6, s * 0.8);
            canvas.stroke_round_rect(body, s * 0.09, t, color);
            canvas.draw_line(
                cx - s * 0.15,
                cy - s * 0.08,
                cx + s * 0.15,
                cy - s * 0.08,
                t * 0.8,
                color,
            );
            canvas.draw_line(
                cx - s * 0.15,
                cy + s * 0.1,
                cx + s * 0.1,
                cy + s * 0.1,
                t * 0.8,
                color,
            );
        }
        Glyph::Download => {
            canvas.draw_line(cx, cy - s * 0.36, cx, cy + s * 0.16, t, color);
            canvas.draw_line(cx - s * 0.23, cy - s * 0.04, cx, cy + s * 0.2, t, color);
            canvas.draw_line(cx + s * 0.23, cy - s * 0.04, cx, cy + s * 0.2, t, color);
            canvas.draw_line(
                cx - s * 0.38,
                cy + s * 0.36,
                cx + s * 0.38,
                cy + s * 0.36,
                t,
                color,
            );
        }
        Glyph::Apps => {
            let cell = s * 0.32;
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let r = RectF::new(
                    cx + dx * s * 0.22 - cell * 0.5,
                    cy + dy * s * 0.22 - cell * 0.5,
                    cell,
                    cell,
                );
                canvas.fill_round_rect(r, s * 0.075, color);
            }
        }
        Glyph::Disk => {
            let body = RectF::new(cx - s * 0.42, cy - s * 0.28, s * 0.84, s * 0.56);
            canvas.stroke_round_rect(body, s * 0.12, t, color);
            canvas.fill_circle(cx - s * 0.22, cy + s * 0.1, s * 0.055, color);
            canvas.draw_line(
                cx - s * 0.04,
                cy + s * 0.1,
                cx + s * 0.25,
                cy + s * 0.1,
                t * 0.8,
                color,
            );
        }
        Glyph::Network => {
            canvas.stroke_circle(cx, cy, s * 0.38, t, color);
            canvas.draw_line(cx - s * 0.38, cy, cx + s * 0.38, cy, t * 0.8, color);
            canvas.draw_line(cx, cy - s * 0.38, cx, cy + s * 0.38, t * 0.8, color);
            canvas.stroke_arc(cx, cy, s * 0.22, t * 0.75, 0.0, 360.0, color);
        }
        Glyph::Search => {
            canvas.stroke_circle(cx - s * 0.07, cy - s * 0.07, s * 0.25, t, color);
            canvas.draw_line(
                cx + s * 0.11,
                cy + s * 0.11,
                cx + s * 0.36,
                cy + s * 0.36,
                t * 1.05,
                color,
            );
        }
        Glyph::ControlCenter => {
            let y1 = cy - s * 0.18;
            let y2 = cy + s * 0.18;
            canvas.draw_line(cx - s * 0.38, y1, cx + s * 0.38, y1, t, color);
            canvas.fill_circle(cx - s * 0.12, y1, s * 0.12, color);
            canvas.draw_line(cx - s * 0.38, y2, cx + s * 0.38, y2, t, color);
            canvas.fill_circle(cx + s * 0.14, y2, s * 0.12, color);
        }
        Glyph::Wifi => {
            let base_y = cy + s * 0.27;
            let pixel = s * 0.82;
            for radius in [0.16, 0.38, 0.6] {
                canvas.stroke_arc(cx, base_y, pixel * radius, t * 0.9, 47.0, 133.0, color);
            }
            canvas.fill_circle(cx, base_y, s * 0.075, color);
        }
        Glyph::Battery => {
            let body = RectF::new(cx - s * 0.44, cy - s * 0.2, s * 0.8, s * 0.4);
            canvas.stroke_round_rect(body, s * 0.11, t, color);
            let fill = RectF::new(cx - s * 0.32, cy - s * 0.09, s * 0.45, s * 0.18);
            canvas.fill_round_rect(fill, s * 0.04, color);
            let nub = RectF::new(cx + s * 0.4, cy - s * 0.075, s * 0.1, s * 0.15);
            canvas.fill_round_rect(nub, s * 0.04, color);
        }
        Glyph::Check => {
            canvas.draw_line(
                cx - s * 0.34,
                cy + s * 0.02,
                cx - s * 0.08,
                cy + s * 0.27,
                t * 1.1,
                color,
            );
            canvas.draw_line(
                cx - s * 0.08,
                cy + s * 0.27,
                cx + s * 0.38,
                cy - s * 0.26,
                t * 1.1,
                color,
            );
        }
        Glyph::Palette => {
            canvas.stroke_circle(cx, cy, s * 0.36, t, color);
            canvas.fill_circle(cx - s * 0.13, cy - s * 0.09, s * 0.075, color);
            canvas.fill_circle(cx + s * 0.13, cy - s * 0.09, s * 0.075, color);
            canvas.fill_circle(cx - s * 0.03, cy + s * 0.15, s * 0.075, color);
        }
        Glyph::Layers => {
            let a = RectF::new(cx - s * 0.36, cy - s * 0.32, s * 0.6, s * 0.48);
            let b = RectF::new(cx - s * 0.24, cy - s * 0.16, s * 0.6, s * 0.48);
            canvas.stroke_round_rect(a, s * 0.1, t, color);
            canvas.stroke_round_rect(b, s * 0.1, t, color);
        }
        Glyph::Chip => {
            let body = RectF::new(cx - s * 0.3, cy - s * 0.3, s * 0.6, s * 0.6);
            canvas.stroke_round_rect(body, s * 0.1, t, color);
            canvas.fill_round_rect(
                RectF::new(cx - s * 0.12, cy - s * 0.12, s * 0.24, s * 0.24),
                s * 0.04,
                color,
            );
            for d in [-0.16f32, 0.16] {
                canvas.draw_line(
                    cx + d - s * 0.0,
                    cy - s * 0.46,
                    cx + d,
                    cy - s * 0.3,
                    t * 0.75,
                    color,
                );
                canvas.draw_line(cx + d, cy + s * 0.3, cx + d, cy + s * 0.46, t * 0.75, color);
                canvas.draw_line(cx - s * 0.46, cy + d, cx - s * 0.3, cy + d, t * 0.75, color);
                canvas.draw_line(cx + s * 0.3, cy + d, cx + s * 0.46, cy + d, t * 0.75, color);
            }
        }
        Glyph::ChevronLeft => {
            canvas.draw_line(cx + s * 0.16, cy - s * 0.3, cx - s * 0.16, cy, t, color);
            canvas.draw_line(cx - s * 0.16, cy, cx + s * 0.16, cy + s * 0.3, t, color);
        }
        Glyph::ChevronRight => {
            canvas.draw_line(cx - s * 0.16, cy - s * 0.3, cx + s * 0.16, cy, t, color);
            canvas.draw_line(cx + s * 0.16, cy, cx - s * 0.16, cy + s * 0.3, t, color);
        }
        Glyph::Folder => {
            let tab = RectF::new(cx - s * 0.36, cy - s * 0.28, s * 0.34, s * 0.18);
            canvas.fill_round_rect(tab, s * 0.06, color);
            let body = RectF::new(cx - s * 0.38, cy - s * 0.15, s * 0.76, s * 0.48);
            canvas.fill_round_rect(body, s * 0.09, color);
        }
        Glyph::Plus => {
            canvas.draw_line(cx - s * 0.32, cy, cx + s * 0.32, cy, t, color);
            canvas.draw_line(cx, cy - s * 0.32, cx, cy + s * 0.32, t, color);
        }
        Glyph::Minus => {
            canvas.draw_line(cx - s * 0.32, cy, cx + s * 0.32, cy, t, color);
        }
        Glyph::Close => {
            canvas.draw_line(
                cx - s * 0.27,
                cy - s * 0.27,
                cx + s * 0.27,
                cy + s * 0.27,
                t,
                color,
            );
            canvas.draw_line(
                cx + s * 0.27,
                cy - s * 0.27,
                cx - s * 0.27,
                cy + s * 0.27,
                t,
                color,
            );
        }
        Glyph::ArrowUp => {
            canvas.draw_line(cx, cy + s * 0.32, cx, cy - s * 0.32, t, color);
            canvas.draw_line(cx - s * 0.27, cy - s * 0.05, cx, cy - s * 0.32, t, color);
            canvas.draw_line(cx + s * 0.27, cy - s * 0.05, cx, cy - s * 0.32, t, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use design_tokens::Theme;

    #[test]
    fn every_app_icon_draws_inside_its_tile() {
        let theme = Theme::dark_glass();
        for icon in [
            AppIcon::Files,
            AppIcon::Terminal,
            AppIcon::Notes,
            AppIcon::Settings,
            AppIcon::Photos,
            AppIcon::Music,
            AppIcon::Calculator,
            AppIcon::Gallery,
            AppIcon::Activity,
            AppIcon::Calendar,
            AppIcon::Installer,
            AppIcon::Trash,
        ] {
            let mut c = Canvas::new(80, 80, theme.palette.desktop);
            let before = c.checksum();
            draw_app_icon(&mut c, 40.0, 40.0, 56.0, icon, &theme);
            assert_ne!(before, c.checksum(), "{icon:?} drew nothing");
            assert!(
                c.pixel(40, 40) != theme.palette.desktop,
                "{icon:?} center is blank"
            );
            assert_eq!(
                c.pixel(1, 1),
                theme.palette.desktop,
                "{icon:?} leaked outside tile"
            );
        }
    }

    #[test]
    fn every_glyph_draws_something() {
        let color = Color::WHITE;
        for glyph in [
            Glyph::Home,
            Glyph::Desktop,
            Glyph::Document,
            Glyph::Download,
            Glyph::Apps,
            Glyph::Disk,
            Glyph::Network,
            Glyph::Search,
            Glyph::ControlCenter,
            Glyph::Wifi,
            Glyph::Battery,
            Glyph::Check,
            Glyph::Palette,
            Glyph::Layers,
            Glyph::Chip,
            Glyph::ChevronLeft,
            Glyph::ChevronRight,
            Glyph::Folder,
            Glyph::Plus,
            Glyph::Minus,
            Glyph::Close,
            Glyph::ArrowUp,
        ] {
            let mut c = Canvas::new(32, 32, Color::BLACK);
            draw_glyph(&mut c, glyph, 16.0, 16.0, 16.0, color);
            assert!(c.is_visually_nonempty(), "{glyph:?} drew nothing");
        }
    }
}
