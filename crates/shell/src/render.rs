//! Desktop layers and overlays: wallpaper, menu bar, Dock, menus, Control
//! Center, Launcher, About dialog, and the pointer.

use design_tokens::theme::Accent;
use design_tokens::tokens::{brand, layout as tokens};
use design_tokens::{Appearance, Color, Material, Theme};
use glass_render::icons::{draw_app_icon, draw_glyph, AppIcon, Glyph};
use glass_render::{Canvas, FontWeight, Fonts, RectF};

use crate::animation::dock_bounce_offset;
use crate::apps::{filter_apps, AppKind, DesktopNotification, LauncherResult};
use crate::layout::*;
use crate::settings::{SessionSettings, ThemePreset};
use crate::ui::{draw_button, draw_toggle, truncate_to_width};
use crate::wallpaper::render_wallpaper;

// ---------- Wallpaper + desktop icons (opaque cache) ----------

pub fn render_desktop_background(
    width: u32,
    height: u32,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
) -> Canvas {
    let mut canvas = render_wallpaper(settings.wallpaper, width, height);
    let p = &theme.palette;
    let surface = theme.surface(Material::GlassRegular);
    if settings.show_desktop_icons {
        for (action, rect) in desktop_icon_rects() {
            let cx = rect.center_x();
            let cy = rect.y + 27.0;
            let tile = RectF::new(cx - 23.0, cy - 23.0, 46.0, 46.0);
            match action {
                DesktopIconAction::Home | DesktopIconAction::Documents => {
                    canvas.shadow_round_rect(tile, 12.0, surface.contact, 0.8);
                    let fill = surface.fill.with_alpha(surface.fill.a.max(150));
                    canvas.fill_round_rect_gradient(
                        tile,
                        12.0,
                        fill.lighten(0.06),
                        fill.darken(0.04),
                    );
                    canvas.stroke_round_rect_specular(
                        tile.inset(0.5),
                        11.5,
                        1.0,
                        surface.border,
                        surface.highlight,
                    );
                    let glyph = match action {
                        DesktopIconAction::Home => Glyph::Home,
                        _ => Glyph::Folder,
                    };
                    let ink = match action {
                        DesktopIconAction::Home => Color::WHITE.with_alpha(235),
                        _ => brand::COPPER.lighten(0.25).with_alpha(245),
                    };
                    draw_glyph(&mut canvas, glyph, cx, cy, 22.0, ink);
                }
                DesktopIconAction::Trash => {
                    draw_app_icon(&mut canvas, cx, cy, 46.0, AppIcon::Trash, theme);
                }
            }
            let label = match action {
                DesktopIconAction::Home => "Home",
                DesktopIconAction::Documents => "Documents",
                DesktopIconAction::Trash => "Trash",
            };
            fonts.draw_center_middle(
                &mut canvas,
                FontWeight::Medium,
                label,
                cx,
                rect.y + 66.0,
                11.5,
                Color::WHITE.with_alpha(240),
            );
        }
    }
    let _ = p;
    canvas
}

// ---------- Menu bar layer ----------

pub fn render_menubar_layer(
    width: u32,
    fonts: &Fonts,
    active_app: &str,
    clock: &str,
    theme: &Theme,
) -> Canvas {
    let w = width as f32;
    let mut canvas = Canvas::new_layer(width, MENU_BAR_H as u32);
    let p = &theme.palette;
    let opaque = theme.uses_opaque_surfaces();
    let surface = theme.surface(Material::GlassThick);
    let bg = if opaque {
        p.titlebar_bg.with_alpha(255)
    } else {
        surface
            .effective_fill(false)
            .with_alpha(match theme.appearance {
                Appearance::Light => 214,
                Appearance::Dark => 196,
            })
    };
    canvas.fill_rect_gradient(
        RectF::new(0.0, 0.0, w, MENU_BAR_H),
        bg.lighten(0.05),
        bg.darken(0.02),
    );
    canvas.fill_rect(RectF::new(0.0, MENU_BAR_H - 1.0, w, 1.0), p.separator);

    let mb = menu_bar_layout(width, fonts, active_app, clock);
    // Original RustyOS mark: round copper/ice tile with an R.
    let logo_x = mb.system.x + 12.0;
    let logo_y = 15.0;
    canvas.fill_circle_gradient(
        logo_x,
        logo_y,
        8.5,
        brand::COPPER.lighten(0.18),
        brand::COPPER_DEEP,
    );
    canvas.fill_circle_gradient(
        logo_x,
        logo_y,
        4.5,
        brand::ICE.lighten(0.2),
        brand::ICE.with_alpha(90),
    );
    fonts.draw_center_middle(
        &mut canvas,
        FontWeight::SemiBold,
        "R",
        logo_x,
        logo_y,
        11.0,
        Color::hex(0x08111F).with_alpha(235),
    );
    fonts.draw_middle(
        &mut canvas,
        FontWeight::SemiBold,
        "RustyOS",
        mb.system.x + 26.0,
        15.0,
        13.0,
        p.text_primary,
    );
    let is_desktop_label = active_app == "Desktop";
    fonts.draw_middle(
        &mut canvas,
        FontWeight::Regular,
        active_app,
        mb.app.x + 10.0,
        15.0,
        13.0,
        if is_desktop_label {
            p.text_tertiary
        } else {
            p.text_primary
        },
    );
    draw_glyph(
        &mut canvas,
        Glyph::Wifi,
        mb.wifi.0,
        mb.wifi.1 + 0.5,
        14.0,
        p.text_secondary,
    );
    draw_glyph(
        &mut canvas,
        Glyph::Battery,
        mb.battery.0,
        mb.battery.1 + 0.5,
        18.0,
        p.text_secondary,
    );
    draw_glyph(
        &mut canvas,
        Glyph::Search,
        mb.search.center_x(),
        15.0,
        15.0,
        p.text_secondary,
    );
    draw_glyph(
        &mut canvas,
        Glyph::ControlCenter,
        mb.control.center_x(),
        15.0,
        15.5,
        p.text_secondary,
    );
    fonts.draw_center_middle(
        &mut canvas,
        FontWeight::Medium,
        clock,
        mb.clock.center_x(),
        15.0,
        12.0,
        p.text_primary,
    );
    canvas
}

// ---------- Dock layer ----------

#[allow(clippy::too_many_arguments)]
pub fn render_dock_layer(
    width: u32,
    height: u32,
    fonts: &Fonts,
    running: &[bool; DOCK_APP_COUNT],
    hovered: Option<usize>,
    hover_progress: f32,
    bounce: Option<(usize, f32)>,
    theme: &Theme,
) -> (Canvas, i32) {
    let layout = dock_layout(width, height);
    let origin_y = ((layout.dock.y - 42.0).max(0.0)).round() as i32;
    let layer_h = (height as i32 - origin_y).max(1) as u32;
    let mut canvas = Canvas::new_layer(width, layer_h);
    let p = &theme.palette;
    let opaque = theme.uses_opaque_surfaces();
    let surface = theme.surface(Material::GlassThick);
    let dock = layout.dock.translate(0.0, -origin_y as f32);
    let radius = tokens::DOCK_RADIUS as f32;

    canvas.shadow_round_rect(dock, radius, surface.ambient, 1.0);
    canvas.shadow_round_rect(dock, radius, surface.contact, 1.0);
    let fill = if opaque {
        surface.effective_fill(true)
    } else {
        surface
            .effective_fill(false)
            .with_alpha(match theme.appearance {
                Appearance::Light => 214,
                Appearance::Dark => 188,
            })
    };
    canvas.fill_round_rect_gradient(dock, radius, fill.lighten(0.06), fill.darken(0.03));
    if !opaque && surface.sheen.a > 0 {
        canvas.fill_round_rect_sheen(dock, radius, surface.sheen.fade(0.55));
    }
    canvas.stroke_round_rect_specular(
        dock.inset(0.5),
        (radius - 0.5).max(0.0),
        1.0,
        surface.border,
        surface.highlight,
    );

    // Divider between apps and Trash.
    let divider_x = dock.x
        + tokens::DOCK_PADDING_X as f32
        + tokens::DOCK_ICON_DEFAULT as f32 * DOCK_APP_COUNT as f32
        + tokens::DOCK_GAP as f32 * (DOCK_APP_COUNT as f32 - 1.0)
        + 8.0;
    canvas.fill_rect(
        RectF::new(divider_x - 0.5, dock.y + 18.0, 1.0, dock.h - 36.0),
        p.separator.with_alpha(180),
    );

    let base_y = dock.y + 31.0;
    let base_icon = tokens::DOCK_ICON_DEFAULT as f32;
    let mag = hover_progress.clamp(0.0, 1.0);
    for index in 0..=DOCK_APP_COUNT {
        let (cx, _) = dock_icon_center(&layout, index);
        let is_hovered = hovered == Some(index);
        let distance = hovered.map(|h| index.abs_diff(h)).unwrap_or(usize::MAX);
        let (grow, lift) = match distance {
            0 => (9.0 * mag, 3.0 * mag),
            1 => (2.5 * mag, 0.8 * mag),
            _ => (0.0, 0.0),
        };
        let size = base_icon + grow;
        let bounce_y = match bounce {
            Some((bounce_index, t)) if bounce_index == index => dock_bounce_offset(t),
            _ => 0.0,
        };
        let cy = base_y - lift + bounce_y;
        if index == DOCK_APP_COUNT {
            draw_app_icon(&mut canvas, cx, cy, size, AppIcon::Trash, theme);
        } else {
            let kind = AppKind::ALL[index];
            draw_app_icon(&mut canvas, cx, cy, size, kind.icon(), theme);
            if running.get(index).copied().unwrap_or(false) {
                canvas.fill_circle(
                    cx,
                    dock.y + dock.h - 8.0,
                    2.2,
                    p.dock_indicator.with_alpha(235),
                );
            }
        }
        if is_hovered {
            let label = if index == DOCK_APP_COUNT {
                "Trash".to_string()
            } else {
                AppKind::ALL[index].short_name().to_string()
            };
            let pill_w = fonts.width(FontWeight::Medium, &label, 11.0) + 18.0;
            let pill = RectF::new(
                (cx - pill_w * 0.5).clamp(4.0, width as f32 - pill_w - 4.0),
                dock.y - 30.0 - 5.0 * (1.0 - mag),
                pill_w,
                22.0,
            );
            canvas.shadow_round_rect(
                pill,
                8.0,
                design_tokens::Shadow {
                    color: Color::BLACK.with_alpha(90),
                    offset_y: 2.0,
                    sigma: 5.0,
                },
                1.0,
            );
            canvas.fill_round_rect(
                pill,
                8.0,
                theme.surface(Material::GlassThick).effective_fill(true),
            );
            canvas.stroke_round_rect(pill.inset(0.5), 7.5, 1.0, p.separator);
            fonts.draw_center_middle(
                &mut canvas,
                FontWeight::Medium,
                &label,
                pill.center_x(),
                pill.center_y(),
                11.0,
                p.text_primary,
            );
        }
    }
    (canvas, origin_y)
}

// ---------- Popovers ----------

fn draw_popover(canvas: &mut Canvas, rect: RectF, radius: f32, theme: &Theme) {
    let opaque = theme.uses_opaque_surfaces();
    let surface = theme.surface(Material::GlassThick);
    let fill = if opaque {
        surface.effective_fill(true)
    } else {
        surface
            .effective_fill(false)
            .with_alpha(match theme.appearance {
                Appearance::Light => 242,
                Appearance::Dark => 234,
            })
    };
    canvas.shadow_round_rect(rect, radius, surface.ambient, 1.0);
    canvas.shadow_round_rect(rect, radius, surface.contact, 1.0);
    canvas.fill_round_rect_gradient(rect, radius, fill.lighten(0.04), fill.darken(0.03));
    if !opaque && surface.sheen.a > 0 {
        canvas.fill_round_rect_sheen(rect, radius, surface.sheen.fade(0.5));
    }
    canvas.stroke_round_rect_specular(
        rect.inset(0.5),
        (radius - 0.5).max(0.0),
        1.0,
        surface.border,
        surface.highlight,
    );
}

fn draw_menu_row(
    canvas: &mut Canvas,
    rect: RectF,
    label: &str,
    hovered: bool,
    danger: bool,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    if hovered {
        canvas.fill_round_rect(rect, 7.0, p.selection.with_alpha(p.selection.a.max(80)));
    }
    let color = if danger { p.danger } else { p.text_primary };
    fonts.draw_middle(
        canvas,
        FontWeight::Regular,
        label,
        rect.x + 12.0,
        rect.center_y(),
        12.5,
        color,
    );
}

pub fn draw_system_menu(
    canvas: &mut Canvas,
    theme: &Theme,
    fonts: &Fonts,
    hovered: Option<SystemMenuItem>,
) {
    let p = &theme.palette;
    let (panel, items) = system_menu_layout();
    draw_popover(canvas, panel, 12.0, theme);
    for (item, rect) in items {
        let (label, danger) = match item {
            SystemMenuItem::About => ("About This System", false),
            SystemMenuItem::Settings => ("System Settings", false),
            SystemMenuItem::Gallery => ("Wallpaper Gallery", false),
            SystemMenuItem::Lock => ("Lock Screen", false),
            SystemMenuItem::Restart => ("Restart...", false),
            SystemMenuItem::Shutdown => ("Shut Down...", true),
        };
        let hovered = hovered == Some(item);
        draw_menu_row(canvas, rect, label, hovered, danger, theme, fonts);
    }
    let sep_y = items[2].1.bottom() + 8.0;
    canvas.fill_rect(
        RectF::new(panel.x + 10.0, sep_y, panel.w - 20.0, 1.0),
        p.separator,
    );
}

pub fn draw_app_menu(
    canvas: &mut Canvas,
    anchor: RectF,
    theme: &Theme,
    fonts: &Fonts,
    hovered: Option<AppMenuItem>,
) {
    let p = &theme.palette;
    let (panel, items) = app_menu_layout(anchor);
    draw_popover(canvas, panel, 12.0, theme);
    for (item, rect) in items {
        let (label, danger) = match item {
            AppMenuItem::Minimize => ("Minimize", false),
            AppMenuItem::Zoom => ("Zoom", false),
            AppMenuItem::TileLeft => ("Tile Left", false),
            AppMenuItem::TileRight => ("Tile Right", false),
            AppMenuItem::Fullscreen => ("Full Screen", false),
            AppMenuItem::Close => ("Close Window", true),
        };
        let hovered = hovered == Some(item);
        draw_menu_row(canvas, rect, label, hovered, danger, theme, fonts);
    }
    let sep_y = items[4].1.bottom() + 8.0;
    canvas.fill_rect(
        RectF::new(panel.x + 10.0, sep_y, panel.w - 20.0, 1.0),
        p.separator,
    );
}

// ---------- Control Center ----------

pub fn draw_control_center(
    canvas: &mut Canvas,
    width: u32,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let cl = control_center_layout(width);
    draw_popover(canvas, cl.panel, 16.0, theme);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "Control Center",
        cl.panel.x + 14.0,
        cl.panel.y + 30.0,
        13.5,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Medium,
        "Appearance",
        cl.panel.x + 14.0,
        cl.panel.y + 52.0,
        11.0,
        p.text_secondary,
    );
    for (index, preset) in ThemePreset::ALL.iter().enumerate() {
        draw_button(
            canvas,
            cl.theme_buttons[index],
            preset.short_label(),
            settings.theme == *preset,
            theme,
            fonts,
            11.5,
        );
    }
    fonts.draw(
        canvas,
        FontWeight::Medium,
        "Accent",
        cl.panel.x + 14.0,
        cl.panel.y + 115.0,
        11.0,
        p.text_secondary,
    );
    for (index, accent) in Accent::ALL.iter().enumerate() {
        let (cx, cy) = cl.accent_centers[index];
        let color = accent.color(theme.appearance);
        canvas.fill_circle_gradient(cx, cy, 10.0, color.lighten(0.15), color.darken(0.1));
        canvas.stroke_circle(cx, cy, 10.0, 1.0, Color::BLACK.with_alpha(40));
        if settings.accent == *accent {
            canvas.stroke_circle(cx, cy, 13.0, 2.0, p.text_primary.with_alpha(230));
        }
    }
    fonts.draw_middle(
        canvas,
        FontWeight::Regular,
        "Reduce Transparency",
        cl.panel.x + 14.0,
        cl.panel.y + 171.0,
        12.0,
        p.text_primary,
    );
    draw_toggle(
        canvas,
        cl.reduce_toggle,
        settings.reduce_transparency,
        theme,
    );
    draw_button(
        canvas,
        cl.gallery_button,
        "Gallery",
        false,
        theme,
        fonts,
        11.5,
    );
    draw_button(
        canvas,
        cl.settings_button,
        "Settings",
        false,
        theme,
        fonts,
        11.5,
    );
    draw_button(
        canvas,
        cl.screenshot_button,
        "Take Screenshot",
        false,
        theme,
        fonts,
        11.5,
    );
}

// ---------- Launcher ----------

pub fn draw_launcher(
    canvas: &mut Canvas,
    width: u32,
    height: u32,
    query: &str,
    results: &[LauncherResult],
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let w = width as f32;
    let h = height as f32;
    canvas.fill_rect(
        RectF::new(0.0, MENU_BAR_H, w, (h - MENU_BAR_H).max(0.0)),
        Color::BLACK.with_alpha(88),
    );
    let ll = launcher_layout(width, height);
    draw_popover(canvas, ll.panel, 20.0, theme);
    // Search field.
    let field_fill = if theme.uses_opaque_surfaces() {
        p.window_bg.with_alpha(255)
    } else {
        p.window_bg.with_alpha(match theme.appearance {
            Appearance::Light => 245,
            Appearance::Dark => 200,
        })
    };
    canvas.fill_round_rect_gradient(
        ll.search,
        12.0,
        field_fill.lighten(0.03),
        field_fill.darken(0.02),
    );
    canvas.stroke_round_rect(
        ll.search.inset(0.5),
        11.5,
        1.0,
        if query.is_empty() {
            p.separator
        } else {
            p.accent_border
        },
    );
    draw_glyph(
        canvas,
        Glyph::Search,
        ll.search.x + 18.0,
        ll.search.center_y(),
        16.0,
        p.text_secondary,
    );
    let text_x = ll.search.x + 40.0;
    if query.is_empty() {
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            "Search apps, files, and settings",
            text_x,
            ll.search.center_y(),
            13.0,
            p.text_tertiary,
        );
    } else {
        let shown = truncate_to_width(fonts, FontWeight::Regular, query, 13.0, ll.search.w - 70.0);
        let shown_w = fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            &shown,
            text_x,
            ll.search.center_y(),
            13.0,
            p.text_primary,
        );
        canvas.fill_rect(
            RectF::new(
                text_x + shown_w + 2.0,
                ll.search.center_y() - 8.0,
                1.6,
                16.0,
            ),
            p.accent.lighten(0.2),
        );
    }

    if query.trim().is_empty() {
        let apps = filter_apps("");
        for (index, app) in apps.iter().take(ll.tiles.len()).enumerate() {
            let tile = ll.tiles[index];
            let card_fill = if theme.uses_opaque_surfaces() {
                theme.surface(Material::GlassClear).effective_fill(true)
            } else {
                p.fill_subtle.mix(p.fill, 0.35)
            };
            canvas.fill_round_rect_gradient(
                tile,
                14.0,
                card_fill.lighten(0.03),
                card_fill.darken(0.02),
            );
            canvas.stroke_round_rect(tile.inset(0.5), 13.5, 1.0, p.separator);
            let icon_size = 46.0_f32.min(tile.h * 0.4);
            let icon_y = tile.y + tile.h * 0.36;
            draw_app_icon(
                canvas,
                tile.center_x(),
                icon_y,
                icon_size,
                app.icon(),
                theme,
            );
            let label =
                truncate_to_width(fonts, FontWeight::Medium, app.name(), 12.0, tile.w - 16.0);
            fonts.draw_center_middle(
                canvas,
                FontWeight::Medium,
                &label,
                tile.center_x(),
                tile.bottom() - 24.0,
                12.0,
                p.text_primary,
            );
        }
        return;
    }
    if results.is_empty() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            "No apps, files, reminders, or settings match.",
            ll.panel.center_x(),
            ll.search.bottom() + 70.0,
            13.0,
            p.text_tertiary,
        );
        return;
    }
    let capacity = ll.result_capacity();
    if results.len() > capacity {
        let more = format!("+{} more results", results.len() - capacity);
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &more,
            ll.panel.right() - 18.0,
            ll.panel.bottom() - 14.0,
            10.5,
            p.text_tertiary,
        );
    }
    for (index, result) in results.iter().take(capacity).enumerate() {
        let row = ll.result_row(index);
        let fill = if theme.uses_opaque_surfaces() {
            theme.surface(Material::GlassClear).effective_fill(true)
        } else {
            p.fill_subtle.mix(p.fill, 0.3)
        };
        canvas.fill_round_rect(row, 10.0, fill);
        canvas.stroke_round_rect(row.inset(0.5), 9.5, 1.0, p.separator);
        match result {
            LauncherResult::App(app) => {
                draw_app_icon(
                    canvas,
                    row.x + 22.0,
                    row.center_y(),
                    22.0,
                    app.icon(),
                    theme,
                );
            }
            LauncherResult::File(path) => {
                let glyph = if path.is_dir() {
                    Glyph::Folder
                } else {
                    Glyph::Document
                };
                draw_glyph(
                    canvas,
                    glyph,
                    row.x + 22.0,
                    row.center_y(),
                    16.0,
                    p.text_secondary,
                );
            }
            LauncherResult::Setting(_) | LauncherResult::Reminder(_) => {
                draw_glyph(
                    canvas,
                    Glyph::Document,
                    row.x + 22.0,
                    row.center_y(),
                    16.0,
                    p.text_secondary,
                );
            }
        }
        let title = result.title();
        let shown = truncate_to_width(fonts, FontWeight::Medium, &title, 12.5, row.w - 120.0);
        fonts.draw_middle(
            canvas,
            FontWeight::Medium,
            &shown,
            row.x + 42.0,
            row.center_y() - 6.0,
            12.5,
            p.text_primary,
        );
        let subtitle = truncate_to_width(
            fonts,
            FontWeight::Regular,
            &result.subtitle(),
            10.0,
            row.w - 120.0,
        );
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            &subtitle,
            row.x + 42.0,
            row.center_y() + 9.0,
            10.0,
            p.text_tertiary,
        );
        let kind = match result {
            LauncherResult::App(_) => "App",
            LauncherResult::Setting(_) => "Setting",
            LauncherResult::File(_) => "File",
            LauncherResult::Reminder(_) => "Reminder",
        };
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            kind,
            row.right() - 10.0,
            row.center_y() + 4.0,
            10.0,
            p.text_tertiary,
        );
    }
}

// ---------- Notifications ----------

pub fn draw_notifications(
    canvas: &mut Canvas,
    width: u32,
    notifications: &[DesktopNotification],
    do_not_disturb: bool,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let nl = notifications_layout(width);
    draw_popover(canvas, nl.panel, 16.0, theme);
    fonts.draw_middle(
        canvas,
        FontWeight::SemiBold,
        "Notifications",
        nl.panel.x + 16.0,
        nl.panel.y + 25.0,
        14.0,
        p.text_primary,
    );
    fonts.draw_right(
        canvas,
        FontWeight::Regular,
        "Do Not Disturb",
        nl.dnd_toggle.x - 8.0,
        nl.panel.y + 29.0,
        11.0,
        p.text_secondary,
    );
    draw_toggle(canvas, nl.dnd_toggle, do_not_disturb, theme);
    draw_button(canvas, nl.clear, "Clear", false, theme, fonts, 11.0);
    if notifications.is_empty() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            "No notifications",
            nl.panel.center_x(),
            nl.panel.center_y() + 20.0,
            12.5,
            p.text_tertiary,
        );
        return;
    }
    for (index, item) in notifications.iter().take(NOTIFICATION_VISIBLE).enumerate() {
        let row = nl.rows[index];
        let fill = if theme.uses_opaque_surfaces() {
            theme.surface(Material::GlassClear).effective_fill(true)
        } else {
            p.fill_subtle.mix(p.fill, 0.3)
        };
        canvas.fill_round_rect(row, 10.0, fill);
        canvas.stroke_round_rect(row.inset(0.5), 9.5, 1.0, p.separator);
        let title = truncate_to_width(fonts, FontWeight::SemiBold, &item.title, 12.0, row.w - 60.0);
        fonts.draw_middle(
            canvas,
            FontWeight::SemiBold,
            &title,
            row.x + 10.0,
            row.y + 15.0,
            12.0,
            p.text_primary,
        );
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &item.time,
            row.right() - 10.0,
            row.y + 19.0,
            10.0,
            p.text_tertiary,
        );
        let body = truncate_to_width(fonts, FontWeight::Regular, &item.body, 11.0, row.w - 20.0);
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            &body,
            row.x + 10.0,
            row.y + 31.0,
            11.0,
            p.text_secondary,
        );
    }
}

// ---------- Alt+Tab switcher ----------

pub fn draw_alt_tab_switcher(
    canvas: &mut Canvas,
    width: u32,
    height: u32,
    entries: &[(String, String, bool)],
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let (panel, rows) = alt_tab_layout(width, height, entries.len());
    canvas.fill_rect(
        RectF::new(
            0.0,
            MENU_BAR_H,
            width as f32,
            (height as f32 - MENU_BAR_H).max(0.0),
        ),
        Color::BLACK.with_alpha(48),
    );
    draw_popover(canvas, panel, 16.0, theme);
    fonts.draw_middle(
        canvas,
        FontWeight::SemiBold,
        "Switch Windows",
        panel.x + 16.0,
        panel.y + 22.0,
        12.5,
        p.text_primary,
    );
    for (index, (title, app, focused)) in entries.iter().take(rows.len()).enumerate() {
        let row = rows[index];
        if *focused {
            canvas.fill_round_rect(row, 9.0, p.selection.with_alpha(210));
        } else {
            canvas.fill_round_rect(row, 9.0, p.fill_subtle.mix(p.fill, 0.25));
        }
        let ink = if *focused {
            p.text_on_accent
        } else {
            p.text_primary
        };
        let shown = truncate_to_width(fonts, FontWeight::Medium, title, 12.0, row.w - 110.0);
        fonts.draw_middle(
            canvas,
            FontWeight::Medium,
            &shown,
            row.x + 12.0,
            row.center_y(),
            12.0,
            ink,
        );
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            app,
            row.right() - 10.0,
            row.center_y() + 4.0,
            10.5,
            if *focused {
                p.text_on_accent.with_alpha(215)
            } else {
                p.text_tertiary
            },
        );
    }
}

// ---------- About dialog ----------

pub fn about_dialog_rects(width: u32, height: u32) -> (RectF, RectF) {
    let w = ((width as f32) - 48.0).clamp(340.0, 540.0);
    let h = 322.0_f32.min((height as f32 - 80.0).max(260.0));
    let panel = RectF::new(
        (width as f32 - w) * 0.5,
        ((height as f32 - h) * 0.5).max(MENU_BAR_H + 10.0),
        w,
        h,
    );
    let close = RectF::new(panel.center_x() - 55.0, panel.bottom() - 52.0, 110.0, 34.0);
    (panel, close)
}

pub fn draw_about_dialog(
    canvas: &mut Canvas,
    width: u32,
    height: u32,
    theme: &Theme,
    fonts: &Fonts,
    settings: &SessionSettings,
) {
    let p = &theme.palette;
    canvas.fill_rect(
        RectF::new(0.0, 0.0, width as f32, height as f32),
        Color::BLACK.with_alpha(96),
    );
    let (panel, close) = about_dialog_rects(width, height);
    draw_popover(canvas, panel, 18.0, theme);
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        "RustyOS 0.2",
        panel.center_x(),
        panel.y + 46.0,
        24.0,
        p.text_primary,
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        "Interactive Desktop Preview",
        panel.center_x(),
        panel.y + 72.0,
        13.0,
        p.accent.lighten(0.25),
    );
    canvas.fill_rect(
        RectF::new(panel.x + 30.0, panel.y + 92.0, panel.w - 60.0, 1.0),
        p.separator,
    );
    let lines = [
        "Linux 7.3.9-0-virt kernel - Rust PID 1 - static musl".to_string(),
        "CPU renderer via DRM/KMS dumb buffer (not Wayland)".to_string(),
        "Apps: Files, Terminal, Notes, Calculator, Clock, Preview,".to_string(),
        "Settings, Gallery, Calendar, Activity, Installer, Reminders".to_string(),
        "Input: /dev/input evdev keyboard, tablet, and mouse".to_string(),
        "Theme, desktop, display, accessibility, and clock settings apply live.".to_string(),
        "Settings: /home/rusty/.config/rustyos/settings.toml".to_string(),
    ];
    for (index, line) in lines.iter().enumerate() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            line,
            panel.center_x(),
            panel.y + 112.0 + index as f32 * 18.0,
            12.0,
            p.text_secondary,
        );
    }
    fonts.draw_center_middle(
        canvas,
        FontWeight::Regular,
        &format!(
            "Desktop: {} - Accent: {}",
            settings.theme.label(),
            crate::settings::accent_id(settings.accent)
        ),
        panel.center_x(),
        panel.y + 240.0,
        11.0,
        p.text_tertiary,
    );
    draw_button(canvas, close, "Close", true, theme, fonts, 12.5);
}

// ---------- Confirmation dialog ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    Restart,
    ShutDown,
}

pub struct ConfirmLayout {
    pub panel: RectF,
    pub cancel: RectF,
    pub confirm: RectF,
}

pub fn confirm_dialog_rects(width: u32, height: u32) -> ConfirmLayout {
    let w = ((width as f32) - 48.0).clamp(340.0, 440.0);
    let h = 204.0_f32.min((height as f32 - 80.0).max(184.0));
    let panel = RectF::new(
        (width as f32 - w) * 0.5,
        ((height as f32 - h) * 0.5).max(MENU_BAR_H + 10.0),
        w,
        h,
    );
    let button_w = 132.0;
    let gap = 12.0;
    let cancel = RectF::new(
        panel.center_x() - button_w - gap * 0.5,
        panel.bottom() - 52.0,
        button_w,
        34.0,
    );
    let confirm = RectF::new(
        panel.center_x() + gap * 0.5,
        panel.bottom() - 52.0,
        button_w,
        34.0,
    );
    ConfirmLayout {
        panel,
        cancel,
        confirm,
    }
}

pub fn draw_confirm_dialog(
    canvas: &mut Canvas,
    width: u32,
    height: u32,
    kind: ConfirmKind,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    canvas.fill_rect(
        RectF::new(0.0, 0.0, width as f32, height as f32),
        Color::BLACK.with_alpha(96),
    );
    let cl = confirm_dialog_rects(width, height);
    draw_popover(canvas, cl.panel, 16.0, theme);
    let title = match kind {
        ConfirmKind::Restart => "Restart RustyOS?",
        ConfirmKind::ShutDown => "Shut Down RustyOS?",
    };
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        title,
        cl.panel.center_x(),
        cl.panel.y + 40.0,
        17.0,
        p.text_primary,
    );
    let body = match kind {
        ConfirmKind::Restart => "This ends the desktop session and restarts the VM.",
        ConfirmKind::ShutDown => "This ends the desktop session and powers off the VM.",
    };
    let shown = truncate_to_width(fonts, FontWeight::Regular, body, 12.0, cl.panel.w - 40.0);
    fonts.draw_center_middle(
        canvas,
        FontWeight::Regular,
        &shown,
        cl.panel.center_x(),
        cl.panel.y + 72.0,
        12.0,
        p.text_secondary,
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::Regular,
        "Save notes first. Without a data disk, home resets on reboot.",
        cl.panel.center_x(),
        cl.panel.y + 94.0,
        11.0,
        p.text_tertiary,
    );
    draw_button(canvas, cl.cancel, "Cancel", false, theme, fonts, 12.5);
    let confirm_label = match kind {
        ConfirmKind::Restart => "Restart",
        ConfirmKind::ShutDown => "Shut Down",
    };
    draw_button(canvas, cl.confirm, confirm_label, true, theme, fonts, 12.5);
}

// ---------- Lock screen ----------

/// Draw the full-screen lock overlay over the wallpaper. No desktop windows,
/// menus, or secrets are visible while locked.
pub fn draw_lock_screen(
    canvas: &mut Canvas,
    width: u32,
    height: u32,
    input_len: usize,
    error: bool,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    // Opaque cover: hide wallpaper desktop icons and windows completely while
    // locked.
    canvas.fill_rect(
        RectF::new(0.0, 0.0, width as f32, height as f32),
        Color::hex(0x050B16),
    );
    let w = 420.0_f32.min((width as f32 - 48.0).max(300.0));
    let h = 286.0_f32.min((height as f32 - 80.0).max(240.0));
    let panel = RectF::new((width as f32 - w) * 0.5, (height as f32 - h) * 0.5, w, h);
    draw_popover(canvas, panel, 20.0, theme);
    // Round brand mark.
    let logo_y = panel.y + 58.0;
    canvas.fill_circle_gradient(
        panel.center_x(),
        logo_y,
        22.0,
        Color::hex(0xD98B4A).lighten(0.18),
        Color::hex(0x8A4A1E),
    );
    canvas.fill_circle_gradient(
        panel.center_x(),
        logo_y,
        11.0,
        Color::hex(0xB8D8F0).lighten(0.2),
        Color::hex(0xB8D8F0).with_alpha(90),
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        "R",
        panel.center_x(),
        logo_y,
        24.0,
        Color::hex(0x08111F).with_alpha(235),
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        "RustyOS is locked",
        panel.center_x(),
        panel.y + 108.0,
        21.0,
        p.text_primary,
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::Regular,
        "Enter your password to unlock",
        panel.center_x(),
        panel.y + 134.0,
        12.5,
        p.text_secondary,
    );
    let field = RectF::new(panel.x + 38.0, panel.y + 160.0, panel.w - 76.0, 40.0);
    let field_fill = if theme.uses_opaque_surfaces() {
        p.window_bg.with_alpha(255)
    } else {
        p.window_bg.with_alpha(215)
    };
    canvas.fill_round_rect_gradient(
        field,
        11.0,
        field_fill.lighten(0.03),
        field_fill.darken(0.02),
    );
    canvas.stroke_round_rect(
        field.inset(0.5),
        10.5,
        1.0,
        if error { p.danger } else { p.separator },
    );
    if input_len == 0 {
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            "Password",
            field.x + 16.0,
            field.center_y(),
            13.0,
            p.text_tertiary,
        );
    } else {
        let dots = "*".repeat(input_len.min(32));
        fonts.draw_middle(
            canvas,
            FontWeight::SemiBold,
            &dots,
            field.x + 16.0,
            field.center_y(),
            15.0,
            p.text_primary,
        );
    }
    if error {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            "Incorrect password. Try again.",
            panel.center_x(),
            panel.y + 226.0,
            12.0,
            p.danger,
        );
    } else {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            "Press Enter to unlock",
            panel.center_x(),
            panel.y + 226.0,
            11.5,
            p.text_tertiary,
        );
    }
}

// ---------- Pointer ----------

fn fill_polygon(canvas: &mut Canvas, points: &[(f32, f32)], color: Color) {
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (_, y) in points {
        min_y = min_y.min(*y);
        max_y = max_y.max(*y);
    }
    let y0 = min_y.floor() as i32;
    let y1 = max_y.ceil() as i32;
    for y in y0..y1 {
        let scan = y as f32 + 0.5;
        let mut xs: Vec<f32> = Vec::new();
        for index in 0..points.len() {
            let (x1, y1p) = points[index];
            let (x2, y2p) = points[(index + 1) % points.len()];
            if (y1p <= scan) != (y2p <= scan) {
                let x = x1 + (scan - y1p) * (x2 - x1) / (y2p - y1p);
                xs.push(x);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut pair = 0;
        while pair + 1 < xs.len() {
            let left = xs[pair];
            let right = xs[pair + 1];
            if right > left {
                canvas.fill_rect(RectF::new(left, y as f32, right - left, 1.0), color);
            }
            pair += 2;
        }
    }
}

/// Software brightness and Night Light overlays for the composed frame.
pub fn draw_display_filters(
    canvas: &mut Canvas,
    width: u32,
    height: u32,
    settings: &SessionSettings,
) {
    let area = RectF::new(0.0, 0.0, width as f32, height as f32);
    let dim = settings.brightness.dim_alpha();
    if dim > 0 {
        canvas.fill_rect(area, Color::BLACK.with_alpha(dim));
    }
    if settings.night_light {
        canvas.fill_rect(area, Color::hex(0xFF8C42).with_alpha(26));
    }
}

pub fn draw_cursor(canvas: &mut Canvas, x: f32, y: f32, pressed: bool, theme: &Theme, large: bool) {
    let press_scale = if pressed && !theme.reduce_motion {
        0.88
    } else {
        1.0
    };
    let scale = press_scale * if large { 1.4 } else { 1.0 };
    let shape: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 18.5),
        (4.6, 14.2),
        (7.6, 21.0),
        (10.4, 19.8),
        (7.5, 13.2),
        (13.4, 13.2),
    ];
    let points: Vec<(f32, f32)> = shape
        .iter()
        .map(|(px, py)| (x + px * scale, y + py * scale))
        .collect();
    // Outline.
    let outline = if large { 3.4 } else { 2.6 };
    for index in 0..points.len() {
        let (x1, y1) = points[index];
        let (x2, y2) = points[(index + 1) % points.len()];
        canvas.draw_line(
            x1,
            y1,
            x2,
            y2,
            outline,
            Color::hex(0x06101E).with_alpha(220),
        );
    }
    fill_polygon(canvas, &points, Color::WHITE);
}
