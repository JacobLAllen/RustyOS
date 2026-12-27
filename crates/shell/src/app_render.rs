//! Rendering for each built-in app inside a window layer.

use design_tokens::theme::Accent;
use design_tokens::{Color, Material, Theme};
use glass_render::icons::{draw_glyph, Glyph};
use glass_render::{Canvas, FontWeight, Fonts, RectF};

use crate::apps::{
    format_stopwatch, format_timer, format_uptime, AppState, CalendarState, ClockState, FilesState,
    InstallerState, InstallerTab, MonitorState, NotesState, PreviewState, PreviewZoom,
    RemindersState, SettingsState,
};
use crate::clock;
use crate::layout::{
    calc_layout, calendar_layout, clock_layout, files_layout, gallery_layout, installer_layout,
    monitor_layout, notes_layout, preview_layout, reminders_layout, settings_layout, terminal_rect,
    CALC_HISTORY_VISIBLE, CALC_KEYS,
};
use crate::settings::{
    accent_id, Brightness, SessionSettings, SettingsPage, ThemePreset, WallpaperStyle,
};
use crate::ui::{
    draw_button, draw_card, draw_toggle, draw_wallpaper_thumb, format_size, truncate_tail_to_width,
    truncate_to_width,
};

#[allow(clippy::too_many_arguments)]
pub fn render_app(
    canvas: &mut Canvas,
    inner: RectF,
    state: &AppState,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
    viewport_w: u32,
    viewport_h: u32,
) {
    match state {
        AppState::Files(files) => render_files(
            canvas,
            inner,
            files,
            settings.show_hidden_files,
            theme,
            fonts,
        ),
        AppState::Terminal(terminal) => render_terminal(canvas, inner, terminal, theme, fonts),
        AppState::Notes(notes) => render_notes(canvas, inner, notes, theme, fonts),
        AppState::Calculator(calc) => render_calculator(canvas, inner, calc, theme, fonts),
        AppState::Settings(state) => render_settings(
            canvas, inner, state, settings, theme, fonts, viewport_w, viewport_h,
        ),
        AppState::Gallery => render_gallery(canvas, inner, settings, theme, fonts),
        AppState::Calendar(calendar) => {
            render_calendar(canvas, inner, calendar, settings, theme, fonts)
        }
        AppState::Activity(monitor) => render_activity(canvas, inner, monitor, theme, fonts),
        AppState::Installer(installer) => render_installer(canvas, inner, installer, theme, fonts),
        AppState::Reminders(reminders) => render_reminders(canvas, inner, reminders, theme, fonts),
        AppState::Clock(clock_state) => {
            render_clock(canvas, inner, clock_state, settings, theme, fonts)
        }
        AppState::Preview(preview) => render_preview(canvas, inner, preview, fonts),
    }
}

fn render_files(
    canvas: &mut Canvas,
    inner: RectF,
    state: &FilesState,
    show_hidden: bool,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let il = files_layout(inner);
    let cy = inner.y + 21.0;
    // Toolbar: a macOS-style segmented location group and rounded path field.
    let button_fill = p.fill_subtle.mix(p.fill, 0.45);
    let segment = RectF::new(il.home.x, il.home.y, il.root.right() - il.home.x, il.home.h);
    canvas.fill_round_rect_gradient(
        segment,
        8.0,
        button_fill.lighten(0.04),
        button_fill.darken(0.025),
    );
    canvas.stroke_round_rect(segment.inset(0.5), 7.5, 1.0, p.separator);
    for rect in [il.documents, il.root] {
        canvas.fill_rect(
            RectF::new(rect.x - 3.0, rect.y + 5.0, 1.0, rect.h - 10.0),
            p.separator.with_alpha(140),
        );
    }
    canvas.fill_round_rect_gradient(
        il.new_folder,
        8.0,
        p.accent_soft.mix(p.fill, 0.25).lighten(0.03),
        p.accent_soft.mix(p.fill, 0.25).darken(0.02),
    );
    canvas.stroke_round_rect(
        il.new_folder.inset(0.5),
        7.5,
        1.0,
        p.accent_border.with_alpha(110),
    );
    canvas.fill_round_rect_gradient(
        il.up,
        8.0,
        button_fill.lighten(0.04),
        button_fill.darken(0.02),
    );
    canvas.stroke_round_rect(il.up.inset(0.5), 7.5, 1.0, p.separator);
    let path_fill = p.fill_subtle.mix(p.fill, 0.4);
    canvas.fill_round_rect_gradient(
        il.path,
        8.0,
        path_fill.lighten(0.02),
        path_fill.darken(0.02),
    );
    canvas.stroke_round_rect(il.path.inset(0.5), 7.5, 1.0, p.separator);
    draw_glyph(
        canvas,
        Glyph::ArrowUp,
        il.up.center_x(),
        il.up.center_y(),
        15.0,
        p.text_primary,
    );

    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        "Home",
        il.home.center_x(),
        il.home.center_y(),
        11.5,
        p.text_primary,
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        "Documents",
        il.documents.center_x(),
        il.documents.center_y(),
        11.5,
        p.text_primary,
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        "Root",
        il.root.center_x(),
        il.root.center_y(),
        11.5,
        p.text_primary,
    );
    for (rect, label) in [
        (il.new_file, "New File"),
        (il.rename, "Rename"),
        (il.trash, "Trash"),
        (il.copy, "Copy"),
        (il.cut, "Cut"),
        (il.paste, "Paste"),
    ] {
        canvas.fill_round_rect_gradient(
            rect,
            7.0,
            button_fill.lighten(0.04),
            button_fill.darken(0.02),
        );
        canvas.stroke_round_rect(rect.inset(0.5), 6.5, 1.0, p.separator);
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            label,
            rect.center_x(),
            rect.center_y(),
            10.5,
            p.text_primary,
        );
    }
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        "New Folder",
        il.new_folder.center_x(),
        il.new_folder.center_y(),
        11.5,
        p.text_primary,
    );

    let path_text = state.cwd.to_string_lossy().to_string();
    let path_shown = truncate_to_width(
        fonts,
        FontWeight::Medium,
        &path_text,
        11.5,
        il.path.w - 20.0,
    );
    fonts.draw_middle(
        canvas,
        FontWeight::Medium,
        &path_shown,
        il.path.x + 10.0,
        cy,
        11.5,
        p.text_secondary,
    );

    canvas.fill_rect(
        RectF::new(inner.x, inner.y + 42.0, inner.w, 1.0),
        p.separator,
    );

    let visible = state.visible_entry_indices(show_hidden);
    if visible.is_empty() {
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            "This folder is empty.",
            il.list.x + 14.0,
            il.list.y + 28.0,
            12.5,
            p.text_tertiary,
        );
    }
    let hidden_count = state.entries.len().saturating_sub(visible.len());
    let mut status_text = if state.status.is_empty() {
        format!("{} items", visible.len())
    } else {
        state.status.clone()
    };
    if hidden_count > 0 {
        status_text = format!("{status_text} ({hidden_count} hidden)");
    }
    let capacity = il.row_capacity();
    for (index, entry_index) in visible.iter().skip(state.scroll).take(capacity).enumerate() {
        let entry = &state.entries[*entry_index];
        let row_y = il.list.y + index as f32 * il.row_height;
        let row_cy = row_y + il.row_height * 0.5;
        let selected = state.selected.as_deref() == Some(entry.name.as_str());
        if selected {
            canvas.fill_round_rect(
                RectF::new(
                    il.list.x + 4.0,
                    row_y + 1.0,
                    il.list.w - 8.0,
                    il.row_height - 2.0,
                ),
                6.0,
                p.selection.with_alpha(if theme.uses_opaque_surfaces() {
                    215
                } else {
                    190
                }),
            );
        }
        let icon_color = if selected {
            p.text_on_accent
        } else if entry.is_dir {
            p.accent.lighten(0.25)
        } else {
            p.text_tertiary
        };
        let glyph = if entry.is_dir {
            Glyph::Folder
        } else {
            Glyph::Document
        };
        draw_glyph(canvas, glyph, il.list.x + 18.0, row_cy, 16.0, icon_color);
        let name_max = (il.list.w - 150.0).max(40.0);
        let name = truncate_to_width(fonts, FontWeight::Regular, &entry.name, 12.5, name_max);
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            &name,
            il.list.x + 38.0,
            row_cy,
            12.5,
            if selected {
                p.text_on_accent
            } else {
                p.text_primary
            },
        );
        let detail = if entry.is_dir {
            "Folder".to_string()
        } else {
            format_size(entry.size)
        };
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &detail,
            il.list.right() - 10.0,
            row_cy + 4.0,
            11.0,
            if selected {
                p.text_on_accent.with_alpha(205)
            } else {
                p.text_tertiary
            },
        );
    }
    if visible.len() > state.scroll + capacity {
        let more = format!("+{} more", visible.len() - state.scroll - capacity);
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &more,
            il.list.right() - 10.0,
            il.list.bottom() - 7.0,
            10.5,
            p.text_tertiary,
        );
    }

    if let Some(prompt) = &state.prompt {
        draw_card(canvas, il.prompt, 8.0, theme);
        let is_error = !state.status.is_empty() && !state.status.starts_with("Type ");
        let line_max = if is_error {
            (il.prompt.w - 190.0).max(100.0)
        } else {
            il.prompt.w - 24.0
        };
        let line = format!("{}: {}", prompt.title, prompt.input);
        let shown = truncate_to_width(fonts, FontWeight::Medium, &line, 11.5, line_max);
        let text_x = il.prompt.x + 10.0;
        let text_w = fonts.draw_middle(
            canvas,
            FontWeight::Medium,
            &shown,
            text_x,
            il.prompt.center_y(),
            11.5,
            p.text_primary,
        );
        canvas.fill_rect(
            RectF::new(
                (text_x + text_w + 2.0).min(il.prompt.right() - 8.0),
                il.prompt.center_y() - 7.0,
                1.5,
                14.0,
            ),
            p.accent.lighten(0.2),
        );
        if is_error {
            let error_max = (il.prompt.w * 0.45).max(60.0);
            let error_shown =
                truncate_to_width(fonts, FontWeight::Regular, &state.status, 10.5, error_max);
            fonts.draw_right(
                canvas,
                FontWeight::Regular,
                &error_shown,
                il.prompt.right() - 10.0,
                il.prompt.center_y() + 4.0,
                10.5,
                p.danger,
            );
        }
    } else {
        draw_button(canvas, il.new_file, "New File", false, theme, fonts, 10.5);
        draw_button(canvas, il.rename, "Rename", false, theme, fonts, 10.5);
        draw_button(canvas, il.trash, "Trash", false, theme, fonts, 10.5);
        let status_x = il.trash.right() + 10.0;
        let status_max = (inner.right() - 12.0 - status_x).max(20.0);
        let shown_status =
            truncate_to_width(fonts, FontWeight::Regular, &status_text, 11.0, status_max);
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            &shown_status,
            status_x,
            inner.bottom() - 14.0,
            11.0,
            p.text_tertiary,
        );
    }
}

fn render_terminal(
    canvas: &mut Canvas,
    inner: RectF,
    state: &crate::apps::TerminalState,
    theme: &Theme,
    fonts: &Fonts,
) {
    let card = terminal_rect(inner);
    let opaque = theme.uses_opaque_surfaces();
    let bg = Color::hex(0x070B13).with_alpha(if opaque { 255 } else { 242 });
    canvas.shadow_round_rect(
        card,
        12.0,
        design_tokens::Shadow {
            color: Color::BLACK.with_alpha(70),
            offset_y: 3.0,
            sigma: 8.0,
        },
        1.0,
    );
    canvas.fill_round_rect_gradient(card, 12.0, bg.lighten(0.03), bg.darken(0.02));
    canvas.stroke_round_rect(card.inset(0.5), 11.5, 1.0, Color::WHITE.with_alpha(22));

    let line_h = 18.0;
    let px = 12.5;
    let pad = 14.0;
    let content = RectF::new(
        card.x + pad,
        card.y + pad,
        card.w - pad * 2.0,
        card.h - pad * 2.0,
    );
    let max_width = content.w;
    let prompt = state.prompt();
    let visible = ((content.h / line_h).floor() as usize).max(1);
    let mut display_lines: Vec<(String, Color)> = Vec::new();
    for (index, line) in state.lines.iter().enumerate() {
        let color = if index < 3 {
            Color::hex(0x9FB2C8)
        } else if line.starts_with("rusty@rustyos") {
            Color::hex(0x8ED8FF)
        } else if line.contains("not found")
            || line.contains("No such")
            || line.starts_with("terminal error")
            || line.starts_with("cd:")
        {
            Color::hex(0xFF9A93)
        } else {
            Color::hex(0xEEF4FB)
        };
        display_lines.push((
            truncate_to_width(fonts, FontWeight::Regular, line, px, max_width),
            color,
        ));
    }
    let input_avail = (max_width - fonts.width(FontWeight::Regular, &prompt, px)).max(20.0);
    let shown_input = truncate_tail_to_width(
        fonts,
        FontWeight::Regular,
        &state.input,
        px,
        input_avail - 10.0,
    );
    display_lines.push((format!("{prompt}{shown_input}"), Color::hex(0xF7FAFF)));

    let start = display_lines.len().saturating_sub(visible);
    for (row, (text, color)) in display_lines[start..].iter().enumerate() {
        let baseline = content.y + 13.0 + row as f32 * line_h;
        if text.starts_with(&prompt) {
            let prompt_w = fonts.draw(
                canvas,
                FontWeight::Medium,
                &prompt,
                content.x,
                baseline,
                px,
                Color::hex(0x7DD3FC),
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                text.strip_prefix(&prompt).unwrap_or(""),
                content.x + prompt_w,
                baseline,
                px,
                *color,
            );
        } else {
            fonts.draw(
                canvas,
                FontWeight::Regular,
                text,
                content.x,
                baseline,
                px,
                *color,
            );
        }
    }
    // Steady block caret at the end of the input line.
    if let Some(last) = display_lines.last() {
        if display_lines.len() > start {
            let row = display_lines.len() - 1 - start;
            let baseline = content.y + 13.0 + row as f32 * line_h;
            let text = &last.0;
            let text_w = fonts.width(FontWeight::Regular, text, px);
            canvas.fill_round_rect(
                RectF::new(content.x + text_w + 1.5, baseline - 11.5, 7.0, 14.0),
                1.5,
                Color::hex(0x7DD3FC).with_alpha(190),
            );
        }
    }
}

struct WrappedLine {
    start: usize,
    end: usize,
}

fn wrap_chars(chars: &[char], fonts: &Fonts, px: f32, max_width: f32) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut width = 0.0f32;
    for (index, ch) in chars.iter().enumerate() {
        if *ch == '\n' {
            lines.push(WrappedLine { start, end: index });
            start = index + 1;
            width = 0.0;
            continue;
        }
        let mut buf = [0u8; 4];
        let text: &str = ch.encode_utf8(&mut buf);
        let ch_w = fonts.width(FontWeight::Regular, text, px);
        if width + ch_w > max_width && index > start {
            lines.push(WrappedLine { start, end: index });
            start = index;
            width = 0.0;
        }
        width += ch_w;
    }
    lines.push(WrappedLine {
        start,
        end: chars.len(),
    });
    lines
}

fn render_notes(
    canvas: &mut Canvas,
    inner: RectF,
    state: &NotesState,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let nl = notes_layout(inner);
    let header_cy = inner.y + 21.0;
    // Small yellow note marker, like the Notes app icon.
    canvas.fill_circle_gradient(
        inner.x + 19.0,
        header_cy,
        5.0,
        Color::hex(0xFFE066),
        Color::hex(0xE9B824),
    );
    canvas.stroke_circle(
        inner.x + 19.0,
        header_cy,
        5.0,
        1.0,
        Color::BLACK.with_alpha(30),
    );
    let label = format!("File: {}", state.file_label());
    let label_max = (nl.save.x - 12.0 - (inner.x + 30.0) - 90.0).max(40.0);
    let label = truncate_to_width(fonts, FontWeight::Medium, &label, 12.0, label_max);
    fonts.draw_middle(
        canvas,
        FontWeight::Medium,
        &label,
        inner.x + 30.0,
        header_cy,
        12.0,
        p.text_primary,
    );
    fonts.draw_right(
        canvas,
        FontWeight::Regular,
        &state.status,
        nl.save.x - 10.0,
        header_cy + 4.0,
        11.0,
        p.text_tertiary,
    );
    draw_button(canvas, nl.save, "Save", true, theme, fonts, 12.0);
    canvas.fill_rect(
        RectF::new(inner.x, inner.y + 42.0, inner.w, 1.0),
        p.separator,
    );

    let area = nl.text_area;
    draw_card(canvas, area, 12.0, theme);
    if state.select_all && !state.chars.is_empty() {
        canvas.fill_round_rect(area.inset(1.0), 11.0, p.selection.with_alpha(130));
    }
    let pad = 14.0;
    let text_x = area.x + pad;
    let text_top = area.y + pad;
    let max_width = (area.w - pad * 2.0).max(40.0);
    let line_h = 20.0;
    let px = 13.0;
    let lines = wrap_chars(&state.chars, fonts, px, max_width);
    let visible = (((area.h - pad * 2.0) / line_h).floor() as usize).max(1);
    // Faint ruled paper lines, like the macOS Notes editor.
    let rule_color = if theme.uses_opaque_surfaces() {
        p.separator.with_alpha(120)
    } else {
        p.separator.with_alpha(28)
    };
    for row in 0..visible {
        let rule_y = text_top + row as f32 * line_h + line_h - 4.0;
        canvas.fill_rect(
            RectF::new(area.x + 10.0, rule_y, area.w - 20.0, 1.0),
            rule_color,
        );
    }
    let cursor = state.cursor.min(state.chars.len());
    let caret_line = lines
        .iter()
        .position(|line| cursor >= line.start && cursor <= line.end)
        .unwrap_or(lines.len().saturating_sub(1));
    let first = if caret_line >= visible {
        caret_line + 1 - visible
    } else {
        0
    };
    if state.chars.is_empty() {
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            "Start typing...",
            text_x,
            text_top + 10.0,
            13.0,
            p.text_tertiary,
        );
    }
    for (row, line) in lines.iter().skip(first).take(visible).enumerate() {
        let baseline = text_top + 14.0 + row as f32 * line_h;
        let text: String = state.chars[line.start..line.end].iter().collect();
        fonts.draw(
            canvas,
            FontWeight::Regular,
            &text,
            text_x,
            baseline,
            px,
            p.text_primary,
        );
    }
    if let Some(line) = lines.get(caret_line) {
        if caret_line >= first && caret_line < first + visible {
            let row = caret_line - first;
            let line_top = text_top + row as f32 * line_h;
            let before: String = state.chars[line.start..cursor.min(line.end)]
                .iter()
                .collect();
            let x = text_x + fonts.width(FontWeight::Regular, &before, px);
            canvas.fill_rect(
                RectF::new(x, line_top + 1.0, 1.6, line_h - 2.0),
                p.accent.lighten(0.2),
            );
        }
    }
}

/// macOS-style calculator: dark body, right-aligned display, and circular keys
/// with orange operators. Hit rectangles stay in `calc_layout`.
fn render_calculator(
    canvas: &mut Canvas,
    inner: RectF,
    state: &crate::apps::CalculatorState,
    _theme: &Theme,
    fonts: &Fonts,
) {
    let cl = calc_layout(inner);
    let body = inner.inset(4.0);
    canvas.fill_round_rect_gradient(body, 12.0, Color::hex(0x262628), Color::hex(0x141416));
    canvas.stroke_round_rect(body.inset(0.5), 11.5, 1.0, Color::WHITE.with_alpha(20));
    canvas.fill_round_rect_gradient(cl.display, 12.0, Color::hex(0x111113), Color::hex(0x0A0A0C));
    canvas.stroke_round_rect(
        cl.display.inset(0.5),
        11.5,
        1.0,
        Color::WHITE.with_alpha(16),
    );

    let value = state.display();
    let font_size = if value.chars().count() > 12 {
        20.0
    } else if value.chars().count() > 9 {
        26.0
    } else {
        34.0
    };
    let shown = truncate_to_width(
        fonts,
        FontWeight::Medium,
        &value,
        font_size,
        cl.display.w - 32.0,
    );
    fonts.draw_right(
        canvas,
        FontWeight::Medium,
        &shown,
        cl.display.right() - 18.0,
        cl.display.y + 76.0,
        font_size,
        if state.error.is_some() {
            Color::hex(0xFF6B6B)
        } else {
            Color::WHITE
        },
    );
    let secondary = state.secondary();
    if !secondary.is_empty() {
        let secondary = truncate_to_width(
            fonts,
            FontWeight::Regular,
            &secondary,
            11.0,
            cl.display.w - 32.0,
        );
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &secondary,
            cl.display.right() - 18.0,
            cl.display.y + 26.0,
            11.0,
            if state.error.is_some() {
                Color::hex(0xFF8A8A)
            } else {
                Color::hex(0xA1A1A6)
            },
        );
    }

    let operator_fill = Color::hex(0xFF9F0A);
    let function_fill = Color::hex(0xA5A5A5);
    let digit_fill = Color::hex(0x505054);
    for (row, row_buttons) in cl.buttons.iter().enumerate() {
        for (col, rect) in row_buttons.iter().enumerate() {
            let label = CALC_KEYS[row][col];
            let is_operator = matches!(label, "+" | "-" | "*" | "/" | "%" | "=");
            let is_function = matches!(label, "AC" | "DEL");
            let (fill, ink) = if is_operator {
                (operator_fill, Color::WHITE)
            } else if is_function {
                (function_fill, Color::hex(0x1C1C1E))
            } else {
                (digit_fill, Color::WHITE)
            };
            let cx = rect.center_x();
            let cy = rect.center_y();
            let radius = (rect.w.min(rect.h) * 0.5 - 2.0).max(12.0);
            canvas.fill_circle_gradient(cx, cy, radius, fill.lighten(0.07), fill.darken(0.06));
            canvas.stroke_circle(cx, cy, radius, 1.0, Color::BLACK.with_alpha(40));
            let font_size = if label == "+/-" { 13.5 } else { 20.0 };
            let font_size = if is_function {
                13.5
            } else if is_operator {
                font_size + 2.0
            } else {
                font_size
            };
            fonts.draw_center_middle(canvas, FontWeight::Medium, label, cx, cy, font_size, ink);
        }
    }

    // History side panel: newest first; click a row to reuse its result.
    canvas.fill_round_rect_gradient(cl.history, 12.0, Color::hex(0x1D1D1F), Color::hex(0x121214));
    canvas.stroke_round_rect(
        cl.history.inset(0.5),
        11.5,
        1.0,
        Color::WHITE.with_alpha(18),
    );
    fonts.draw_middle(
        canvas,
        FontWeight::SemiBold,
        "History",
        cl.history.x + 14.0,
        cl.history.y + 22.0,
        12.5,
        Color::hex(0xE5E5EA),
    );
    let clear_enabled = !state.history.is_empty();
    canvas.fill_round_rect(
        cl.clear_history,
        7.0,
        if clear_enabled {
            Color::hex(0x3A3A3D)
        } else {
            Color::hex(0x242426)
        },
    );
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        "Clear",
        cl.clear_history.center_x(),
        cl.clear_history.center_y(),
        10.5,
        if clear_enabled {
            Color::hex(0xD1D1D6)
        } else {
            Color::hex(0x6E6E73)
        },
    );
    if state.history.is_empty() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            "No history yet",
            cl.history.center_x(),
            cl.history.center_y() - 6.0,
            11.5,
            Color::hex(0x8E8E93),
        );
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            "Results appear here.",
            cl.history.center_x(),
            cl.history.center_y() + 12.0,
            10.0,
            Color::hex(0x6E6E73),
        );
    } else {
        let visible = state
            .history
            .iter()
            .skip(state.history_scroll)
            .take(CALC_HISTORY_VISIBLE);
        for (row, entry) in cl.history_rows.iter().zip(visible) {
            canvas.fill_round_rect(*row, 8.0, Color::hex(0x2C2C2F));
            let result_w = (row.w * 0.45).max(28.0);
            let expr_max = (row.w - result_w - 24.0).max(20.0);
            let expr = truncate_to_width(
                fonts,
                FontWeight::Regular,
                &format!("{} =", entry.expr),
                10.5,
                expr_max,
            );
            fonts.draw_middle(
                canvas,
                FontWeight::Regular,
                &expr,
                row.x + 10.0,
                row.center_y(),
                10.5,
                Color::hex(0xA1A1A6),
            );
            let result =
                truncate_to_width(fonts, FontWeight::SemiBold, &entry.result, 13.0, result_w);
            fonts.draw_right(
                canvas,
                FontWeight::SemiBold,
                &result,
                row.right() - 10.0,
                row.center_y() + 4.5,
                13.0,
                Color::WHITE,
            );
        }
        let total = state.history.len();
        if total > CALC_HISTORY_VISIBLE {
            let first = state.history_scroll + 1;
            let last = (state.history_scroll + CALC_HISTORY_VISIBLE).min(total);
            let hint = format!("Showing {first}-{last} of {total} - scroll for more");
            let hint = truncate_to_width(
                fonts,
                FontWeight::Regular,
                &hint,
                9.5,
                (cl.history.w - 24.0).max(20.0),
            );
            fonts.draw_middle(
                canvas,
                FontWeight::Regular,
                &hint,
                cl.history.x + 12.0,
                cl.history.bottom() - 16.0,
                9.5,
                Color::hex(0x6E6E73),
            );
        }
    }
}

/// Clock app: live UTC time plus stopwatch and countdown timer cards.
fn render_clock(
    canvas: &mut Canvas,
    inner: RectF,
    state: &ClockState,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let layout = clock_layout(inner);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "Clock",
        inner.x + 22.0,
        inner.y + 32.0,
        20.0,
        p.text_primary,
    );
    let time_text = clock::format_time(state.unix_secs, 0, settings.clock_24h);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        &time_text,
        inner.x + 22.0,
        inner.y + 86.0,
        40.0,
        p.text_primary,
    );
    let time_w = fonts.width(FontWeight::SemiBold, &time_text, 40.0);
    let date = clock::date_from_unix(state.unix_secs);
    let date_text = clock::long_date(date.year, date.month, date.day);
    let date_x = (inner.x + 34.0 + time_w).min(inner.x + 180.0);
    fonts.draw_middle(
        canvas,
        FontWeight::Regular,
        &truncate_to_width(
            fonts,
            FontWeight::Regular,
            &date_text,
            12.5,
            (inner.right() - 22.0 - date_x).max(40.0),
        ),
        date_x,
        inner.y + 80.0,
        12.5,
        p.text_secondary,
    );

    // Stopwatch card.
    let sw = layout.stopwatch_card;
    draw_card(canvas, sw, 14.0, theme);
    fonts.draw_middle(
        canvas,
        FontWeight::SemiBold,
        "Stopwatch",
        sw.x + 16.0,
        sw.y + 26.0,
        12.5,
        p.text_secondary,
    );
    let digits_y = sw.y + (sw.h * 0.36).clamp(84.0, 140.0);
    let elapsed = format_stopwatch(state.stopwatch_elapsed_ms());
    let mut digit_size = 38.0;
    while digit_size > 20.0 && fonts.width(FontWeight::SemiBold, &elapsed, digit_size) > sw.w - 28.0
    {
        digit_size -= 3.0;
    }
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        &elapsed,
        sw.center_x(),
        digits_y,
        digit_size,
        if state.stopwatch.running {
            p.accent.lighten(0.18)
        } else {
            p.text_primary
        },
    );
    let sw_state = if state.stopwatch.running {
        "Running"
    } else if state.stopwatch_elapsed_ms() > 0 {
        "Paused"
    } else {
        "Ready"
    };
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        sw_state,
        sw.center_x(),
        digits_y + 34.0,
        11.0,
        if state.stopwatch.running {
            p.accent.lighten(0.2)
        } else {
            p.text_tertiary
        },
    );
    draw_button(
        canvas,
        layout.stopwatch_toggle,
        if state.stopwatch.running {
            "Pause"
        } else {
            "Start"
        },
        true,
        theme,
        fonts,
        11.5,
    );
    draw_button(
        canvas,
        layout.stopwatch_reset,
        "Reset",
        state.stopwatch_elapsed_ms() > 0,
        theme,
        fonts,
        11.5,
    );

    // Timer card.
    let tm = layout.timer_card;
    draw_card(canvas, tm, 14.0, theme);
    fonts.draw_middle(
        canvas,
        FontWeight::SemiBold,
        "Timer",
        tm.x + 16.0,
        tm.y + 26.0,
        12.5,
        p.text_secondary,
    );
    let timer_digits = format_timer(state.timer_remaining_ms());
    let mut timer_size = 38.0;
    while timer_size > 20.0
        && fonts.width(FontWeight::SemiBold, &timer_digits, timer_size) > tm.w - 28.0
    {
        timer_size -= 3.0;
    }
    fonts.draw_center_middle(
        canvas,
        FontWeight::SemiBold,
        &timer_digits,
        tm.center_x(),
        digits_y,
        timer_size,
        if state.timer.finished {
            p.control_close.lighten(0.1)
        } else if state.timer.running {
            p.accent.lighten(0.18)
        } else {
            p.text_primary
        },
    );
    let timer_state = if state.timer.finished {
        "Time's up!".to_string()
    } else if state.timer.running {
        "Running".to_string()
    } else if state.timer.base_remaining_ms != state.timer.duration_ms {
        "Paused".to_string()
    } else {
        format!("{} min timer", state.timer.duration_secs() / 60)
    };
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        &truncate_to_width(fonts, FontWeight::Medium, &timer_state, 11.0, tm.w - 28.0),
        tm.center_x(),
        digits_y + 34.0,
        11.0,
        if state.timer.finished {
            p.control_close.lighten(0.12)
        } else if state.timer.running {
            p.accent.lighten(0.2)
        } else {
            p.text_tertiary
        },
    );
    draw_button(
        canvas,
        layout.timer_minus,
        "-1 min",
        false,
        theme,
        fonts,
        10.5,
    );
    draw_button(
        canvas,
        layout.timer_plus,
        "+1 min",
        false,
        theme,
        fonts,
        10.5,
    );
    let timer_toggle_label = if state.timer.running {
        "Pause"
    } else if state.timer.finished {
        "Restart"
    } else {
        "Start"
    };
    draw_button(
        canvas,
        layout.timer_toggle,
        timer_toggle_label,
        true,
        theme,
        fonts,
        11.5,
    );
    draw_button(
        canvas,
        layout.timer_reset,
        "Reset",
        state.timer.running
            || state.timer.finished
            || state.timer.base_remaining_ms != state.timer.duration_ms,
        theme,
        fonts,
        11.5,
    );

    canvas.fill_circle(
        layout.status.x + 6.0,
        layout.status.center_y(),
        3.5,
        if state.timer.finished {
            p.control_close
        } else {
            p.accent
        },
    );
    let status = truncate_to_width(
        fonts,
        FontWeight::Medium,
        &state.status,
        11.0,
        (layout.status.w - 20.0).max(20.0),
    );
    fonts.draw_middle(
        canvas,
        FontWeight::Medium,
        &status,
        layout.status.x + 18.0,
        layout.status.center_y(),
        11.0,
        p.text_secondary,
    );
}

/// Preview app: PNG image viewer with fit and fixed zoom steps. Image pixels
/// are drawn into a view canvas clipped to the viewer area, then composited.
/// Dark header button for Preview, so controls stay readable on the dark body
/// in both light and dark desktop themes.
fn draw_preview_button(
    canvas: &mut Canvas,
    rect: RectF,
    label: &str,
    enabled: bool,
    fonts: &Fonts,
    font_size: f32,
) {
    let radius = 8.0;
    let (top, bottom, border, ink) = if enabled {
        (
            Color::hex(0x3C4048),
            Color::hex(0x2C2F36),
            Color::WHITE.with_alpha(40),
            Color::hex(0xF2F2F7),
        )
    } else {
        (
            Color::hex(0x24262B),
            Color::hex(0x1E2025),
            Color::WHITE.with_alpha(16),
            Color::hex(0x7C7C82),
        )
    };
    canvas.fill_round_rect_gradient(rect, radius, top, bottom);
    canvas.stroke_round_rect(rect.inset(0.5), radius - 0.5, 1.0, border);
    fonts.draw_center_middle(
        canvas,
        FontWeight::Medium,
        label,
        rect.center_x(),
        rect.center_y(),
        font_size,
        ink,
    );
}

fn render_preview(canvas: &mut Canvas, inner: RectF, state: &PreviewState, fonts: &Fonts) {
    let pl = preview_layout(inner);
    let body = inner.inset(4.0);
    canvas.fill_round_rect_gradient(body, 12.0, Color::hex(0x24262B), Color::hex(0x111318));
    canvas.stroke_round_rect(body.inset(0.5), 11.5, 1.0, Color::WHITE.with_alpha(20));
    let has_image = state.image.is_some();
    let header_x = inner.x + 22.0;
    let header_max = (pl.zoom_out.x - 12.0 - header_x).max(40.0);
    let title = if has_image {
        state.file_name.clone()
    } else {
        "Preview".to_string()
    };
    fonts.draw_middle(
        canvas,
        FontWeight::SemiBold,
        &truncate_to_width(fonts, FontWeight::SemiBold, &title, 14.0, header_max),
        header_x,
        inner.y + 24.0,
        14.0,
        Color::hex(0xF2F2F7),
    );
    let info = match (&state.image, state.dimensions()) {
        (Some(_), Some((width, height))) => {
            if state.rotation == 0 {
                format!("{width} x {height}  -  {}", state.zoom_label())
            } else {
                format!(
                    "{width} x {height}  -  {}  -  {}°",
                    state.zoom_label(),
                    state.rotation
                )
            }
        }
        _ => "PNG, JPEG, GIF, and WebP viewer".to_string(),
    };
    fonts.draw_middle(
        canvas,
        FontWeight::Regular,
        &truncate_to_width(fonts, FontWeight::Regular, &info, 10.5, header_max),
        header_x,
        inner.y + 42.0,
        10.5,
        Color::hex(0xA1A1A6),
    );
    let can_zoom_in = has_image && state.zoom != PreviewZoom::Percent(200);
    draw_preview_button(
        canvas,
        pl.zoom_out,
        "-",
        has_image && state.zoom != PreviewZoom::Fit,
        fonts,
        14.0,
    );
    draw_preview_button(
        canvas,
        pl.fit,
        &state.zoom_label(),
        has_image && state.zoom != PreviewZoom::Fit,
        fonts,
        11.0,
    );
    draw_preview_button(canvas, pl.zoom_in, "+", can_zoom_in, fonts, 14.0);
    draw_preview_button(canvas, pl.rotate, "Rotate", has_image, fonts, 11.0);
    draw_preview_button(
        canvas,
        pl.slideshow,
        if state.slideshow { "Stop" } else { "Slideshow" },
        state.can_slideshow(),
        fonts,
        11.0,
    );

    canvas.fill_round_rect(pl.area, 10.0, Color::hex(0x0A0B0E));
    canvas.stroke_round_rect(pl.area.inset(0.5), 9.5, 1.0, Color::WHITE.with_alpha(18));
    let Some(source) = &state.image else {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            "No image open",
            pl.area.center_x(),
            pl.area.center_y() - 8.0,
            14.0,
            Color::hex(0xC7C7CC),
        );
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            "Open an image from Files.",
            pl.area.center_x(),
            pl.area.center_y() + 14.0,
            11.0,
            Color::hex(0x8E8E93),
        );
        return;
    };
    let rotated = if state.rotation.is_multiple_of(360) {
        None
    } else {
        Some(rotate_canvas_cw(source, state.rotation / 90))
    };
    let image = rotated.as_ref().unwrap_or(source);
    let view_w = pl.area.w.round().max(1.0) as u32;
    let view_h = pl.area.h.round().max(1.0) as u32;
    let mut view = Canvas::new(view_w, view_h, Color::hex(0x0A0B0E));
    let img_w = image.width() as f32;
    let img_h = image.height() as f32;
    let scale = match state.zoom {
        crate::apps::PreviewZoom::Fit => (view_w as f32 / img_w).min(view_h as f32 / img_h),
        crate::apps::PreviewZoom::Percent(percent) => percent as f32 / 100.0,
    }
    .max(0.01);
    let draw_w = img_w * scale;
    let draw_h = img_h * scale;
    let dst_x = (view_w as f32 - draw_w) * 0.5;
    let dst_y = (view_h as f32 - draw_h) * 0.5;
    view.blit_layer_scaled(image, (0.0, 0.0), (dst_x, dst_y), scale, scale, 1.0);
    canvas.blit_layer(&view, pl.area.x.round() as i32, pl.area.y.round() as i32);
}

/// Rotate a canvas clockwise by 90-degree steps without changing alpha.
fn rotate_canvas_cw(source: &Canvas, quarters: u16) -> Canvas {
    let mut current = source.clone();
    for _ in 0..(quarters % 4) {
        let w = current.width();
        let h = current.height();
        let src = current.data();
        let mut out = vec![0u8; src.len()];
        for y in 0..h {
            for x in 0..w {
                let si = ((y * w + x) * 4) as usize;
                let dx = h - 1 - y;
                let dy = x;
                let di = ((dy * h + dx) * 4) as usize;
                out[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
        current = Canvas::from_rgba(h, w, out).unwrap_or_else(|| source.clone());
    }
    current
}

#[allow(clippy::too_many_arguments)]
fn draw_settings_toggle_row(
    canvas: &mut Canvas,
    label_x: f32,
    center_y: f32,
    label: &str,
    toggle: RectF,
    on: bool,
    theme: &Theme,
    fonts: &Fonts,
) {
    fonts.draw_middle(
        canvas,
        FontWeight::Regular,
        label,
        label_x,
        center_y,
        12.5,
        theme.palette.text_primary,
    );
    draw_toggle(canvas, toggle, on, theme);
}

fn draw_settings_footer(
    canvas: &mut Canvas,
    rect: RectF,
    title: &str,
    lines: &[&str],
    theme: &Theme,
    fonts: &Fonts,
) {
    if rect.h < 40.0 {
        return;
    }
    let p = &theme.palette;
    draw_card(canvas, rect, 14.0, theme);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        title,
        rect.x + 18.0,
        rect.y + 26.0,
        13.0,
        p.text_primary,
    );
    for (index, line) in lines.iter().enumerate() {
        let baseline = rect.y + 50.0 + index as f32 * 19.0;
        if baseline < rect.bottom() - 4.0 {
            let shown = truncate_to_width(fonts, FontWeight::Regular, line, 11.5, rect.w - 36.0);
            fonts.draw(
                canvas,
                FontWeight::Regular,
                &shown,
                rect.x + 18.0,
                baseline,
                11.5,
                if index == 0 {
                    p.text_secondary
                } else {
                    p.text_tertiary
                },
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_settings(
    canvas: &mut Canvas,
    inner: RectF,
    state: &SettingsState,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
    viewport_w: u32,
    viewport_h: u32,
) {
    let p = &theme.palette;
    let sl = settings_layout(inner);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "System Settings",
        inner.x + 22.0,
        inner.y + 30.0,
        20.0,
        p.text_primary,
    );
    // macOS-style segmented page control.
    let tab_track = RectF::new(
        sl.tabs[0].x - 4.0,
        sl.tabs[0].y - 3.0,
        sl.tabs[5].right() - sl.tabs[0].x + 8.0,
        sl.tabs[0].h + 6.0,
    );
    let opaque_settings = theme.uses_opaque_surfaces();
    let track_fill = if opaque_settings {
        theme.surface(Material::GlassClear).effective_fill(true)
    } else {
        p.fill_subtle.mix(p.fill_strong, 0.45)
    };
    canvas.fill_round_rect_gradient(
        tab_track,
        10.0,
        track_fill.lighten(0.03),
        track_fill.darken(0.025),
    );
    canvas.stroke_round_rect(tab_track.inset(0.5), 9.5, 1.0, p.separator);
    for (index, page) in SettingsPage::ALL.iter().enumerate() {
        let tab = sl.tabs[index];
        let active = state.page == *page;
        if active {
            let pill = tab.inset(2.0);
            let top = if opaque_settings {
                p.window_bg.with_alpha(255).lighten(0.04)
            } else {
                p.accent.with_alpha(78)
            };
            let bottom = top.darken(0.04);
            canvas.fill_round_rect_gradient(pill, 8.0, top, bottom);
            canvas.stroke_round_rect(
                pill.inset(0.5),
                7.5,
                1.0,
                if opaque_settings {
                    p.separator
                } else {
                    p.accent_border.with_alpha(130)
                },
            );
        }
        fonts.draw_center_middle(
            canvas,
            if active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            page.label(),
            tab.center_x(),
            tab.center_y(),
            10.5,
            if active {
                p.text_primary
            } else {
                p.text_secondary
            },
        );
    }
    draw_card(canvas, sl.card, 14.0, theme);

    match state.page {
        SettingsPage::Appearance => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "Appearance",
                sl.card.x + 18.0,
                sl.card.y + 27.0,
                13.5,
                p.text_primary,
            );
            for (index, preset) in ThemePreset::ALL.iter().enumerate() {
                let active = settings.theme == *preset;
                draw_button(
                    canvas,
                    sl.theme_buttons[index],
                    preset.label(),
                    active,
                    theme,
                    fonts,
                    12.0,
                );
            }
            fonts.draw(
                canvas,
                FontWeight::Medium,
                "Accent color",
                sl.card.x + 18.0,
                sl.card.y + 108.0,
                12.0,
                p.text_secondary,
            );
            for (index, accent) in Accent::ALL.iter().enumerate() {
                let (cx, cy) = sl.accent_centers[index];
                let color = accent.color(theme.appearance);
                canvas.fill_circle_gradient(cx, cy, 11.0, color.lighten(0.15), color.darken(0.1));
                canvas.stroke_circle(cx, cy, 11.0, 1.0, Color::BLACK.with_alpha(40));
                if settings.accent == *accent {
                    canvas.stroke_circle(cx, cy, 14.0, 2.0, p.text_primary.with_alpha(230));
                }
            }
            fonts.draw_middle(
                canvas,
                FontWeight::Regular,
                "Reduce Transparency",
                sl.card.x + 18.0,
                sl.card.y + 169.0,
                12.5,
                p.text_primary,
            );
            draw_toggle(
                canvas,
                sl.reduce_toggle,
                settings.reduce_transparency,
                theme,
            );
            fonts.draw(
                canvas,
                FontWeight::Medium,
                "Wallpaper",
                sl.card.x + 18.0,
                sl.card.y + 205.0,
                12.0,
                p.text_secondary,
            );
            for (index, style) in WallpaperStyle::ALL.iter().enumerate() {
                let card = sl.wallpaper_cards[index];
                let active = settings.wallpaper == *style;
                let preview = RectF::new(card.x + 4.0, card.y + 4.0, card.w - 8.0, card.h - 28.0);
                draw_wallpaper_thumb(canvas, preview, *style);
                canvas.stroke_round_rect(
                    preview.inset(0.5),
                    (6.0_f32 - 0.5).max(0.0),
                    1.0,
                    if active { p.accent } else { p.separator },
                );
                if active {
                    canvas.stroke_round_rect(
                        preview.inset(-0.5),
                        (6.0_f32 + 0.5).max(0.0),
                        2.0,
                        p.accent.lighten(0.2),
                    );
                    canvas.fill_circle(card.right() - 14.0, card.y + 14.0, 7.0, p.accent);
                    draw_glyph(
                        canvas,
                        Glyph::Check,
                        card.right() - 14.0,
                        card.y + 14.0,
                        10.0,
                        p.text_on_accent,
                    );
                }
                fonts.draw_center_middle(
                    canvas,
                    if active {
                        FontWeight::Medium
                    } else {
                        FontWeight::Regular
                    },
                    style.label(),
                    card.center_x(),
                    card.bottom() - 12.0,
                    10.5,
                    if active {
                        p.text_primary
                    } else {
                        p.text_secondary
                    },
                );
            }
            if sl.about_card.h >= 40.0 {
                draw_card(canvas, sl.about_card, 14.0, theme);
                fonts.draw(
                    canvas,
                    FontWeight::SemiBold,
                    "Appearance & Backup",
                    sl.about_card.x + 18.0,
                    sl.about_card.y + 26.0,
                    13.0,
                    p.text_primary,
                );
                draw_button(
                    canvas,
                    sl.restore_button,
                    "Restore Latest Backup",
                    false,
                    theme,
                    fonts,
                    11.0,
                );
                draw_button(
                    canvas,
                    sl.reset_button,
                    "Reset Appearance",
                    false,
                    theme,
                    fonts,
                    11.0,
                );
                let lines = [
                    "Reset Appearance restores theme, accent, transparency, and wallpaper.",
                    "Restore Latest Backup runs rustyos-restore latest, then off-disk latest.",
                    "Settings file: /home/rusty/.config/rustyos/settings.toml",
                ];
                for (index, line) in lines.iter().enumerate() {
                    let baseline = sl.about_card.y + 58.0 + index as f32 * 19.0;
                    if baseline >= sl.about_card.bottom() - 4.0 {
                        continue;
                    }
                    let shown = truncate_to_width(
                        fonts,
                        FontWeight::Regular,
                        line,
                        11.5,
                        sl.about_card.w - 36.0,
                    );
                    fonts.draw(
                        canvas,
                        FontWeight::Regular,
                        &shown,
                        sl.about_card.x + 18.0,
                        baseline,
                        11.5,
                        if index == 0 {
                            p.text_secondary
                        } else {
                            p.text_tertiary
                        },
                    );
                }
            }
        }
        SettingsPage::Desktop => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "Desktop & Files",
                sl.card.x + 18.0,
                sl.card.y + 27.0,
                13.5,
                p.text_primary,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 78.0,
                "Show Desktop Icons",
                sl.show_icons_toggle,
                settings.show_desktop_icons,
                theme,
                fonts,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 130.0,
                "Show Dock",
                sl.show_dock_toggle,
                settings.show_dock,
                theme,
                fonts,
            );
            canvas.fill_rect(
                RectF::new(sl.card.x + 18.0, sl.card.y + 158.0, sl.card.w - 36.0, 1.0),
                p.separator,
            );
            fonts.draw(
                canvas,
                FontWeight::Medium,
                "File Manager",
                sl.card.x + 18.0,
                sl.card.y + 184.0,
                12.0,
                p.text_secondary,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 210.0,
                "Show Hidden Files",
                sl.show_hidden_toggle,
                settings.show_hidden_files,
                theme,
                fonts,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Hidden names start with a dot, such as .config.",
                sl.card.x + 18.0,
                sl.card.y + 252.0,
                11.5,
                p.text_secondary,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "The Launcher still opens apps when the Dock is hidden.",
                sl.card.x + 18.0,
                sl.card.y + 272.0,
                11.5,
                p.text_tertiary,
            );
            draw_settings_footer(
                canvas,
                sl.about_card,
                "Desktop Tips",
                &[
                    "Desktop icons open Home, Documents, and Trash in Files.",
                    "Show Hidden Files also applies to the Files list.",
                    "Settings are saved to /home/rusty/.config/rustyos/settings.toml",
                ],
                theme,
                fonts,
            );
        }
        SettingsPage::Display => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "Display",
                sl.card.x + 18.0,
                sl.card.y + 27.0,
                13.5,
                p.text_primary,
            );
            fonts.draw(
                canvas,
                FontWeight::Medium,
                "Brightness",
                sl.card.x + 18.0,
                sl.card.y + 64.0,
                12.0,
                p.text_secondary,
            );
            for (index, brightness) in Brightness::ALL.iter().enumerate() {
                draw_button(
                    canvas,
                    sl.brightness_buttons[index],
                    brightness.label(),
                    settings.brightness == *brightness,
                    theme,
                    fonts,
                    12.0,
                );
            }
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 154.0,
                "Night Light",
                sl.night_light_toggle,
                settings.night_light,
                theme,
                fonts,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Night Light adds a warm color filter for evening use.",
                sl.card.x + 18.0,
                sl.card.y + 198.0,
                11.5,
                p.text_secondary,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Brightness dims the frame in software before it is presented.",
                sl.card.x + 18.0,
                sl.card.y + 218.0,
                11.5,
                p.text_tertiary,
            );
            draw_settings_footer(
                canvas,
                sl.about_card,
                "Software Display Filters",
                &[
                    "Filters cover the desktop and the lock screen without a GPU.",
                    "High brightness and Night Light off match the original look.",
                    "Settings are saved to /home/rusty/.config/rustyos/settings.toml",
                ],
                theme,
                fonts,
            );
        }
        SettingsPage::Accessibility => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "Accessibility",
                sl.card.x + 18.0,
                sl.card.y + 27.0,
                13.5,
                p.text_primary,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 78.0,
                "Reduce Motion",
                sl.reduce_motion_toggle,
                settings.reduce_motion,
                theme,
                fonts,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 130.0,
                "Increase Contrast",
                sl.high_contrast_toggle,
                settings.high_contrast,
                theme,
                fonts,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 182.0,
                "Larger Pointer",
                sl.large_pointer_toggle,
                settings.large_pointer,
                theme,
                fonts,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Reduce Motion stops pointer press scaling.",
                sl.card.x + 18.0,
                sl.card.y + 238.0,
                11.5,
                p.text_secondary,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Increase Contrast uses opaque surfaces and stronger text.",
                sl.card.x + 18.0,
                sl.card.y + 258.0,
                11.5,
                p.text_tertiary,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Larger Pointer draws a bigger mouse cursor.",
                sl.card.x + 18.0,
                sl.card.y + 278.0,
                11.5,
                p.text_tertiary,
            );
            draw_settings_footer(
                canvas,
                sl.about_card,
                "Accessibility Notes",
                &[
                    "Accessibility options apply live to all desktop layers.",
                    "Classic themes already use opaque surfaces and no blur.",
                    "Settings are saved to /home/rusty/.config/rustyos/settings.toml",
                ],
                theme,
                fonts,
            );
        }
        SettingsPage::DateTime => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "Date & Time",
                sl.card.x + 18.0,
                sl.card.y + 27.0,
                13.5,
                p.text_primary,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 78.0,
                "Use 24-Hour Clock",
                sl.clock_24h_toggle,
                settings.clock_24h,
                theme,
                fonts,
            );
            draw_settings_toggle_row(
                canvas,
                sl.card.x + 18.0,
                sl.card.y + 130.0,
                "Show Date in Menu Bar",
                sl.clock_show_date_toggle,
                settings.clock_show_date,
                theme,
                fonts,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "The menu bar uses UTC system time.",
                sl.card.x + 18.0,
                sl.card.y + 188.0,
                11.5,
                p.text_secondary,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "24-hour example: 13:05. 12-hour example: 1:05 PM.",
                sl.card.x + 18.0,
                sl.card.y + 208.0,
                11.5,
                p.text_tertiary,
            );
            fonts.draw(
                canvas,
                FontWeight::Regular,
                "Date example: Thu 1 Jan. Clock changes apply immediately.",
                sl.card.x + 18.0,
                sl.card.y + 228.0,
                11.5,
                p.text_tertiary,
            );
            draw_settings_footer(
                canvas,
                sl.about_card,
                "Clock Formatting",
                &[
                    "The clock wakes at each minute boundary in the session loop.",
                    "The date and 24-hour options change only the menu bar label.",
                    "Settings are saved to /home/rusty/.config/rustyos/settings.toml",
                ],
                theme,
                fonts,
            );
        }
        SettingsPage::System => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "System & About",
                sl.card.x + 18.0,
                sl.card.y + 27.0,
                13.5,
                p.text_primary,
            );
            let display_line =
                format!("Display: {viewport_w} x {viewport_h} - Software CPU renderer");
            let info_lines: [(&str, f32, Color); 3] = [
                (
                    "RustyOS 0.2 - Interactive Desktop Preview",
                    12.0,
                    p.text_primary,
                ),
                (
                    "Linux 7.3.9-0-virt kernel - Rust PID 1 - static musl",
                    11.5,
                    p.text_secondary,
                ),
                (display_line.as_str(), 11.5, p.text_tertiary),
            ];
            for (index, (text, size, color)) in info_lines.iter().enumerate() {
                let shown =
                    truncate_to_width(fonts, FontWeight::Regular, text, *size, sl.card.w - 36.0);
                fonts.draw(
                    canvas,
                    FontWeight::Regular,
                    &shown,
                    sl.card.x + 18.0,
                    sl.card.y + 54.0 + index as f32 * 19.0,
                    *size,
                    *color,
                );
            }
            canvas.fill_rect(
                RectF::new(sl.card.x + 18.0, sl.card.y + 116.0, sl.card.w - 36.0, 1.0),
                p.separator,
            );
            fonts.draw(
                canvas,
                FontWeight::Medium,
                "Current Settings",
                sl.card.x + 18.0,
                sl.card.y + 140.0,
                12.0,
                p.text_secondary,
            );
            let summary = [
                format!(
                    "Theme: {} - Accent: {} - Wallpaper: {}",
                    settings.theme.label(),
                    accent_id(settings.accent),
                    settings.wallpaper.label()
                ),
                format!(
                    "Brightness: {} - Night Light: {} - Reduce Motion: {}",
                    settings.brightness.label(),
                    if settings.night_light { "On" } else { "Off" },
                    if settings.reduce_motion { "On" } else { "Off" }
                ),
                format!(
                    "Clock: {} - Desktop icons: {} - Dock: {}",
                    if settings.clock_24h {
                        "24-hour"
                    } else {
                        "12-hour"
                    },
                    if settings.show_desktop_icons {
                        "Shown"
                    } else {
                        "Hidden"
                    },
                    if settings.show_dock {
                        "Shown"
                    } else {
                        "Hidden"
                    }
                ),
                "Files and settings live in /home/rusty".to_string(),
            ];
            for (index, line) in summary.iter().enumerate() {
                let shown =
                    truncate_to_width(fonts, FontWeight::Regular, line, 11.5, sl.card.w - 36.0);
                fonts.draw(
                    canvas,
                    FontWeight::Regular,
                    &shown,
                    sl.card.x + 18.0,
                    sl.card.y + 164.0 + index as f32 * 20.0,
                    11.5,
                    if index < 3 {
                        p.text_secondary
                    } else {
                        p.text_tertiary
                    },
                );
            }
            if sl.about_card.h >= 40.0 {
                draw_card(canvas, sl.about_card, 14.0, theme);
                fonts.draw(
                    canvas,
                    FontWeight::SemiBold,
                    "Settings & Backup",
                    sl.about_card.x + 18.0,
                    sl.about_card.y + 26.0,
                    13.0,
                    p.text_primary,
                );
                draw_button(
                    canvas,
                    sl.restore_button,
                    "Restore Latest Backup",
                    false,
                    theme,
                    fonts,
                    11.0,
                );
                draw_button(
                    canvas,
                    sl.reset_all_button,
                    "Reset All Settings",
                    false,
                    theme,
                    fonts,
                    11.0,
                );
                let lines = [
                    "Reset All Settings restores every option to its default.",
                    "Reset Appearance resets only the Appearance page options.",
                    "Settings file: /home/rusty/.config/rustyos/settings.toml",
                ];
                for (index, line) in lines.iter().enumerate() {
                    let baseline = sl.about_card.y + 58.0 + index as f32 * 19.0;
                    if baseline >= sl.about_card.bottom() - 4.0 {
                        continue;
                    }
                    let shown = truncate_to_width(
                        fonts,
                        FontWeight::Regular,
                        line,
                        11.5,
                        sl.about_card.w - 36.0,
                    );
                    fonts.draw(
                        canvas,
                        FontWeight::Regular,
                        &shown,
                        sl.about_card.x + 18.0,
                        baseline,
                        11.5,
                        if index == 0 {
                            p.text_secondary
                        } else {
                            p.text_tertiary
                        },
                    );
                }
            }
        }
    }
}

fn render_calendar(
    canvas: &mut Canvas,
    inner: RectF,
    state: &CalendarState,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let cl = calendar_layout(inner);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        &clock::month_label(state.view_year, state.view_month),
        inner.x + 22.0,
        inner.y + 38.0,
        21.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Regular,
        "UTC calendar and clock",
        inner.x + 22.0,
        inner.y + 56.0,
        11.0,
        p.text_tertiary,
    );
    draw_button(canvas, cl.today, "Today", false, theme, fonts, 11.5);
    draw_button(canvas, cl.prev, "", false, theme, fonts, 11.0);
    draw_button(canvas, cl.next, "", false, theme, fonts, 11.0);
    draw_glyph(
        canvas,
        Glyph::ChevronLeft,
        cl.prev.center_x(),
        cl.prev.center_y(),
        14.0,
        p.text_primary,
    );
    draw_glyph(
        canvas,
        Glyph::ChevronRight,
        cl.next.center_x(),
        cl.next.center_y(),
        14.0,
        p.text_primary,
    );

    draw_card(canvas, cl.grid, 14.0, theme);
    draw_card(canvas, cl.info, 14.0, theme);
    for (col, weekday) in clock::WEEKDAYS.iter().enumerate() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            weekday,
            cl.cells[0][col].center_x(),
            cl.weekday_y,
            10.5,
            p.text_tertiary,
        );
    }
    let grid_days = state.month_grid();
    for (index, day) in grid_days.iter().enumerate() {
        let Some(day) = day else {
            continue;
        };
        let row = index / 7;
        let col = index % 7;
        let cell = cl.cells[row][col];
        let selected = state.selected == Some((state.view_year, state.view_month, *day));
        let today = state.is_today(state.view_year, state.view_month, *day);
        let inner_cell = cell.inset(3.0);
        if selected {
            canvas.fill_round_rect_gradient(
                inner_cell,
                9.0,
                p.accent.lighten(0.12),
                p.accent.darken(0.06),
            );
        } else if today {
            canvas.stroke_round_rect(inner_cell, 9.0, 1.5, p.accent_border);
        }
        fonts.draw_center_middle(
            canvas,
            if selected || today {
                FontWeight::SemiBold
            } else {
                FontWeight::Regular
            },
            &day.to_string(),
            cell.center_x(),
            cell.center_y(),
            12.5,
            if selected {
                p.text_on_accent
            } else if today {
                p.accent.lighten(0.25)
            } else {
                p.text_primary
            },
        );
    }

    let today = state.today();
    let target = state
        .selected
        .unwrap_or((today.year, today.month, today.day));
    let weekday = clock::WEEKDAY_NAMES[clock::weekday_for_date(target.0, target.1, target.2)];
    let month_name = clock::MONTH_NAMES[(target.1.clamp(1, 12) - 1) as usize];
    let info = cl.info;
    fonts.draw(
        canvas,
        FontWeight::Medium,
        if state.selected.is_some() {
            "Selected day"
        } else {
            "Today"
        },
        info.x + 16.0,
        info.y + 28.0,
        11.0,
        p.text_secondary,
    );
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        weekday,
        info.x + 16.0,
        info.y + 56.0,
        13.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        &format!("{} {month_name}", target.2),
        info.x + 16.0,
        info.y + 82.0,
        17.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Regular,
        &target.0.to_string(),
        info.x + 16.0,
        info.y + 102.0,
        12.0,
        p.text_secondary,
    );
    canvas.fill_rect(
        RectF::new(info.x + 16.0, info.y + 120.0, info.w - 32.0, 1.0),
        p.separator,
    );
    fonts.draw(
        canvas,
        FontWeight::Medium,
        "Time (UTC)",
        info.x + 16.0,
        info.y + 146.0,
        11.0,
        p.text_secondary,
    );
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        &clock::format_time(state.today_unix, 0, settings.clock_24h),
        info.x + 16.0,
        info.y + 180.0,
        26.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Regular,
        &format!(
            "Today: {}",
            clock::long_date(today.year, today.month, today.day)
        ),
        info.x + 16.0,
        info.y + 208.0,
        10.5,
        p.text_tertiary,
    );
}

fn render_reminders(
    canvas: &mut Canvas,
    inner: RectF,
    state: &RemindersState,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let rl = reminders_layout(inner);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "Reminders",
        inner.x + 22.0,
        inner.y + 34.0,
        20.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Regular,
        &state.summary(),
        inner.x + 22.0,
        inner.y + 55.0,
        11.5,
        p.text_tertiary,
    );

    draw_card(canvas, rl.input, 10.0, theme);
    let text_x = rl.input.x + 14.0;
    let max_input_w = (rl.input.w - 28.0).max(20.0);
    let placeholder = state.input.is_empty();
    let input_text = if placeholder {
        "Add a reminder...".to_string()
    } else {
        state.input.clone()
    };
    let shown = truncate_tail_to_width(fonts, FontWeight::Regular, &input_text, 13.0, max_input_w);
    fonts.draw_middle(
        canvas,
        FontWeight::Regular,
        &shown,
        text_x,
        rl.input.center_y(),
        13.0,
        if placeholder {
            p.text_tertiary
        } else {
            p.text_primary
        },
    );
    let full_input_w = fonts.width(FontWeight::Regular, &state.input, 13.0);
    let caret_x = if placeholder {
        text_x
    } else if full_input_w > max_input_w {
        text_x + max_input_w
    } else {
        text_x + full_input_w
    };
    canvas.fill_rect(
        RectF::new(caret_x, rl.input.center_y() - 9.0, 1.6, 18.0),
        if placeholder {
            p.accent.with_alpha(150)
        } else {
            p.accent.lighten(0.2)
        },
    );
    draw_button(
        canvas,
        rl.add,
        "Add",
        !state.input.trim().is_empty(),
        theme,
        fonts,
        11.5,
    );

    draw_card(canvas, rl.list, 14.0, theme);
    let capacity = rl.visible_rows();
    if state.items.is_empty() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Medium,
            "No reminders yet",
            rl.list.center_x(),
            rl.list.center_y() - 10.0,
            13.0,
            p.text_secondary,
        );
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            "Type a reminder above and press Enter.",
            rl.list.center_x(),
            rl.list.center_y() + 12.0,
            11.0,
            p.text_tertiary,
        );
    } else {
        for row in 0..capacity {
            let index = state.scroll + row;
            let Some(item) = state.items.get(index) else {
                break;
            };
            let row_rect = rl.row_rect(row);
            let row_cy = row_rect.center_y();
            canvas.fill_round_rect(
                row_rect,
                9.0,
                p.fill_subtle.with_alpha(if item.done { 60 } else { 120 }),
            );
            let circle_x = row_rect.x + 22.0;
            if item.done {
                canvas.fill_circle(circle_x, row_cy, 9.0, p.accent);
                draw_glyph(
                    canvas,
                    Glyph::Check,
                    circle_x,
                    row_cy,
                    12.0,
                    p.text_on_accent,
                );
            } else {
                canvas.stroke_circle(circle_x, row_cy, 8.5, 1.5, p.text_tertiary);
            }
            let delete = rl.delete_rect(row);
            let item_x = row_rect.x + 44.0;
            let max_item_w = (delete.x - 8.0 - item_x).max(20.0);
            let shown_item =
                truncate_to_width(fonts, FontWeight::Medium, &item.text, 12.5, max_item_w);
            fonts.draw_middle(
                canvas,
                FontWeight::Medium,
                &shown_item,
                item_x,
                row_cy,
                12.5,
                if item.done {
                    p.text_tertiary
                } else {
                    p.text_primary
                },
            );
            if item.done {
                let line_w = fonts.width(FontWeight::Medium, &shown_item, 12.5);
                canvas.draw_line(
                    item_x,
                    row_cy,
                    item_x + line_w,
                    row_cy,
                    1.2,
                    p.text_tertiary.with_alpha(180),
                );
            }
            draw_glyph(
                canvas,
                Glyph::Close,
                delete.center_x(),
                delete.center_y(),
                11.0,
                p.text_tertiary,
            );
            if row + 1 < capacity && index + 1 < state.items.len() {
                canvas.fill_rect(
                    RectF::new(
                        rl.list.x + 14.0,
                        row_rect.bottom() + 2.0,
                        rl.list.w - 28.0,
                        1.0,
                    ),
                    p.separator.with_alpha(16),
                );
            }
        }
    }

    let status_error = state.status.starts_with("Cannot")
        || state.status.starts_with("Too many")
        || state.status.starts_with("Reminder is");
    canvas.fill_circle(
        rl.status.x + 6.0,
        rl.status.center_y(),
        3.5,
        if status_error {
            p.control_close
        } else {
            p.accent
        },
    );
    let status = truncate_to_width(
        fonts,
        FontWeight::Medium,
        &state.status,
        11.0,
        (rl.status.w - 20.0).max(20.0),
    );
    fonts.draw_middle(
        canvas,
        FontWeight::Medium,
        &status,
        rl.status.x + 18.0,
        rl.status.center_y(),
        11.0,
        p.text_secondary,
    );
}

fn render_activity(
    canvas: &mut Canvas,
    inner: RectF,
    state: &MonitorState,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    let ml = monitor_layout(inner);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "Activity Monitor",
        inner.x + 22.0,
        inner.y + 42.0,
        20.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Regular,
        &state.status,
        inner.x + 22.0,
        inner.y + 59.0,
        10.5,
        p.text_tertiary,
    );
    draw_button(canvas, ml.refresh, "Refresh", false, theme, fonts, 11.5);

    let sample = &state.sample;
    for card in ml.cards {
        draw_card(canvas, card, 12.0, theme);
    }
    let cpu_value = if !sample.available {
        "--".to_string()
    } else if let Some(percent) = sample.cpu_busy_percent {
        format!("{percent:.0}%")
    } else {
        "Sampling".to_string()
    };
    let cpu_sub = if sample.available && sample.load_one > 0.0 {
        format!(
            "Load {:.2} {:.2} {:.2}",
            sample.load_one, sample.load_five, sample.load_fifteen
        )
    } else {
        "Load average".to_string()
    };
    draw_metric(
        canvas,
        ml.cards[0],
        "CPU busy",
        &cpu_value,
        &cpu_sub,
        theme,
        fonts,
    );

    let memory_value = if sample.mem_total_kb > 0 {
        format!(
            "{} / {}",
            format_size(sample.memory_used_kb() * 1024),
            format_size(sample.mem_total_kb * 1024)
        )
    } else {
        "--".to_string()
    };
    let memory_sub = if sample.mem_total_kb > 0 {
        format!("{:.0}% used", sample.memory_percent())
    } else {
        "Memory".to_string()
    };
    draw_metric(
        canvas,
        ml.cards[1],
        "Memory",
        &memory_value,
        &memory_sub,
        theme,
        fonts,
    );
    if sample.mem_total_kb > 0 {
        let bar = RectF::new(
            ml.cards[1].x + 12.0,
            ml.cards[1].bottom() - 14.0,
            ml.cards[1].w - 24.0,
            4.0,
        );
        canvas.fill_round_rect(bar, 2.0, p.fill);
        let fill_w = (bar.w * sample.memory_percent() / 100.0).max(1.0);
        canvas.fill_round_rect(
            RectF::new(bar.x, bar.y, fill_w.min(bar.w), bar.h),
            2.0,
            p.accent,
        );
    }

    let uptime_value = if sample.available {
        format_uptime(sample.uptime_secs)
    } else {
        "--".to_string()
    };
    draw_metric(
        canvas,
        ml.cards[2],
        "Uptime",
        &uptime_value,
        "Since boot",
        theme,
        fonts,
    );
    let process_value = if sample.available {
        sample.process_count.to_string()
    } else {
        "--".to_string()
    };
    draw_metric(
        canvas,
        ml.cards[3],
        "Processes",
        &process_value,
        "Visible in /proc",
        theme,
        fonts,
    );

    let header_y = ml.list.y - 14.0;
    fonts.draw(
        canvas,
        FontWeight::Medium,
        "PID",
        ml.list.x + 12.0,
        header_y,
        10.5,
        p.text_tertiary,
    );
    fonts.draw(
        canvas,
        FontWeight::Medium,
        "Process",
        ml.list.x + 78.0,
        header_y,
        10.5,
        p.text_tertiary,
    );
    fonts.draw_right(
        canvas,
        FontWeight::Medium,
        "State",
        ml.list.right() - 128.0,
        header_y,
        10.5,
        p.text_tertiary,
    );
    fonts.draw_right(
        canvas,
        FontWeight::Medium,
        "Memory",
        ml.list.right() - 16.0,
        header_y,
        10.5,
        p.text_tertiary,
    );
    draw_card(canvas, ml.list, 12.0, theme);
    if sample.processes.is_empty() {
        fonts.draw_center_middle(
            canvas,
            FontWeight::Regular,
            if sample.available {
                "No process data."
            } else {
                "System statistics are not available in this environment."
            },
            ml.list.center_x(),
            ml.list.y + 36.0,
            12.0,
            p.text_tertiary,
        );
        return;
    }
    let capacity = ml.row_capacity();
    for (row, process) in sample.processes.iter().take(capacity).enumerate() {
        let row_y = ml.list.y + row as f32 * ml.row_height;
        let row_cy = row_y + ml.row_height * 0.5;
        fonts.draw_middle(
            canvas,
            FontWeight::Regular,
            &process.pid.to_string(),
            ml.list.x + 12.0,
            row_cy,
            11.5,
            p.text_tertiary,
        );
        let name_max = (ml.list.w - 300.0).max(60.0);
        let name = truncate_to_width(fonts, FontWeight::Medium, &process.name, 12.0, name_max);
        fonts.draw_middle(
            canvas,
            FontWeight::Medium,
            &name,
            ml.list.x + 78.0,
            row_cy,
            12.0,
            p.text_primary,
        );
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &process.state.to_ascii_uppercase().to_string(),
            ml.list.right() - 128.0,
            row_cy,
            11.0,
            p.text_secondary,
        );
        fonts.draw_right(
            canvas,
            FontWeight::Regular,
            &format_size(process.rss_kb * 1024),
            ml.list.right() - 16.0,
            row_cy,
            11.0,
            p.text_secondary,
        );
        if row + 1 < capacity && row + 1 < sample.processes.len() {
            canvas.fill_rect(
                RectF::new(
                    ml.list.x + 10.0,
                    row_y + ml.row_height - 1.0,
                    ml.list.w - 20.0,
                    1.0,
                ),
                p.separator.with_alpha(16),
            );
        }
    }
}

fn draw_metric(
    canvas: &mut Canvas,
    card: RectF,
    label: &str,
    value: &str,
    sub: &str,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    fonts.draw(
        canvas,
        FontWeight::Medium,
        label,
        card.x + 12.0,
        card.y + 22.0,
        10.5,
        p.text_secondary,
    );
    let shown_value = truncate_to_width(fonts, FontWeight::SemiBold, value, 17.0, card.w - 24.0);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        &shown_value,
        card.x + 12.0,
        card.y + 48.0,
        17.0,
        p.text_primary,
    );
    let shown_sub = truncate_to_width(fonts, FontWeight::Regular, sub, 9.5, card.w - 24.0);
    fonts.draw(
        canvas,
        FontWeight::Regular,
        &shown_sub,
        card.x + 12.0,
        card.y + 68.0,
        9.5,
        p.text_tertiary,
    );
}

fn render_gallery(
    canvas: &mut Canvas,
    inner: RectF,
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
) {
    let p = &theme.palette;
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "Wallpaper Gallery",
        inner.x + 22.0,
        inner.y + 32.0,
        20.0,
        p.text_primary,
    );
    fonts.draw(
        canvas,
        FontWeight::Regular,
        "Original procedural wallpapers. Click one to set the desktop background.",
        inner.x + 22.0,
        inner.y + 52.0,
        11.5,
        p.text_secondary,
    );
    let cards = gallery_layout(inner);
    for (index, style) in crate::settings::WallpaperStyle::ALL.iter().enumerate() {
        let card = cards[index];
        let active = settings.wallpaper == *style;
        draw_card(canvas, card, 14.0, theme);
        let preview = RectF::new(card.x + 6.0, card.y + 6.0, card.w - 12.0, card.h - 34.0);
        draw_wallpaper_thumb(canvas, preview, *style);
        canvas.stroke_round_rect(
            preview.inset(0.5),
            8.0,
            1.0,
            if active { p.accent } else { p.separator },
        );
        if active {
            canvas.stroke_round_rect(card.inset(0.5), 13.5, 2.0, p.accent.lighten(0.15));
            canvas.fill_circle(card.right() - 18.0, card.y + 18.0, 9.0, p.accent);
            draw_glyph(
                canvas,
                Glyph::Check,
                card.right() - 18.0,
                card.y + 18.0,
                12.0,
                p.text_on_accent,
            );
        }
        fonts.draw_center_middle(
            canvas,
            if active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            style.label(),
            card.center_x(),
            card.bottom() - 14.0,
            12.0,
            if active {
                p.text_primary
            } else {
                p.text_secondary
            },
        );
    }
}

// ---------- App Installer ----------

fn installer_wrap(
    fonts: &Fonts,
    text: &str,
    px: f32,
    max_width: f32,
    max_lines: usize,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    if max_lines == 0 {
        return lines;
    }
    for paragraph in text.split('\n') {
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if current.is_empty() {
                word.to_string()
            } else {
                format!("{current} {word}")
            };
            if fonts.width(FontWeight::Regular, &candidate, px) <= max_width {
                current = candidate;
            } else {
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                    if lines.len() >= max_lines {
                        return lines;
                    }
                }
                current = word.to_string();
            }
        }
        if !current.is_empty() {
            lines.push(current);
            if lines.len() >= max_lines {
                return lines;
            }
        }
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn installer_paragraph(
    canvas: &mut Canvas,
    fonts: &Fonts,
    text: &str,
    x: f32,
    mut y: f32,
    max_width: f32,
    max_lines: usize,
    px: f32,
    weight: FontWeight,
    color: Color,
) -> f32 {
    for line in installer_wrap(fonts, text, px, max_width, max_lines) {
        let line = truncate_to_width(fonts, weight, &line, px, max_width);
        fonts.draw(canvas, weight, &line, x, y, px, color);
        y += px * 1.42;
    }
    y
}

#[allow(clippy::too_many_arguments)]
fn installer_info_row(
    canvas: &mut Canvas,
    fonts: &Fonts,
    label: &str,
    value: &str,
    x: f32,
    y: f32,
    width: f32,
    theme: &Theme,
) -> f32 {
    let p = &theme.palette;
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        label,
        x,
        y,
        9.5,
        p.text_tertiary,
    );
    let value = truncate_tail_to_width(fonts, FontWeight::Regular, value, 11.0, width);
    fonts.draw(
        canvas,
        FontWeight::Regular,
        &value,
        x,
        y + 16.0,
        11.0,
        p.text_secondary,
    );
    y + 36.0
}

fn render_installer(
    canvas: &mut Canvas,
    inner: RectF,
    state: &InstallerState,
    theme: &Theme,
    fonts: &Fonts,
) {
    use crate::compat::{format_size, Backend};
    let p = &theme.palette;
    let il = installer_layout(inner);

    // Segmented tabs.
    let strip = RectF::new(
        il.tabs[0].x,
        il.tabs[0].y,
        il.tabs[2].right() - il.tabs[0].x,
        il.tabs[0].h,
    );
    canvas.fill_round_rect(strip, 10.0, p.fill_subtle.mix(p.fill, 0.4));
    canvas.stroke_round_rect(strip.inset(0.5), 9.5, 1.0, p.separator);
    for (index, tab) in InstallerTab::ALL.iter().enumerate() {
        let rect = il.tabs[index];
        let active = state.tab == *tab;
        if active {
            canvas.fill_round_rect(rect.inset(3.0), 8.0, p.accent);
        }
        fonts.draw_center_middle(
            canvas,
            if active {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            tab.label(),
            rect.center_x(),
            rect.center_y(),
            11.5,
            if active {
                p.text_on_accent
            } else {
                p.text_secondary
            },
        );
    }
    draw_button(canvas, il.refresh, "Refresh", false, theme, fonts, 11.5);
    draw_card(canvas, il.list, 12.0, theme);
    draw_card(canvas, il.details, 12.0, theme);
    draw_card(canvas, il.status, 9.0, theme);

    // List rows.
    let visible = il.visible_rows();
    let row_count = state.row_count();
    let selected_index = state.selected_index();
    let max_scroll = row_count.saturating_sub(visible);
    let scroll = state.scroll.min(max_scroll);
    if row_count == 0 {
        let (title, detail) = match state.tab {
            InstallerTab::Available => (
                "No packages found",
                "Put .exe, .msi, .dmg, .apk, .deb, .rpm, .tar.gz, or Linux apps in ~/Downloads or ~/Desktop, then Refresh.",
            ),
            InstallerTab::Installed => (
                "No installed apps",
                "Select a package in Available and choose Install.",
            ),
            InstallerTab::Runtimes => ("No runtimes", "Press Refresh to rescan."),
        };
        fonts.draw_center_middle(
            canvas,
            FontWeight::SemiBold,
            title,
            il.list.center_x(),
            il.list.y + il.list.h * 0.4,
            13.0,
            p.text_secondary,
        );
        installer_paragraph(
            canvas,
            fonts,
            detail,
            il.list.x + 18.0,
            il.list.y + il.list.h * 0.4 + 24.0,
            il.list.w - 36.0,
            4,
            10.5,
            FontWeight::Regular,
            p.text_tertiary,
        );
    } else {
        for visible_index in 0..visible {
            let index = scroll + visible_index;
            if index >= row_count {
                break;
            }
            let row = il.row_rect(visible_index);
            let selected = selected_index == Some(index) && state.tab != InstallerTab::Runtimes;
            if selected {
                canvas.fill_round_rect(row, 8.0, p.accent_soft.mix(p.fill, 0.15));
                canvas.stroke_round_rect(row.inset(0.5), 7.5, 1.0, p.accent_border.with_alpha(140));
            }
            match state.tab {
                InstallerTab::Available => {
                    if let Some(probe) = state.packages.get(index) {
                        let chip = RectF::new(row.right() - 68.0, row.y + 8.0, 58.0, 18.0);
                        canvas.fill_round_rect(chip, 6.0, p.fill_subtle.mix(p.fill, 0.4));
                        canvas.stroke_round_rect(chip.inset(0.5), 5.5, 1.0, p.separator);
                        let chip_text = truncate_to_width(
                            fonts,
                            FontWeight::Medium,
                            probe.format.short_label(),
                            8.5,
                            chip.w - 10.0,
                        );
                        fonts.draw_center_middle(
                            canvas,
                            FontWeight::Medium,
                            &chip_text,
                            chip.center_x(),
                            chip.center_y(),
                            8.5,
                            p.text_secondary,
                        );
                        let title = truncate_to_width(
                            fonts,
                            FontWeight::SemiBold,
                            &probe.file_name,
                            12.0,
                            (row.w - 24.0 - 66.0).max(40.0),
                        );
                        fonts.draw(
                            canvas,
                            FontWeight::SemiBold,
                            &title,
                            row.x + 12.0,
                            row.y + 21.0,
                            12.0,
                            p.text_primary,
                        );
                        let subtitle =
                            format!("{} · {}", format_size(probe.size_bytes), probe.summary);
                        let subtitle = truncate_to_width(
                            fonts,
                            FontWeight::Regular,
                            &subtitle,
                            10.0,
                            (row.w - 24.0).max(40.0),
                        );
                        fonts.draw(
                            canvas,
                            FontWeight::Regular,
                            &subtitle,
                            row.x + 12.0,
                            row.y + 38.0,
                            10.0,
                            if selected {
                                p.text_secondary
                            } else {
                                p.text_tertiary
                            },
                        );
                    }
                }
                InstallerTab::Installed => {
                    if let Some(app) = state.installed.get(index) {
                        let chip = RectF::new(row.right() - 68.0, row.y + 8.0, 58.0, 18.0);
                        canvas.fill_round_rect(chip, 6.0, p.fill_subtle.mix(p.fill, 0.4));
                        canvas.stroke_round_rect(chip.inset(0.5), 5.5, 1.0, p.separator);
                        let chip_text = truncate_to_width(
                            fonts,
                            FontWeight::Medium,
                            app.format.short_label(),
                            8.5,
                            chip.w - 10.0,
                        );
                        fonts.draw_center_middle(
                            canvas,
                            FontWeight::Medium,
                            &chip_text,
                            chip.center_x(),
                            chip.center_y(),
                            8.5,
                            p.text_secondary,
                        );
                        let title = truncate_to_width(
                            fonts,
                            FontWeight::SemiBold,
                            &app.name,
                            12.0,
                            (row.w - 24.0 - 66.0).max(40.0),
                        );
                        fonts.draw(
                            canvas,
                            FontWeight::SemiBold,
                            &title,
                            row.x + 12.0,
                            row.y + 21.0,
                            12.0,
                            p.text_primary,
                        );
                        let mut parts = Vec::new();
                        if !app.version.is_empty() {
                            parts.push(format!("v{}", app.version));
                        }
                        parts.push(app.backend.label().to_string());
                        let subtitle = truncate_to_width(
                            fonts,
                            FontWeight::Regular,
                            &parts.join(" · "),
                            10.0,
                            (row.w - 24.0).max(40.0),
                        );
                        fonts.draw(
                            canvas,
                            FontWeight::Regular,
                            &subtitle,
                            row.x + 12.0,
                            row.y + 38.0,
                            10.0,
                            if selected {
                                p.text_secondary
                            } else {
                                p.text_tertiary
                            },
                        );
                    }
                }
                InstallerTab::Runtimes => {
                    if let Some(status) = state.runtimes.get(index) {
                        let title = truncate_to_width(
                            fonts,
                            FontWeight::SemiBold,
                            status.backend.label(),
                            12.0,
                            (row.w - 88.0).max(60.0),
                        );
                        fonts.draw(
                            canvas,
                            FontWeight::SemiBold,
                            &title,
                            row.x + 12.0,
                            row.y + 21.0,
                            12.0,
                            p.text_primary,
                        );
                        let badge = if status.available { "Ready" } else { "Missing" };
                        let badge_w = fonts.width(FontWeight::SemiBold, badge, 10.0);
                        fonts.draw(
                            canvas,
                            FontWeight::SemiBold,
                            badge,
                            row.right() - 12.0 - badge_w,
                            row.y + 21.0,
                            10.0,
                            if status.available {
                                p.success
                            } else {
                                p.warning
                            },
                        );
                        let detail = status
                            .executable
                            .as_ref()
                            .map(|path| path.to_string_lossy().to_string())
                            .unwrap_or_else(|| status.hint.clone());
                        let detail = truncate_to_width(
                            fonts,
                            FontWeight::Regular,
                            &detail,
                            10.0,
                            (row.w - 24.0).max(40.0),
                        );
                        fonts.draw(
                            canvas,
                            FontWeight::Regular,
                            &detail,
                            row.x + 12.0,
                            row.y + 38.0,
                            10.0,
                            p.text_tertiary,
                        );
                    }
                }
            }
        }
        if row_count > visible {
            let track = RectF::new(
                il.list.right() - 6.5,
                il.list.y + 10.0,
                3.0,
                il.list.h - 20.0,
            );
            canvas.fill_round_rect(track, 1.5, p.fill_subtle);
            let thumb_h = (visible as f32 / row_count as f32 * track.h).max(18.0);
            let travel = (track.h - thumb_h).max(0.0);
            let thumb_y = track.y + travel * (scroll as f32 / max_scroll.max(1) as f32);
            canvas.fill_round_rect(
                RectF::new(track.x, thumb_y, track.w, thumb_h),
                1.5,
                p.scrollbar,
            );
        }
    }

    // Details panel.
    let dx = il.details.x + 16.0;
    let dw = (il.details.w - 32.0).max(60.0);
    let limit_y = il.details.bottom() - 58.0;
    let mut y = il.details.y + 30.0;
    match state.tab {
        InstallerTab::Available => {
            if let Some(probe) = state.selected_package() {
                let title =
                    truncate_to_width(fonts, FontWeight::SemiBold, &probe.file_name, 16.0, dw);
                fonts.draw(
                    canvas,
                    FontWeight::SemiBold,
                    &title,
                    dx,
                    y,
                    16.0,
                    p.text_primary,
                );
                y += 20.0;
                let subtitle = format!(
                    "{} · {}",
                    probe.format.label(),
                    format_size(probe.size_bytes)
                );
                let subtitle = truncate_to_width(fonts, FontWeight::Regular, &subtitle, 11.0, dw);
                fonts.draw(
                    canvas,
                    FontWeight::Regular,
                    &subtitle,
                    dx,
                    y,
                    11.0,
                    p.text_tertiary,
                );
                y += 18.0;
                canvas.fill_rect(RectF::new(dx, y, dw, 1.0), p.separator);
                y += 22.0;
                let runtime_ready = probe.backend == Backend::Native
                    || state
                        .runtimes
                        .iter()
                        .find(|runtime| runtime.backend == probe.backend)
                        .is_some_and(|runtime| runtime.available);
                let runtime_text = format!(
                    "{} — {}",
                    probe.backend.label(),
                    if runtime_ready {
                        "Ready"
                    } else {
                        "Not installed"
                    }
                );
                y = installer_info_row(canvas, fonts, "RUNTIME", &runtime_text, dx, y, dw, theme);
                let source = probe.path.to_string_lossy().to_string();
                y = installer_info_row(canvas, fonts, "FILE", &source, dx, y, dw, theme);
                let plan = match probe.format {
                    crate::compat::PackageFormat::LinuxElf => {
                        "Copies the binary into ~/Applications and runs it natively."
                    }
                    crate::compat::PackageFormat::LinuxDeb
                    | crate::compat::PackageFormat::LinuxRpm
                    | crate::compat::PackageFormat::LinuxApk
                    | crate::compat::PackageFormat::LinuxTarGz
                    | crate::compat::PackageFormat::LinuxTar => {
                        "Extracts app files into ~/Applications and finds a .desktop or runnable entry."
                    }
                    crate::compat::PackageFormat::WindowsExe
                    | crate::compat::PackageFormat::WindowsMsi => {
                        "Stages the payload for Wine, then launches it in its own app folder."
                    }
                    crate::compat::PackageFormat::MacDmg => {
                        "Stages the disk image for a Darling runtime adapter."
                    }
                    crate::compat::PackageFormat::AndroidApk => {
                        "Reads AndroidManifest.xml and stages the APK for Waydroid or ADB."
                    }
                    _ => "This format is detected for information only.",
                };
                y = installer_paragraph(
                    canvas,
                    fonts,
                    plan,
                    dx,
                    y,
                    dw,
                    2,
                    10.5,
                    FontWeight::Regular,
                    p.text_secondary,
                );
                for note in probe.notes.iter().take(3) {
                    if y > limit_y - 14.0 {
                        break;
                    }
                    y = installer_paragraph(
                        canvas,
                        fonts,
                        note,
                        dx,
                        y,
                        dw,
                        2,
                        10.0,
                        FontWeight::Regular,
                        p.text_tertiary,
                    );
                }
                if !state.output.is_empty() && y < limit_y - 16.0 {
                    y += 6.0;
                    render_installer_output(
                        canvas,
                        fonts,
                        &state.output,
                        dx,
                        y,
                        dw,
                        limit_y,
                        theme,
                    );
                }
            } else {
                fonts.draw_center_middle(
                    canvas,
                    FontWeight::Medium,
                    "Select a package to inspect",
                    il.details.center_x(),
                    il.details.y + il.details.h * 0.45,
                    12.5,
                    p.text_secondary,
                );
            }
        }
        InstallerTab::Installed => {
            if let Some(app) = state.selected_installed() {
                let title = truncate_to_width(fonts, FontWeight::SemiBold, &app.name, 16.0, dw);
                fonts.draw(
                    canvas,
                    FontWeight::SemiBold,
                    &title,
                    dx,
                    y,
                    16.0,
                    p.text_primary,
                );
                y += 20.0;
                let mut subtitle = if app.version.is_empty() {
                    app.format.label().to_string()
                } else {
                    format!("{} · v{}", app.format.label(), app.version)
                };
                subtitle.push_str(&format!(" · {}", app.id));
                let subtitle = truncate_to_width(fonts, FontWeight::Regular, &subtitle, 11.0, dw);
                fonts.draw(
                    canvas,
                    FontWeight::Regular,
                    &subtitle,
                    dx,
                    y,
                    11.0,
                    p.text_tertiary,
                );
                y += 18.0;
                canvas.fill_rect(RectF::new(dx, y, dw, 1.0), p.separator);
                y += 22.0;
                let runtime_ready = app.backend == Backend::Native
                    || state
                        .runtimes
                        .iter()
                        .find(|runtime| runtime.backend == app.backend)
                        .is_some_and(|runtime| runtime.available);
                let runtime_text = format!(
                    "{} — {}",
                    app.backend.label(),
                    runtime_ready_status(runtime_ready)
                );
                y = installer_info_row(canvas, fonts, "RUNTIME", &runtime_text, dx, y, dw, theme);
                if !app.package.is_empty() {
                    y = installer_info_row(
                        canvas,
                        fonts,
                        "PACKAGE",
                        &app.package,
                        dx,
                        y,
                        dw,
                        theme,
                    );
                }
                let entry_text = match &app.exec {
                    Some(exec) => format!("~/Applications/{}/files/{exec}", app.id),
                    None => format!("Staged payload: {}", app.source_name),
                };
                y = installer_info_row(canvas, fonts, "ENTRY", &entry_text, dx, y, dw, theme);
                for note in app.notes.iter().take(3) {
                    if y > limit_y - 14.0 {
                        break;
                    }
                    y = installer_paragraph(
                        canvas,
                        fonts,
                        note,
                        dx,
                        y,
                        dw,
                        2,
                        10.0,
                        FontWeight::Regular,
                        p.text_tertiary,
                    );
                }
                if y < limit_y - 16.0 {
                    y += 4.0;
                    render_installer_output(
                        canvas,
                        fonts,
                        &state.output,
                        dx,
                        y,
                        dw,
                        limit_y,
                        theme,
                    );
                }
            } else {
                fonts.draw_center_middle(
                    canvas,
                    FontWeight::Medium,
                    "No app selected",
                    il.details.center_x(),
                    il.details.y + il.details.h * 0.45,
                    12.5,
                    p.text_secondary,
                );
            }
        }
        InstallerTab::Runtimes => {
            fonts.draw(
                canvas,
                FontWeight::SemiBold,
                "Launch runtimes",
                dx,
                y,
                16.0,
                p.text_primary,
            );
            y += 24.0;
            y = installer_paragraph(
                canvas,
                fonts,
                "Linux apps run natively. Windows, macOS, and Android packages use runtime adapters. Put a runtime under ~/.local/share/rustyos/runtimes/<engine>/bin/ and press Rescan.",
                dx,
                y,
                dw,
                4,
                10.5,
                FontWeight::Regular,
                p.text_secondary,
            );
            y += 8.0;
            for status in &state.runtimes {
                if y > limit_y - 34.0 {
                    break;
                }
                let label = format!(
                    "{} — {}",
                    status.backend.label(),
                    if status.available { "Ready" } else { "Missing" }
                );
                let label = truncate_to_width(fonts, FontWeight::SemiBold, &label, 11.5, dw);
                fonts.draw(
                    canvas,
                    FontWeight::SemiBold,
                    &label,
                    dx,
                    y,
                    11.5,
                    if status.available {
                        p.success
                    } else {
                        p.text_secondary
                    },
                );
                y += 16.0;
                let detail = status
                    .executable
                    .as_ref()
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or_else(|| status.hint.clone());
                y = installer_paragraph(
                    canvas,
                    fonts,
                    &detail,
                    dx,
                    y,
                    dw,
                    2,
                    10.0,
                    FontWeight::Regular,
                    p.text_tertiary,
                );
                y += 4.0;
            }
        }
    }

    // Action buttons.
    match state.tab {
        InstallerTab::Available => draw_button(
            canvas,
            il.primary,
            "Install",
            state.selected_package().is_some(),
            theme,
            fonts,
            11.5,
        ),
        InstallerTab::Installed => {
            let has_app = state.selected_installed().is_some();
            draw_button(canvas, il.primary, "Run", has_app, theme, fonts, 11.5);
            let confirming = state
                .selected_installed()
                .is_some_and(|app| state.confirm_remove.as_deref() == Some(app.id.as_str()));
            draw_button(
                canvas,
                il.secondary,
                if confirming { "Confirm" } else { "Remove" },
                confirming,
                theme,
                fonts,
                11.0,
            );
        }
        InstallerTab::Runtimes => {
            draw_button(canvas, il.primary, "Rescan", true, theme, fonts, 11.5)
        }
    }

    // Status bar.
    canvas.fill_circle(il.status.x + 16.0, il.status.center_y(), 4.0, p.accent);
    let status = truncate_to_width(
        fonts,
        FontWeight::Medium,
        &state.status,
        11.5,
        (il.status.w - 44.0).max(40.0),
    );
    fonts.draw(
        canvas,
        FontWeight::Medium,
        &status,
        il.status.x + 28.0,
        il.status.center_y() + 4.0,
        11.5,
        p.text_secondary,
    );
}

fn runtime_ready_status(ready: bool) -> &'static str {
    if ready {
        "Ready"
    } else {
        "Not installed"
    }
}

#[allow(clippy::too_many_arguments)]
fn render_installer_output(
    canvas: &mut Canvas,
    fonts: &Fonts,
    output: &[String],
    x: f32,
    mut y: f32,
    width: f32,
    limit_y: f32,
    theme: &Theme,
) -> f32 {
    let p = &theme.palette;
    canvas.fill_rect(RectF::new(x, y - 8.0, width, 1.0), p.separator);
    fonts.draw(
        canvas,
        FontWeight::SemiBold,
        "OUTPUT",
        x,
        y + 8.0,
        9.5,
        p.text_tertiary,
    );
    y += 26.0;
    for line in output {
        if y > limit_y {
            break;
        }
        let line = truncate_to_width(fonts, FontWeight::Regular, line, 10.5, width);
        fonts.draw(
            canvas,
            FontWeight::Regular,
            &line,
            x,
            y,
            10.5,
            p.text_secondary,
        );
        y += 15.5;
    }
    y
}
