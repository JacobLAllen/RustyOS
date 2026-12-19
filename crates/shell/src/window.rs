//! Window layer rendering: glass chrome, controls, app content, and shadow.

use design_tokens::tokens::radii;
use design_tokens::{Appearance, Color, Material, Shadow, Theme};
use glass_render::icons::{draw_app_icon, draw_glyph, Glyph};
use glass_render::{Canvas, FontWeight, Fonts, RectF};

use crate::app_render::render_app;
use crate::apps::AppKind;
use crate::apps::AppState;
use crate::layout::{
    resize_grip_rect, window_content_rect, window_control_centers, WindowControl,
    WINDOW_SHADOW_MARGIN, WINDOW_TOOLBAR_H,
};
use crate::settings::SessionSettings;
use crate::ui::truncate_to_width;

pub struct WindowView<'a> {
    pub id: u64,
    pub title: &'a str,
    pub app: AppKind,
    pub rect: RectF,
    pub focused: bool,
    pub state: &'a AppState,
}

pub struct WindowLayer {
    pub canvas: Canvas,
    pub origin_x: i32,
    pub origin_y: i32,
}

/// Cached window chrome without app content. The base layer holds the shadow,
/// glass body, and content background; the overlay holds the toolbar, window
/// controls, title, border, and grip. Typing in an app only re-renders app
/// content between these two cached layers.
pub struct WindowChrome {
    pub base: Canvas,
    pub overlay: Canvas,
    local_rect: RectF,
}

impl WindowChrome {
    /// True when cached chrome pixels still line up with the window rectangle.
    pub fn matches_rect(&self, rect: RectF) -> bool {
        let local = layer_local_rect(rect);
        self.local_rect.x == local.x
            && self.local_rect.y == local.y
            && self.local_rect.w == local.w
            && self.local_rect.h == local.h
    }
}

/// Local rectangle of the window inside its shadow-margin layer.
pub fn layer_local_rect(rect: RectF) -> RectF {
    layer_geometry(rect).4
}

fn layer_geometry(rect: RectF) -> (i32, i32, u32, u32, RectF) {
    let margin = WINDOW_SHADOW_MARGIN;
    let origin_x = (rect.x - margin).round() as i32;
    let origin_y = (rect.y - margin).round() as i32;
    let width = ((rect.w + margin * 2.0).ceil() as u32 + 1).max(1);
    let height = ((rect.h + margin * 2.0).ceil() as u32 + 1).max(1);
    let local = RectF::new(
        rect.x - origin_x as f32,
        rect.y - origin_y as f32,
        rect.w,
        rect.h,
    );
    (origin_x, origin_y, width, height, local)
}

/// Render the cached chrome layers for one window.
pub fn render_window_chrome(
    view: &WindowView<'_>,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
    viewport_w: u32,
    viewport_h: u32,
) -> WindowChrome {
    let _ = (settings, viewport_w, viewport_h);
    let (_, _, width, height, rect) = layer_geometry(view.rect);
    let mut base = Canvas::new_layer(width, height);
    let mut overlay = Canvas::new_layer(width, height);
    draw_window_base(&mut base, rect, view, theme);
    draw_window_overlay(&mut overlay, rect, view, theme, fonts);
    WindowChrome {
        base,
        overlay,
        local_rect: rect,
    }
}

/// Compose app content between cached chrome layers.
pub fn compose_window_layer(
    chrome: &WindowChrome,
    view: &WindowView<'_>,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
    viewport_w: u32,
    viewport_h: u32,
) -> WindowLayer {
    let (origin_x, origin_y, _, _, rect) = layer_geometry(view.rect);
    let mut canvas = chrome.base.clone();
    let inner = window_content_rect(rect);
    render_app(
        &mut canvas,
        inner,
        view.state,
        settings,
        theme,
        fonts,
        viewport_w,
        viewport_h,
    );
    canvas.blit_layer(&chrome.overlay, 0, 0);
    WindowLayer {
        canvas,
        origin_x,
        origin_y,
    }
}

/// Render one window into its own transparent layer, including shadow margin.
pub fn render_window_layer(
    view: &WindowView<'_>,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
    viewport_w: u32,
    viewport_h: u32,
) -> WindowLayer {
    let chrome = render_window_chrome(view, settings, theme, fonts, viewport_w, viewport_h);
    compose_window_layer(
        &chrome, view, settings, theme, fonts, viewport_w, viewport_h,
    )
}

fn draw_window_base(canvas: &mut Canvas, rect: RectF, view: &WindowView<'_>, theme: &Theme) {
    let p = &theme.palette;
    let opaque = theme.uses_opaque_surfaces();
    let radius = radii::REGULAR as f32;
    let surface = theme.surface(Material::GlassRegular);

    // Drop shadow (lighter when unfocused). Sigma and opacity are clamped so
    // the blur stays inside the cached layer's transparent margin.
    let ambient = Shadow {
        color: surface
            .ambient
            .color
            .with_alpha(surface.ambient.color.a.min(120)),
        offset_y: surface.ambient.offset_y.min(10.0),
        sigma: surface.ambient.sigma.min(12.0),
    };
    let contact = Shadow {
        color: surface.contact.color,
        offset_y: surface.contact.offset_y.min(4.0),
        sigma: surface.contact.sigma.min(5.0),
    };
    canvas.shadow_round_rect(rect, radius, ambient, if view.focused { 1.0 } else { 0.62 });
    canvas.shadow_round_rect(rect, radius, contact, if view.focused { 1.0 } else { 0.7 });

    // Base glass body.
    let base_fill = surface.effective_fill(opaque);
    canvas.fill_round_rect_gradient(
        rect,
        radius,
        base_fill.lighten(0.04),
        base_fill.darken(0.04),
    );
    if !opaque && surface.sheen.a > 0 {
        canvas.fill_round_rect_sheen(rect, radius, surface.sheen.fade(0.45));
    }

    // Content background, squared at the toolbar boundary.
    let toolbar_h = WINDOW_TOOLBAR_H;
    let content_panel = RectF::new(
        rect.x,
        rect.y + toolbar_h,
        rect.w,
        (rect.h - toolbar_h).max(0.0),
    );
    let content_fill = if opaque {
        p.content_bg.with_alpha(255)
    } else {
        p.content_bg.with_alpha(match theme.appearance {
            Appearance::Light => 232,
            Appearance::Dark => 224,
        })
    };
    canvas.fill_round_rect_gradient(
        content_panel,
        radius,
        content_fill.lighten(0.02),
        content_fill.darken(0.015),
    );
    canvas.fill_rect(
        RectF::new(rect.x, content_panel.y, rect.w, radius.min(content_panel.h)),
        content_fill.lighten(0.02),
    );
}

fn draw_window_overlay(
    canvas: &mut Canvas,
    rect: RectF,
    view: &WindowView<'_>,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let opaque = theme.uses_opaque_surfaces();
    let radius = radii::REGULAR as f32;
    let surface = theme.surface(Material::GlassRegular);
    let toolbar_h = WINDOW_TOOLBAR_H;

    // Toolbar glass over the top of the window.
    let toolbar = RectF::new(rect.x, rect.y, rect.w, toolbar_h);
    let toolbar_fill = if opaque {
        p.titlebar_bg.with_alpha(255)
    } else {
        p.titlebar_bg.with_alpha(match theme.appearance {
            Appearance::Light => 214,
            Appearance::Dark => 182,
        })
    };
    canvas.fill_round_rect_gradient(toolbar, radius, toolbar_fill.lighten(0.05), toolbar_fill);
    canvas.fill_rect(
        RectF::new(
            rect.x,
            toolbar.bottom() - radius.min(toolbar.h),
            rect.w,
            radius.min(toolbar.h),
        ),
        toolbar_fill.darken(0.015),
    );
    if !opaque && surface.sheen.a > 0 {
        canvas.fill_round_rect_sheen(toolbar, radius, surface.sheen.fade(0.5));
    }
    canvas.fill_rect(
        RectF::new(rect.x, toolbar.bottom() - 1.0, rect.w, 1.0),
        p.separator,
    );

    // Traffic-light window controls.
    let controls = window_control_centers(rect);
    for (control, cx, cy) in controls {
        let (base, radius_dot) = match control {
            WindowControl::Close => (p.control_close, 6.5),
            WindowControl::Minimize => (p.control_minimize, 6.5),
            WindowControl::Zoom => (p.control_zoom, 6.5),
        };
        canvas.fill_circle_gradient(cx, cy, radius_dot, base.lighten(0.12), base.darken(0.08));
        canvas.stroke_circle(cx, cy, radius_dot, 1.0, Color::BLACK.with_alpha(36));
        let ink = p.icon_glyph_dark.with_alpha(205);
        match control {
            WindowControl::Close => draw_glyph(canvas, Glyph::Close, cx, cy, 7.0, ink),
            WindowControl::Minimize => draw_glyph(canvas, Glyph::Minus, cx, cy, 8.0, ink),
            WindowControl::Zoom => {
                canvas.draw_line(cx - 3.0, cy + 1.5, cx + 1.5, cy - 3.0, 1.25, ink);
                canvas.draw_line(cx - 1.5, cy + 3.0, cx + 3.0, cy - 1.5, 1.25, ink);
            }
        }
    }

    // App icon and title.
    draw_app_icon(
        canvas,
        rect.x + 88.0,
        rect.y + 26.0,
        21.0,
        view.app.icon(),
        theme,
    );
    let title_max = (rect.w - 178.0).max(40.0);
    let title = truncate_to_width(fonts, FontWeight::SemiBold, view.title, 12.5, title_max);
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        &title,
        rect.center_x() + 15.0,
        rect.y + 26.0,
        12.5,
        if view.focused {
            p.text_primary
        } else {
            p.text_secondary
        },
    );

    // Border and focus ring.
    canvas.stroke_round_rect_specular(
        rect.inset(0.5),
        (radius - 0.5).max(0.0),
        1.0,
        surface.border,
        surface.highlight,
    );
    if view.focused {
        canvas.stroke_round_rect(
            rect.inset(-0.5),
            radius + 0.5,
            1.5,
            p.accent_border.with_alpha(150),
        );
    }

    // Resize grip in the bottom-right corner.
    let grip = resize_grip_rect(rect);
    let gx = grip.right() - 4.0;
    let gy = grip.bottom() - 4.0;
    let grip_color = p.text_tertiary.with_alpha(120);
    for step in 0..3 {
        let offset = step as f32 * 4.0;
        canvas.draw_line(
            gx - 9.0 - offset,
            gy,
            gx,
            gy - 9.0 - offset,
            1.2,
            grip_color,
        );
    }
}
