//! Shared layout geometry for rendering and hit testing.

use design_tokens::tokens::layout as tokens;
use glass_render::{FontWeight, Fonts, RectF};

use crate::apps::{AppKind, APP_COUNT};

pub const MENU_BAR_H: f32 = tokens::MENU_BAR_HEIGHT as f32;
pub const WINDOW_TOOLBAR_H: f32 = tokens::TOOLBAR_HEIGHT as f32;
pub const WINDOW_SHADOW_MARGIN: f32 = 40.0;
pub const DOCK_HEIGHT: f32 = 70.0;

/// Usable area above the Dock and below the menu bar.
pub fn workspace_rect(width: u32, height: u32) -> RectF {
    let w = width as f32;
    let h = height as f32;
    let top = MENU_BAR_H + 6.0;
    let bottom = h - DOCK_HEIGHT - tokens::DOCK_BOTTOM_MARGIN as f32 - 10.0;
    RectF::new(10.0, top, (w - 20.0).max(10.0), (bottom - top).max(120.0))
}

/// Screen rectangle of a window's app content area.
pub fn window_content_rect(window: RectF) -> RectF {
    RectF::new(
        window.x,
        window.y + WINDOW_TOOLBAR_H,
        window.w,
        (window.h - WINDOW_TOOLBAR_H).max(0.0),
    )
}

// ---------- Menu bar ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuBarHit {
    System,
    App,
    Search,
    Control,
    Clock,
}

pub struct MenuBarLayout {
    pub height: f32,
    pub system: RectF,
    pub app: RectF,
    pub search: RectF,
    pub control: RectF,
    pub clock: RectF,
    pub wifi: (f32, f32),
    pub battery: (f32, f32),
}

impl MenuBarLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<MenuBarHit> {
        if y < 0.0 || y > self.height {
            return None;
        }
        if self.clock.contains(x, y) {
            return Some(MenuBarHit::Clock);
        }
        if self.control.contains(x, y) {
            return Some(MenuBarHit::Control);
        }
        if self.search.contains(x, y) {
            return Some(MenuBarHit::Search);
        }
        if self.app.contains(x, y) {
            return Some(MenuBarHit::App);
        }
        if self.system.contains(x, y) {
            return Some(MenuBarHit::System);
        }
        None
    }
}

pub fn menu_bar_layout(width: u32, fonts: &Fonts, active_app: &str, clock: &str) -> MenuBarLayout {
    let w = width as f32;
    let label_w = fonts.width(FontWeight::SemiBold, "RustyOS", 13.0);
    let system = RectF::new(6.0, 3.0, 30.0 + label_w, 22.0);
    let app_w = fonts.width(FontWeight::Regular, active_app, 13.0) + 20.0;
    let app = RectF::new(system.right() + 2.0, 3.0, app_w, 22.0);
    // Keep the right-side icons at fixed positions. The clock text width
    // changes with the date and time, so reserve a width that fits any
    // weekday, month, day, hour, and minute the clock can show.
    let clock_w = fonts
        .width(FontWeight::Medium, clock, 12.5)
        .max(fonts.width(FontWeight::Medium, "Wed 88 May  88:88 PM", 12.5));
    let clock_rect = RectF::new(w - 12.0 - clock_w, 3.0, clock_w + 8.0, 22.0);
    let mut edge = clock_rect.x - 4.0;
    let control = RectF::new(edge - 28.0, 3.0, 28.0, 22.0);
    edge = control.x - 2.0;
    let search = RectF::new(edge - 28.0, 3.0, 28.0, 22.0);
    edge = search.x - 6.0;
    let battery = (edge - 10.0, 14.0);
    edge -= 24.0;
    let wifi = (edge - 10.0, 14.0);
    MenuBarLayout {
        height: MENU_BAR_H,
        system,
        app,
        search,
        control,
        clock: clock_rect,
        wifi,
        battery,
    }
}

// ---------- Dock ----------

pub const DOCK_APP_COUNT: usize = APP_COUNT;

pub struct DockLayout {
    pub dock: RectF,
    pub app_rects: [RectF; DOCK_APP_COUNT],
    pub trash_rect: RectF,
}

impl DockLayout {
    /// Returns 0..=9 for apps and 10 for Trash.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        for (index, rect) in self.app_rects.iter().enumerate() {
            if rect.contains(x, y) {
                return Some(index);
            }
        }
        if self.trash_rect.contains(x, y) {
            return Some(DOCK_APP_COUNT);
        }
        None
    }
}

pub fn dock_layout(width: u32, height: u32) -> DockLayout {
    let w = width as f32;
    let h = height as f32;
    let icon = tokens::DOCK_ICON_DEFAULT as f32;
    let padding_x = tokens::DOCK_PADDING_X as f32;
    let gap = tokens::DOCK_GAP as f32;
    let divider_zone = 16.0;
    let dock_w = padding_x * 2.0
        + icon * (DOCK_APP_COUNT as f32 + 1.0)
        + gap * (DOCK_APP_COUNT as f32 - 1.0)
        + divider_zone;
    let dock_x = ((w - dock_w) * 0.5).max(4.0);
    let dock_y = h - tokens::DOCK_BOTTOM_MARGIN as f32 - DOCK_HEIGHT;
    let dock = RectF::new(dock_x, dock_y, dock_w, DOCK_HEIGHT);
    let mut app_rects = [RectF::new(0.0, 0.0, 0.0, 0.0); DOCK_APP_COUNT];
    for (index, rect) in app_rects.iter_mut().enumerate() {
        let cx = dock_x + padding_x + icon * 0.5 + index as f32 * (icon + gap);
        *rect = RectF::new(cx - 24.0, dock_y + 4.0, 48.0, DOCK_HEIGHT - 8.0);
    }
    let trash_cx = dock_x + dock_w - padding_x - icon * 0.5;
    let trash_rect = RectF::new(trash_cx - 24.0, dock_y + 4.0, 48.0, DOCK_HEIGHT - 8.0);
    DockLayout {
        dock,
        app_rects,
        trash_rect,
    }
}

/// Screen center of a Dock icon (0..=9 apps, 10 Trash).
pub fn dock_icon_center(layout: &DockLayout, index: usize) -> (f32, f32) {
    if index >= DOCK_APP_COUNT {
        (layout.trash_rect.center_x(), layout.dock.y + 31.0)
    } else {
        let rect = layout.app_rects[index];
        (rect.center_x(), layout.dock.y + 31.0)
    }
}

// ---------- Desktop icons ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopIconAction {
    Home,
    Documents,
    Trash,
}

pub fn desktop_icon_rects() -> [(DesktopIconAction, RectF); 3] {
    let top = MENU_BAR_H + 18.0;
    [
        (DesktopIconAction::Home, RectF::new(22.0, top, 86.0, 86.0)),
        (
            DesktopIconAction::Documents,
            RectF::new(22.0, top + 94.0, 86.0, 86.0),
        ),
        (
            DesktopIconAction::Trash,
            RectF::new(22.0, top + 188.0, 86.0, 86.0),
        ),
    ]
}

// ---------- Window controls ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowControl {
    Close,
    Minimize,
    Zoom,
}

pub fn window_control_centers(window: RectF) -> [(WindowControl, f32, f32); 3] {
    let cy = window.y + 26.0;
    [
        (WindowControl::Close, window.x + 22.0, cy),
        (WindowControl::Minimize, window.x + 42.0, cy),
        (WindowControl::Zoom, window.x + 62.0, cy),
    ]
}

pub fn window_control_at(window: RectF, x: f32, y: f32) -> Option<WindowControl> {
    for (control, cx, cy) in window_control_centers(window) {
        let dx = x - cx;
        let dy = y - cy;
        if dx * dx + dy * dy <= 11.0 * 11.0 {
            return Some(control);
        }
    }
    None
}

pub fn resize_grip_rect(window: RectF) -> RectF {
    RectF::new(
        (window.right() - 22.0).max(window.x),
        (window.bottom() - 22.0).max(window.y),
        22.0,
        22.0,
    )
}

// ---------- Files ----------

pub struct FilesLayout {
    pub up: RectF,
    pub path: RectF,
    pub home: RectF,
    pub documents: RectF,
    pub root: RectF,
    pub new_folder: RectF,
    pub list: RectF,
    pub row_height: f32,
    pub new_file: RectF,
    pub rename: RectF,
    pub trash: RectF,
    pub copy: RectF,
    pub cut: RectF,
    pub paste: RectF,
    pub prompt: RectF,
}

pub fn files_layout(inner: RectF) -> FilesLayout {
    let up = RectF::new(inner.x + 12.0, inner.y + 8.0, 46.0, 26.0);
    let new_folder = RectF::new(inner.right() - 12.0 - 92.0, inner.y + 8.0, 92.0, 26.0);
    let root = RectF::new(new_folder.x - 6.0 - 42.0, inner.y + 8.0, 42.0, 26.0);
    let documents = RectF::new(root.x - 6.0 - 78.0, inner.y + 8.0, 78.0, 26.0);
    let home = RectF::new(documents.x - 6.0 - 50.0, inner.y + 8.0, 50.0, 26.0);
    let path_x = up.right() + 10.0;
    let path = RectF::new(
        path_x,
        inner.y + 6.0,
        (home.x - 10.0 - path_x).max(24.0),
        30.0,
    );
    let list = RectF::new(
        inner.x + 10.0,
        inner.y + 48.0,
        (inner.w - 20.0).max(20.0),
        (inner.h - 48.0 - 26.0).max(40.0),
    );
    let action_y = inner.bottom() - 25.0;
    let new_file = RectF::new(inner.x + 10.0, action_y, 70.0, 22.0);
    let rename = RectF::new(new_file.right() + 6.0, action_y, 64.0, 22.0);
    let trash = RectF::new(rename.right() + 6.0, action_y, 58.0, 22.0);
    let copy = RectF::new(trash.right() + 6.0, action_y, 46.0, 22.0);
    let cut = RectF::new(copy.right() + 6.0, action_y, 40.0, 22.0);
    let paste = RectF::new(cut.right() + 6.0, action_y, 50.0, 22.0);
    let prompt = RectF::new(
        inner.x + 10.0,
        inner.bottom() - 36.0,
        (inner.w - 20.0).max(20.0),
        30.0,
    );
    FilesLayout {
        up,
        path,
        home,
        documents,
        root,
        new_folder,
        list,
        row_height: 30.0,
        new_file,
        rename,
        trash,
        copy,
        cut,
        paste,
        prompt,
    }
}

impl FilesLayout {
    pub fn row_capacity(&self) -> usize {
        ((self.list.h / self.row_height).floor() as usize).max(1)
    }
}

// ---------- Notes ----------

pub struct NotesLayout {
    pub save: RectF,
    pub text_area: RectF,
}

pub fn notes_layout(inner: RectF) -> NotesLayout {
    let save = RectF::new(inner.right() - 12.0 - 66.0, inner.y + 7.0, 66.0, 28.0);
    let text_area = RectF::new(
        inner.x + 18.0,
        inner.y + 52.0,
        (inner.w - 36.0).max(40.0),
        (inner.h - 52.0 - 16.0).max(60.0),
    );
    NotesLayout { save, text_area }
}

// ---------- Terminal ----------

pub fn terminal_rect(inner: RectF) -> RectF {
    RectF::new(
        inner.x + 10.0,
        inner.y + 10.0,
        (inner.w - 20.0).max(40.0),
        (inner.h - 20.0).max(40.0),
    )
}

// ---------- Calculator ----------

pub const CALC_KEYS: [[&str; 4]; 5] = [
    ["AC", "DEL", "%", "/"],
    ["7", "8", "9", "*"],
    ["4", "5", "6", "-"],
    ["1", "2", "3", "+"],
    ["+/-", "0", ".", "="],
];

/// History entries visible in the Calculator side panel.
pub const CALC_HISTORY_VISIBLE: usize = 6;

pub struct CalcLayout {
    pub display: RectF,
    pub buttons: [[RectF; 4]; 5],
    pub history: RectF,
    pub history_rows: [RectF; CALC_HISTORY_VISIBLE],
    pub clear_history: RectF,
}

pub fn calc_layout(inner: RectF) -> CalcLayout {
    let pad = 18.0;
    let history_w = (inner.w * 0.32).clamp(128.0, 190.0);
    let keypad_w = (inner.w - 2.0 * pad - 12.0 - history_w).max(180.0);
    let display = RectF::new(inner.x + pad, inner.y + 14.0, keypad_w, 104.0);
    let gap = 8.0;
    let grid_y = display.bottom() + 12.0;
    let grid_w = keypad_w;
    let grid_h = (inner.bottom() - 16.0 - grid_y).max(140.0);
    let button_w = (grid_w - gap * 3.0) / 4.0;
    let button_h = ((grid_h - gap * 4.0) / 5.0).max(28.0);
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let mut buttons = [[zero; 4]; 5];
    for (row, row_buttons) in buttons.iter_mut().enumerate() {
        for (col, rect) in row_buttons.iter_mut().enumerate() {
            let x = inner.x + pad + col as f32 * (button_w + gap);
            let y = grid_y + row as f32 * (button_h + gap);
            *rect = RectF::new(x, y, button_w, button_h);
        }
    }
    let history = RectF::new(
        display.right() + 12.0,
        inner.y + 14.0,
        (inner.right() - pad - (display.right() + 12.0)).max(80.0),
        (inner.bottom() - 14.0 - (inner.y + 14.0)).max(120.0),
    );
    let clear_history = RectF::new(history.right() - 10.0 - 52.0, history.y + 10.0, 52.0, 24.0);
    let rows_top = history.y + 44.0;
    let row_h = 40.0;
    let mut history_rows = [zero; CALC_HISTORY_VISIBLE];
    for (index, rect) in history_rows.iter_mut().enumerate() {
        *rect = RectF::new(
            history.x + 8.0,
            rows_top + index as f32 * row_h,
            (history.w - 16.0).max(20.0),
            row_h - 4.0,
        );
    }
    CalcLayout {
        display,
        buttons,
        history,
        history_rows,
        clear_history,
    }
}

// ---------- Clock ----------

pub struct ClockLayout {
    pub stopwatch_card: RectF,
    pub timer_card: RectF,
    pub stopwatch_toggle: RectF,
    pub stopwatch_reset: RectF,
    pub timer_minus: RectF,
    pub timer_plus: RectF,
    pub timer_toggle: RectF,
    pub timer_reset: RectF,
    pub status: RectF,
}

pub fn clock_layout(inner: RectF) -> ClockLayout {
    let pad = 20.0;
    let status = RectF::new(
        inner.x + pad,
        inner.bottom() - 32.0,
        (inner.w - 2.0 * pad).max(40.0),
        24.0,
    );
    let top = inner.y + 122.0;
    let bottom = (status.y - 12.0).max(top + 140.0).min(inner.bottom() - 4.0);
    let card_gap = 14.0;
    let card_w = ((inner.w - 2.0 * pad - card_gap) / 2.0).max(120.0);
    let card_h = (bottom - top).max(100.0);
    let stopwatch_card = RectF::new(inner.x + pad, top, card_w, card_h);
    let timer_card = RectF::new(stopwatch_card.right() + card_gap, top, card_w, card_h);
    let btn_h = 34.0;
    let btn_gap = 10.0;
    let btn_w = ((card_w - 28.0 - btn_gap) / 2.0).max(44.0);
    let row_y = stopwatch_card.bottom() - 14.0 - btn_h;
    let stopwatch_toggle = RectF::new(stopwatch_card.x + 14.0, row_y, btn_w, btn_h);
    let stopwatch_reset = RectF::new(stopwatch_toggle.right() + btn_gap, row_y, btn_w, btn_h);
    let timer_toggle = RectF::new(timer_card.x + 14.0, row_y, btn_w, btn_h);
    let timer_reset = RectF::new(timer_toggle.right() + btn_gap, row_y, btn_w, btn_h);
    let adjust_y = row_y - 8.0 - 30.0;
    let timer_minus = RectF::new(timer_card.x + 14.0, adjust_y, btn_w, 30.0);
    let timer_plus = RectF::new(timer_minus.right() + btn_gap, adjust_y, btn_w, 30.0);
    ClockLayout {
        stopwatch_card,
        timer_card,
        stopwatch_toggle,
        stopwatch_reset,
        timer_minus,
        timer_plus,
        timer_toggle,
        timer_reset,
        status,
    }
}

// ---------- Preview ----------

pub struct PreviewLayout {
    pub zoom_out: RectF,
    pub fit: RectF,
    pub zoom_in: RectF,
    pub rotate: RectF,
    pub slideshow: RectF,
    pub area: RectF,
}

pub fn preview_layout(inner: RectF) -> PreviewLayout {
    let pad = 18.0;
    let btn_h = 30.0;
    let zoom_in = RectF::new(inner.right() - pad - 36.0, inner.y + 14.0, 36.0, btn_h);
    let fit = RectF::new(zoom_in.x - 8.0 - 54.0, inner.y + 14.0, 54.0, btn_h);
    let zoom_out = RectF::new(fit.x - 8.0 - 36.0, inner.y + 14.0, 36.0, btn_h);
    let slideshow = RectF::new(zoom_out.x - 10.0 - 76.0, inner.y + 14.0, 76.0, btn_h);
    let rotate = RectF::new(slideshow.x - 6.0 - 52.0, inner.y + 14.0, 52.0, btn_h);
    let area = RectF::new(
        inner.x + pad,
        inner.y + 58.0,
        (inner.w - 2.0 * pad).max(80.0),
        (inner.bottom() - 18.0 - (inner.y + 58.0)).max(80.0),
    );
    PreviewLayout {
        zoom_out,
        fit,
        zoom_in,
        rotate,
        slideshow,
        area,
    }
}

// ---------- Settings ----------

pub struct SettingsLayout {
    pub tabs: [RectF; 6],
    pub card: RectF,
    pub theme_buttons: [RectF; 3],
    pub accent_centers: [(f32, f32); 8],
    pub reduce_toggle: RectF,
    pub wallpaper_cards: [RectF; 4],
    pub show_icons_toggle: RectF,
    pub show_dock_toggle: RectF,
    pub show_hidden_toggle: RectF,
    pub brightness_buttons: [RectF; 3],
    pub night_light_toggle: RectF,
    pub reduce_motion_toggle: RectF,
    pub high_contrast_toggle: RectF,
    pub large_pointer_toggle: RectF,
    pub clock_24h_toggle: RectF,
    pub clock_show_date_toggle: RectF,
    pub about_card: RectF,
    pub reset_button: RectF,
    pub restore_button: RectF,
    pub reset_all_button: RectF,
}

pub fn settings_layout(inner: RectF) -> SettingsLayout {
    let pad = 20.0;
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let tab_gap = 6.0;
    let tab_w = ((inner.w - 2.0 * pad - tab_gap * 5.0) / 6.0).max(40.0);
    let mut tabs = [zero; 6];
    for (i, rect) in tabs.iter_mut().enumerate() {
        *rect = RectF::new(
            inner.x + pad + i as f32 * (tab_w + tab_gap),
            inner.y + 40.0,
            tab_w,
            24.0,
        );
    }
    // The Appearance card keeps its original geometry so existing controls
    // and tests stay at the same positions.
    let card = RectF::new(
        inner.x + pad,
        inner.y + 68.0,
        (inner.w - 2.0 * pad).max(200.0),
        312.0,
    );
    let inner_w = (card.w - 36.0).max(100.0);
    let gap = 10.0;
    let button_w = (inner_w - gap * 2.0) / 3.0;
    let mut theme_buttons = [zero; 3];
    for (i, rect) in theme_buttons.iter_mut().enumerate() {
        *rect = RectF::new(
            card.x + 18.0 + i as f32 * (button_w + gap),
            card.y + 44.0,
            button_w,
            32.0,
        );
    }
    let mut accent_centers = [(0.0, 0.0); 8];
    for (i, center) in accent_centers.iter_mut().enumerate() {
        *center = (card.x + 31.0 + i as f32 * 32.0, card.y + 132.0);
    }
    let toggle =
        |y_offset: f32| RectF::new(card.right() - 18.0 - 40.0, card.y + y_offset, 40.0, 22.0);
    let reduce_toggle = toggle(158.0);
    let show_icons_toggle = toggle(67.0);
    let show_dock_toggle = toggle(119.0);
    let show_hidden_toggle = toggle(199.0);
    let night_light_toggle = toggle(143.0);
    let reduce_motion_toggle = toggle(67.0);
    let high_contrast_toggle = toggle(119.0);
    let large_pointer_toggle = toggle(171.0);
    let clock_24h_toggle = toggle(67.0);
    let clock_show_date_toggle = toggle(119.0);
    let mut brightness_buttons = [zero; 3];
    for (i, rect) in brightness_buttons.iter_mut().enumerate() {
        *rect = RectF::new(
            card.x + 18.0 + i as f32 * (button_w + gap),
            card.y + 76.0,
            button_w,
            32.0,
        );
    }
    let card_w = (inner_w - gap * 3.0) / 4.0;
    let mut wallpaper_cards = [zero; 4];
    for (i, rect) in wallpaper_cards.iter_mut().enumerate() {
        *rect = RectF::new(
            card.x + 18.0 + i as f32 * (card_w + gap),
            card.y + 214.0,
            card_w,
            82.0,
        );
    }
    let about_y = card.bottom() + 14.0;
    let about_card = RectF::new(
        card.x,
        about_y,
        card.w,
        (inner.bottom() - 14.0 - about_y).max(0.0),
    );
    let reset_button = RectF::new(
        (about_card.right() - 18.0 - 138.0).max(about_card.x + 18.0),
        about_card.y + 10.0,
        138.0,
        28.0,
    );
    let restore_button = RectF::new(
        (reset_button.x - 10.0 - 166.0).max(about_card.x + 18.0),
        about_card.y + 10.0,
        166.0,
        28.0,
    );
    let reset_all_button = RectF::new(
        reset_button.x,
        reset_button.y,
        reset_button.w,
        reset_button.h,
    );
    SettingsLayout {
        tabs,
        card,
        theme_buttons,
        accent_centers,
        reduce_toggle,
        wallpaper_cards,
        show_icons_toggle,
        show_dock_toggle,
        show_hidden_toggle,
        brightness_buttons,
        night_light_toggle,
        reduce_motion_toggle,
        high_contrast_toggle,
        large_pointer_toggle,
        clock_24h_toggle,
        clock_show_date_toggle,
        about_card,
        reset_button,
        restore_button,
        reset_all_button,
    }
}

// ---------- Calendar ----------

pub struct CalendarLayout {
    pub prev: RectF,
    pub next: RectF,
    pub today: RectF,
    pub grid: RectF,
    pub info: RectF,
    pub weekday_y: f32,
    pub cells: [[RectF; 7]; 6],
}

pub fn calendar_layout(inner: RectF) -> CalendarLayout {
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let next = RectF::new(inner.right() - 20.0 - 32.0, inner.y + 20.0, 32.0, 32.0);
    let prev = RectF::new(next.x - 6.0 - 32.0, inner.y + 20.0, 32.0, 32.0);
    let today = RectF::new(prev.x - 10.0 - 72.0, inner.y + 21.0, 72.0, 30.0);
    let top = inner.y + 68.0;
    let bottom = inner.bottom() - 18.0;
    let side_gap = 16.0;
    let info_w = (inner.w * 0.3).clamp(150.0, 230.0);
    let grid_w = (inner.w - 40.0 - side_gap - info_w).max(260.0);
    let grid = RectF::new(inner.x + 20.0, top, grid_w, (bottom - top).max(160.0));
    let info = RectF::new(grid.right() + side_gap, top, info_w, grid.h);
    let weekday_y = grid.y + 22.0;
    let pad = 10.0;
    let header = 36.0;
    let cell_w = ((grid.w - pad * 2.0) / 7.0).max(20.0);
    let cell_h = ((grid.h - header - pad) / 6.0).max(20.0);
    let mut cells = [[zero; 7]; 6];
    for (row, week) in cells.iter_mut().enumerate() {
        for (col, cell) in week.iter_mut().enumerate() {
            *cell = RectF::new(
                grid.x + pad + col as f32 * cell_w,
                grid.y + header + row as f32 * cell_h,
                cell_w,
                cell_h,
            );
        }
    }
    CalendarLayout {
        prev,
        next,
        today,
        grid,
        info,
        weekday_y,
        cells,
    }
}

// ---------- Activity Monitor ----------

pub struct MonitorLayout {
    pub refresh: RectF,
    pub cards: [RectF; 4],
    pub list: RectF,
    pub row_height: f32,
}

impl MonitorLayout {
    pub fn row_capacity(&self) -> usize {
        ((self.list.h / self.row_height).floor() as usize).max(1)
    }
}

pub fn monitor_layout(inner: RectF) -> MonitorLayout {
    let refresh = RectF::new(inner.right() - 20.0 - 92.0, inner.y + 22.0, 92.0, 30.0);
    let top = inner.y + 68.0;
    let gap = 12.0;
    let card_w = ((inner.w - 40.0 - gap * 3.0) / 4.0).max(70.0);
    let mut cards = [RectF::new(0.0, 0.0, 0.0, 0.0); 4];
    for (index, card) in cards.iter_mut().enumerate() {
        *card = RectF::new(
            inner.x + 20.0 + index as f32 * (card_w + gap),
            top,
            card_w,
            88.0,
        );
    }
    let list_top = top + 88.0 + 38.0;
    let list = RectF::new(
        inner.x + 20.0,
        list_top,
        (inner.w - 40.0).max(100.0),
        (inner.bottom() - 22.0 - list_top).max(60.0),
    );
    MonitorLayout {
        refresh,
        cards,
        list,
        row_height: 28.0,
    }
}

// ---------- App Installer ----------

pub struct InstallerLayout {
    pub tabs: [RectF; 3],
    pub refresh: RectF,
    pub list: RectF,
    pub details: RectF,
    pub primary: RectF,
    pub secondary: RectF,
    pub status: RectF,
    pub row_height: f32,
}

impl InstallerLayout {
    pub fn visible_rows(&self) -> usize {
        (((self.list.h - 8.0) / self.row_height).floor() as usize).max(1)
    }

    pub fn row_rect(&self, visible_row: usize) -> RectF {
        RectF::new(
            self.list.x + 6.0,
            self.list.y + 4.0 + visible_row as f32 * self.row_height,
            (self.list.w - 12.0).max(10.0),
            self.row_height - 4.0,
        )
    }
}

pub fn installer_layout(inner: RectF) -> InstallerLayout {
    let pad = 20.0;
    let tab_w = 110.0;
    let tabs = std::array::from_fn(|index| {
        RectF::new(
            inner.x + pad + index as f32 * tab_w,
            inner.y + 16.0,
            tab_w,
            34.0,
        )
    });
    let refresh = RectF::new(inner.right() - pad - 88.0, inner.y + 17.0, 88.0, 32.0);
    let top = inner.y + 66.0;
    let status = RectF::new(
        inner.x + pad,
        inner.bottom() - 52.0,
        (inner.w - 2.0 * pad).max(50.0),
        36.0,
    );
    let main_w = (inner.w - 2.0 * pad).max(100.0);
    let main_h = (status.y - 12.0 - top).max(100.0);
    let left_w = (main_w * 0.38)
        .clamp(230.0, 320.0)
        .min((main_w - 180.0).max(80.0));
    let list = RectF::new(inner.x + pad, top, left_w, main_h);
    let details_x = list.right() + 16.0;
    let details = RectF::new(
        details_x,
        top,
        (inner.right() - pad - details_x).max(120.0),
        main_h,
    );
    let primary = RectF::new(details.x + 16.0, details.bottom() - 46.0, 112.0, 34.0);
    let secondary = RectF::new(primary.right() + 10.0, details.bottom() - 46.0, 118.0, 34.0);
    InstallerLayout {
        tabs,
        refresh,
        list,
        details,
        primary,
        secondary,
        status,
        row_height: 50.0,
    }
}

// ---------- Reminders ----------

pub struct RemindersLayout {
    pub input: RectF,
    pub add: RectF,
    pub list: RectF,
    pub status: RectF,
    pub row_height: f32,
}

impl RemindersLayout {
    pub fn visible_rows(&self) -> usize {
        (((self.list.h - 8.0) / self.row_height).floor() as usize).max(1)
    }

    pub fn row_rect(&self, visible_row: usize) -> RectF {
        RectF::new(
            self.list.x + 6.0,
            self.list.y + 4.0 + visible_row as f32 * self.row_height,
            (self.list.w - 12.0).max(10.0),
            self.row_height - 4.0,
        )
    }

    pub fn delete_rect(&self, visible_row: usize) -> RectF {
        let row = self.row_rect(visible_row);
        RectF::new(row.right() - 34.0, row.center_y() - 14.0, 28.0, 28.0)
    }
}

pub fn reminders_layout(inner: RectF) -> RemindersLayout {
    let pad = 20.0;
    let input = RectF::new(
        inner.x + pad,
        inner.y + 70.0,
        (inner.w - 2.0 * pad - 80.0).max(60.0),
        32.0,
    );
    let add = RectF::new(input.right() + 8.0, input.y, 72.0, 32.0);
    let status = RectF::new(
        inner.x + pad,
        inner.bottom() - 34.0,
        (inner.w - 2.0 * pad).max(40.0),
        24.0,
    );
    let list_top = input.bottom() + 14.0;
    let list = RectF::new(
        inner.x + pad,
        list_top,
        (inner.w - 2.0 * pad).max(80.0),
        (status.y - 10.0 - list_top).max(60.0),
    );
    RemindersLayout {
        input,
        add,
        list,
        status,
        row_height: 44.0,
    }
}

// ---------- Gallery ----------

pub fn gallery_layout(inner: RectF) -> [RectF; 4] {
    let pad = 20.0;
    let gap = 14.0;
    let top = inner.y + 62.0;
    let cell_w = ((inner.w - 2.0 * pad - gap) / 2.0).max(100.0);
    let cell_h = ((inner.bottom() - 16.0 - top - gap) / 2.0).max(80.0);
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let mut cards = [zero; 4];
    for (i, rect) in cards.iter_mut().enumerate() {
        let col = (i % 2) as f32;
        let row = (i / 2) as f32;
        *rect = RectF::new(
            inner.x + pad + col * (cell_w + gap),
            top + row * (cell_h + gap),
            cell_w,
            cell_h,
        );
    }
    cards
}

/// Filtered apps corresponding to launcher tile slots. Used by both render
/// and click handling so indices always agree.
pub fn launcher_apps_for_query(query: &str) -> Vec<AppKind> {
    crate::apps::filter_apps(query)
}

// ---------- Menus / overlays ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemMenuItem {
    About,
    Settings,
    Gallery,
    Lock,
    Restart,
    Shutdown,
}

pub fn system_menu_layout() -> (RectF, [(SystemMenuItem, RectF); 6]) {
    let x = 10.0;
    let y = MENU_BAR_H + 6.0;
    let w = 244.0;
    let panel = RectF::new(x, y, w, 230.0);
    let item_w = w - 12.0;
    let items = [
        (
            SystemMenuItem::About,
            RectF::new(x + 6.0, y + 6.0, item_w, 32.0),
        ),
        (
            SystemMenuItem::Settings,
            RectF::new(x + 6.0, y + 40.0, item_w, 32.0),
        ),
        (
            SystemMenuItem::Gallery,
            RectF::new(x + 6.0, y + 74.0, item_w, 32.0),
        ),
        (
            SystemMenuItem::Lock,
            RectF::new(x + 6.0, y + 122.0, item_w, 32.0),
        ),
        (
            SystemMenuItem::Restart,
            RectF::new(x + 6.0, y + 156.0, item_w, 32.0),
        ),
        (
            SystemMenuItem::Shutdown,
            RectF::new(x + 6.0, y + 190.0, item_w, 32.0),
        ),
    ];
    (panel, items)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMenuItem {
    Minimize,
    Zoom,
    TileLeft,
    TileRight,
    Fullscreen,
    Close,
}

pub fn app_menu_layout(anchor: RectF) -> (RectF, [(AppMenuItem, RectF); 6]) {
    let x = (anchor.x - 4.0).max(6.0);
    let y = MENU_BAR_H + 6.0;
    let w = 216.0;
    let panel = RectF::new(x, y, w, 224.0);
    let item_w = w - 12.0;
    let items = [
        (
            AppMenuItem::Minimize,
            RectF::new(x + 6.0, y + 6.0, item_w, 32.0),
        ),
        (
            AppMenuItem::Zoom,
            RectF::new(x + 6.0, y + 40.0, item_w, 32.0),
        ),
        (
            AppMenuItem::TileLeft,
            RectF::new(x + 6.0, y + 74.0, item_w, 32.0),
        ),
        (
            AppMenuItem::TileRight,
            RectF::new(x + 6.0, y + 108.0, item_w, 32.0),
        ),
        (
            AppMenuItem::Fullscreen,
            RectF::new(x + 6.0, y + 142.0, item_w, 32.0),
        ),
        (
            AppMenuItem::Close,
            RectF::new(x + 6.0, y + 186.0, item_w, 32.0),
        ),
    ];
    (panel, items)
}

// ---------- Notifications ----------

pub const NOTIFICATION_VISIBLE: usize = 5;

pub struct NotificationsLayout {
    pub panel: RectF,
    pub dnd_toggle: RectF,
    pub clear: RectF,
    pub rows: [RectF; NOTIFICATION_VISIBLE],
    pub row_height: f32,
}

pub fn notifications_layout(width: u32) -> NotificationsLayout {
    let panel_w = 330.0;
    let panel = RectF::new(
        (width as f32 - panel_w - 10.0).max(8.0),
        MENU_BAR_H + 6.0,
        panel_w,
        318.0,
    );
    let dnd_toggle = RectF::new(panel.x + panel.w - 16.0 - 40.0, panel.y + 14.0, 40.0, 22.0);
    let clear = RectF::new(panel.right() - 16.0 - 52.0, panel.y + 44.0, 52.0, 24.0);
    let top = panel.y + 78.0;
    let row_height = 46.0;
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let mut rows = [zero; NOTIFICATION_VISIBLE];
    for (index, row) in rows.iter_mut().enumerate() {
        *row = RectF::new(
            panel.x + 10.0,
            top + index as f32 * row_height,
            panel.w - 20.0,
            row_height - 4.0,
        );
    }
    NotificationsLayout {
        panel,
        dnd_toggle,
        clear,
        rows,
        row_height,
    }
}

// ---------- Alt+Tab switcher ----------

pub fn alt_tab_layout(width: u32, height: u32, count: usize) -> (RectF, Vec<RectF>) {
    let panel_w = 300.0_f32.min((width as f32 - 20.0).max(120.0));
    let rows = count.clamp(1, 8);
    let row_h = 36.0;
    let panel_h = 44.0 + rows as f32 * row_h;
    let panel = RectF::new(
        (width as f32 - panel_w) * 0.5,
        ((height as f32 - panel_h) * 0.5).max(MENU_BAR_H + 8.0),
        panel_w,
        panel_h,
    );
    let rects = (0..rows)
        .map(|index| {
            RectF::new(
                panel.x + 8.0,
                panel.y + 38.0 + index as f32 * row_h,
                panel.w - 16.0,
                row_h - 4.0,
            )
        })
        .collect();
    (panel, rects)
}

pub struct ControlCenterLayout {
    pub panel: RectF,
    pub theme_buttons: [RectF; 3],
    pub accent_centers: [(f32, f32); 8],
    pub reduce_toggle: RectF,
    pub gallery_button: RectF,
    pub settings_button: RectF,
    pub screenshot_button: RectF,
}

pub fn control_center_layout(width: u32) -> ControlCenterLayout {
    let w = width as f32;
    let panel_w = 300.0;
    let panel = RectF::new(
        (w - panel_w - 10.0).max(8.0),
        MENU_BAR_H + 8.0,
        panel_w,
        286.0,
    );
    let pad = 14.0;
    let button_w = (panel.w - 2.0 * pad - 16.0) / 3.0;
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let mut theme_buttons = [zero; 3];
    for (i, rect) in theme_buttons.iter_mut().enumerate() {
        *rect = RectF::new(
            panel.x + pad + i as f32 * (button_w + 8.0),
            panel.y + 62.0,
            button_w,
            30.0,
        );
    }
    let mut accent_centers = [(0.0, 0.0); 8];
    let start_x = panel.x + pad + 14.0;
    let end_x = panel.right() - pad - 14.0;
    for (i, center) in accent_centers.iter_mut().enumerate() {
        let x = start_x + (end_x - start_x) * (i as f32 / 7.0);
        *center = (x, panel.y + 132.0);
    }
    let reduce_toggle = RectF::new(panel.right() - pad - 40.0, panel.y + 160.0, 40.0, 22.0);
    let half = (panel.w - 2.0 * pad - 8.0) / 2.0;
    let gallery_button = RectF::new(panel.x + pad, panel.y + 206.0, half, 30.0);
    let settings_button = RectF::new(panel.x + pad + half + 8.0, panel.y + 206.0, half, 30.0);
    let screenshot_button = RectF::new(panel.x + pad, panel.y + 244.0, panel.w - 2.0 * pad, 30.0);
    ControlCenterLayout {
        panel,
        theme_buttons,
        accent_centers,
        reduce_toggle,
        gallery_button,
        settings_button,
        screenshot_button,
    }
}

pub struct LauncherLayout {
    pub panel: RectF,
    pub search: RectF,
    pub tiles: [RectF; APP_COUNT],
}

impl LauncherLayout {
    pub fn result_capacity(&self) -> usize {
        let top = self.search.bottom() + 12.0;
        (((self.panel.bottom() - 12.0 - top) / 38.0).floor() as usize).max(1)
    }

    pub fn result_row(&self, index: usize) -> RectF {
        RectF::new(
            self.panel.x + 14.0,
            self.search.bottom() + 12.0 + index as f32 * 38.0,
            self.panel.w - 28.0,
            34.0,
        )
    }
}

pub fn launcher_layout(width: u32, height: u32) -> LauncherLayout {
    let w = width as f32;
    let h = height as f32;
    let panel_w = (w - 80.0).clamp(480.0, 620.0).min((w - 20.0).max(200.0));
    let panel_h = 380.0_f32.min((h - MENU_BAR_H - 60.0).max(260.0));
    let panel_x = (w - panel_w) * 0.5;
    let panel_y = MENU_BAR_H + ((h - MENU_BAR_H - panel_h) * 0.34).max(24.0);
    let panel = RectF::new(panel_x, panel_y, panel_w, panel_h);
    let search = RectF::new(panel.x + 18.0, panel.y + 18.0, panel.w - 36.0, 42.0);
    let top = search.bottom() + 16.0;
    let gap = 12.0;
    let tile_w = ((panel.w - 36.0 - gap * 3.0) / 4.0).max(72.0);
    let rows = APP_COUNT.div_ceil(4) as f32;
    let tile_h = ((panel.bottom() - 16.0 - top - gap * (rows - 1.0)) / rows).max(64.0);
    let zero = RectF::new(0.0, 0.0, 0.0, 0.0);
    let mut tiles = [zero; APP_COUNT];
    for (i, rect) in tiles.iter_mut().enumerate() {
        let col = (i % 4) as f32;
        let row = (i / 4) as f32;
        *rect = RectF::new(
            panel.x + 18.0 + col * (tile_w + gap),
            top + row * (tile_h + gap),
            tile_w,
            tile_h,
        );
    }
    LauncherLayout {
        panel,
        search,
        tiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_bar_icons_stay_fixed_when_clock_text_changes() {
        let fonts = Fonts::load();
        let a = menu_bar_layout(1280, &fonts, "Desktop", "Thu 18 Dec  3:18 PM");
        let b = menu_bar_layout(1280, &fonts, "Desktop", "Mon 1 Jan  1:05 AM");
        assert_eq!(a.search.x, b.search.x);
        assert_eq!(a.search.y, b.search.y);
        assert_eq!(a.search.w, b.search.w);
        assert_eq!(a.control.x, b.control.x);
        assert_eq!(a.clock.x, b.clock.x);
        assert_eq!(a.clock.w, b.clock.w);
    }

    #[test]
    fn calendar_grid_has_42_ordered_cells() {
        let inner = RectF::new(100.0, 100.0, 760.0, 548.0);
        let layout = calendar_layout(inner);
        assert_eq!(layout.cells.len(), 6);
        assert!(layout.cells[0][0].y < layout.cells[5][0].y);
        assert!(layout.cells[0][0].x < layout.cells[0][6].x);
        assert!(layout
            .grid
            .contains(layout.cells[5][6].center_x(), layout.cells[5][6].center_y()));
    }

    #[test]
    fn monitor_cards_fit_inside_the_content_area() {
        let inner = RectF::new(100.0, 100.0, 700.0, 508.0);
        let layout = monitor_layout(inner);
        assert!(layout.refresh.right() <= inner.right());
        assert!(layout.cards[3].right() <= inner.right());
        assert!(layout.list.bottom() <= inner.bottom());
        assert!(layout.row_capacity() >= 4);
    }

    #[test]
    fn installer_layout_fits_minimum_and_launcher_rows_fit_panel() {
        for inner in [
            RectF::new(100.0, 100.0, 680.0, 398.0),
            RectF::new(100.0, 100.0, 860.0, 558.0),
        ] {
            let layout = installer_layout(inner);
            assert!(layout.tabs[0].x >= inner.x);
            assert!(layout.tabs[2].right() < layout.refresh.x);
            assert!(layout.refresh.right() <= inner.right());
            assert!(layout.list.right() < layout.details.x);
            assert!(layout.details.right() <= inner.right());
            assert!(layout.primary.right() < layout.secondary.x);
            assert!(layout.secondary.right() <= layout.details.right());
            assert!(layout.primary.bottom() <= layout.details.bottom());
            assert!(layout.status.bottom() <= inner.bottom());
            assert!(layout.visible_rows() >= 3);
            let last_row = layout.row_rect(layout.visible_rows() - 1);
            assert!(last_row.bottom() <= layout.list.bottom());
        }
        let launcher = launcher_layout(1280, 800);
        for tile in launcher.tiles {
            assert!(tile.bottom() <= launcher.panel.bottom(), "{tile:?}");
            assert!(tile.right() <= launcher.panel.right(), "{tile:?}");
        }
        let dock = dock_layout(1280, 800);
        assert_eq!(
            dock.hit(
                dock.app_rects[DOCK_APP_COUNT - 1].center_x(),
                dock.app_rects[DOCK_APP_COUNT - 1].center_y()
            ),
            Some(DOCK_APP_COUNT - 1)
        );
        assert_eq!(
            dock.hit(dock.trash_rect.center_x(), dock.trash_rect.center_y()),
            Some(DOCK_APP_COUNT)
        );
        // Twelve apps plus Trash still fit inside an 800 px wide screen.
        let narrow = dock_layout(800, 600);
        assert!(narrow.dock.x >= 0.0 && narrow.dock.right() <= 800.0);
        assert!(narrow.trash_rect.right() <= 800.0);
    }

    #[test]
    fn calculator_clock_and_preview_layouts_fit_default_and_minimum_windows() {
        // Calculator at the default 600x500 content and minimum 460x430.
        for inner in [
            RectF::new(100.0, 100.0, 600.0, 448.0),
            RectF::new(100.0, 100.0, 460.0, 378.0),
        ] {
            let layout = calc_layout(inner);
            assert!(layout.history.x > layout.display.right());
            assert!(layout.history.right() <= inner.right());
            assert!(layout.history.bottom() <= inner.bottom());
            assert!(layout.clear_history.right() <= layout.history.right());
            for row in layout.history_rows {
                assert!(row.right() <= layout.history.right());
                assert!(row.bottom() <= layout.history.bottom());
            }
            let last_button = layout.buttons[4][3];
            assert!(last_button.bottom() <= inner.bottom());
            assert!(last_button.right() <= layout.display.right());
        }
        // Clock at default 620x560 content and minimum 440x440.
        for inner in [
            RectF::new(100.0, 100.0, 620.0, 508.0),
            RectF::new(100.0, 100.0, 440.0, 388.0),
        ] {
            let layout = clock_layout(inner);
            assert!(layout.stopwatch_card.right() < layout.timer_card.x);
            assert!(layout.timer_card.right() <= inner.right());
            assert!(layout.stopwatch_toggle.bottom() <= layout.stopwatch_card.bottom());
            assert!(layout.timer_minus.bottom() < layout.timer_toggle.y);
            assert!(layout.timer_plus.right() <= layout.timer_card.right());
            assert!(layout.stopwatch_reset.right() <= layout.stopwatch_card.right());
            assert!(layout.status.bottom() <= inner.bottom());
        }
        // Preview at default 760x600 content and minimum 520x420.
        for inner in [
            RectF::new(100.0, 100.0, 760.0, 548.0),
            RectF::new(100.0, 100.0, 520.0, 368.0),
        ] {
            let layout = preview_layout(inner);
            assert!(layout.zoom_out.right() < layout.fit.x);
            assert!(layout.fit.right() < layout.zoom_in.x);
            assert!(layout.zoom_in.right() <= inner.right());
            assert!(layout.area.y > layout.zoom_in.bottom());
            assert!(layout.area.bottom() <= inner.bottom());
        }
    }
}
