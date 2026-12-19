//! Reference scenes: the M0 compositor first frame and the boot splash.

use design_tokens::tokens::{brand, layout, radii, typography};
use design_tokens::{Color, Material, Shadow, Theme};

use crate::icons::{draw_app_icon, draw_glyph, AppIcon, Glyph};
use crate::text::{baseline_for_middle, Fonts};
use crate::{Canvas, RectF};

/// Stateful software renderer. Fonts are parsed once and reused across frames.
pub struct Renderer {
    fonts: Fonts,
    theme: Theme,
}

impl Renderer {
    /// Create a renderer with a resolved theme.
    pub fn new(theme: Theme) -> Self {
        Self {
            fonts: Fonts::load(),
            theme,
        }
    }

    /// Create a renderer with the default dark Liquid Glass theme.
    pub fn default_dark() -> Self {
        Self::new(Theme::dark_glass())
    }

    pub fn fonts(&self) -> &Fonts {
        &self.fonts
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Render the M0 desktop test frame: solid background, floating glass menu
    /// bar, one rounded shadowed window, and a floating glass Dock.
    pub fn render_test_frame(&self, width: u32, height: u32) -> Canvas {
        let w = width as f32;
        let h = height as f32;
        let theme = &self.theme;
        let mut canvas = Canvas::new(width, height, theme.palette.desktop.with_alpha(255));

        self.draw_menu_bar(&mut canvas, w);
        let window = self.draw_window(&mut canvas, w, h);
        self.draw_dock(&mut canvas, w, h, window);
        canvas
    }

    /// Render the RustyOS boot splash at the default progress.
    pub fn render_splash(&self, width: u32, height: u32) -> Canvas {
        self.render_splash_with_progress(width, height, 0.68, "Preparing the desktop")
    }

    /// Render the boot splash with a progress value (0..=1) and stage label.
    pub fn render_splash_with_progress(
        &self,
        width: u32,
        height: u32,
        progress: f32,
        stage: &str,
    ) -> Canvas {
        let w = width as f32;
        let h = height as f32;
        let theme = &self.theme;
        let p = &theme.palette;
        let mut canvas = Canvas::new(width, height, p.splash_from.with_alpha(255));

        canvas.fill_rect_gradient(
            RectF::new(0.0, 0.0, w, h),
            p.splash_from.with_alpha(255),
            p.splash_to.with_alpha(255),
        );

        // Soft color fields from the brand palette.
        canvas.fill_radial_glow(
            RectF::new(0.0, 0.0, w, h),
            w * 0.16,
            h * 0.16,
            w * 0.48,
            p.splash_glow_warm.with_alpha(64),
        );
        canvas.fill_radial_glow(
            RectF::new(0.0, 0.0, w, h),
            w * 0.86,
            h * 0.82,
            w * 0.52,
            p.splash_glow_cool.with_alpha(92),
        );
        canvas.fill_radial_glow(
            RectF::new(0.0, 0.0, w, h),
            w * 0.5,
            h * 0.3,
            h * 0.52,
            brand::ICE.with_alpha(24),
        );

        // Thin ornamental glass rings, kept very subtle.
        let ring_color = Color::WHITE.with_alpha(implicit_alpha(14));
        canvas.stroke_circle(w * 0.1, h * 0.88, w * 0.24, 1.0, ring_color);
        canvas.stroke_circle(w * 0.93, h * 0.12, w * 0.17, 1.0, ring_color);
        canvas.stroke_circle(
            w * 0.93,
            h * 0.12,
            w * 0.17 + 18.0,
            1.0,
            Color::WHITE.with_alpha(implicit_alpha(8)),
        );

        // Logo mark: copper squircle with a white R.
        let mark_size = (h * 0.135).clamp(84.0, 112.0);
        let mark_cy = h * 0.3;
        let mark_rx = mark_size * 0.5;
        let mark_ry = mark_size * 0.5;
        let mark_rect = RectF::new(w * 0.5 - mark_rx, mark_cy - mark_ry, mark_size, mark_size);
        canvas.shadow_round_rect(
            mark_rect,
            mark_size * radii::ICON_CORNER_FRACTION,
            Shadow {
                color: p.shadow_tint.with_alpha(160),
                offset_y: 18.0,
                sigma: 34.0,
            },
            1.0,
        );
        canvas.fill_radial_glow(
            RectF::new(
                w * 0.5 - mark_size * 1.4,
                mark_cy - mark_size * 1.4,
                mark_size * 2.8,
                mark_size * 2.8,
            ),
            w * 0.5,
            mark_cy,
            mark_size * 1.25,
            brand::COPPER.with_alpha(implicit_alpha(34)),
        );
        canvas.fill_superellipse(
            w * 0.5,
            mark_cy,
            mark_rx,
            mark_ry,
            radii::ICON_SQUIRCLE_EXPONENT,
            brand::COPPER.lighten(0.16),
            brand::COPPER_DEEP.darken(0.14),
        );
        // Top glass sheen and rim.
        canvas.fill_superellipse(
            w * 0.5,
            mark_cy - mark_size * 0.16,
            mark_rx * 0.82,
            mark_ry * 0.5,
            radii::ICON_SQUIRCLE_EXPONENT,
            Color::WHITE.with_alpha(implicit_alpha(50)),
            Color::TRANSPARENT,
        );
        canvas.stroke_superellipse(
            w * 0.5,
            mark_cy,
            mark_rx - 0.8,
            mark_ry - 0.8,
            radii::ICON_SQUIRCLE_EXPONENT,
            1.2,
            Color::WHITE.with_alpha(implicit_alpha(140)),
            Color::WHITE.with_alpha(implicit_alpha(30)),
        );
        // Small ice highlight dot for a two-color brand mark.
        canvas.fill_circle(
            w * 0.5 + mark_size * 0.215,
            mark_cy - mark_size * 0.215,
            mark_size * 0.052,
            brand::ICE,
        );
        self.fonts.draw_center_middle(
            &mut canvas,
            crate::FontWeight::SemiBold,
            "R",
            w * 0.5 - mark_size * 0.015,
            mark_cy + mark_size * 0.01,
            mark_size * 0.58,
            Color::WHITE,
        );

        // Wordmark.
        let word_baseline = mark_cy + mark_ry + h * 0.115;
        self.fonts.draw_center_tracked(
            &mut canvas,
            crate::FontWeight::SemiBold,
            "RustyOS",
            w * 0.5,
            word_baseline,
            (h * 0.08).clamp(50.0, 68.0),
            p.text_primary,
            -1.6,
        );
        self.fonts.draw_center_tracked(
            &mut canvas,
            crate::FontWeight::SemiBold,
            "DESKTOP PREVIEW  ·  RUSTYOS",
            w * 0.5,
            word_baseline + 38.0,
            typography::CAPTION.size + 0.5,
            p.text_tertiary,
            2.2,
        );

        // Progress module.
        let progress_y = h * 0.745;
        let track_w = (w * 0.3).clamp(260.0, 380.0);
        let track_h = 6.0;
        let track = RectF::new(w * 0.5 - track_w * 0.5, progress_y, track_w, track_h);
        self.fonts.draw_center_middle(
            &mut canvas,
            crate::FontWeight::Medium,
            stage,
            w * 0.5,
            progress_y - 22.0,
            typography::SUBTEXT_SIZE,
            p.text_secondary,
        );
        canvas.fill_round_rect(
            track,
            track_h * 0.5,
            Color::WHITE.with_alpha(implicit_alpha(28)),
        );
        let clamped = progress.clamp(0.0, 1.0);
        if clamped > 0.004 {
            let fill_w = (track_w * clamped).max(track_h);
            let fill_rect = RectF::new(track.x, track.y, fill_w, track_h);
            if !theme.uses_opaque_surfaces() {
                canvas.fill_radial_glow(
                    RectF::new(fill_rect.right() - 26.0, progress_y - 22.0, 52.0, 50.0),
                    fill_rect.right(),
                    progress_y + track_h * 0.5,
                    24.0,
                    brand::ICE.with_alpha(implicit_alpha(90)),
                );
            }
            canvas.fill_round_rect_hgradient(
                fill_rect,
                track_h * 0.5,
                brand::COPPER.lighten(0.08),
                brand::ICE,
            );
            canvas.fill_circle(
                fill_rect.right() - track_h * 0.5,
                progress_y + track_h * 0.5,
                2.0,
                Color::WHITE.with_alpha(implicit_alpha(210)),
            );
        }

        // Footer.
        self.fonts.draw_center_middle(
            &mut canvas,
            crate::FontWeight::Regular,
            "Linux underneath  ·  Built in Rust",
            w * 0.5,
            h - 42.0,
            typography::FOOTNOTE.size + 0.5,
            p.text_tertiary.with_alpha(210),
        );
        canvas
    }

    fn draw_menu_bar(&self, canvas: &mut Canvas, w: f32) {
        let theme = &self.theme;
        let p = &theme.palette;
        let opaque = theme.uses_opaque_surfaces();
        let bar_h = layout::MENU_BAR_HEIGHT as f32;
        let surface = theme.surface(Material::GlassRegular);
        let fill = surface.effective_fill(opaque);
        let bar = RectF::new(0.0, 0.0, w, bar_h);
        canvas.fill_rect_gradient(bar, fill.lighten(0.065), fill.darken(0.055));
        if !opaque && surface.sheen.a > 0 {
            canvas.fill_rect_gradient(
                RectF::new(0.0, 0.0, w, bar_h * 0.55),
                surface.sheen.fade(0.55),
                surface.sheen.with_alpha(0),
            );
        }
        canvas.fill_rect(
            RectF::new(0.0, bar_h - 1.0, w, 1.0),
            p.separator.mix(surface.highlight, 0.25),
        );

        let cy = bar_h * 0.5;
        let baseline = baseline_for_middle(cy, typography::BODY.size);
        let mut x = 18.0;
        let app_w = self.fonts.draw(
            canvas,
            crate::FontWeight::SemiBold,
            "RustyOS",
            x,
            baseline,
            typography::BODY.size,
            p.text_primary,
        );
        x += app_w + 22.0;

        // Status items are measured first so menus can stop before overlap.
        let clock = "Thu 17 Dec  9:41 AM";
        let clock_px = typography::SUBTEXT_SIZE;
        let clock_w = self.fonts.width(crate::FontWeight::Medium, clock, clock_px);
        let mut right = w - 18.0;
        let clock_x = right - clock_w;
        self.fonts.draw(
            canvas,
            crate::FontWeight::Medium,
            clock,
            clock_x,
            baseline_for_middle(cy, clock_px),
            clock_px,
            p.text_primary,
        );
        right = clock_x - 15.0;
        let status_glyphs = [
            (Glyph::Battery, 19.0f32),
            (Glyph::Wifi, 17.0),
            (Glyph::ControlCenter, 17.0),
            (Glyph::Search, 15.0),
        ];
        for (glyph, size) in status_glyphs {
            let cx = right - size * 0.5;
            draw_glyph(canvas, glyph, cx, cy, size, p.text_primary.with_alpha(236));
            right -= size + 14.0;
        }

        let menus = ["File", "Edit", "View", "Window", "Help"];
        for (index, menu) in menus.iter().enumerate() {
            let menu_w = self
                .fonts
                .width(crate::FontWeight::Regular, menu, typography::BODY.size);
            if x + menu_w > right - 24.0 {
                break;
            }
            let color = if index == 0 {
                p.text_primary.with_alpha(240)
            } else {
                p.text_secondary
            };
            self.fonts.draw(
                canvas,
                crate::FontWeight::Regular,
                menu,
                x,
                baseline,
                typography::BODY.size,
                color,
            );
            x += menu_w + 21.0;
        }
    }

    fn draw_window(&self, canvas: &mut Canvas, w: f32, h: f32) -> RectF {
        let theme = &self.theme;
        let p = &theme.palette;
        let opaque = theme.uses_opaque_surfaces();
        let window_w = (w - 200.0).min(852.0);
        let window_h = (h - 220.0).min(552.0);
        let window_x = (w - window_w) * 0.5;
        let window_y =
            layout::MENU_BAR_HEIGHT as f32 + (h - layout::MENU_BAR_HEIGHT as f32 - window_h) * 0.4;
        let window = RectF::new(window_x, window_y, window_w, window_h);
        let radius = radii::REGULAR as f32;
        let toolbar_h = layout::TOOLBAR_HEIGHT as f32;
        let sidebar_w = layout::SIDEBAR_WIDTH as f32;
        let thick = theme.surface(Material::GlassThick);

        // Window shadows and glass body.
        canvas.shadow_round_rect(window, radius, thick.ambient, 1.0);
        canvas.shadow_round_rect(window, radius, thick.contact, 1.0);
        let body_fill = thick.effective_fill(opaque);
        canvas.fill_round_rect_gradient(
            window,
            radius,
            body_fill.lighten(0.075),
            body_fill.darken(0.06),
        );
        if !opaque && thick.sheen.a > 0 {
            canvas.fill_round_rect_sheen(window, radius, thick.sheen);
        }

        // Subtle warm/cool bloom inside the glass body.
        if !opaque {
            canvas.fill_radial_glow(
                window.inset(2.0),
                window.x + 130.0,
                window.y + 70.0,
                330.0,
                p.accent.with_alpha(implicit_alpha(18)),
            );
        }

        // Sidebar and content panels, clipped to the rounded window.
        let sidebar = RectF::new(
            window.x,
            window.y + toolbar_h,
            sidebar_w,
            window.h - toolbar_h,
        );
        let sidebar_fill = p.sidebar_bg.with_alpha(if opaque { 255 } else { 176 });
        canvas.fill_rect_clipped_round(
            sidebar,
            window,
            radius,
            sidebar_fill.lighten(0.035),
            sidebar_fill.darken(0.025),
        );
        let content = RectF::new(
            window.x + sidebar_w,
            window.y + toolbar_h,
            window.w - sidebar_w,
            window.h - toolbar_h,
        );
        let content_fill = p.content_bg.with_alpha(if opaque { 255 } else { 168 });
        canvas.fill_rect_clipped_round(
            content,
            window,
            radius,
            content_fill.lighten(0.02),
            content_fill.darken(0.02),
        );

        // Toolbar tint overlay.
        let toolbar = RectF::new(window.x, window.y, window.w, toolbar_h);
        let title_fill = p.titlebar_bg.with_alpha(if opaque { 255 } else { 96 });
        canvas.fill_rect_clipped_round(
            toolbar,
            window,
            radius,
            title_fill.lighten(0.04),
            title_fill.darken(0.03),
        );

        // Content bloom.
        if !opaque {
            canvas.fill_radial_glow(
                RectF::new(
                    content.x + 2.0,
                    content.y + 2.0,
                    content.w - 4.0,
                    content.h - 4.0,
                ),
                content.right() - 60.0,
                content.y + 16.0,
                280.0,
                p.accent.with_alpha(implicit_alpha(36)),
            );
            canvas.fill_radial_glow(
                RectF::new(
                    content.x + 2.0,
                    content.y + 2.0,
                    content.w - 4.0,
                    content.h - 4.0,
                ),
                content.x + 60.0,
                content.bottom() - 20.0,
                220.0,
                brand::COPPER.with_alpha(implicit_alpha(14)),
            );
        }

        // Dividers.
        canvas.fill_rect(
            RectF::new(window.x + 1.0, window.y + toolbar_h, window.w - 2.0, 1.0),
            p.separator,
        );
        canvas.fill_rect(
            RectF::new(
                window.x + sidebar_w,
                window.y + toolbar_h + 1.0,
                1.0,
                window.h - toolbar_h - 2.0,
            ),
            p.separator,
        );

        // Window outline.
        canvas.stroke_round_rect_specular(
            window.inset(0.5),
            radius - 0.5,
            1.0,
            thick.border,
            thick.highlight,
        );

        self.draw_titlebar(canvas, &window, toolbar_h);
        self.draw_sidebar(canvas, &window, sidebar_w, toolbar_h);
        self.draw_window_content(canvas, &window, sidebar_w, toolbar_h);

        window
    }

    fn draw_titlebar(&self, canvas: &mut Canvas, window: &RectF, toolbar_h: f32) {
        let theme = &self.theme;
        let p = &theme.palette;
        let cy = window.y + toolbar_h * 0.5;

        // Window controls.
        let controls = [
            (window.x + 22.0, p.control_close),
            (window.x + 42.0, p.control_minimize),
            (window.x + 62.0, p.control_zoom),
        ];
        for (cx, color) in controls {
            canvas.fill_circle_gradient(cx, cy, 6.2, color.lighten(0.18), color.darken(0.08));
            canvas.stroke_circle(cx, cy, 6.2, 1.0, color.darken(0.28).with_alpha(130));
            canvas.fill_circle(cx - 1.8, cy - 2.0, 1.35, Color::WHITE.with_alpha(72));
        }

        // Back and forward navigation.
        draw_glyph(
            canvas,
            Glyph::ChevronLeft,
            window.x + 96.0,
            cy,
            14.0,
            p.text_secondary.with_alpha(210),
        );
        draw_glyph(
            canvas,
            Glyph::ChevronRight,
            window.x + 120.0,
            cy,
            14.0,
            p.text_tertiary.with_alpha(170),
        );

        // Centered title.
        self.fonts.draw_center_middle(
            canvas,
            crate::FontWeight::Medium,
            "RustyOS — M0 Preview",
            window.center_x(),
            cy,
            typography::BODY.size,
            p.text_primary.with_alpha(225),
        );

        // Search button on the right.
        draw_glyph(
            canvas,
            Glyph::Search,
            window.right() - 26.0,
            cy,
            15.0,
            p.text_secondary,
        );
    }

    fn draw_sidebar(&self, canvas: &mut Canvas, window: &RectF, sidebar_w: f32, toolbar_h: f32) {
        let theme = &self.theme;
        let p = &theme.palette;
        let sx = window.x;
        let sy = window.y + toolbar_h;
        let sh = window.h - toolbar_h;

        let header_baseline = sy + 28.0;
        self.fonts.draw_tracked(
            canvas,
            crate::FontWeight::SemiBold,
            "FAVORITES",
            sx + 20.0,
            header_baseline,
            typography::CAPTION.size,
            p.text_tertiary,
            0.9,
        );

        let favorites = [
            ("Home", Glyph::Home, false),
            ("Desktop", Glyph::Desktop, true),
            ("Documents", Glyph::Document, false),
            ("Downloads", Glyph::Download, false),
            ("Applications", Glyph::Apps, false),
        ];
        let mut row_y = sy + 38.0;
        for (label, glyph, selected) in favorites {
            self.draw_sidebar_row(canvas, window, sx, sidebar_w, row_y, label, glyph, selected);
            row_y += 30.0;
        }

        let locations_header = row_y + 22.0;
        self.fonts.draw_tracked(
            canvas,
            crate::FontWeight::SemiBold,
            "LOCATIONS",
            sx + 20.0,
            locations_header,
            typography::CAPTION.size,
            p.text_tertiary,
            0.9,
        );
        row_y += 32.0;
        for (label, glyph, selected) in [
            ("RustyOS Disk", Glyph::Disk, false),
            ("Network", Glyph::Network, false),
        ] {
            self.draw_sidebar_row(canvas, window, sx, sidebar_w, row_y, label, glyph, selected);
            row_y += 30.0;
        }

        // Small footer badge.
        let badge = RectF::new(sx + 14.0, sy + sh - 40.0, sidebar_w - 28.0, 26.0);
        let surface = theme.surface(Material::GlassClear);
        let opaque = theme.uses_opaque_surfaces();
        canvas.fill_round_rect(
            badge,
            8.0,
            surface
                .effective_fill(opaque)
                .with_alpha(if opaque { 255 } else { 64 }),
        );
        canvas.stroke_round_rect(badge.inset(0.5), 7.5, 1.0, surface.border.with_alpha(70));
        canvas.fill_circle(badge.x + 14.0, badge.center_y(), 4.0, brand::COPPER);
        self.fonts.draw_middle(
            canvas,
            crate::FontWeight::Medium,
            "RustyOS 0.1 · M0",
            badge.x + 25.0,
            badge.center_y(),
            typography::FOOTNOTE.size,
            p.text_secondary,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_sidebar_row(
        &self,
        canvas: &mut Canvas,
        window: &RectF,
        sx: f32,
        sidebar_w: f32,
        row_y: f32,
        label: &str,
        glyph: Glyph,
        selected: bool,
    ) {
        let theme = &self.theme;
        let p = &theme.palette;
        let row = RectF::new(sx + 10.0, row_y, sidebar_w - 20.0, 28.0);
        let _ = window;
        if selected {
            let surface = theme.surface(Material::GlassTinted);
            let fill = surface.effective_fill(theme.uses_opaque_surfaces());
            canvas.fill_round_rect_gradient(row, 8.0, fill.lighten(0.04), fill.darken(0.03));
            canvas.stroke_round_rect(row.inset(0.5), 7.5, 1.0, p.accent_border.with_alpha(120));
        }
        let color = if selected {
            p.text_primary
        } else {
            p.text_secondary
        };
        let icon_color = if selected {
            p.accent.lighten(0.32)
        } else {
            p.text_tertiary
        };
        draw_glyph(
            canvas,
            glyph,
            row.x + 16.0,
            row.center_y(),
            15.0,
            icon_color,
        );
        self.fonts.draw_middle(
            canvas,
            if selected {
                crate::FontWeight::Medium
            } else {
                crate::FontWeight::Regular
            },
            label,
            row.x + 34.0,
            row.center_y(),
            typography::BODY.size,
            color,
        );
    }

    fn draw_window_content(
        &self,
        canvas: &mut Canvas,
        window: &RectF,
        sidebar_w: f32,
        toolbar_h: f32,
    ) {
        let theme = &self.theme;
        let p = &theme.palette;
        let opaque = theme.uses_opaque_surfaces();
        let cx = window.x + sidebar_w;
        let cy = window.y + toolbar_h;
        let cw = window.w - sidebar_w;
        let ch = window.h - toolbar_h;
        let pad = 32.0;

        // Eyebrow.
        self.fonts.draw_tracked(
            canvas,
            crate::FontWeight::SemiBold,
            "MILESTONE M0  ·  FOUNDATIONS",
            cx + pad,
            cy + 42.0,
            typography::CAPTION.size,
            p.accent.lighten(0.32),
            1.6,
        );

        // Title and subtitle.
        self.fonts.draw_tracked(
            canvas,
            crate::FontWeight::SemiBold,
            "Welcome to RustyOS",
            cx + pad,
            cy + 88.0,
            32.0,
            p.text_primary,
            -0.5,
        );
        self.fonts.draw(
            canvas,
            crate::FontWeight::Regular,
            "A fast, Linux-based desktop with a Liquid Glass interface, built in Rust.",
            cx + pad,
            cy + 116.0,
            14.0,
            p.text_secondary,
        );

        // Primary status card.
        let card = RectF::new(cx + pad, cy + 142.0, cw - pad * 2.0, 110.0);
        self.draw_card(canvas, card, 14.0, Material::GlassRegular, 0.65);
        let badge_cx = card.x + 46.0;
        let badge_cy = card.center_y();
        if !opaque {
            canvas.fill_radial_glow(
                RectF::new(badge_cx - 40.0, badge_cy - 40.0, 80.0, 80.0),
                badge_cx,
                badge_cy,
                40.0,
                p.accent.with_alpha(implicit_alpha(64)),
            );
        }
        canvas.fill_circle_gradient(
            badge_cx,
            badge_cy,
            20.0,
            p.accent.lighten(0.22),
            p.accent.darken(0.12),
        );
        canvas.stroke_circle(
            badge_cx,
            badge_cy,
            20.0,
            1.0,
            p.accent.lighten(0.5).with_alpha(120),
        );
        draw_glyph(
            canvas,
            Glyph::Check,
            badge_cx,
            badge_cy,
            21.0,
            p.text_on_accent,
        );

        self.fonts.draw(
            canvas,
            crate::FontWeight::SemiBold,
            "First frame committed",
            card.x + 80.0,
            card.y + 47.0,
            16.0,
            p.text_primary,
        );
        self.fonts.draw(
            canvas,
            crate::FontWeight::Regular,
            &format!(
                "Headless software renderer  ·  {} × {}",
                canvas.width(),
                canvas.height()
            ),
            card.x + 80.0,
            card.y + 70.0,
            12.5,
            p.text_secondary,
        );
        self.fonts.draw(
            canvas,
            crate::FontWeight::Regular,
            "Rounded shadowed window, glass sidebar and floating Dock.",
            card.x + 80.0,
            card.y + 89.0,
            11.5,
            p.text_tertiary,
        );

        // M0 pill in the card corner.
        let pill = RectF::new(card.right() - 64.0, card.y + 18.0, 46.0, 24.0);
        let pill_fill = theme.surface(Material::GlassTinted).effective_fill(opaque);
        canvas.fill_round_rect(pill, 12.0, pill_fill);
        canvas.stroke_round_rect(pill.inset(0.5), 11.5, 1.0, p.accent_border.with_alpha(130));
        self.fonts.draw_center_middle(
            canvas,
            crate::FontWeight::SemiBold,
            "M0",
            pill.center_x(),
            pill.center_y(),
            typography::FOOTNOTE.size,
            p.text_primary,
        );

        // Three feature tiles.
        let tiles_y = card.bottom() + 16.0;
        let gap = 14.0;
        let tile_w = (cw - pad * 2.0 - gap * 2.0) / 3.0;
        let tiles = [
            ("Design tokens", "Shared Rust constants", Glyph::Palette),
            (
                "Software renderer",
                "Deterministic CPU pixels",
                Glyph::Layers,
            ),
            ("Bootable image", "Pinned Linux + Rust init", Glyph::Chip),
        ];
        for (index, (title, description, glyph)) in tiles.iter().enumerate() {
            let tile = RectF::new(
                cx + pad + index as f32 * (tile_w + gap),
                tiles_y,
                tile_w,
                102.0,
            );
            self.draw_card(canvas, tile, 14.0, Material::GlassClear, 0.35);
            let tile_cx = tile.x + 32.0;
            let tile_cy = tile.y + 33.0;
            canvas.fill_superellipse(
                tile_cx,
                tile_cy,
                15.0,
                15.0,
                radii::ICON_SQUIRCLE_EXPONENT,
                p.accent
                    .with_alpha(if opaque { 255 } else { 64 })
                    .lighten(0.08),
                p.accent
                    .with_alpha(if opaque { 255 } else { 44 })
                    .darken(0.08),
            );
            canvas.stroke_superellipse(
                tile_cx,
                tile_cy,
                14.4,
                14.4,
                radii::ICON_SQUIRCLE_EXPONENT,
                1.0,
                p.accent.lighten(0.5).with_alpha(110),
                p.accent.lighten(0.2).with_alpha(40),
            );
            draw_glyph(
                canvas,
                *glyph,
                tile_cx,
                tile_cy,
                15.0,
                p.accent.lighten(0.42),
            );
            self.fonts.draw(
                canvas,
                crate::FontWeight::Medium,
                title,
                tile.x + 18.0,
                tile.y + 68.0,
                13.0,
                p.text_primary,
            );
            self.fonts.draw(
                canvas,
                crate::FontWeight::Regular,
                description,
                tile.x + 18.0,
                tile.y + 86.0,
                11.0,
                p.text_secondary,
            );
        }

        // Footer line.
        let footer_baseline = window.bottom() - 22.0;
        self.fonts.draw(
            canvas,
            crate::FontWeight::Regular,
            "docs/plans/M0.md  ·  Foundations",
            cx + pad,
            footer_baseline,
            10.5,
            p.text_tertiary,
        );
        let brand_text = "RustyOS";
        let brand_w = self
            .fonts
            .width(crate::FontWeight::Medium, brand_text, 11.0);
        self.fonts.draw(
            canvas,
            crate::FontWeight::Medium,
            brand_text,
            window.right() - pad - brand_w,
            footer_baseline,
            11.0,
            p.text_secondary,
        );
        canvas.fill_circle(
            window.right() - pad - brand_w - 10.0,
            footer_baseline - 4.0,
            3.2,
            brand::COPPER,
        );
        let _ = ch;
    }

    /// Draw a small rounded glass card with shadow, sheen, and specular border.
    fn draw_card(
        &self,
        canvas: &mut Canvas,
        rect: RectF,
        radius: f32,
        material: Material,
        shadow_opacity: f32,
    ) {
        let theme = &self.theme;
        let opaque = theme.uses_opaque_surfaces();
        let surface = theme.surface(material);
        canvas.shadow_round_rect(
            rect,
            radius,
            Shadow {
                color: theme.palette.shadow_tint.with_alpha(implicit_alpha(120)),
                offset_y: 8.0,
                sigma: 16.0,
            },
            shadow_opacity,
        );
        let fill = surface.effective_fill(opaque);
        canvas.fill_round_rect_gradient(rect, radius, fill.lighten(0.045), fill.darken(0.035));
        if !opaque && surface.sheen.a > 0 {
            canvas.fill_round_rect_sheen(rect, radius, surface.sheen.fade(0.6));
        }
        canvas.stroke_round_rect_specular(
            rect.inset(0.5),
            (radius - 0.5).max(0.0),
            1.0,
            surface.border,
            surface.highlight,
        );
    }

    fn draw_dock(&self, canvas: &mut Canvas, w: f32, h: f32, window: RectF) {
        let theme = &self.theme;
        let p = &theme.palette;
        let opaque = theme.uses_opaque_surfaces();
        let icon_size = 48.0f32;
        let padding_x = 14.0f32;
        let gap = layout::DOCK_GAP as f32;
        let divider_zone = 16.0f32;
        let dock_w = padding_x * 2.0 + icon_size * 7.0 + gap * 5.0 + divider_zone;
        let dock_h = 70.0f32;
        let dock_x = (w - dock_w) * 0.5;
        let dock_y = h - layout::DOCK_BOTTOM_MARGIN as f32 - dock_h;
        let dock = RectF::new(dock_x, dock_y, dock_w, dock_h);
        let radius = layout::DOCK_RADIUS as f32;

        // Smart hide in M0: the reference frame keeps the Dock visible, but an
        // overlapping window is a useful guard for small framebuffer modes.
        let overlaps = window.bottom() > dock.y + 6.0;
        if overlaps && h < 600.0 {
            return;
        }

        let surface = theme.surface(Material::GlassRegular);
        // Dock shadow is slightly stronger and softer than a small card.
        let soft_shadow = Shadow {
            color: p.shadow_tint.with_alpha(implicit_alpha(150)),
            offset_y: 18.0,
            sigma: 30.0,
        };
        canvas.shadow_round_rect(dock, radius, soft_shadow, 1.0);
        canvas.draw_glass_surface(dock, radius, &surface, opaque, 0.95);

        let icons = [
            AppIcon::Files,
            AppIcon::Terminal,
            AppIcon::Notes,
            AppIcon::Settings,
            AppIcon::Photos,
            AppIcon::Music,
        ];
        let icon_cy = dock_y + 31.0;
        let first_cx = dock_x + padding_x + icon_size * 0.5;
        for (index, icon) in icons.iter().enumerate() {
            let cx = first_cx + index as f32 * (icon_size + gap);
            draw_app_icon(canvas, cx, icon_cy, icon_size, *icon, theme);
            if index == 0 {
                canvas.fill_round_rect(
                    RectF::new(cx - 6.0, dock_y + dock_h - 10.0, 12.0, 3.0),
                    1.5,
                    p.dock_indicator.with_alpha(if opaque { 255 } else { 220 }),
                );
            } else if index == 1 {
                canvas.fill_circle(
                    cx,
                    dock_y + dock_h - 8.5,
                    2.0,
                    p.dock_indicator.with_alpha(if opaque { 255 } else { 200 }),
                );
            }
        }

        // Divider.
        let divider_cx = dock_x + padding_x + icon_size * 6.0 + gap * 5.0 + divider_zone * 0.5;
        canvas.fill_round_rect(
            RectF::new(divider_cx - 0.5, dock_y + 15.0, 1.0, dock_h - 30.0),
            0.5,
            p.separator.mix(surface.highlight, 0.18),
        );

        // Trash at the end.
        let trash_cx = dock_x + dock_w - padding_x - icon_size * 0.5;
        draw_app_icon(canvas, trash_cx, icon_cy, icon_size, AppIcon::Trash, theme);
    }
}

fn implicit_alpha(value: u8) -> u8 {
    value
}

/// Convenience helper: render the M0 first frame with default tokens.
pub fn render_test_frame(width: u32, height: u32) -> Canvas {
    Renderer::default_dark().render_test_frame(width, height)
}

/// Convenience helper: render the splash with default tokens and progress.
pub fn render_splash(width: u32, height: u32) -> Canvas {
    Renderer::default_dark().render_splash(width, height)
}

/// Convenience helper: render the splash with explicit progress.
pub fn render_splash_progress(width: u32, height: u32, progress: f32, stage: &str) -> Canvas {
    Renderer::default_dark().render_splash_with_progress(width, height, progress, stage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_frame_has_expected_size_and_content() {
        let renderer = Renderer::default_dark();
        let frame = renderer.render_test_frame(1280, 800);
        assert_eq!(frame.width(), 1280);
        assert_eq!(frame.height(), 800);
        assert!(frame.is_visually_nonempty());
        // Desktop corner is the flat desktop color in the reference frame.
        assert_eq!(
            frame.pixel(4, 760),
            renderer.theme().palette.desktop.with_alpha(255)
        );
        // Center is inside the test window and must not be the desktop color.
        assert_ne!(frame.pixel(640, 400).r, 11);
    }

    #[test]
    fn splash_renders_and_uses_progress() {
        let renderer = Renderer::default_dark();
        let early = renderer.render_splash_with_progress(1280, 800, 0.12, "Loading");
        let late = renderer.render_splash_with_progress(1280, 800, 0.9, "Ready");
        assert!(early.is_visually_nonempty());
        assert_ne!(early.checksum(), late.checksum());
        assert!(!early.data().is_empty());
    }

    #[test]
    fn render_is_deterministic_across_runs_and_sizes() {
        let renderer = Renderer::default_dark();
        let a = renderer.render_test_frame(1024, 768);
        let b = renderer.render_test_frame(1024, 768);
        assert_eq!(a.checksum(), b.checksum());
        assert!(a.is_visually_nonempty());
    }

    #[test]
    fn opaque_theme_keeps_frame_nonempty_and_differs() {
        let glass = Renderer::new(Theme::dark_glass());
        let classic = Renderer::new(Theme::classic_dark());
        let a = glass.render_test_frame(640, 480);
        let b = classic.render_test_frame(640, 480);
        assert!(a.is_visually_nonempty() && b.is_visually_nonempty());
        assert_ne!(a.checksum(), b.checksum());
    }

    #[test]
    fn accent_change_changes_the_frame() {
        let blue = Renderer::default_dark().render_test_frame(640, 480);
        let purple = Renderer::new(Theme::dark_glass().with_accent(
            design_tokens::theme::Accent::Purple.color(design_tokens::Appearance::Dark),
        ))
        .render_test_frame(640, 480);
        assert_ne!(blue.checksum(), purple.checksum());
    }
}
