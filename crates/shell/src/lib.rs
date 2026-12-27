//! RustyOS desktop shell: state, input handling, window manager, built-in apps,
//! cached layer composition, and scripted self-test.
//!
//! The shell is safe Rust (`#![forbid(unsafe_code)]`). Hardware access lives in
//! `rustyos-linux-input` (evdev) and the init crate (framebuffer, reboot).
//!
//! Owner: RustyOS desktop team.

#![forbid(unsafe_code)]

pub mod animation;
pub mod app_render;
pub mod app_sandbox;
pub mod apps;
pub mod auth;
pub mod calc;
pub mod clock;
pub mod compat;
pub mod keys;
pub mod layout;
pub mod render;
pub mod settings;
pub mod ui;
pub mod wallpaper;
pub mod window;

use std::fs;
use std::path::{Path, PathBuf};

use design_tokens::theme::Accent;
use design_tokens::Theme;
use glass_render::{Canvas, Fonts, RectF};

use crate::animation::{
    advance, ease_out, ease_out_back, lerp_rect, DOCK_BOUNCE_MS, DOCK_MAGNIFY_MS, GHOST_MS,
    OVERLAY_MS, WINDOW_MOTION_MS, WINDOW_OPEN_MS,
};
use crate::apps::{
    filter_apps, filter_settings, is_preview_image_path, parse_reminders, AppKind, AppState,
    CalculatorState, CalendarState, ClockState, DesktopNotification, FilesPromptAction, FilesState,
    InstallerState, InstallerTab, LauncherResult, MonitorState, NotesState, PreviewState,
    RemindersState, SettingsState, TerminalState,
};
use crate::keys::{DesktopInput, Key, Modifiers, MouseButton};
use crate::layout::*;
use crate::render::{ConfirmKind, ConfirmLayout};
use crate::settings::{Brightness, SessionSettings, SettingsPage, ThemePreset, WallpaperStyle};
use crate::window::{
    compose_window_layer, render_window_chrome, WindowChrome, WindowLayer, WindowView,
};

/// Action requested by the desktop that the OS init process must perform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopAction {
    PowerOff,
    Reboot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsChange {
    Theme(ThemePreset),
    Accent(Accent),
    Wallpaper(WallpaperStyle),
    ReduceTransparency(bool),
    ShowDesktopIcons(bool),
    ShowDock(bool),
    ShowHiddenFiles(bool),
    Brightness(Brightness),
    NightLight(bool),
    ReduceMotion(bool),
    HighContrast(bool),
    LargePointer(bool),
    Clock24Hour(bool),
    ClockShowDate(bool),
}

enum FollowUp {
    OpenNotes(PathBuf, String),
    OpenPreview(PreviewState),
    NoteSaved,
    Settings(SettingsChange),
    ResetAppearance,
    ResetSettings,
    RestoreBackup,
}

fn settings_log_fields(settings: &SessionSettings) -> String {
    format!(
        "theme={} accent={} wallpaper={} reduce_transparency={} show_desktop_icons={} show_dock={} show_hidden_files={} brightness={} night_light={} reduce_motion={} high_contrast={} large_pointer={} clock_24h={} clock_show_date={}",
        settings.theme.id(),
        settings::accent_id(settings.accent),
        settings.wallpaper.id(),
        settings.reduce_transparency,
        settings.show_desktop_icons,
        settings.show_dock,
        settings.show_hidden_files,
        settings.brightness.id(),
        settings.night_light,
        settings.reduce_motion,
        settings.high_contrast,
        settings.large_pointer,
        settings.clock_24h,
        settings.clock_show_date
    )
}

enum DragState {
    Move {
        window_id: u64,
        grab_dx: f32,
        grab_dy: f32,
    },
    Resize {
        window_id: u64,
        start_rect: RectF,
        start_pointer: (f32, f32),
    },
}

struct Window {
    id: u64,
    kind: AppKind,
    title: String,
    rect: RectF,
    min_size: (f32, f32),
    restore_rect: Option<RectF>,
    minimized: bool,
    state: AppState,
    layer: Option<WindowLayer>,
    chrome: Option<WindowChrome>,
    layer_dirty: bool,
    chrome_dirty: bool,
    /// 0..=1 pop-in progress for new and restored windows.
    open_t: f32,
    /// Old rectangle while a zoom or tile spring animation runs.
    motion_from: Option<RectF>,
    motion_t: f32,
    /// Frozen layer snapshot shown scaled during a zoom or tile animation.
    motion_layer: Option<WindowLayer>,
}

/// Transient closing or minimizing window ghost. It fades and shrinks from
/// the window center toward a target (a Dock icon for minimize).
struct GhostWindow {
    layer: Canvas,
    src_center: (f32, f32),
    start_center: (f32, f32),
    target_center: (f32, f32),
    end_scale: f32,
    progress: f32,
    duration_ms: f32,
}

/// Which transient overlay is currently on screen, in draw priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverlayKind {
    None,
    Confirm,
    About,
    SystemMenu,
    AppMenu,
    ControlCenter,
    Notifications,
    Launcher,
}

#[derive(Clone, Debug)]
struct FileClipboard {
    source: PathBuf,
    cut: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileOp {
    Copy,
    Cut,
    Paste,
}

pub struct Desktop {
    width: u32,
    height: u32,
    home: PathBuf,
    settings_path: PathBuf,
    log_enabled: bool,
    fonts: Fonts,
    settings: SessionSettings,
    theme: Theme,
    clock: String,
    clock_unix: Option<u64>,
    /// Origin for the monotonic millisecond clock used by live apps.
    mono_origin: std::time::Instant,

    windows: Vec<Window>,
    next_window_id: u64,
    focused: Option<u64>,
    cascade: u32,

    launcher_open: bool,
    launcher_query: String,
    launcher_results: Vec<LauncherResult>,
    notifications: Vec<DesktopNotification>,
    notifications_open: bool,
    do_not_disturb: bool,
    system_menu_open: bool,
    app_menu_open: bool,
    app_menu_anchor: RectF,
    control_center_open: bool,
    about_open: bool,
    confirm: Option<ConfirmKind>,
    hover_system: Option<SystemMenuItem>,
    hover_app: Option<AppMenuItem>,
    animations_enabled: bool,
    ghosts: Vec<GhostWindow>,
    dock_magnify: f32,
    dock_bounce: Option<(usize, f32)>,
    overlay_t: f32,
    overlay_shown: OverlayKind,
    auth: auth::AuthConfig,
    locked: bool,
    lock_input: String,
    lock_error: bool,

    pointer: (f32, f32),
    pointer_pressed: bool,
    dock_hover: Option<usize>,
    drag: Option<DragState>,
    clipboard: String,
    file_clipboard: Option<FileClipboard>,
    alt_switcher_until: Option<u64>,

    background: Canvas,
    menubar_layer: Canvas,
    dock_layer: Canvas,
    dock_origin_y: i32,
    dock_cache: [Option<Canvas>; DOCK_APP_COUNT + 2],
    scene: Canvas,
    scene_base: Canvas,
    cursor_bounds: Option<(u32, u32, u32, u32)>,
    last_damage: (u32, u32, u32, u32),
    background_dirty: bool,
    menubar_dirty: bool,
    dock_dirty: bool,
    dirty: bool,
    base_dirty: bool,
}

impl Desktop {
    pub fn new(width: u32, height: u32, home: PathBuf, clock: String, log_enabled: bool) -> Self {
        let settings_path = home.join(".config/rustyos/settings.toml");
        let settings = SessionSettings::load(&settings_path);
        let theme = settings.resolved_theme();
        let (auth, _) = auth::load_or_default(&auth::auth_path_for_home(&home));
        let fonts = Fonts::load();
        let background =
            render::render_desktop_background(width, height, &settings, &theme, &fonts);
        let menubar_layer = render::render_menubar_layer(width, &fonts, "Desktop", &clock, &theme);
        let running = [false; DOCK_APP_COUNT];
        let (dock_layer, dock_origin_y) =
            render::render_dock_layer(width, height, &fonts, &running, None, 0.0, None, &theme);
        let scene = Canvas::new(width, height, design_tokens::Color::hex(0x050B16));
        let scene_base = Canvas::new(width, height, design_tokens::Color::hex(0x050B16));
        let desktop = Self {
            width,
            height,
            home,
            settings_path,
            log_enabled,
            fonts,
            settings,
            theme,
            clock,
            clock_unix: None,
            mono_origin: std::time::Instant::now(),
            windows: Vec::new(),
            next_window_id: 1,
            focused: None,
            cascade: 0,
            launcher_open: false,
            launcher_query: String::new(),
            launcher_results: Vec::new(),
            notifications: Vec::new(),
            notifications_open: false,
            do_not_disturb: false,
            system_menu_open: false,
            app_menu_open: false,
            app_menu_anchor: RectF::new(0.0, 0.0, 0.0, 0.0),
            control_center_open: false,
            about_open: false,
            confirm: None,
            hover_system: None,
            hover_app: None,
            animations_enabled: false,
            ghosts: Vec::new(),
            dock_magnify: 0.0,
            dock_bounce: None,
            overlay_t: 1.0,
            overlay_shown: OverlayKind::None,
            auth,
            locked: false,
            lock_input: String::new(),
            lock_error: false,
            pointer: (width as f32 * 0.5, height as f32 * 0.5),
            pointer_pressed: false,
            dock_hover: None,
            drag: None,
            clipboard: String::new(),
            file_clipboard: None,
            alt_switcher_until: None,
            background,
            menubar_layer,
            dock_layer,
            dock_origin_y,
            dock_cache: std::array::from_fn(|_| None),
            scene,
            scene_base,
            cursor_bounds: None,
            last_damage: (0, 0, width, height),
            background_dirty: false,
            menubar_dirty: false,
            dock_dirty: false,
            dirty: true,
            base_dirty: true,
        };
        if log_enabled {
            let mb = menu_bar_layout(width, &desktop.fonts, "Desktop", &desktop.clock);
            eprintln!(
                "RUSTYOS_MENU_BAR search_x={:.1} control_x={:.1} app_x={:.1} clock_x={:.1}",
                mb.search.center_x(),
                mb.control.center_x(),
                mb.app.center_x(),
                mb.clock.center_x()
            );
            eprintln!(
                "RUSTYOS_SETTINGS_LOADED path={} {}",
                desktop.settings_path.display(),
                settings_log_fields(&desktop.settings)
            );
        }
        desktop
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn log_enabled(&self) -> bool {
        self.log_enabled
    }

    pub fn settings(&self) -> &SessionSettings {
        &self.settings
    }

    pub fn clock(&self) -> &str {
        &self.clock
    }

    fn current_unix(&self) -> u64 {
        self.clock_unix.unwrap_or_else(clock::current_unix)
    }

    fn mono_ms(&self) -> u64 {
        self.mono_origin
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    /// True while the lock screen hides the desktop and consumes input.
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Show the lock screen before the normal desktop starts or from the
    /// system menu. No password is logged.
    pub fn lock_screen(&mut self) {
        self.locked = true;
        self.lock_input.clear();
        self.lock_error = false;
        self.system_menu_open = false;
        self.app_menu_open = false;
        self.control_center_open = false;
        self.notifications_open = false;
        self.launcher_open = false;
        self.about_open = false;
        self.confirm = None;
        self.drag = None;
        self.alt_switcher_until = None;
        self.pointer_pressed = false;
        self.settle_animations();
        self.mark_dirty();
        self.log("RUSTYOS_LOCK_SCREEN shown=true");
    }

    fn handle_lock_key(&mut self, key: Key, mods: Modifiers) {
        match key {
            Key::Enter => {
                if self.auth.verify(&self.lock_input) {
                    self.locked = false;
                    self.lock_input.clear();
                    self.lock_error = false;
                    self.mark_dirty();
                    self.log("RUSTYOS_LOCK_UNLOCKED");
                } else {
                    self.lock_input.clear();
                    self.lock_error = true;
                    self.mark_dirty();
                    self.log("RUSTYOS_LOCK_DENIED");
                }
            }
            Key::Backspace | Key::Delete => {
                if self.lock_input.pop().is_some() {
                    self.lock_error = false;
                    self.mark_dirty();
                }
            }
            Key::Char(ch) if !mods.ctrl && !mods.alt && self.lock_input.chars().count() < 64 => {
                self.lock_input.push(ch);
                self.lock_error = false;
                self.mark_dirty();
            }
            _ => {}
        }
    }

    /// Update the clock label shown in the menu bar from a fixed string.
    pub fn set_clock(&mut self, clock: String) {
        self.clock_unix = None;
        if clock != self.clock {
            self.clock = clock;
            self.menubar_dirty = true;
            self.mark_dirty();
        }
    }

    /// Update the menu bar clock from a UTC Unix timestamp using the current
    /// Date & Time settings.
    pub fn set_clock_time(&mut self, unix_secs: u64) {
        let time_changed = self.clock_unix != Some(unix_secs);
        self.clock_unix = Some(unix_secs);
        let text = clock::format_clock(
            unix_secs,
            self.settings.clock_24h,
            self.settings.clock_show_date,
        )
        .text;
        if text != self.clock {
            self.clock = text;
            self.menubar_dirty = true;
            self.mark_dirty();
        }
        if time_changed {
            let mut changed = false;
            for window in &mut self.windows {
                match &mut window.state {
                    AppState::Calendar(calendar) => {
                        let old_today = calendar.today();
                        let following = calendar.view_year == old_today.year
                            && calendar.view_month == old_today.month
                            && calendar.selected
                                == Some((old_today.year, old_today.month, old_today.day));
                        calendar.set_today_unix(unix_secs, following);
                        window.layer_dirty = true;
                        changed = true;
                    }
                    AppState::Activity(monitor) => {
                        monitor.refresh();
                        window.layer_dirty = true;
                        changed = true;
                    }
                    AppState::Clock(clock_state) => {
                        if clock_state.set_unix(unix_secs) {
                            window.layer_dirty = true;
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
            if changed {
                self.mark_dirty();
            }
        }
    }

    fn refresh_clock_label(&mut self) {
        if let Some(unix_secs) = self.clock_unix {
            let text = clock::format_clock(
                unix_secs,
                self.settings.clock_24h,
                self.settings.clock_show_date,
            )
            .text;
            if text != self.clock {
                self.clock = text;
                self.menubar_dirty = true;
                self.mark_dirty();
            }
        }
    }

    fn log(&self, marker: &str) {
        if self.log_enabled {
            eprintln!("{marker}");
        }
    }

    /// Add a notification to the center unless Do Not Disturb is on.
    fn push_notification(&mut self, kind: &str, title: &str, body: &str) {
        if self.do_not_disturb {
            self.log(&format!("RUSTYOS_NOTIFICATION kind={kind} suppressed=true"));
            return;
        }
        let time = clock::format_clock(self.current_unix(), true, false).text;
        self.notifications.insert(
            0,
            DesktopNotification {
                title: title.to_string(),
                body: body.to_string(),
                time,
            },
        );
        self.notifications.truncate(20);
        self.log(&format!(
            "RUSTYOS_NOTIFICATION kind={kind} title={title:?} count={}",
            self.notifications.len()
        ));
        if self.notifications_open {
            self.mark_dirty();
        }
    }

    fn collect_search_files(dir: &Path, query: &str, out: &mut Vec<LauncherResult>, depth: usize) {
        if depth > 2 || out.len() >= 12 {
            return;
        }
        let Ok(entries) = crate::app_sandbox::list_dir(dir) else {
            return;
        };
        for entry in entries {
            if out.len() >= 12 {
                break;
            }
            if entry.name.starts_with('.')
                || entry.name == "Applications"
                || entry.name == "Trash"
                || entry.name == "node_modules"
            {
                continue;
            }
            let path = dir.join(&entry.name);
            if entry.name.to_ascii_lowercase().contains(query) {
                out.push(LauncherResult::File(path.clone()));
                if out.len() >= 12 {
                    break;
                }
            }
            if entry.is_dir {
                Self::collect_search_files(&path, query, out, depth + 1);
            }
        }
    }

    /// Recompute mixed Launcher results when the query changes.
    fn rebuild_launcher_results(&mut self) {
        let query = self.launcher_query.trim().to_ascii_lowercase();
        if query.is_empty() {
            self.launcher_results = filter_apps("")
                .into_iter()
                .map(LauncherResult::App)
                .collect();
            return;
        }
        let mut out: Vec<LauncherResult> = filter_apps(&query)
            .into_iter()
            .map(LauncherResult::App)
            .collect();
        for page in filter_settings(&query) {
            out.push(LauncherResult::Setting(page));
        }
        let reminder_path = self.home.join(crate::apps::REMINDERS_RELATIVE_PATH);
        if reminder_path.exists() {
            if let Ok(text) = crate::app_sandbox::read_text("files", &reminder_path) {
                for item in parse_reminders(&text) {
                    if !item.done && item.text.to_ascii_lowercase().contains(&query) {
                        out.push(LauncherResult::Reminder(item.text));
                    }
                }
            }
        }
        Self::collect_search_files(&self.home, &query, &mut out, 0);
        out.truncate(24);
        self.launcher_results = out;
    }

    fn activate_launcher_result(&mut self, result: LauncherResult) {
        let kind = result.id();
        let title = result.title();
        self.log(&format!("RUSTYOS_SEARCH_OPEN kind={kind} title={title:?}"));
        match result {
            LauncherResult::App(app) => self.open_app(app),
            LauncherResult::Setting(page) => {
                self.open_app(AppKind::Settings);
                if let Some(index) = self.window_index_by_kind(AppKind::Settings) {
                    if let AppState::Settings(state) = &mut self.windows[index].state {
                        state.page = page;
                    }
                    self.windows[index].layer_dirty = true;
                    self.mark_dirty();
                }
            }
            LauncherResult::File(path) => {
                if path.is_dir() {
                    self.open_files_at(path);
                } else if is_preview_image_path(&path) {
                    match crate::app_sandbox::read_bytes("files", &path) {
                        Ok(bytes) => match PreviewState::open(path.clone(), &bytes) {
                            Ok(mut preview) => {
                                preview.load_slides();
                                self.open_preview_window(preview);
                            }
                            Err(_) => self.open_file_parent(&path),
                        },
                        Err(_) => self.open_file_parent(&path),
                    }
                } else if let Ok(text) = crate::app_sandbox::read_text("files", &path) {
                    self.open_file_notes_window(path.clone(), text);
                } else {
                    self.open_file_parent(&path);
                }
            }
            LauncherResult::Reminder(_) => self.open_app(AppKind::Reminders),
        }
    }

    fn open_file_parent(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            self.open_files_at(parent.to_path_buf());
        }
    }

    /// Copy, cut, or paste the selected Files entry through the files helper
    /// profile. Returns the serial marker on success.
    fn files_clipboard_op(&mut self, index: usize, op: FileOp) -> Option<String> {
        match op {
            FileOp::Copy | FileOp::Cut => {
                let source = {
                    let window = self.windows.get_mut(index)?;
                    let AppState::Files(files) = &mut window.state else {
                        return None;
                    };
                    let Some(name) = files.selected.clone() else {
                        files.status = "Select a file or folder first".to_string();
                        return None;
                    };
                    let source = files.cwd.join(&name);
                    if !source.exists() {
                        files.status = format!("{name} no longer exists");
                        return None;
                    }
                    files.status = format!(
                        "{} {name}",
                        if op == FileOp::Cut { "Cut" } else { "Copied" }
                    );
                    source
                };
                let name = source
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.clipboard = source.display().to_string();
                self.file_clipboard = Some(FileClipboard {
                    source,
                    cut: op == FileOp::Cut,
                });
                Some(format!(
                    "RUSTYOS_FILE_{} name={name}",
                    if op == FileOp::Cut { "CUT" } else { "COPIED" }
                ))
            }
            FileOp::Paste => {
                let Some(clipboard) = self.file_clipboard.clone() else {
                    if let Some(window) = self.windows.get_mut(index) {
                        if let AppState::Files(files) = &mut window.state {
                            files.status = "Clipboard is empty".to_string();
                        }
                    }
                    return None;
                };
                let source_name = clipboard
                    .source
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                let target = {
                    let window = self.windows.get_mut(index)?;
                    let AppState::Files(files) = &mut window.state else {
                        return None;
                    };
                    let target = files.cwd.join(&source_name);
                    if target.exists() {
                        files.status = format!("{source_name} already exists here");
                        return None;
                    }
                    target
                };
                if let Err(error) = crate::app_sandbox::copy_path(&clipboard.source, &target) {
                    if let Some(window) = self.windows.get_mut(index) {
                        if let AppState::Files(files) = &mut window.state {
                            files.status = format!("Cannot paste: {error}");
                        }
                    }
                    return None;
                }
                if clipboard.cut {
                    if let Err(error) = crate::app_sandbox::remove_path(&clipboard.source) {
                        if let Some(window) = self.windows.get_mut(index) {
                            if let AppState::Files(files) = &mut window.state {
                                files.status = format!("Copied, but cannot remove source: {error}");
                            }
                        }
                        return None;
                    }
                    self.file_clipboard = None;
                }
                let mut updated = false;
                if let Some(window) = self.windows.get_mut(index) {
                    if let AppState::Files(files) = &mut window.state {
                        files.refresh();
                        files.selected = Some(source_name.clone());
                        files.status = format!("Pasted {source_name}");
                        window.layer_dirty = true;
                        updated = true;
                    }
                }
                if updated {
                    self.mark_dirty();
                }
                Some(format!("RUSTYOS_FILE_PASTED name={source_name}"))
            }
        }
    }

    fn window_index(&self, id: u64) -> Option<usize> {
        self.windows.iter().position(|window| window.id == id)
    }

    fn window_index_by_kind(&self, kind: AppKind) -> Option<usize> {
        self.windows.iter().position(|window| window.kind == kind)
    }

    fn focused_index(&self) -> Option<usize> {
        self.focused.and_then(|id| self.window_index(id))
    }

    fn active_app_label(&self) -> String {
        match self.focused_index() {
            Some(index) if !self.windows[index].minimized => {
                self.windows[index].kind.short_name().to_string()
            }
            _ => "Desktop".to_string(),
        }
    }

    fn running_apps(&self) -> [bool; DOCK_APP_COUNT] {
        let mut running = [false; DOCK_APP_COUNT];
        for window in &self.windows {
            running[window.kind.dock_index()] = true;
        }
        running
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.base_dirty = true;
    }

    fn mark_dock_dirty(&mut self) {
        self.dock_dirty = true;
        self.dock_cache = std::array::from_fn(|_| None);
        self.mark_dirty();
    }

    fn mark_all_layers_dirty(&mut self) {
        self.background_dirty = true;
        self.menubar_dirty = true;
        self.dock_dirty = true;
        self.dock_cache = std::array::from_fn(|_| None);
        for window in &mut self.windows {
            window.layer_dirty = true;
            window.chrome_dirty = true;
        }
        self.mark_dirty();
    }

    // ---------- macOS-style motion ----------

    /// Enable live motion. The init session calls this; host previews and
    /// unit tests keep animations off unless they opt in, so static frames
    /// stay deterministic.
    pub fn enable_animations(&mut self) {
        self.animations_enabled = true;
    }

    fn motion_enabled(&self) -> bool {
        self.animations_enabled && !self.settings.reduce_motion
    }

    fn overlay_kind(&self) -> OverlayKind {
        if self.confirm.is_some() {
            OverlayKind::Confirm
        } else if self.about_open {
            OverlayKind::About
        } else if self.system_menu_open {
            OverlayKind::SystemMenu
        } else if self.app_menu_open {
            OverlayKind::AppMenu
        } else if self.control_center_open {
            OverlayKind::ControlCenter
        } else if self.notifications_open {
            OverlayKind::Notifications
        } else if self.launcher_open {
            OverlayKind::Launcher
        } else {
            OverlayKind::None
        }
    }

    fn sync_overlay_animation(&mut self) {
        let kind = self.overlay_kind();
        if kind != self.overlay_shown {
            self.overlay_shown = kind;
            self.overlay_t = if kind != OverlayKind::None && self.motion_enabled() {
                0.0
            } else {
                1.0
            };
            self.mark_dirty();
        }
    }

    fn overlay_anchor(&self) -> (f32, f32) {
        if self.confirm.is_some() {
            let cl = render::confirm_dialog_rects(self.width, self.height);
            (cl.panel.center_x(), cl.panel.center_y())
        } else if self.about_open {
            let (panel, _) = render::about_dialog_rects(self.width, self.height);
            (panel.center_x(), panel.center_y())
        } else if self.system_menu_open {
            let (panel, _) = system_menu_layout();
            (panel.x + 18.0, panel.y + 8.0)
        } else if self.app_menu_open {
            (
                self.app_menu_anchor.x + 18.0,
                self.app_menu_anchor.bottom() + 8.0,
            )
        } else if self.control_center_open {
            let cl = control_center_layout(self.width);
            (cl.panel.right() - 12.0, cl.panel.y + 10.0)
        } else if self.notifications_open {
            let nl = notifications_layout(self.width);
            (nl.panel.right() - 12.0, nl.panel.y + 10.0)
        } else if self.launcher_open {
            let ll = launcher_layout(self.width, self.height);
            (ll.panel.center_x(), ll.panel.y + 24.0)
        } else {
            (self.width as f32 * 0.5, self.height as f32 * 0.5)
        }
    }

    /// True while any animation still needs frames. When false the session
    /// loop can wake for a live app tick or block on input or the next minute.
    pub fn is_animating(&self) -> bool {
        if !self.motion_enabled() {
            return false;
        }
        if self.overlay_kind() != OverlayKind::None && self.overlay_t < 1.0 {
            return true;
        }
        if self.dock_hover.is_some() && self.dock_magnify < 1.0 {
            return true;
        }
        if self.dock_bounce.is_some() || !self.ghosts.is_empty() {
            return true;
        }
        self.windows
            .iter()
            .any(|window| window.open_t < 1.0 || window.motion_t < 1.0)
    }

    /// Wake interval in milliseconds for live apps (the Clock stopwatch or
    /// timer while running, or a Preview slideshow), or `None` when nothing
    /// needs a periodic redraw.
    pub fn next_tick_ms(&self) -> Option<u64> {
        if self.alt_switcher_until.is_some() {
            return Some(100);
        }
        let live = self.windows.iter().any(|window| match &window.state {
            AppState::Clock(clock_state) => clock_state.needs_tick(),
            AppState::Preview(preview) => preview.needs_tick(),
            _ => false,
        });
        live.then_some(250)
    }

    /// Advance live apps to the current monotonic time and redraw a window
    /// only when its displayed second, finished state, or slide changed.
    pub fn tick_live(&mut self) {
        let now = self.mono_ms();
        let mut markers = Vec::new();
        let mut notifications: Vec<(&'static str, &'static str, &'static str)> = Vec::new();
        let mut changed = false;
        if let Some(until) = self.alt_switcher_until {
            if now >= until {
                self.alt_switcher_until = None;
                changed = true;
            }
        }
        for window in &mut self.windows {
            let mut new_title: Option<String> = None;
            match &mut window.state {
                AppState::Clock(clock_state) => {
                    let (marker, redraw) = clock_state.tick(now);
                    if redraw {
                        window.layer_dirty = true;
                        changed = true;
                    }
                    if let Some(marker) = marker {
                        if marker == "RUSTYOS_CLOCK_TIMER_DONE" {
                            notifications.push(("timer", "Clock", "Time's up!"));
                        }
                        markers.push(marker);
                    }
                }
                AppState::Preview(preview) => {
                    let (marker, redraw) = preview.tick_slideshow(now);
                    if redraw {
                        window.layer_dirty = true;
                        changed = true;
                        new_title = Some(format!("Preview - {}", preview.file_name));
                    }
                    if let Some(marker) = marker {
                        markers.push(marker);
                    }
                }
                _ => {}
            }
            if let Some(title) = new_title {
                window.title = title;
                window.chrome_dirty = true;
            }
        }
        for marker in &markers {
            self.log(marker);
        }
        for (kind, title, body) in notifications {
            self.push_notification(kind, title, body);
        }
        if changed {
            self.mark_dirty();
        }
    }

    /// Snap every active animation to its settled state. Used when Reduce
    /// Motion turns on or when the screen locks.
    fn settle_animations(&mut self) {
        self.ghosts.clear();
        self.dock_bounce = None;
        self.dock_magnify = if self.dock_hover.is_some() { 1.0 } else { 0.0 };
        self.overlay_t = 1.0;
        self.overlay_shown = self.overlay_kind();
        for window in &mut self.windows {
            window.open_t = 1.0;
            if window.motion_t < 1.0 || window.motion_layer.is_some() {
                window.motion_from = None;
                window.motion_t = 1.0;
                window.motion_layer = None;
                window.layer_dirty = true;
                window.chrome_dirty = true;
            }
        }
        self.dock_dirty = true;
        self.mark_dirty();
    }

    /// Advance active motion by `dt_ms`. Returns true when pixels changed.
    /// Call only while `is_animating()` is true.
    pub fn tick_animations(&mut self, dt_ms: f32) -> bool {
        if !self.motion_enabled() || dt_ms <= 0.0 {
            return false;
        }
        // Clamp so a slow software frame cannot skip straight to the end
        // without drawing intermediate motion, yet still settles in a few
        // frames on emulated hardware.
        let dt = dt_ms.min(250.0);
        let mut changed = false;
        let mut motion_settled = false;
        for window in &mut self.windows {
            if advance(&mut window.open_t, dt, WINDOW_OPEN_MS) {
                changed = true;
            }
            if window.motion_t < 1.0 && advance(&mut window.motion_t, dt, WINDOW_MOTION_MS) {
                changed = true;
                if window.motion_t >= 1.0 {
                    window.motion_from = None;
                    window.motion_layer = None;
                    window.layer_dirty = true;
                    window.chrome_dirty = true;
                    motion_settled = true;
                }
            }
        }
        for ghost in &mut self.ghosts {
            if advance(&mut ghost.progress, dt, ghost.duration_ms) {
                changed = true;
            }
        }
        let ghost_count = self.ghosts.len();
        self.ghosts.retain(|ghost| ghost.progress < 1.0);
        if self.ghosts.len() != ghost_count {
            changed = true;
        }
        if self.dock_hover.is_some()
            && self.dock_magnify < 1.0
            && advance(&mut self.dock_magnify, dt, DOCK_MAGNIFY_MS)
        {
            self.dock_dirty = true;
            changed = true;
        }
        let mut bounce_changed = false;
        let mut bounce_finished = false;
        if let Some((_, progress)) = self.dock_bounce.as_mut() {
            if advance(progress, dt, DOCK_BOUNCE_MS) {
                bounce_changed = true;
            }
            bounce_finished = *progress >= 1.0;
        }
        if bounce_changed {
            self.dock_dirty = true;
            changed = true;
        }
        if bounce_finished {
            self.dock_bounce = None;
            changed = true;
        }
        if self.overlay_kind() != OverlayKind::None
            && self.overlay_t < 1.0
            && advance(&mut self.overlay_t, dt, OVERLAY_MS)
        {
            changed = true;
        }
        if changed || motion_settled {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    // ---------- Window management ----------

    fn default_size(kind: AppKind) -> (f32, f32, f32, f32) {
        match kind {
            AppKind::Files => (720.0, 480.0, 420.0, 300.0),
            AppKind::Terminal => (640.0, 420.0, 380.0, 260.0),
            AppKind::Notes => (600.0, 460.0, 380.0, 300.0),
            AppKind::Settings => (760.0, 620.0, 600.0, 500.0),
            AppKind::Gallery => (760.0, 580.0, 560.0, 440.0),
            AppKind::Calendar => (760.0, 600.0, 560.0, 460.0),
            AppKind::Activity => (760.0, 560.0, 560.0, 420.0),
            AppKind::Installer => (860.0, 600.0, 680.0, 440.0),
            AppKind::Reminders => (620.0, 560.0, 400.0, 340.0),
            AppKind::Clock => (620.0, 560.0, 440.0, 440.0),
            AppKind::Preview => (760.0, 600.0, 520.0, 420.0),
            AppKind::Calculator => (600.0, 500.0, 460.0, 430.0),
        }
    }

    fn next_rect(&mut self, kind: AppKind) -> RectF {
        let (want_w, want_h, min_w, min_h) = Self::default_size(kind);
        let ws = workspace_rect(self.width, self.height);
        let w = want_w.min(ws.w - 8.0).max(min_w.min(ws.w - 8.0)).max(200.0);
        let h = want_h.min(ws.h - 8.0).max(min_h.min(ws.h - 8.0)).max(160.0);
        let step = (self.cascade % 6) as f32 * 26.0;
        self.cascade = self.cascade.wrapping_add(1);
        let x = (ws.x + (ws.w - w) * 0.5 - 50.0 + step).clamp(ws.x, (ws.right() - w).max(ws.x));
        let y = (ws.y + 8.0 + step * 0.55).clamp(ws.y, (ws.bottom() - h).max(ws.y));
        RectF::new(x, y, w, h)
    }

    fn push_window(&mut self, kind: AppKind, state: AppState) -> u64 {
        let rect = self.next_rect(kind);
        let (_, _, min_w, min_h) = Self::default_size(kind);
        let ws = workspace_rect(self.width, self.height);
        let id = self.next_window_id;
        self.next_window_id += 1;
        let title = match kind {
            AppKind::Notes => match &state {
                AppState::Notes(notes) => format!("Notes - {}", notes.file_label()),
                _ => "Notes".to_string(),
            },
            AppKind::Preview => match &state {
                AppState::Preview(preview) if !preview.file_name.is_empty() => {
                    format!("Preview - {}", preview.file_name)
                }
                _ => "Preview".to_string(),
            },
            _ => kind.name().to_string(),
        };
        let animate = self.motion_enabled();
        let window = Window {
            id,
            kind,
            title,
            rect,
            min_size: (min_w.min(ws.w), min_h.min(ws.h)),
            restore_rect: None,
            minimized: false,
            state,
            layer: None,
            chrome: None,
            layer_dirty: true,
            chrome_dirty: true,
            open_t: if animate { 0.0 } else { 1.0 },
            motion_from: None,
            motion_t: 1.0,
            motion_layer: None,
        };
        if let Some(old) = self.focused_index() {
            self.windows[old].layer_dirty = true;
            self.windows[old].chrome_dirty = true;
        }
        self.focused = Some(id);
        self.windows.push(window);
        self.mark_dock_dirty();
        if animate && self.settings.show_dock {
            self.dock_bounce = Some((kind.dock_index(), 0.0));
            self.dock_dirty = true;
        }
        self.menubar_dirty = true;
        self.mark_dirty();
        self.log(&format!("RUSTYOS_APP_OPEN app={}", kind.id()));
        id
    }

    fn focus_window(&mut self, id: u64) {
        let Some(index) = self.window_index(id) else {
            return;
        };
        if let Some(old_id) = self.focused {
            if old_id != id {
                if let Some(old_index) = self.window_index(old_id) {
                    self.windows[old_index].layer_dirty = true;
                    self.windows[old_index].chrome_dirty = true;
                }
            }
        }
        let was_minimized = self.windows[index].minimized;
        if self.focused != Some(id) || was_minimized {
            let mut window = self.windows.remove(index);
            window.minimized = false;
            if was_minimized {
                let animate = self.motion_enabled();
                if animate {
                    window.open_t = 0.0;
                    window.motion_from = None;
                    window.motion_t = 1.0;
                    window.motion_layer = None;
                    if self.settings.show_dock {
                        self.dock_bounce = Some((window.kind.dock_index(), 0.0));
                        self.dock_dirty = true;
                    }
                }
            }
            window.layer_dirty = true;
            window.chrome_dirty = true;
            self.windows.push(window);
            self.focused = Some(id);
            self.menubar_dirty = true;
            self.mark_dirty();
        }
    }

    fn clear_focus(&mut self) {
        if let Some(old) = self.focused.take() {
            if let Some(index) = self.window_index(old) {
                self.windows[index].layer_dirty = true;
                self.windows[index].chrome_dirty = true;
            }
            self.menubar_dirty = true;
            self.mark_dirty();
        }
    }

    fn log_close(&mut self, kind: AppKind) {
        self.log(&format!("RUSTYOS_APP_CLOSE app={}", kind.id()));
    }

    fn close_window(&mut self, id: u64) {
        let Some(index) = self.window_index(id) else {
            return;
        };
        let kind = self.windows[index].kind;
        if self.motion_enabled() && !self.windows[index].minimized {
            let rect = self.windows[index].rect;
            if let Some(layer) = self.windows[index].layer.take() {
                let center = (rect.center_x(), rect.center_y());
                let src_center = (
                    layer.canvas.width() as f32 * 0.5,
                    layer.canvas.height() as f32 * 0.5,
                );
                self.ghosts.push(GhostWindow {
                    layer: layer.canvas,
                    src_center,
                    start_center: center,
                    target_center: (center.0, center.1 + 10.0),
                    end_scale: 0.94,
                    progress: 0.0,
                    duration_ms: GHOST_MS,
                });
            }
        }
        self.windows.remove(index);
        if self.focused == Some(id) {
            self.focused = None;
            if let Some(next) = self
                .windows
                .iter()
                .rev()
                .find(|window| !window.minimized)
                .map(|window| window.id)
            {
                if let Some(next_index) = self.window_index(next) {
                    self.windows[next_index].layer_dirty = true;
                    self.windows[next_index].chrome_dirty = true;
                }
                self.focused = Some(next);
            }
        }
        self.log_close(kind);
        self.mark_dock_dirty();
        self.menubar_dirty = true;
        self.mark_dirty();
    }

    fn minimize_window(&mut self, id: u64) {
        let Some(index) = self.window_index(id) else {
            return;
        };
        if self.motion_enabled() && !self.windows[index].minimized {
            let rect = self.windows[index].rect;
            let kind = self.windows[index].kind;
            if let Some(layer) = self.windows[index].layer.take() {
                let center = (rect.center_x(), rect.center_y());
                let src_center = (
                    layer.canvas.width() as f32 * 0.5,
                    layer.canvas.height() as f32 * 0.5,
                );
                let target = if self.settings.show_dock {
                    let dock = dock_layout(self.width, self.height);
                    dock_icon_center(&dock, kind.dock_index())
                } else {
                    (self.width as f32 * 0.5, self.height as f32 + 40.0)
                };
                self.ghosts.push(GhostWindow {
                    layer: layer.canvas,
                    src_center,
                    start_center: center,
                    target_center: target,
                    end_scale: 0.08,
                    progress: 0.0,
                    duration_ms: GHOST_MS,
                });
            }
        }
        self.windows[index].minimized = true;
        if self.focused == Some(id) {
            self.focused = None;
            if let Some(next) = self
                .windows
                .iter()
                .rev()
                .find(|window| !window.minimized)
                .map(|window| window.id)
            {
                if let Some(next_index) = self.window_index(next) {
                    self.windows[next_index].layer_dirty = true;
                    self.windows[next_index].chrome_dirty = true;
                }
                self.focused = Some(next);
            }
        }
        self.menubar_dirty = true;
        self.mark_dirty();
    }

    /// Move a window rectangle with a spring-like motion from its old size.
    /// The logical rectangle changes at once for input and tests; when a frame
    /// snapshot exists, the old layer is scaled to the new rectangle while the
    /// animation runs, then a fresh layer is built at the new size.
    fn start_window_motion(window: &mut Window, from: RectF, animate: bool) {
        let snapshot = if animate {
            window.motion_layer.take().or_else(|| window.layer.take())
        } else {
            window.motion_layer = None;
            None
        };
        if animate && snapshot.is_some() {
            window.motion_from = Some(from);
            window.motion_t = 0.0;
            window.motion_layer = snapshot;
        } else {
            window.motion_from = None;
            window.motion_t = 1.0;
            window.motion_layer = None;
        }
        window.layer_dirty = true;
        window.chrome_dirty = true;
    }

    fn toggle_zoom(&mut self, index: usize) {
        let ws = workspace_rect(self.width, self.height);
        let animate = self.motion_enabled();
        let window = &mut self.windows[index];
        let old_rect = window.rect;
        if let Some(restore) = window.restore_rect.take() {
            window.rect = restore;
        } else {
            window.restore_rect = Some(window.rect);
            window.rect = RectF::new(
                ws.x + 6.0,
                ws.y,
                (ws.w - 12.0).max(200.0),
                (ws.h - 4.0).max(160.0),
            );
        }
        Self::start_window_motion(window, old_rect, animate);
        self.mark_dirty();
    }

    /// Toggle the focused window between its old rectangle and a full-screen
    /// workspace rectangle.
    fn toggle_fullscreen(&mut self, index: usize) {
        let ws = workspace_rect(self.width, self.height);
        let animate = self.motion_enabled();
        let (app, fullscreen) = {
            let window = &mut self.windows[index];
            let old_rect = window.rect;
            if let Some(restore) = window.restore_rect.take() {
                window.rect = restore;
            } else {
                window.restore_rect = Some(window.rect);
                window.rect = RectF::new(ws.x, ws.y, ws.w.max(200.0), ws.h.max(160.0));
            }
            Self::start_window_motion(window, old_rect, animate);
            (window.kind.id(), window.restore_rect.is_some())
        };
        self.log(&format!(
            "RUSTYOS_WINDOW_FULLSCREEN app={app} state={}",
            if fullscreen { "fullscreen" } else { "restored" }
        ));
        self.mark_dirty();
    }

    fn tile_focused(&mut self, left: bool) {
        let Some(index) = self.focused_index() else {
            return;
        };
        let ws = workspace_rect(self.width, self.height);
        let half = ((ws.w - 8.0) * 0.5).max(180.0);
        let animate = self.motion_enabled();
        let window = &mut self.windows[index];
        let old_rect = window.rect;
        if window.restore_rect.is_none() {
            window.restore_rect = Some(window.rect);
        }
        window.rect = RectF::new(
            if left { ws.x } else { ws.x + ws.w - half },
            ws.y,
            half,
            (ws.h - 4.0).max(160.0),
        );
        Self::start_window_motion(window, old_rect, animate);
        self.mark_dirty();
    }

    fn open_file_notes_window(&mut self, path: PathBuf, text: String) {
        if let Some(index) = self.window_index_by_kind(AppKind::Notes) {
            let window = &mut self.windows[index];
            let notes = NotesState::from_file(path, text);
            window.title = format!("Notes - {}", notes.file_label());
            window.state = AppState::Notes(notes);
            window.layer_dirty = true;
            window.chrome_dirty = true;
            let id = window.id;
            self.focus_window(id);
            self.mark_dirty();
            self.log("RUSTYOS_APP_OPEN app=notes");
            return;
        }
        let state = AppState::Notes(NotesState::from_file(path, text));
        self.push_window(AppKind::Notes, state);
    }

    fn open_files_at(&mut self, path: PathBuf) {
        if let Some(index) = self.window_index_by_kind(AppKind::Files) {
            let window = &mut self.windows[index];
            if let AppState::Files(files) = &mut window.state {
                files.open_path(path);
            }
            window.layer_dirty = true;
            let id = window.id;
            self.focus_window(id);
            self.mark_dirty();
            return;
        }
        let state = AppState::Files(FilesState::new(path));
        self.push_window(AppKind::Files, state);
    }

    fn open_trash(&mut self) {
        let trash = self.home.join(".local/share/Trash/files");
        let _ = crate::app_sandbox::mkdir(&trash);
        self.open_files_at(trash);
    }

    /// Switch focus to the next (or previous) non-minimized window in z-order.
    fn switch_window(&mut self, reverse: bool) {
        let candidates: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, window)| !window.minimized)
            .map(|(index, _)| index)
            .collect();
        if candidates.len() < 2 {
            return;
        }
        let position = self
            .focused_index()
            .and_then(|index| candidates.iter().position(|&candidate| candidate == index));
        // Windows are stored back-to-front, so the focused window is last and
        // the one below it is the previously focused window. Alt+Tab moves
        // down (toward the previously focused window); Shift+Alt+Tab moves up
        // and wraps around.
        let next = match (position, reverse) {
            (Some(index), false) => (index + candidates.len() - 1) % candidates.len(),
            (Some(index), true) => (index + 1) % candidates.len(),
            (None, false) => candidates.len() - 1,
            (None, true) => 0,
        };
        let id = self.windows[candidates[next]].id;
        self.focus_window(id);
        if let Some(index) = self.window_index(id) {
            self.log(&format!(
                "RUSTYOS_WINDOW_SWITCH app={}",
                self.windows[index].kind.id()
            ));
        }
    }

    /// Show a decoded image in Preview, reusing its window when one exists.
    fn open_preview_window(&mut self, preview: PreviewState) {
        let title = if preview.file_name.is_empty() {
            "Preview".to_string()
        } else {
            format!("Preview - {}", preview.file_name)
        };
        let marker = match preview.dimensions() {
            Some((width, height)) => format!(
                "RUSTYOS_PREVIEW_OPEN path={} width={width} height={height} zoom={}",
                preview
                    .path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
                preview.zoom.id()
            ),
            None => "RUSTYOS_PREVIEW_OPEN path=none".to_string(),
        };
        if let Some(index) = self.window_index_by_kind(AppKind::Preview) {
            let window = &mut self.windows[index];
            window.title = title;
            window.state = AppState::Preview(preview);
            window.layer_dirty = true;
            window.chrome_dirty = true;
            let id = window.id;
            self.focus_window(id);
            self.mark_dirty();
            self.log(&marker);
            return;
        }
        self.push_window(AppKind::Preview, AppState::Preview(preview));
        self.log(&marker);
    }

    /// Open a built-in app, or focus its existing window.
    pub fn open_app(&mut self, kind: AppKind) {
        if let Some(index) = self.window_index_by_kind(kind) {
            let id = self.windows[index].id;
            let unix_secs = self.current_unix();
            let now_ms = self.mono_ms();
            let mut refreshed = false;
            match &mut self.windows[index].state {
                AppState::Files(files) => {
                    if files.cwd != self.home {
                        files.refresh();
                        refreshed = true;
                    }
                }
                AppState::Activity(monitor) => {
                    monitor.refresh();
                    refreshed = true;
                }
                AppState::Calendar(calendar) => {
                    calendar.set_today_unix(unix_secs, false);
                    refreshed = true;
                }
                AppState::Clock(clock_state) => {
                    clock_state.set_unix(unix_secs);
                    clock_state.now_ms = clock_state.now_ms.max(now_ms);
                    refreshed = true;
                }
                _ => {}
            }
            if refreshed {
                self.windows[index].layer_dirty = true;
            }
            self.focus_window(id);
            self.mark_dirty();
            return;
        }
        let state = match kind {
            AppKind::Files => AppState::Files(FilesState::new(self.home.clone())),
            AppKind::Terminal => AppState::Terminal(TerminalState::new_at(self.home.clone())),
            AppKind::Notes => AppState::Notes(NotesState::new_empty_at(
                self.home.join("Documents/Untitled.txt"),
            )),
            AppKind::Calculator => AppState::Calculator(CalculatorState::new()),
            AppKind::Settings => AppState::Settings(SettingsState::default()),
            AppKind::Gallery => AppState::Gallery,
            AppKind::Calendar => {
                let unix_secs = self.current_unix();
                AppState::Calendar(CalendarState::new(unix_secs))
            }
            AppKind::Activity => AppState::Activity(MonitorState::new()),
            AppKind::Installer => AppState::Installer(InstallerState::new(&self.home)),
            AppKind::Reminders => AppState::Reminders(RemindersState::load(&self.home)),
            AppKind::Clock => AppState::Clock(ClockState::new(self.mono_ms(), self.current_unix())),
            AppKind::Preview => AppState::Preview(PreviewState::empty()),
        };
        self.push_window(kind, state);
    }

    // ---------- Settings ----------

    fn change_settings(&mut self, change: SettingsChange) {
        let before = self.settings;
        match change {
            SettingsChange::Theme(preset) => self.settings.theme = preset,
            SettingsChange::Accent(accent) => self.settings.accent = accent,
            SettingsChange::Wallpaper(style) => self.settings.wallpaper = style,
            SettingsChange::ReduceTransparency(value) => self.settings.reduce_transparency = value,
            SettingsChange::ShowDesktopIcons(value) => self.settings.show_desktop_icons = value,
            SettingsChange::ShowDock(value) => self.settings.show_dock = value,
            SettingsChange::ShowHiddenFiles(value) => self.settings.show_hidden_files = value,
            SettingsChange::Brightness(value) => self.settings.brightness = value,
            SettingsChange::NightLight(value) => self.settings.night_light = value,
            SettingsChange::ReduceMotion(value) => self.settings.reduce_motion = value,
            SettingsChange::HighContrast(value) => self.settings.high_contrast = value,
            SettingsChange::LargePointer(value) => self.settings.large_pointer = value,
            SettingsChange::Clock24Hour(value) => self.settings.clock_24h = value,
            SettingsChange::ClockShowDate(value) => self.settings.clock_show_date = value,
        }
        if self.settings == before {
            return;
        }
        self.theme = self.settings.resolved_theme();
        if self.settings.clock_24h != before.clock_24h
            || self.settings.clock_show_date != before.clock_show_date
        {
            self.refresh_clock_label();
        }
        if !self.motion_enabled() {
            self.settle_animations();
        }
        self.persist_settings("RUSTYOS_SETTINGS_SAVED");
    }

    fn persist_settings(&mut self, marker: &str) {
        match crate::app_sandbox::write_text(
            "settings",
            &self.settings_path,
            &self.settings.to_toml(),
        ) {
            Ok(()) => self.log(&format!(
                "{marker} path={} {}",
                self.settings_path.display(),
                settings_log_fields(&self.settings)
            )),
            Err(error) => self.log(&format!("RUSTYOS_SETTINGS_ERROR {error}")),
        }
        self.mark_all_layers_dirty();
    }

    /// Reload settings from disk after a restore and update the live theme,
    /// clock format, and layers.
    fn reload_settings_from_disk(&mut self) {
        self.settings = SessionSettings::load(&self.settings_path);
        self.theme = self.settings.resolved_theme();
        self.refresh_clock_label();
        self.settle_animations();
        self.mark_all_layers_dirty();
    }

    /// Restore only the Appearance page fields and keep all other settings.
    fn reset_appearance(&mut self) {
        let defaults = SessionSettings::default();
        self.settings.theme = defaults.theme;
        self.settings.accent = defaults.accent;
        self.settings.reduce_transparency = defaults.reduce_transparency;
        self.settings.wallpaper = defaults.wallpaper;
        self.theme = self.settings.resolved_theme();
        self.persist_settings("RUSTYOS_SETTINGS_RESET");
    }

    /// Restore the newest local or off-disk reset backup through the real
    /// `rustyos-restore` command while keeping the session sandbox active.
    fn restore_latest_backup(&mut self) {
        let tool = "/bin/rustyos-restore";
        if !std::path::Path::new(tool).exists() {
            self.log(&format!(
                "RUSTYOS_RESTORE_UI status=failed error=\"{tool} is only available inside RustyOS\""
            ));
            return;
        }
        let mut last_error = String::new();
        for args in [&["latest"][..], &["--offdisk", "latest"][..]] {
            let output = std::process::Command::new(tool)
                .args(args)
                .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
                .env("HOME", "/home/rusty")
                .output();
            match output {
                Ok(output) if output.status.success() => {
                    let stdout = String::from_utf8_lossy(&output.stdout)
                        .trim()
                        .replace('\n', " | ");
                    self.reload_settings_from_disk();
                    self.log(&format!(
                        "RUSTYOS_RESTORE_UI status=ok args=\"{}\" output=\"{}\"",
                        args.join(" "),
                        stdout.replace('"', "'")
                    ));
                    return;
                }
                Ok(output) => {
                    last_error = format!(
                        "{}: {}",
                        args.join(" "),
                        String::from_utf8_lossy(&output.stderr).trim()
                    );
                }
                Err(error) => {
                    last_error = format!("{}: {error}", args.join(" "));
                }
            }
        }
        self.log(&format!(
            "RUSTYOS_RESTORE_UI status=failed error=\"{}\"",
            last_error.replace('"', "'")
        ));
    }

    fn reset_settings(&mut self) {
        self.settings = SessionSettings::default();
        self.theme = self.settings.resolved_theme();
        self.refresh_clock_label();
        self.persist_settings("RUSTYOS_SETTINGS_RESET_ALL");
    }

    fn handle_control_center_click(&mut self, cl: &ControlCenterLayout, x: f32, y: f32) {
        for (index, preset) in ThemePreset::ALL.iter().enumerate() {
            if cl.theme_buttons[index].contains(x, y) {
                self.control_center_open = false;
                self.change_settings(SettingsChange::Theme(*preset));
                self.mark_dirty();
                return;
            }
        }
        for (index, accent) in Accent::ALL.iter().enumerate() {
            let (cx, cy) = cl.accent_centers[index];
            let dx = x - cx;
            let dy = y - cy;
            if dx * dx + dy * dy <= 15.0 * 15.0 {
                self.control_center_open = false;
                self.change_settings(SettingsChange::Accent(*accent));
                self.mark_dirty();
                return;
            }
        }
        if cl.reduce_toggle.contains(x, y) {
            let next = !self.settings.reduce_transparency;
            self.control_center_open = false;
            self.change_settings(SettingsChange::ReduceTransparency(next));
            self.mark_dirty();
            return;
        }
        if cl.gallery_button.contains(x, y) {
            self.control_center_open = false;
            self.open_app(AppKind::Gallery);
            self.mark_dirty();
            return;
        }
        if cl.settings_button.contains(x, y) {
            self.control_center_open = false;
            self.open_app(AppKind::Settings);
            self.mark_dirty();
            return;
        }
        if cl.screenshot_button.contains(x, y) {
            self.control_center_open = false;
            self.take_screenshot();
            self.mark_dirty();
        }
    }

    /// Save the clean composed desktop (no cursor or overlay) as a PNG in
    /// `/home/rusty/Pictures` through the `files` helper profile.
    fn take_screenshot(&mut self) -> Option<PathBuf> {
        self.control_center_open = false;
        self.system_menu_open = false;
        self.app_menu_open = false;
        self.launcher_open = false;
        self.about_open = false;
        self.base_dirty = true;
        self.mark_dirty();
        self.compose();
        let dir = self.home.join("Pictures");
        let secs = self.current_unix();
        let mut path = dir.join(format!("Screenshot-{secs}.png"));
        let mut suffix = 2;
        while path.exists() && suffix <= 99 {
            path = dir.join(format!("Screenshot-{secs}-{suffix}.png"));
            suffix += 1;
        }
        let bytes = match self.scene_base.encode_png() {
            Ok(bytes) => bytes,
            Err(error) => {
                self.log(&format!(
                    "RUSTYOS_SCREENSHOT_FAILED error=\"{}\"",
                    error.replace('"', "'")
                ));
                return None;
            }
        };
        match crate::app_sandbox::write_bytes("files", &path, &bytes) {
            Ok(()) => {
                self.log(&format!("RUSTYOS_SCREENSHOT_SAVED path={}", path.display()));
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.push_notification("screenshot", "Screenshot saved", &name);
                Some(path)
            }
            Err(error) => {
                self.log(&format!(
                    "RUSTYOS_SCREENSHOT_FAILED error=\"{}\"",
                    error.replace('"', "'")
                ));
                None
            }
        }
    }

    fn activate_system_menu(&mut self, item: SystemMenuItem) {
        match item {
            SystemMenuItem::About => self.about_open = true,
            SystemMenuItem::Settings => self.open_app(AppKind::Settings),
            SystemMenuItem::Gallery => self.open_app(AppKind::Gallery),
            SystemMenuItem::Lock => {
                self.lock_screen();
                return;
            }
            SystemMenuItem::Restart => self.confirm = Some(ConfirmKind::Restart),
            SystemMenuItem::Shutdown => self.confirm = Some(ConfirmKind::ShutDown),
        }
        self.mark_dirty();
    }

    fn activate_app_menu(&mut self, item: AppMenuItem) {
        let Some(id) = self.focused else {
            return;
        };
        let Some(index) = self.window_index(id) else {
            return;
        };
        match item {
            AppMenuItem::Minimize => self.minimize_window(id),
            AppMenuItem::Zoom => self.toggle_zoom(index),
            AppMenuItem::TileLeft => self.tile_focused(true),
            AppMenuItem::TileRight => self.tile_focused(false),
            AppMenuItem::Fullscreen => self.toggle_fullscreen(index),
            AppMenuItem::Close => self.close_window(id),
        }
    }

    // ---------- App clicks ----------

    fn handle_app_click(&mut self, window_id: u64, x: f32, y: f32) {
        let Some(index) = self.window_index(window_id) else {
            return;
        };
        let content = window_content_rect(self.windows[index].rect);
        let home = self.home.clone();
        let now_ms = self.mono_ms();
        let current_settings = self.settings;
        let mut follow: Option<FollowUp> = None;
        let mut layer_dirty = false;
        let mut file_marker: Option<String> = None;
        let mut file_op: Option<FileOp> = None;
        {
            let window = &mut self.windows[index];
            match &mut window.state {
                AppState::Files(files) => {
                    let fl = files_layout(content);
                    if files.prompt.is_some() {
                        if !fl.prompt.contains(x, y) {
                            files.cancel_prompt();
                            layer_dirty = true;
                        }
                    } else if fl.up.contains(x, y) {
                        files.go_up();
                        layer_dirty = true;
                    } else if fl.home.contains(x, y) {
                        files.open_path(home.clone());
                        layer_dirty = true;
                    } else if fl.documents.contains(x, y) {
                        files.open_path(home.join("Documents"));
                        layer_dirty = true;
                    } else if fl.root.contains(x, y) {
                        files.open_path("/");
                        layer_dirty = true;
                    } else if fl.new_folder.contains(x, y) {
                        let _ = files.create_folder();
                        layer_dirty = true;
                    } else if fl.new_file.contains(x, y) {
                        files.begin_new_file();
                        layer_dirty = true;
                    } else if fl.rename.contains(x, y) {
                        let _ = files.begin_rename();
                        layer_dirty = true;
                    } else if fl.trash.contains(x, y) {
                        if let Ok(name) = files.trash_selected(&home) {
                            file_marker = Some(format!("RUSTYOS_FILE_TRASHED name={name}"));
                        }
                        layer_dirty = true;
                    } else if fl.copy.contains(x, y) {
                        file_op = Some(FileOp::Copy);
                    } else if fl.cut.contains(x, y) {
                        file_op = Some(FileOp::Cut);
                    } else if fl.paste.contains(x, y) {
                        file_op = Some(FileOp::Paste);
                    } else if fl.list.contains(x, y) {
                        let row = ((y - fl.list.y) / fl.row_height).floor() as usize;
                        let visible =
                            files.visible_entry_indices(current_settings.show_hidden_files);
                        let entry_index = visible.get(files.scroll + row).copied();
                        let entry = entry_index.and_then(|i| files.entries.get(i)).cloned();
                        if let Some(entry) = entry {
                            files.selected = Some(entry.name.clone());
                            let path = files.cwd.join(&entry.name);
                            if entry.is_dir {
                                files.open_path(path);
                                layer_dirty = true;
                            } else if is_preview_image_path(&path) {
                                match crate::app_sandbox::read_bytes("files", &path) {
                                    Ok(bytes) => match PreviewState::open(path, &bytes) {
                                        Ok(mut preview) => {
                                            preview.load_slides();
                                            follow = Some(FollowUp::OpenPreview(preview))
                                        }
                                        Err(error) => {
                                            files.status = format!("Cannot preview: {error}");
                                            layer_dirty = true;
                                        }
                                    },
                                    Err(error) => {
                                        files.status = format!("Cannot read image: {error}");
                                        layer_dirty = true;
                                    }
                                }
                            } else {
                                match crate::app_sandbox::read_text("files", &path) {
                                    Ok(text) => follow = Some(FollowUp::OpenNotes(path, text)),
                                    Err(error) => {
                                        files.status = format!("Not a text file ({error})");
                                        layer_dirty = true;
                                    }
                                }
                            }
                        }
                    }
                }
                AppState::Notes(notes) => {
                    let nl = notes_layout(content);
                    if nl.save.contains(x, y) {
                        match notes.save() {
                            Ok(_) => follow = Some(FollowUp::NoteSaved),
                            Err(error) => {
                                notes.status = error;
                                layer_dirty = true;
                            }
                        }
                    }
                }
                AppState::Calculator(calc) => {
                    let cl = calc_layout(content);
                    'buttons: for (row, row_buttons) in cl.buttons.iter().enumerate() {
                        for (col, rect) in row_buttons.iter().enumerate() {
                            if rect.contains(x, y) {
                                if calc.press(CALC_KEYS[row][col]) {
                                    layer_dirty = true;
                                }
                                break 'buttons;
                            }
                        }
                    }
                    if let Some(marker) = calc.take_event() {
                        file_marker = Some(marker);
                    }
                    if cl.history.contains(x, y) {
                        if cl.clear_history.contains(x, y) {
                            if let Some(marker) = calc.clear_history() {
                                file_marker = Some(marker);
                                layer_dirty = true;
                            }
                        } else {
                            for (history_index, row) in cl.history_rows.iter().enumerate() {
                                if row.contains(x, y) {
                                    let entry_index = calc.history_scroll + history_index;
                                    if let Some(marker) = calc.recall_history(entry_index) {
                                        file_marker = Some(marker);
                                        layer_dirty = true;
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
                AppState::Settings(settings_state) => {
                    let sl = settings_layout(content);
                    let mut tab_pressed = false;
                    for (i, page) in SettingsPage::ALL.iter().enumerate() {
                        if sl.tabs[i].contains(x, y) {
                            tab_pressed = true;
                            if settings_state.page != *page {
                                settings_state.page = *page;
                                layer_dirty = true;
                            }
                            break;
                        }
                    }
                    if !tab_pressed {
                        let mut change: Option<SettingsChange> = None;
                        match settings_state.page {
                            SettingsPage::Appearance => {
                                for (i, preset) in ThemePreset::ALL.iter().enumerate() {
                                    if sl.theme_buttons[i].contains(x, y) {
                                        change = Some(SettingsChange::Theme(*preset));
                                    }
                                }
                                if change.is_none() {
                                    for (i, accent) in Accent::ALL.iter().enumerate() {
                                        let (cx, cy) = sl.accent_centers[i];
                                        let dx = x - cx;
                                        let dy = y - cy;
                                        if dx * dx + dy * dy <= 15.0 * 15.0 {
                                            change = Some(SettingsChange::Accent(*accent));
                                            break;
                                        }
                                    }
                                }
                                if change.is_none() && sl.reduce_toggle.contains(x, y) {
                                    change = Some(SettingsChange::ReduceTransparency(
                                        !current_settings.reduce_transparency,
                                    ));
                                }
                                if change.is_none() {
                                    for (i, style) in WallpaperStyle::ALL.iter().enumerate() {
                                        if sl.wallpaper_cards[i].contains(x, y) {
                                            change = Some(SettingsChange::Wallpaper(*style));
                                            break;
                                        }
                                    }
                                }
                                if change.is_none() && sl.about_card.h >= 40.0 {
                                    if sl.reset_button.contains(x, y) {
                                        follow = Some(FollowUp::ResetAppearance);
                                    } else if sl.restore_button.contains(x, y) {
                                        follow = Some(FollowUp::RestoreBackup);
                                    }
                                }
                            }
                            SettingsPage::Desktop => {
                                if sl.show_icons_toggle.contains(x, y) {
                                    change = Some(SettingsChange::ShowDesktopIcons(
                                        !current_settings.show_desktop_icons,
                                    ));
                                } else if sl.show_dock_toggle.contains(x, y) {
                                    change =
                                        Some(SettingsChange::ShowDock(!current_settings.show_dock));
                                } else if sl.show_hidden_toggle.contains(x, y) {
                                    change = Some(SettingsChange::ShowHiddenFiles(
                                        !current_settings.show_hidden_files,
                                    ));
                                }
                            }
                            SettingsPage::Display => {
                                for (i, brightness) in Brightness::ALL.iter().enumerate() {
                                    if sl.brightness_buttons[i].contains(x, y) {
                                        change = Some(SettingsChange::Brightness(*brightness));
                                        break;
                                    }
                                }
                                if change.is_none() && sl.night_light_toggle.contains(x, y) {
                                    change = Some(SettingsChange::NightLight(
                                        !current_settings.night_light,
                                    ));
                                }
                            }
                            SettingsPage::Accessibility => {
                                if sl.reduce_motion_toggle.contains(x, y) {
                                    change = Some(SettingsChange::ReduceMotion(
                                        !current_settings.reduce_motion,
                                    ));
                                } else if sl.high_contrast_toggle.contains(x, y) {
                                    change = Some(SettingsChange::HighContrast(
                                        !current_settings.high_contrast,
                                    ));
                                } else if sl.large_pointer_toggle.contains(x, y) {
                                    change = Some(SettingsChange::LargePointer(
                                        !current_settings.large_pointer,
                                    ));
                                }
                            }
                            SettingsPage::DateTime => {
                                if sl.clock_24h_toggle.contains(x, y) {
                                    change = Some(SettingsChange::Clock24Hour(
                                        !current_settings.clock_24h,
                                    ));
                                } else if sl.clock_show_date_toggle.contains(x, y) {
                                    change = Some(SettingsChange::ClockShowDate(
                                        !current_settings.clock_show_date,
                                    ));
                                }
                            }
                            SettingsPage::System => {
                                if sl.about_card.h >= 40.0 {
                                    if sl.reset_all_button.contains(x, y) {
                                        follow = Some(FollowUp::ResetSettings);
                                    } else if sl.restore_button.contains(x, y) {
                                        follow = Some(FollowUp::RestoreBackup);
                                    }
                                }
                            }
                        }
                        if let Some(change) = change {
                            follow = Some(FollowUp::Settings(change));
                        }
                    }
                }
                AppState::Gallery => {
                    let cards = gallery_layout(content);
                    for (i, style) in WallpaperStyle::ALL.iter().enumerate() {
                        if cards[i].contains(x, y) {
                            follow = Some(FollowUp::Settings(SettingsChange::Wallpaper(*style)));
                            break;
                        }
                    }
                }
                AppState::Calendar(calendar) => {
                    let cl = calendar_layout(content);
                    if cl.prev.contains(x, y) {
                        calendar.go_month(-1);
                        layer_dirty = true;
                    } else if cl.next.contains(x, y) {
                        calendar.go_month(1);
                        layer_dirty = true;
                    } else if cl.today.contains(x, y) {
                        calendar.go_today();
                        layer_dirty = true;
                    } else {
                        let grid = calendar.month_grid();
                        'days: for (row, week) in cl.cells.iter().enumerate() {
                            for (col, cell) in week.iter().enumerate() {
                                if cell.contains(x, y) {
                                    if let Some(Some(day)) = grid.get(row * 7 + col) {
                                        calendar.select_day(*day);
                                        layer_dirty = true;
                                    }
                                    break 'days;
                                }
                            }
                        }
                    }
                }
                AppState::Activity(monitor) => {
                    let ml = monitor_layout(content);
                    if ml.refresh.contains(x, y) {
                        monitor.refresh();
                        layer_dirty = true;
                    }
                }
                AppState::Installer(installer) => {
                    let il = installer_layout(content);
                    if il.refresh.contains(x, y) {
                        installer.refresh_action(&home);
                        file_marker = Some("RUSTYOS_INSTALLER action=refresh".to_string());
                        layer_dirty = true;
                    } else {
                        let mut tab_clicked = false;
                        for (i, tab) in InstallerTab::ALL.iter().enumerate() {
                            if il.tabs[i].contains(x, y) {
                                installer.set_tab(*tab);
                                layer_dirty = true;
                                tab_clicked = true;
                                break;
                            }
                        }
                        if !tab_clicked {
                            if il.list.contains(x, y) {
                                let visible = il.visible_rows();
                                let row = (((y - (il.list.y + 4.0)) / il.row_height)
                                    .floor()
                                    .max(0.0) as usize)
                                    .min(visible.saturating_sub(1));
                                let index = installer.scroll + row;
                                if index < installer.row_count() {
                                    match installer.tab {
                                        InstallerTab::Available => {
                                            if let Some(probe) = installer.packages.get(index) {
                                                installer.select_package(probe.path.clone());
                                            }
                                        }
                                        InstallerTab::Installed => {
                                            if let Some(app) = installer.installed.get(index) {
                                                installer.select_installed(app.id.clone());
                                            }
                                        }
                                        InstallerTab::Runtimes => {}
                                    }
                                    layer_dirty = true;
                                }
                            } else if il.primary.contains(x, y) {
                                file_marker = Some(match installer.tab {
                                    InstallerTab::Available => installer.install_selected(&home),
                                    InstallerTab::Installed => installer.run_selected(&home),
                                    InstallerTab::Runtimes => {
                                        installer.refresh_action(&home);
                                        "RUSTYOS_INSTALLER action=refresh".to_string()
                                    }
                                });
                                layer_dirty = true;
                            } else if installer.tab == InstallerTab::Installed
                                && il.secondary.contains(x, y)
                            {
                                file_marker = installer.remove_selected(&home);
                                layer_dirty = true;
                            }
                        }
                    }
                }
                AppState::Reminders(reminders) => {
                    let rl = reminders_layout(content);
                    if rl.add.contains(x, y) {
                        if let Some(marker) = reminders.submit_input() {
                            file_marker = Some(marker);
                        }
                        layer_dirty = true;
                    } else if rl.list.contains(x, y) {
                        let visible = rl.visible_rows();
                        let row = (((y - (rl.list.y + 4.0)) / rl.row_height).floor().max(0.0)
                            as usize)
                            .min(visible.saturating_sub(1));
                        let index = reminders.scroll + row;
                        if index < reminders.items.len() {
                            let marker = if rl.delete_rect(row).contains(x, y) {
                                reminders.delete(index)
                            } else {
                                reminders.toggle(index)
                            };
                            reminders.clamp_scroll(visible);
                            if let Some(marker) = marker {
                                file_marker = Some(marker);
                            }
                            layer_dirty = true;
                        }
                    }
                }
                AppState::Clock(clock_state) => {
                    let layout = clock_layout(content);
                    let marker = if layout.stopwatch_toggle.contains(x, y) {
                        Some(clock_state.toggle_stopwatch(now_ms))
                    } else if layout.stopwatch_reset.contains(x, y) {
                        Some(clock_state.reset_stopwatch(now_ms))
                    } else if layout.timer_toggle.contains(x, y) {
                        Some(clock_state.toggle_timer(now_ms))
                    } else if layout.timer_reset.contains(x, y) {
                        Some(clock_state.reset_timer(now_ms))
                    } else if layout.timer_minus.contains(x, y) {
                        clock_state.adjust_timer(-1, now_ms)
                    } else if layout.timer_plus.contains(x, y) {
                        clock_state.adjust_timer(1, now_ms)
                    } else {
                        None
                    };
                    if let Some(marker) = marker {
                        file_marker = Some(marker);
                        layer_dirty = true;
                    }
                }
                AppState::Preview(preview) => {
                    let layout = preview_layout(content);
                    let marker = if layout.zoom_out.contains(x, y) {
                        preview.zoom_out()
                    } else if layout.zoom_in.contains(x, y) {
                        preview.zoom_in()
                    } else if layout.fit.contains(x, y) {
                        preview.reset_zoom()
                    } else if layout.rotate.contains(x, y) {
                        preview.rotate_cw()
                    } else if layout.slideshow.contains(x, y) {
                        preview.toggle_slideshow(now_ms)
                    } else {
                        None
                    };
                    if let Some(marker) = marker {
                        file_marker = Some(marker);
                        layer_dirty = true;
                    }
                }
                AppState::Terminal(_) => {}
            }
        }
        if let Some(op) = file_op {
            if let Some(marker) = self.files_clipboard_op(index, op) {
                file_marker = Some(marker);
            }
            layer_dirty = true;
        }
        if layer_dirty {
            if let Some(window) = self.windows.get_mut(index) {
                window.layer_dirty = true;
            }
            self.mark_dirty();
        }
        if let Some(marker) = file_marker {
            self.log(&marker);
        }
        match follow {
            Some(FollowUp::OpenNotes(path, text)) => self.open_file_notes_window(path, text),
            Some(FollowUp::OpenPreview(preview)) => self.open_preview_window(preview),
            Some(FollowUp::NoteSaved) => {
                let mut saved_path: Option<PathBuf> = None;
                if let Some(window) = self.windows.get_mut(index) {
                    if let AppState::Notes(notes) = &window.state {
                        let label = notes.file_label();
                        window.title = format!("Notes - {label}");
                        saved_path = notes.path.clone();
                    }
                    window.layer_dirty = true;
                    window.chrome_dirty = true;
                }
                self.mark_dirty();
                if let Some(path) = saved_path {
                    self.log(&format!("RUSTYOS_NOTE_SAVED path={}", path.display()));
                }
            }
            Some(FollowUp::Settings(change)) => self.change_settings(change),
            Some(FollowUp::ResetAppearance) => self.reset_appearance(),
            Some(FollowUp::ResetSettings) => self.reset_settings(),
            Some(FollowUp::RestoreBackup) => self.restore_latest_backup(),
            None => {}
        }
    }

    // ---------- Pointer handling ----------

    fn set_pointer(&mut self, x: f32, y: f32) {
        let max_x = self.width.saturating_sub(1) as f32;
        let max_y = self.height.saturating_sub(1) as f32;
        let nx = x.clamp(0.0, max_x);
        let ny = y.clamp(0.0, max_y);
        let moved = (nx - self.pointer.0).abs() > 0.01 || (ny - self.pointer.1).abs() > 0.01;
        self.pointer = (nx, ny);
        if moved {
            self.dirty = true;
        }
        if let Some(drag) = self.drag.take() {
            self.apply_drag(drag, nx, ny);
        }
        self.update_hover();
    }

    fn apply_drag(&mut self, drag: DragState, x: f32, y: f32) {
        match drag {
            DragState::Move {
                window_id,
                grab_dx,
                grab_dy,
            } => {
                let Some(index) = self.window_index(window_id) else {
                    return;
                };
                let ws = workspace_rect(self.width, self.height);
                let window = &mut self.windows[index];
                let max_x = (ws.right() - window.rect.w).max(ws.x);
                let max_y = (ws.bottom() - window.rect.h).max(ws.y);
                window.rect.x = (x - grab_dx).round().clamp(ws.x, max_x);
                window.rect.y = (y - grab_dy).round().clamp(ws.y, max_y);
                window.motion_from = None;
                window.motion_t = 1.0;
                window.motion_layer = None;
                // The cached layer stores its origin. Integer moves reuse the
                // cached chrome shape and only recompose app content.
                window.layer_dirty = true;
                self.mark_dirty();
                self.drag = Some(DragState::Move {
                    window_id,
                    grab_dx,
                    grab_dy,
                });
            }
            DragState::Resize {
                window_id,
                start_rect,
                start_pointer,
            } => {
                let Some(index) = self.window_index(window_id) else {
                    return;
                };
                let ws = workspace_rect(self.width, self.height);
                let dx = x - start_pointer.0;
                let dy = y - start_pointer.1;
                let window = &mut self.windows[index];
                let max_w = (ws.right() - window.rect.x).max(window.min_size.0);
                let max_h = (ws.bottom() - window.rect.y).max(window.min_size.1);
                window.rect.w = (start_rect.w + dx).clamp(window.min_size.0, max_w);
                window.rect.h = (start_rect.h + dy).clamp(window.min_size.1, max_h);
                window.motion_from = None;
                window.motion_t = 1.0;
                window.motion_layer = None;
                window.layer_dirty = true;
                window.chrome_dirty = true;
                self.mark_dirty();
                self.drag = Some(DragState::Resize {
                    window_id,
                    start_rect,
                    start_pointer,
                });
            }
        }
    }

    fn update_hover(&mut self) {
        let (x, y) = self.pointer;
        let overlay_open = self.about_open
            || self.launcher_open
            || self.system_menu_open
            || self.app_menu_open
            || self.control_center_open
            || self.notifications_open
            || self.confirm.is_some();
        let new_dock_hover = if overlay_open || !self.settings.show_dock {
            None
        } else {
            dock_layout(self.width, self.height).hit(x, y)
        };
        if new_dock_hover != self.dock_hover {
            self.dock_hover = new_dock_hover;
            self.dock_magnify = if new_dock_hover.is_some() {
                if self.motion_enabled() {
                    0.0
                } else {
                    1.0
                }
            } else {
                0.0
            };
            self.dock_dirty = true;
            self.mark_dirty();
        }
        let mut hover_changed = false;
        if self.system_menu_open {
            let (_, items) = system_menu_layout();
            let hit = items
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                .map(|(item, _)| *item);
            if hit != self.hover_system {
                self.hover_system = hit;
                hover_changed = true;
            }
        }
        if self.app_menu_open {
            let (_, items) = app_menu_layout(self.app_menu_anchor);
            let hit = items
                .iter()
                .find(|(_, rect)| rect.contains(x, y))
                .map(|(item, _)| *item);
            if hit != self.hover_app {
                self.hover_app = hit;
                hover_changed = true;
            }
        }
        if hover_changed {
            self.mark_dirty();
        }
    }

    fn pointer_press(&mut self, x: f32, y: f32) -> Option<DesktopAction> {
        let (px, py) = (
            x.clamp(0.0, self.width as f32 - 1.0),
            y.clamp(0.0, self.height as f32 - 1.0),
        );
        self.pointer = (px, py);
        self.pointer_pressed = true;
        self.dirty = true;
        if self.alt_switcher_until.take().is_some() {
            self.mark_dirty();
        }

        if let Some(kind) = self.confirm {
            let cl: ConfirmLayout = render::confirm_dialog_rects(self.width, self.height);
            if cl.cancel.contains(px, py) {
                self.confirm = None;
                self.mark_dirty();
                return None;
            }
            if cl.confirm.contains(px, py) {
                self.confirm = None;
                self.mark_dirty();
                return Some(match kind {
                    ConfirmKind::Restart => {
                        self.log("RUSTYOS_REBOOT_CONFIRMED");
                        DesktopAction::Reboot
                    }
                    ConfirmKind::ShutDown => {
                        self.log("RUSTYOS_POWEROFF_CONFIRMED");
                        DesktopAction::PowerOff
                    }
                });
            }
            return None;
        }
        if self.about_open {
            let (panel, close) = render::about_dialog_rects(self.width, self.height);
            if close.contains(px, py) || !panel.contains(px, py) {
                self.about_open = false;
                self.mark_dirty();
            }
            return None;
        }
        if self.launcher_open {
            let ll = launcher_layout(self.width, self.height);
            let mut chosen: Option<LauncherResult> = None;
            if self.launcher_query.trim().is_empty() {
                let apps = filter_apps("");
                for (i, app) in apps.iter().take(ll.tiles.len()).enumerate() {
                    if ll.tiles[i].contains(px, py) {
                        chosen = Some(LauncherResult::App(*app));
                        break;
                    }
                }
            } else {
                let capacity = ll.result_capacity();
                for (i, result) in self.launcher_results.iter().take(capacity).enumerate() {
                    if ll.result_row(i).contains(px, py) {
                        chosen = Some(result.clone());
                        break;
                    }
                }
            }
            if let Some(result) = chosen {
                self.launcher_open = false;
                self.launcher_query.clear();
                self.launcher_results.clear();
                self.activate_launcher_result(result);
                self.mark_dirty();
            } else if !ll.panel.contains(px, py) {
                self.launcher_open = false;
                self.launcher_query.clear();
                self.launcher_results.clear();
                self.mark_dirty();
            }
            return None;
        }
        if self.system_menu_open {
            let (_, items) = system_menu_layout();
            let hit = items
                .iter()
                .find(|(_, rect)| rect.contains(px, py))
                .map(|(item, _)| *item);
            self.system_menu_open = false;
            self.hover_system = None;
            self.mark_dirty();
            if let Some(item) = hit {
                self.activate_system_menu(item);
            }
            return None;
        }
        if self.app_menu_open {
            let (_, items) = app_menu_layout(self.app_menu_anchor);
            let hit = items
                .iter()
                .find(|(_, rect)| rect.contains(px, py))
                .map(|(item, _)| *item);
            self.app_menu_open = false;
            self.hover_app = None;
            self.mark_dirty();
            if let Some(item) = hit {
                self.activate_app_menu(item);
            }
            return None;
        }
        if self.control_center_open {
            let cl = control_center_layout(self.width);
            if cl.panel.contains(px, py) {
                self.handle_control_center_click(&cl, px, py);
            } else {
                self.control_center_open = false;
                self.mark_dirty();
            }
            self.update_hover();
            return None;
        }
        if self.notifications_open {
            let nl = notifications_layout(self.width);
            if nl.panel.contains(px, py) {
                if nl.dnd_toggle.contains(px, py) {
                    self.do_not_disturb = !self.do_not_disturb;
                    self.log(&format!(
                        "RUSTYOS_NOTIFICATIONS_DND enabled={}",
                        self.do_not_disturb
                    ));
                } else if nl.clear.contains(px, py) && !self.notifications.is_empty() {
                    self.notifications.clear();
                    self.log("RUSTYOS_NOTIFICATIONS_CLEARED");
                }
            } else {
                self.notifications_open = false;
            }
            self.update_hover();
            self.mark_dirty();
            return None;
        }

        // Menu bar.
        let active = self.active_app_label();
        let mb = menu_bar_layout(self.width, &self.fonts, &active, &self.clock);
        if let Some(hit) = mb.hit(px, py) {
            match hit {
                MenuBarHit::System => {
                    self.system_menu_open = true;
                    self.hover_system = None;
                }
                MenuBarHit::App => {
                    if self.focused_index().is_some() {
                        self.app_menu_anchor = mb.app;
                        self.app_menu_open = true;
                        self.hover_app = None;
                    }
                }
                MenuBarHit::Search => {
                    self.launcher_open = true;
                    self.launcher_query.clear();
                    self.rebuild_launcher_results();
                    self.log("RUSTYOS_LAUNCHER_OPEN");
                }
                MenuBarHit::Control => {
                    self.control_center_open = true;
                }
                MenuBarHit::Clock => {
                    self.notifications_open = true;
                    self.log("RUSTYOS_NOTIFICATIONS_OPEN shown=true");
                }
            }
            self.update_hover();
            self.mark_dirty();
            return None;
        }

        // Dock.
        if self.settings.show_dock {
            let dock = dock_layout(self.width, self.height);
            if let Some(index) = dock.hit(px, py) {
                if index < DOCK_APP_COUNT {
                    self.open_app(AppKind::ALL[index]);
                } else {
                    self.open_trash();
                }
                self.update_hover();
                return None;
            }
        }

        // Windows, topmost first.
        let ids: Vec<u64> = self
            .windows
            .iter()
            .rev()
            .filter(|window| !window.minimized)
            .map(|window| window.id)
            .collect();
        for id in ids {
            let Some(index) = self.window_index(id) else {
                continue;
            };
            let rect = self.windows[index].rect;
            if !rect.contains(px, py) {
                continue;
            }
            self.focus_window(id);
            let index = self.window_index(id)?;
            let rect = self.windows[index].rect;
            if let Some(control) = window_control_at(rect, px, py) {
                match control {
                    WindowControl::Close => self.close_window(id),
                    WindowControl::Minimize => self.minimize_window(id),
                    WindowControl::Zoom => self.toggle_zoom(index),
                }
                return None;
            }
            if resize_grip_rect(rect).contains(px, py) {
                self.drag = Some(DragState::Resize {
                    window_id: id,
                    start_rect: rect,
                    start_pointer: (px, py),
                });
                return None;
            }
            if py <= rect.y + WINDOW_TOOLBAR_H {
                self.drag = Some(DragState::Move {
                    window_id: id,
                    grab_dx: px - rect.x,
                    grab_dy: py - rect.y,
                });
                return None;
            }
            self.handle_app_click(id, px, py);
            return None;
        }

        // Desktop icons (below windows in z-order).
        if self.settings.show_desktop_icons {
            for (action, rect) in desktop_icon_rects() {
                if rect.contains(px, py) {
                    match action {
                        DesktopIconAction::Home => self.open_files_at(self.home.clone()),
                        DesktopIconAction::Documents => {
                            self.open_files_at(self.home.join("Documents"))
                        }
                        DesktopIconAction::Trash => self.open_trash(),
                    }
                    self.update_hover();
                    return None;
                }
            }
        }

        // Empty desktop click: clear focus.
        self.clear_focus();
        self.mark_dirty();
        None
    }

    fn pointer_release(&mut self) -> Option<DesktopAction> {
        self.pointer_pressed = false;
        self.drag = None;
        self.dirty = true;
        None
    }

    // ---------- Keyboard handling ----------

    fn handle_key(&mut self, key: Key, mods: Modifiers) -> Option<DesktopAction> {
        if !(key == Key::Tab && mods.alt && !mods.ctrl) && self.alt_switcher_until.take().is_some()
        {
            self.mark_dirty();
        }
        if let Some(kind) = self.confirm {
            match key {
                Key::Escape => {
                    self.confirm = None;
                    self.mark_dirty();
                    return None;
                }
                Key::Enter => {
                    self.confirm = None;
                    self.mark_dirty();
                    return Some(match kind {
                        ConfirmKind::Restart => {
                            self.log("RUSTYOS_REBOOT_CONFIRMED");
                            DesktopAction::Reboot
                        }
                        ConfirmKind::ShutDown => {
                            self.log("RUSTYOS_POWEROFF_CONFIRMED");
                            DesktopAction::PowerOff
                        }
                    });
                }
                _ => return None,
            }
        }
        if self.about_open {
            if matches!(key, Key::Escape | Key::Enter) {
                self.about_open = false;
                self.mark_dirty();
            }
            return None;
        }
        if self.system_menu_open
            || self.app_menu_open
            || self.control_center_open
            || self.notifications_open
        {
            if key == Key::Escape {
                self.system_menu_open = false;
                self.app_menu_open = false;
                self.control_center_open = false;
                self.notifications_open = false;
                self.hover_system = None;
                self.hover_app = None;
                self.mark_dirty();
            }
            return None;
        }
        if self.launcher_open {
            match key {
                Key::Escape => {
                    self.launcher_open = false;
                    self.launcher_query.clear();
                    self.launcher_results.clear();
                    self.mark_dirty();
                }
                Key::Backspace => {
                    if self.launcher_query.pop().is_some() {
                        self.rebuild_launcher_results();
                        self.mark_dirty();
                    } else {
                        self.launcher_open = false;
                        self.launcher_results.clear();
                        self.mark_dirty();
                    }
                }
                Key::Enter => {
                    if let Some(result) = self.launcher_results.first().cloned() {
                        self.launcher_open = false;
                        self.launcher_query.clear();
                        self.launcher_results.clear();
                        self.activate_launcher_result(result);
                        self.mark_dirty();
                    }
                }
                Key::Char(ch)
                    if !mods.ctrl && !mods.alt && self.launcher_query.chars().count() < 40 =>
                {
                    self.launcher_query.push(ch);
                    self.rebuild_launcher_results();
                    self.mark_dirty();
                }
                _ => {}
            }
            return None;
        }

        // Alt+Tab (and Shift+Alt+Tab) cycles through open windows.
        if key == Key::Tab && mods.alt && !mods.ctrl {
            self.switch_window(mods.shift);
            self.alt_switcher_until = Some(self.mono_ms() + 1500);
            self.mark_dirty();
            return None;
        }

        let index = self.focused_index()?;
        if self.windows[index].minimized {
            return None;
        }
        if mods.ctrl && !mods.alt {
            if let Key::Char(ch) = key {
                let files_ready = matches!(&self.windows[index].state, AppState::Files(files) if files.prompt.is_none());
                if files_ready {
                    let op = match ch.to_ascii_lowercase() {
                        'c' => Some(FileOp::Copy),
                        'x' => Some(FileOp::Cut),
                        'v' => Some(FileOp::Paste),
                        _ => None,
                    };
                    if let Some(op) = op {
                        if let Some(marker) = self.files_clipboard_op(index, op) {
                            self.log(&marker);
                        }
                        self.windows[index].layer_dirty = true;
                        self.mark_dirty();
                        return None;
                    }
                }
            }
        }
        let mut layer_dirty = false;
        let mut terminal_marker: Option<String> = None;
        let mut note_marker: Option<String> = None;
        let mut file_marker: Option<String> = None;
        let mut next_clipboard: Option<String> = None;
        let clipboard = self.clipboard.clone();
        {
            let window = &mut self.windows[index];
            match &mut window.state {
                AppState::Terminal(terminal) => match key {
                    Key::Char(ch) if mods.ctrl && (ch == 'c' || ch == 'C') => {
                        terminal
                            .lines
                            .push(format!("{}{}^C", terminal.prompt(), terminal.input));
                        terminal.input.clear();
                        layer_dirty = true;
                    }
                    Key::Char(ch) if mods.ctrl && (ch == 'l' || ch == 'L') => {
                        terminal.lines.clear();
                        layer_dirty = true;
                    }
                    Key::Char(ch) if mods.ctrl && (ch == 'v' || ch == 'V') => {
                        for ch in clipboard.chars() {
                            if terminal.input.chars().count() >= 240 {
                                break;
                            }
                            let ch = if ch == '\n' || ch == '\r' || ch == '\t' {
                                ' '
                            } else {
                                ch
                            };
                            if !ch.is_control() {
                                terminal.input.push(ch);
                                layer_dirty = true;
                            }
                        }
                    }
                    Key::Char(ch) if !mods.ctrl && !mods.alt => {
                        if !ch.is_control() && terminal.input.chars().count() < 240 {
                            terminal.input.push(ch);
                            layer_dirty = true;
                        }
                    }
                    Key::Backspace => {
                        if terminal.input.pop().is_some() {
                            layer_dirty = true;
                        }
                    }
                    Key::Up => {
                        if terminal.history_prev() {
                            layer_dirty = true;
                        }
                    }
                    Key::Down => {
                        if terminal.history_next() {
                            layer_dirty = true;
                        }
                    }
                    Key::Enter => {
                        if let Some((command, code)) = terminal.submit_input() {
                            let code_text = code
                                .map(|value| value.to_string())
                                .unwrap_or_else(|| "signal".to_string());
                            terminal_marker = Some(format!(
                                "RUSTYOS_TERMINAL_EXIT code={} cmd={:?}",
                                code_text, command
                            ));
                        }
                        layer_dirty = true;
                    }
                    _ => {}
                },
                AppState::Notes(notes) => {
                    let mut changed = true;
                    match key {
                        Key::Char(ch) if mods.ctrl && (ch == 's' || ch == 'S') => {
                            match notes.save() {
                                Ok(path) => {
                                    note_marker =
                                        Some(format!("RUSTYOS_NOTE_SAVED path={}", path.display()));
                                }
                                Err(error) => {
                                    notes.status = error;
                                    changed = true;
                                }
                            }
                        }
                        Key::Char(ch) if mods.ctrl && (ch == 'a' || ch == 'A') => {
                            notes.select_all_text();
                            changed = true;
                        }
                        Key::Char(ch) if mods.ctrl && (ch == 'c' || ch == 'C') => {
                            if let Some(text) = notes.copy_selection() {
                                next_clipboard = Some(text);
                                notes.status = "Copied".to_string();
                                changed = true;
                            } else {
                                changed = false;
                            }
                        }
                        Key::Char(ch) if mods.ctrl && (ch == 'x' || ch == 'X') => {
                            if let Some(text) = notes.cut_selection() {
                                next_clipboard = Some(text);
                                notes.status = "Cut".to_string();
                                changed = true;
                            } else {
                                changed = false;
                            }
                        }
                        Key::Char(ch) if mods.ctrl && (ch == 'v' || ch == 'V') => {
                            if clipboard.is_empty() {
                                changed = false;
                            } else {
                                notes.paste_text(&clipboard);
                                changed = true;
                            }
                        }
                        Key::Char(ch) if !mods.ctrl && !mods.alt => {
                            if ch == '\n' {
                                notes.insert_char('\n');
                            } else if !ch.is_control() {
                                notes.insert_char(ch);
                            } else {
                                changed = false;
                            }
                        }
                        Key::Enter => notes.insert_char('\n'),
                        Key::Tab => notes.insert_tab(),
                        Key::Backspace => changed = notes.backspace(),
                        Key::Delete => changed = notes.delete(),
                        Key::Left => {
                            notes.move_left();
                            changed = true;
                        }
                        Key::Right => {
                            notes.move_right();
                            changed = true;
                        }
                        Key::Home => {
                            notes.move_home();
                            changed = true;
                        }
                        Key::End => {
                            notes.move_end();
                            changed = true;
                        }
                        _ => changed = false,
                    }
                    if changed {
                        layer_dirty = true;
                    }
                }
                AppState::Calculator(calc) => {
                    let changed = if mods.ctrl && matches!(key, Key::Char('c' | 'C')) {
                        let text = calc.display();
                        next_clipboard = Some(text.clone());
                        file_marker =
                            Some(format!("RUSTYOS_CLIPBOARD_COPY app=calculator text={text}"));
                        true
                    } else {
                        match key {
                            Key::Char(ch) if !mods.ctrl && !mods.alt => calc.press(&ch.to_string()),
                            Key::Enter => calc.press("="),
                            Key::Backspace | Key::Delete => calc.press("DEL"),
                            Key::Escape => calc.press("AC"),
                            _ => false,
                        }
                    };
                    if changed {
                        layer_dirty = true;
                    }
                    if let Some(marker) = calc.take_event() {
                        file_marker = Some(marker);
                    }
                }
                AppState::Files(files) => {
                    if let Some(prompt) = &files.prompt {
                        let action = prompt.action;
                        match key {
                            Key::Enter => match files.confirm_prompt() {
                                Ok(Some(name)) => {
                                    let op = match action {
                                        FilesPromptAction::NewFile => "new-file",
                                        FilesPromptAction::Rename => "rename",
                                    };
                                    file_marker =
                                        Some(format!("RUSTYOS_FILE_NAME_OK op={op} name={name}"));
                                    layer_dirty = true;
                                }
                                Ok(None) => {}
                                Err(_) => {
                                    layer_dirty = true;
                                }
                            },
                            Key::Escape => {
                                files.cancel_prompt();
                                layer_dirty = true;
                            }
                            Key::Backspace | Key::Delete => {
                                files.prompt_backspace();
                                layer_dirty = true;
                            }
                            Key::Char(ch) if !mods.ctrl && !mods.alt && !ch.is_control() => {
                                files.prompt_push_char(ch);
                                layer_dirty = true;
                            }
                            _ => {}
                        }
                    } else if key == Key::Backspace {
                        files.go_up();
                        layer_dirty = true;
                    }
                }
                AppState::Reminders(reminders) => {
                    let mut changed = false;
                    match key {
                        Key::Enter => {
                            if let Some(marker) = reminders.submit_input() {
                                file_marker = Some(marker);
                            }
                            changed = true;
                        }
                        Key::Escape => changed = reminders.clear_input(),
                        Key::Backspace => changed = reminders.backspace(),
                        Key::Char(ch) if mods.ctrl && (ch == 'v' || ch == 'V') => {
                            changed = reminders.paste_text(&clipboard);
                        }
                        Key::Char(ch) if !mods.ctrl && !mods.alt && !ch.is_control() => {
                            changed = reminders.push_input(ch);
                        }
                        _ => {}
                    }
                    if changed {
                        layer_dirty = true;
                    }
                }
                AppState::Settings(_)
                | AppState::Gallery
                | AppState::Calendar(_)
                | AppState::Activity(_)
                | AppState::Installer(_)
                | AppState::Clock(_)
                | AppState::Preview(_) => {}
            }
        }
        if let Some(text) = next_clipboard {
            self.clipboard = text;
        }
        if layer_dirty {
            self.windows[index].layer_dirty = true;
            self.mark_dirty();
        }
        if let Some(marker) = file_marker {
            self.log(&marker);
        }
        if let Some(marker) = terminal_marker {
            self.log(&marker);
        }
        if let Some(marker) = note_marker {
            if let Some(window) = self.windows.get_mut(index) {
                if let AppState::Notes(notes) = &window.state {
                    let label = notes.file_label();
                    window.title = format!("Notes - {label}");
                    window.layer_dirty = true;
                    window.chrome_dirty = true;
                }
            }
            self.log(&marker);
            self.mark_dirty();
        }
        None
    }

    // ---------- Input entry point ----------

    /// Handle one high-level input event from evdev or the scripted self-test.
    pub fn handle_input(&mut self, input: DesktopInput) -> Option<DesktopAction> {
        if self.locked {
            if let DesktopInput::Key { key, mods } = input {
                self.handle_lock_key(key, mods);
            }
            return None;
        }
        let action = match input {
            DesktopInput::PointerAbs { x, y } => {
                self.set_pointer(
                    x.clamp(0.0, 1.0) * (self.width.saturating_sub(1)) as f32,
                    y.clamp(0.0, 1.0) * (self.height.saturating_sub(1)) as f32,
                );
                None
            }
            DesktopInput::PointerRel { dx, dy } => {
                let (x, y) = self.pointer;
                self.set_pointer(x + dx, y + dy);
                None
            }
            DesktopInput::PointerButton { button, pressed } => {
                let (x, y) = self.pointer;
                if button == MouseButton::Left {
                    if pressed {
                        self.pointer_press(x, y)
                    } else {
                        self.pointer_release()
                    }
                } else if pressed && button == MouseButton::Right {
                    // Right click closes transient UI; it never triggers destructive actions.
                    self.system_menu_open = false;
                    self.app_menu_open = false;
                    self.control_center_open = false;
                    self.notifications_open = false;
                    self.mark_dirty();
                    None
                } else {
                    None
                }
            }
            DesktopInput::Wheel { delta } => {
                self.handle_wheel(delta);
                None
            }
            DesktopInput::Key { key, mods } => self.handle_key(key, mods),
        };
        self.sync_overlay_animation();
        action
    }

    fn handle_wheel(&mut self, delta: i32) {
        if delta == 0
            || self.about_open
            || self.launcher_open
            || self.system_menu_open
            || self.app_menu_open
            || self.control_center_open
            || self.notifications_open
            || self.confirm.is_some()
        {
            return;
        }
        let (x, y) = self.pointer;
        let ids: Vec<u64> = self
            .windows
            .iter()
            .rev()
            .filter(|window| !window.minimized)
            .map(|window| window.id)
            .collect();
        for id in ids {
            let Some(index) = self.window_index(id) else {
                continue;
            };
            let rect = self.windows[index].rect;
            if !rect.contains(x, y) {
                continue;
            }
            let content = window_content_rect(rect);
            let show_hidden = self.settings.show_hidden_files;
            let window = &mut self.windows[index];
            if let AppState::Files(files) = &mut window.state {
                let fl = files_layout(content);
                if fl.list.contains(x, y) {
                    let capacity = fl.row_capacity();
                    let visible_count = files.visible_entry_indices(show_hidden).len();
                    let max_scroll = visible_count.saturating_sub(capacity);
                    let new_scroll = if delta > 0 {
                        files.scroll.saturating_sub(delta.unsigned_abs() as usize)
                    } else {
                        (files.scroll + delta.unsigned_abs() as usize).min(max_scroll)
                    };
                    if new_scroll != files.scroll {
                        files.scroll = new_scroll;
                        window.layer_dirty = true;
                        self.mark_dirty();
                    }
                }
            } else if let AppState::Installer(installer) = &mut window.state {
                let il = installer_layout(content);
                if il.list.contains(x, y) {
                    let max_scroll = installer.row_count().saturating_sub(il.visible_rows());
                    let new_scroll = if delta > 0 {
                        installer
                            .scroll
                            .saturating_sub(delta.unsigned_abs() as usize)
                    } else {
                        (installer.scroll + delta.unsigned_abs() as usize).min(max_scroll)
                    };
                    if new_scroll != installer.scroll {
                        installer.scroll = new_scroll;
                        window.layer_dirty = true;
                        self.mark_dirty();
                    }
                }
            } else if let AppState::Calculator(calc) = &mut window.state {
                let cl = calc_layout(content);
                if cl.history.contains(x, y) && calc.scroll_history(delta, CALC_HISTORY_VISIBLE) {
                    window.layer_dirty = true;
                    self.mark_dirty();
                }
            } else if let AppState::Reminders(reminders) = &mut window.state {
                let rl = reminders_layout(content);
                if rl.list.contains(x, y) && reminders.scroll_by(delta, rl.visible_rows()) {
                    window.layer_dirty = true;
                    self.mark_dirty();
                }
            }
            return;
        }
    }

    // ---------- Frame composition ----------

    fn cursor_rect(&self) -> Option<(u32, u32, u32, u32)> {
        if self.locked || self.width == 0 || self.height == 0 {
            return None;
        }
        let press_scale = if self.pointer_pressed && !self.theme.reduce_motion {
            0.88
        } else {
            1.0
        };
        let scale = press_scale
            * if self.settings.large_pointer {
                1.4
            } else {
                1.0
            };
        let pad = 10.0;
        let x0 = (self.pointer.0 - pad).floor().max(0.0) as u32;
        let y0 = (self.pointer.1 - pad).floor().max(0.0) as u32;
        let x1 = (self.pointer.0 + 13.4 * scale + pad)
            .ceil()
            .min(self.width as f32) as u32;
        let y1 = (self.pointer.1 + 21.0 * scale + pad)
            .ceil()
            .min(self.height as f32) as u32;
        if x0 >= x1 || y0 >= y1 {
            None
        } else {
            Some((x0, y0, x1 - x0, y1 - y0))
        }
    }

    fn union_damage(
        a: Option<(u32, u32, u32, u32)>,
        b: Option<(u32, u32, u32, u32)>,
        width: u32,
        height: u32,
    ) -> (u32, u32, u32, u32) {
        match (a, b) {
            (Some(a), Some(b)) => {
                let x0 = a.0.min(b.0);
                let y0 = a.1.min(b.1);
                let x1 = (a.0 + a.2).max(b.0 + b.2).min(width);
                let y1 = (a.1 + a.3).max(b.1 + b.3).min(height);
                (x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => (0, 0, width, height),
        }
    }

    /// Compose and return the scene without exposing the damage rectangle.
    pub fn frame(&mut self) -> &Canvas {
        self.compose();
        &self.scene
    }

    /// Compose and return the scene together with the pixel rectangle that
    /// changed since the previous frame.
    pub fn frame_with_damage(&mut self) -> (&Canvas, (u32, u32, u32, u32)) {
        self.compose();
        (&self.scene, self.last_damage)
    }

    /// Compose the current frame into the scene canvas. Layers are re-rendered
    /// only when their content changed; plain mouse motion restores the old
    /// cursor area from the cached desktop and draws only the new cursor.
    fn compose(&mut self) {
        if self.background_dirty {
            self.background = render::render_desktop_background(
                self.width,
                self.height,
                &self.settings,
                &self.theme,
                &self.fonts,
            );
            self.background_dirty = false;
        }
        if !self.locked && !self.base_dirty {
            let old = self.cursor_bounds;
            if let Some((x, y, w, h)) = old {
                self.scene.copy_region_from(&self.scene_base, x, y, w, h);
            }
            render::draw_cursor(
                &mut self.scene,
                self.pointer.0,
                self.pointer.1,
                self.pointer_pressed,
                &self.theme,
                self.settings.large_pointer,
            );
            let new = self.cursor_rect();
            self.cursor_bounds = new;
            self.last_damage = Self::union_damage(old, new, self.width, self.height);
            self.dirty = false;
            return;
        }
        if self.locked {
            self.scene_base.copy_from_canvas(&self.background);
            render::draw_lock_screen(
                &mut self.scene_base,
                self.width,
                self.height,
                self.lock_input.chars().count(),
                self.lock_error,
                &self.theme,
                &self.fonts,
            );
            render::draw_display_filters(
                &mut self.scene_base,
                self.width,
                self.height,
                &self.settings,
            );
            self.scene.copy_from_canvas(&self.scene_base);
            self.cursor_bounds = None;
            self.last_damage = (0, 0, self.width, self.height);
            self.base_dirty = false;
            self.dirty = false;
            return;
        }
        if self.menubar_dirty {
            let active = self.active_app_label();
            self.menubar_layer = render::render_menubar_layer(
                self.width,
                &self.fonts,
                &active,
                &self.clock,
                &self.theme,
            );
            self.menubar_dirty = false;
        }
        if self.dock_dirty {
            let animating = self.dock_bounce.is_some()
                || (self.dock_hover.is_some() && self.dock_magnify < 0.999);
            let slot = self.dock_hover.map(|index| index + 1).unwrap_or(0);
            let cached = if animating {
                None
            } else {
                self.dock_cache[slot].clone()
            };
            if let Some(layer) = cached {
                self.dock_layer = layer;
            } else {
                let running = self.running_apps();
                let (layer, origin_y) = render::render_dock_layer(
                    self.width,
                    self.height,
                    &self.fonts,
                    &running,
                    self.dock_hover,
                    self.dock_magnify,
                    self.dock_bounce,
                    &self.theme,
                );
                self.dock_layer = layer;
                self.dock_origin_y = origin_y;
                if !animating {
                    self.dock_cache[slot] = Some(self.dock_layer.clone());
                }
            }
            self.dock_dirty = false;
        }
        for index in 0..self.windows.len() {
            if self.windows[index].minimized {
                continue;
            }
            if self.windows[index].motion_layer.is_some() && self.windows[index].motion_t < 1.0 {
                // Keep the frozen layer; the blit below scales it to the new
                // rectangle until the motion tick settles and marks it dirty.
                continue;
            }
            let needs_layer =
                self.windows[index].layer.is_none() || self.windows[index].layer_dirty;
            if !needs_layer {
                continue;
            }
            let needs_chrome = {
                let window = &self.windows[index];
                window.chrome_dirty
                    || match &window.chrome {
                        Some(chrome) => !chrome.matches_rect(window.rect),
                        None => true,
                    }
            };
            if needs_chrome {
                let chrome = {
                    let window = &self.windows[index];
                    let view = WindowView {
                        id: window.id,
                        title: &window.title,
                        app: window.kind,
                        rect: window.rect,
                        focused: self.focused == Some(window.id),
                        state: &window.state,
                    };
                    render_window_chrome(
                        &view,
                        &self.settings,
                        &self.theme,
                        &self.fonts,
                        self.width,
                        self.height,
                    )
                };
                self.windows[index].chrome = Some(chrome);
                self.windows[index].chrome_dirty = false;
            }
            let layer = {
                let window = &self.windows[index];
                let view = WindowView {
                    id: window.id,
                    title: &window.title,
                    app: window.kind,
                    rect: window.rect,
                    focused: self.focused == Some(window.id),
                    state: &window.state,
                };
                window
                    .chrome
                    .as_ref()
                    .map(|chrome| {
                        compose_window_layer(
                            chrome,
                            &view,
                            &self.settings,
                            &self.theme,
                            &self.fonts,
                            self.width,
                            self.height,
                        )
                    })
                    .expect("window chrome is cached")
            };
            self.windows[index].layer = Some(layer);
            self.windows[index].layer_dirty = false;
        }

        self.scene_base.copy_from_canvas(&self.background);
        self.scene_base.blit_layer(&self.menubar_layer, 0, 0);
        let motion_on = self.motion_enabled();
        for window in &self.windows {
            if window.minimized {
                continue;
            }
            if let Some(motion_layer) = &window.motion_layer {
                if window.motion_t < 1.0 {
                    let from = window.motion_from.unwrap_or(window.rect);
                    let eased = ease_out(window.motion_t);
                    let rect = lerp_rect(from, window.rect, eased);
                    let margin = WINDOW_SHADOW_MARGIN;
                    let dest = RectF::new(
                        rect.x - margin,
                        rect.y - margin,
                        rect.w + margin * 2.0,
                        rect.h + margin * 2.0,
                    );
                    let sx = dest.w / motion_layer.canvas.width() as f32;
                    let sy = dest.h / motion_layer.canvas.height() as f32;
                    self.scene_base.blit_layer_scaled(
                        &motion_layer.canvas,
                        (0.0, 0.0),
                        (dest.x, dest.y),
                        sx,
                        sy,
                        1.0,
                    );
                    continue;
                }
            }
            if let Some(layer) = &window.layer {
                if motion_on && window.open_t < 1.0 {
                    let t = window.open_t;
                    let scale = 0.92 + 0.08 * ease_out_back(t);
                    let offset_y = (1.0 - ease_out(t)) * 16.0;
                    let alpha = ease_out((t * 1.35).min(1.0));
                    let src_center = (
                        layer.canvas.width() as f32 * 0.5,
                        layer.canvas.height() as f32 * 0.5,
                    );
                    let dst_center = (window.rect.center_x(), window.rect.center_y() + offset_y);
                    self.scene_base.blit_layer_scaled(
                        &layer.canvas,
                        src_center,
                        dst_center,
                        scale,
                        scale,
                        alpha,
                    );
                } else {
                    self.scene_base
                        .blit_layer(&layer.canvas, layer.origin_x, layer.origin_y);
                }
            }
        }
        for ghost in &self.ghosts {
            let t = ghost.progress;
            let eased = ease_out(t);
            let center_x =
                ghost.start_center.0 + (ghost.target_center.0 - ghost.start_center.0) * eased;
            let center_y =
                ghost.start_center.1 + (ghost.target_center.1 - ghost.start_center.1) * eased;
            let scale = 1.0 + (ghost.end_scale - 1.0) * eased;
            let alpha = 1.0 - ease_out(t);
            if alpha > 0.01 {
                self.scene_base.blit_layer_scaled(
                    &ghost.layer,
                    ghost.src_center,
                    (center_x, center_y),
                    scale,
                    scale,
                    alpha,
                );
            }
        }
        if self.settings.show_dock {
            self.scene_base
                .blit_layer(&self.dock_layer, 0, self.dock_origin_y);
        }

        let alt_tab_entries: Vec<(String, String, bool)> = if self.alt_switcher_until.is_some() {
            self.windows
                .iter()
                .rev()
                .filter(|window| !window.minimized)
                .take(8)
                .map(|window| {
                    (
                        window.title.clone(),
                        window.kind.short_name().to_string(),
                        Some(window.id) == self.focused,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        if self.overlay_kind() != OverlayKind::None || !alt_tab_entries.is_empty() {
            let draw_current = |target: &mut Canvas| {
                draw_overlays(
                    target,
                    self.width,
                    self.height,
                    self.confirm,
                    self.about_open,
                    self.system_menu_open,
                    self.hover_system,
                    self.app_menu_open,
                    self.app_menu_anchor,
                    self.hover_app,
                    self.control_center_open,
                    self.notifications_open,
                    &self.notifications,
                    self.do_not_disturb,
                    if alt_tab_entries.is_empty() {
                        None
                    } else {
                        Some(alt_tab_entries.as_slice())
                    },
                    self.launcher_open,
                    &self.launcher_query,
                    &self.launcher_results,
                    &self.settings,
                    &self.theme,
                    &self.fonts,
                );
            };
            if motion_on && self.overlay_t < 0.999 {
                let mut layer = Canvas::new_layer(self.width, self.height);
                draw_current(&mut layer);
                let (anchor_x, anchor_y) = self.overlay_anchor();
                let scale = 0.94 + 0.06 * ease_out_back(self.overlay_t);
                let alpha = ease_out((self.overlay_t * 1.35).min(1.0));
                let slide = (1.0 - ease_out(self.overlay_t)) * 6.0;
                self.scene_base.blit_layer_scaled(
                    &layer,
                    (anchor_x, anchor_y),
                    (anchor_x, anchor_y + slide),
                    scale,
                    scale,
                    alpha,
                );
            } else {
                draw_current(&mut self.scene_base);
            }
        }
        render::draw_display_filters(
            &mut self.scene_base,
            self.width,
            self.height,
            &self.settings,
        );
        self.scene.copy_from_canvas(&self.scene_base);
        render::draw_cursor(
            &mut self.scene,
            self.pointer.0,
            self.pointer.1,
            self.pointer_pressed,
            &self.theme,
            self.settings.large_pointer,
        );
        self.cursor_bounds = self.cursor_rect();
        self.last_damage = (0, 0, self.width, self.height);
        self.base_dirty = false;
        self.dirty = false;
    }

    /// True when something changed since the last composed frame.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Pixel rectangle `(x, y, width, height)` changed by the last frame.
    pub fn last_damage(&self) -> (u32, u32, u32, u32) {
        self.last_damage
    }

    // ---------- Scripted self-test ----------

    fn synthetic_click(&mut self, x: f32, y: f32) -> Option<DesktopAction> {
        let nx = (x / self.width as f32).clamp(0.0, 1.0);
        let ny = (y / self.height as f32).clamp(0.0, 1.0);
        let _ = self.handle_input(DesktopInput::PointerAbs { x: nx, y: ny });
        let _ = self.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: true,
        });
        self.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: false,
        })
    }

    fn synthetic_key(&mut self, key: Key, mods: Modifiers) -> Option<DesktopAction> {
        self.handle_input(DesktopInput::Key { key, mods })
    }

    fn synthetic_type(&mut self, text: &str) {
        let none = Modifiers::default();
        for ch in text.chars() {
            let _ = self.synthetic_key(Key::Char(ch), none);
        }
    }

    /// Click the Files row whose visible label is `name`.
    fn synthetic_click_files_row(&mut self, name: &str) -> bool {
        let Some(rect) = self.window_rect_by_kind(AppKind::Files) else {
            return false;
        };
        let fl = files_layout(window_content_rect(rect));
        let show_hidden = self.settings.show_hidden_files;
        let row = self.windows.iter().find_map(|window| match &window.state {
            AppState::Files(files) => files
                .visible_entry_indices(show_hidden)
                .iter()
                .position(|&index| {
                    files
                        .entries
                        .get(index)
                        .is_some_and(|entry| entry.name == name)
                })
                .map(|row| row.saturating_sub(files.scroll)),
            _ => None,
        });
        let Some(row) = row else {
            return false;
        };
        self.synthetic_click(
            fl.list.x + 60.0,
            fl.list.y + row as f32 * fl.row_height + fl.row_height * 0.5,
        );
        true
    }

    fn window_rect_by_kind(&self, kind: AppKind) -> Option<RectF> {
        self.windows
            .iter()
            .find(|window| window.kind == kind)
            .map(|window| window.rect)
    }

    /// Screen rectangle of the open window for `kind`, if any.
    pub fn window_rect_of(&self, kind: AppKind) -> Option<RectF> {
        self.window_rect_by_kind(kind)
    }

    /// Menu bar geometry for the current clock and active app label.
    pub fn menu_bar(&self) -> MenuBarLayout {
        menu_bar_layout(
            self.width,
            &self.fonts,
            &self.active_app_label(),
            &self.clock,
        )
    }

    /// Simulate a full left click at a screen position (host preview/tests).
    pub fn click(&mut self, x: f32, y: f32) {
        let _ = self.synthetic_click(x, y);
    }

    /// Simulate typing text through the normal key path (host preview).
    pub fn type_text(&mut self, text: &str) {
        self.synthetic_type(text);
    }

    /// Simulate one key press (host preview).
    pub fn press_key(&mut self, key: Key) {
        let _ = self.synthetic_key(key, Modifiers::default());
    }

    /// Run a deterministic desktop flow using the same input paths as real
    /// devices: open apps from the Dock, type in Terminal/Notes/Calculator,
    /// click Settings and Gallery controls, and verify real state/files.
    pub fn run_self_test(&mut self) -> (DesktopAction, bool) {
        self.log("RUSTYOS_SELFTEST_START");
        let mut passed = 0u32;
        let mut total = 0u32;

        // 1. Terminal: open from Dock and run a real shell command.
        total += 1;
        let dock = dock_layout(self.width, self.height);
        let (tx, ty) = dock_icon_center(&dock, AppKind::Terminal.dock_index());
        self.synthetic_click(tx, ty);
        self.synthetic_type("echo SELFTEST-$((6*7))");
        let _ = self.synthetic_key(Key::Enter, Modifiers::default());
        let terminal_ok = self.windows.iter().any(|window| {
            matches!(&window.state, AppState::Terminal(terminal) if terminal.lines.iter().any(|line| line.contains("SELFTEST-42")))
        });
        self.log(&format!("RUSTYOS_SELFTEST_TERMINAL ok={terminal_ok}"));
        if terminal_ok {
            passed += 1;
        }

        // 2. Notes: open, type, and save with Ctrl+S.
        total += 1;
        let (nx, ny) = dock_icon_center(&dock, AppKind::Notes.dock_index());
        self.synthetic_click(nx, ny);
        self.synthetic_type("RustyOS desktop self test");
        let _ = self.synthetic_key(
            Key::Char('s'),
            Modifiers {
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        let note_path = self.home.join("Documents/Untitled.txt");
        let note_ok = fs::read_to_string(&note_path)
            .map(|text| text == "RustyOS desktop self test")
            .unwrap_or(false);
        self.log(&format!("RUSTYOS_SELFTEST_NOTES ok={note_ok}"));
        if note_ok {
            passed += 1;
        }

        // 3. Calculator: open from Dock, type 6*7 and Enter, and check history.
        total += 1;
        let (cx, cy) = dock_icon_center(&dock, AppKind::Calculator.dock_index());
        self.synthetic_click(cx, cy);
        self.synthetic_type("6*7");
        let _ = self.synthetic_key(Key::Enter, Modifiers::default());
        let calc_ok = self.windows.iter().any(|window| {
            matches!(
                &window.state,
                AppState::Calculator(calc)
                    if calc.display() == "42"
                        && calc.history.first().is_some_and(|entry| {
                            entry.expr == "6*7" && entry.result == "42"
                        })
            )
        });
        self.log(&format!("RUSTYOS_SELFTEST_CALC ok={calc_ok}"));
        if calc_ok {
            passed += 1;
        }

        // 4. Settings: open from Dock and click "Light Glass".
        total += 1;
        let (sx, sy) = dock_icon_center(&dock, AppKind::Settings.dock_index());
        self.synthetic_click(sx, sy);
        if let Some(rect) = self.window_rect_by_kind(AppKind::Settings) {
            let button = settings_layout(window_content_rect(rect)).theme_buttons[1];
            self.synthetic_click(button.center_x(), button.center_y());
        }
        let settings_text = fs::read_to_string(&self.settings_path).unwrap_or_default();
        let settings_ok =
            self.settings.theme == ThemePreset::LightGlass && settings_text.contains("light-glass");
        self.log(&format!("RUSTYOS_SELFTEST_SETTINGS ok={settings_ok}"));
        if settings_ok {
            passed += 1;
        }

        // 5. Settings reset: click Reset Appearance and verify defaults return.
        total += 1;
        if let Some(rect) = self.window_rect_by_kind(AppKind::Settings) {
            let reset = settings_layout(window_content_rect(rect)).reset_button;
            self.synthetic_click(reset.center_x(), reset.center_y());
        }
        let reset_text = fs::read_to_string(&self.settings_path).unwrap_or_default();
        let reset_ok = self.settings == SessionSettings::default()
            && reset_text.contains("theme = \"dark-glass\"")
            && reset_text.contains("accent = \"blue\"")
            && reset_text.contains("wallpaper = \"aurora\"")
            && reset_text.contains("reduce_transparency = false");
        self.log(&format!("RUSTYOS_SELFTEST_RESET ok={reset_ok}"));
        if reset_ok {
            passed += 1;
        }

        // 6. Gallery: open from Dock and click the Tide wallpaper card.
        total += 1;
        let (gx, gy) = dock_icon_center(&dock, AppKind::Gallery.dock_index());
        self.synthetic_click(gx, gy);
        if let Some(rect) = self.window_rect_by_kind(AppKind::Gallery) {
            let card = gallery_layout(window_content_rect(rect))[2];
            self.synthetic_click(card.center_x(), card.center_y());
        }
        let gallery_ok = self.settings.wallpaper == WallpaperStyle::Tide
            && fs::read_to_string(&self.settings_path)
                .map(|text| text.contains("tide"))
                .unwrap_or(false);
        self.log(&format!("RUSTYOS_SELFTEST_GALLERY ok={gallery_ok}"));
        if gallery_ok {
            passed += 1;
        }

        // 7. Files: open from Dock and check entries are listed.
        total += 1;
        let (fx, fy) = dock_icon_center(&dock, AppKind::Files.dock_index());
        self.synthetic_click(fx, fy);
        let files_ok = self.windows.iter().any(|window| {
            matches!(&window.state, AppState::Files(files) if files.entries.iter().any(|entry| entry.name == "Documents"))
        });
        self.log(&format!("RUSTYOS_SELFTEST_FILES ok={files_ok}"));
        if files_ok {
            passed += 1;
        }

        // 8. Files operations: create, rename, and move a file to Trash via UI.
        total += 1;
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.new_file.center_x(), fl.new_file.center_y());
            self.synthetic_type("selftest.txt");
            let _ = self.synthetic_key(Key::Enter, Modifiers::default());
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.rename.center_x(), fl.rename.center_y());
            self.synthetic_type("renamed.txt");
            let _ = self.synthetic_key(Key::Enter, Modifiers::default());
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.trash.center_x(), fl.trash.center_y());
        }
        let trash_path = self.home.join(".local/share/Trash/files/renamed.txt");
        let fileops_ok = trash_path.exists() && !self.home.join("renamed.txt").exists();
        self.log(&format!("RUSTYOS_SELFTEST_FILEOPS ok={fileops_ok}"));
        if fileops_ok {
            passed += 1;
        }

        // 9. Calendar: open from Dock and advance one month with the arrow.
        total += 1;
        let (cal_x, cal_y) = dock_icon_center(&dock, AppKind::Calendar.dock_index());
        self.synthetic_click(cal_x, cal_y);
        let mut calendar_ok = false;
        if let Some(rect) = self.window_rect_by_kind(AppKind::Calendar) {
            let before = self.windows.iter().find_map(|window| match &window.state {
                AppState::Calendar(calendar) => Some((calendar.view_year, calendar.view_month)),
                _ => None,
            });
            let cl = calendar_layout(window_content_rect(rect));
            self.synthetic_click(cl.next.center_x(), cl.next.center_y());
            let after = self.windows.iter().find_map(|window| match &window.state {
                AppState::Calendar(calendar) => Some((calendar.view_year, calendar.view_month)),
                _ => None,
            });
            if let (Some((year, month)), Some((new_year, new_month))) = (before, after) {
                calendar_ok = (new_year, new_month) == clock::shift_month(year, month, 1);
            }
        }
        self.log(&format!("RUSTYOS_SELFTEST_CALENDAR ok={calendar_ok}"));
        if calendar_ok {
            passed += 1;
        }

        // 10. Activity Monitor: open and refresh the /proc sample.
        total += 1;
        let (act_x, act_y) = dock_icon_center(&dock, AppKind::Activity.dock_index());
        self.synthetic_click(act_x, act_y);
        let mut activity_ok = false;
        if let Some(rect) = self.window_rect_by_kind(AppKind::Activity) {
            let ml = monitor_layout(window_content_rect(rect));
            self.synthetic_click(ml.refresh.center_x(), ml.refresh.center_y());
            activity_ok = self.windows.iter().any(|window| match &window.state {
                AppState::Activity(monitor) => {
                    monitor.refresh_count >= 2
                        && (!cfg!(target_os = "linux")
                            || (monitor.sample.available && monitor.sample.mem_total_kb > 0))
                }
                _ => false,
            });
        }
        self.log(&format!("RUSTYOS_SELFTEST_ACTIVITY ok={activity_ok}"));
        if activity_ok {
            passed += 1;
        }

        // 11. Reminders: add and complete a reminder, saved through its profile.
        total += 1;
        let (rem_x, rem_y) = dock_icon_center(&dock, AppKind::Reminders.dock_index());
        self.synthetic_click(rem_x, rem_y);
        self.synthetic_type("Self test reminder");
        let _ = self.synthetic_key(Key::Enter, Modifiers::default());
        if let Some(rect) = self.window_rect_by_kind(AppKind::Reminders) {
            let rl = reminders_layout(window_content_rect(rect));
            let row = rl.row_rect(0);
            self.synthetic_click(row.center_x(), row.center_y());
        }
        let reminders_text =
            fs::read_to_string(self.home.join(crate::apps::REMINDERS_RELATIVE_PATH))
                .unwrap_or_default();
        let reminders_ok = reminders_text.contains("[x] Self test reminder");
        self.log(&format!("RUSTYOS_SELFTEST_REMINDERS ok={reminders_ok}"));
        if reminders_ok {
            passed += 1;
        }

        // 12. Screenshot: save the clean desktop from the Control Center.
        total += 1;
        let mb = self.menu_bar();
        self.synthetic_click(mb.control.center_x(), mb.control.center_y());
        let cc = control_center_layout(self.width);
        self.synthetic_click(
            cc.screenshot_button.center_x(),
            cc.screenshot_button.center_y(),
        );
        let pictures = self.home.join("Pictures");
        let screenshot_path = fs::read_dir(&pictures).ok().and_then(|entries| {
            entries.flatten().map(|entry| entry.path()).find(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().starts_with("Screenshot-"))
                    .unwrap_or(false)
            })
        });
        let base_checksum = self.scene_base.checksum();
        let screenshot_ok = screenshot_path
            .and_then(|path| fs::read(&path).ok().map(|bytes| (path, bytes)))
            .is_some_and(|(path, bytes)| {
                bytes.starts_with(&[0x89, b'P', b'N', b'G'])
                    && glass_render::Canvas::load_png(&path).is_ok_and(|canvas| {
                        canvas.width() == self.width
                            && canvas.height() == self.height
                            && canvas.checksum() == base_checksum
                    })
            });
        self.log(&format!("RUSTYOS_SELFTEST_SCREENSHOT ok={screenshot_ok}"));
        if screenshot_ok {
            passed += 1;
        }

        // 13. Clock: start and pause the stopwatch, then adjust and start the timer.
        total += 1;
        let (clock_x, clock_y) = dock_icon_center(&dock, AppKind::Clock.dock_index());
        self.synthetic_click(clock_x, clock_y);
        let mut clock_ok = false;
        if let Some(rect) = self.window_rect_by_kind(AppKind::Clock) {
            let cl = clock_layout(window_content_rect(rect));
            self.synthetic_click(
                cl.stopwatch_toggle.center_x(),
                cl.stopwatch_toggle.center_y(),
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
            self.tick_live();
            self.synthetic_click(
                cl.stopwatch_toggle.center_x(),
                cl.stopwatch_toggle.center_y(),
            );
            self.synthetic_click(cl.timer_plus.center_x(), cl.timer_plus.center_y());
            self.synthetic_click(cl.timer_toggle.center_x(), cl.timer_toggle.center_y());
            clock_ok = self.windows.iter().any(|window| match &window.state {
                AppState::Clock(clock_state) => {
                    !clock_state.stopwatch.running
                        && clock_state.stopwatch_elapsed_ms() > 0
                        && clock_state.timer.duration_secs() == 360
                        && clock_state.timer.running
                }
                _ => false,
            });
        }
        self.log(&format!("RUSTYOS_SELFTEST_CLOCK ok={clock_ok}"));
        if clock_ok {
            passed += 1;
        }
        if let Some(rect) = self.window_rect_by_kind(AppKind::Clock) {
            let cl = clock_layout(window_content_rect(rect));
            self.synthetic_click(cl.timer_reset.center_x(), cl.timer_reset.center_y());
            self.synthetic_click(cl.stopwatch_reset.center_x(), cl.stopwatch_reset.center_y());
        }

        // 14. Preview: write a PNG, open it in Preview, and step the zoom.
        total += 1;
        let preview_path = self.home.join("Pictures/SelfTest.png");
        let png_bytes = Canvas::new(64, 40, design_tokens::Color::hex(0x3B8CFF))
            .encode_png()
            .unwrap_or_default();
        let wrote_png = crate::app_sandbox::write_bytes("files", &preview_path, &png_bytes).is_ok();
        let preview_ok = match PreviewState::open(preview_path, &png_bytes) {
            Ok(preview) if preview.dimensions() == Some((64, 40)) => {
                self.open_preview_window(preview);
                let zoomed = if let Some(rect) = self.window_rect_by_kind(AppKind::Preview) {
                    let pl = preview_layout(window_content_rect(rect));
                    self.synthetic_click(pl.zoom_in.center_x(), pl.zoom_in.center_y());
                    self.windows.iter().any(|window| {
                        matches!(&window.state, AppState::Preview(preview) if preview.zoom_label() == "100%")
                    })
                } else {
                    false
                };
                wrote_png && zoomed
            }
            Ok(_) => false,
            Err(error) => {
                self.log(&format!("RUSTYOS_PREVIEW_FAILED error=\"{error}\""));
                false
            }
        };
        self.log(&format!("RUSTYOS_SELFTEST_PREVIEW ok={preview_ok}"));
        if preview_ok {
            passed += 1;
        }

        // 15. Preview polish: create a second image, rotate, and run the slideshow.
        total += 1;
        let preview_path2 = self.home.join("Pictures/SelfTest2.png");
        let second_png = Canvas::new(20, 30, design_tokens::Color::hex(0xFF8A3D))
            .encode_png()
            .unwrap_or_default();
        let wrote_second =
            crate::app_sandbox::write_bytes("files", &preview_path2, &second_png).is_ok();
        let previous_preview_name = self.windows.iter().find_map(|window| match &window.state {
            AppState::Preview(preview) => Some(preview.file_name.clone()),
            _ => None,
        });
        if let Some(rect) = self.window_rect_by_kind(AppKind::Preview) {
            for window in &mut self.windows {
                if let AppState::Preview(preview) = &mut window.state {
                    preview.load_slides();
                }
            }
            let pl = preview_layout(window_content_rect(rect));
            self.synthetic_click(pl.rotate.center_x(), pl.rotate.center_y());
            self.synthetic_click(pl.slideshow.center_x(), pl.slideshow.center_y());
        }
        let mut preview_polish_ok = false;
        if wrote_second {
            let mut rotated = false;
            let mut started = false;
            for window in &mut self.windows {
                if let AppState::Preview(preview) = &mut window.state {
                    rotated = preview.rotation == 90 && preview.slides.len() >= 2;
                    started = preview.slideshow && preview.can_slideshow();
                    if started {
                        let next = preview
                            .slide_started_ms
                            .saturating_add(crate::apps::PREVIEW_SLIDE_MS);
                        let _ = preview.tick_slideshow(next);
                    }
                }
            }
            let slid = self.windows.iter().any(|window| match &window.state {
                AppState::Preview(preview) => {
                    previous_preview_name.as_deref() != Some(preview.file_name.as_str())
                        && preview.rotation == 0
                }
                _ => false,
            });
            for window in &mut self.windows {
                if let AppState::Preview(preview) = &mut window.state {
                    preview.slideshow = false;
                }
            }
            preview_polish_ok = rotated && started && slid;
        }
        self.log(&format!(
            "RUSTYOS_SELFTEST_PREVIEW_POLISH ok={preview_polish_ok}"
        ));
        if preview_polish_ok {
            passed += 1;
        }

        // 16. Files clipboard: copy and cut through the footer buttons, paste into a folder.
        total += 1;
        let (fx, fy) = dock_icon_center(&dock, AppKind::Files.dock_index());
        self.synthetic_click(fx, fy);
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.new_file.center_x(), fl.new_file.center_y());
            self.synthetic_type("copy-src.txt");
            let _ = self.synthetic_key(Key::Enter, Modifiers::default());
        }
        let created_copy_src = self.home.join("copy-src.txt").exists();
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.copy.center_x(), fl.copy.center_y());
        }
        let copied = self
            .file_clipboard
            .as_ref()
            .is_some_and(|entry| !entry.cut && entry.source.ends_with("copy-src.txt"));
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.new_folder.center_x(), fl.new_folder.center_y());
        }
        let made_folder = self.home.join("New Folder").is_dir();
        let entered = self.synthetic_click_files_row("New Folder");
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.paste.center_x(), fl.paste.center_y());
        }
        let copy_pasted = self.home.join("New Folder/copy-src.txt").exists()
            && self.home.join("copy-src.txt").exists();
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.up.center_x(), fl.up.center_y());
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.new_file.center_x(), fl.new_file.center_y());
            self.synthetic_type("cut-src.txt");
            let _ = self.synthetic_key(Key::Enter, Modifiers::default());
        }
        let created_cut_src = self.home.join("cut-src.txt").exists();
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.cut.center_x(), fl.cut.center_y());
        }
        let cut_copied = self.file_clipboard.as_ref().is_some_and(|entry| entry.cut);
        let entered_again = self.synthetic_click_files_row("New Folder");
        if let Some(rect) = self.window_rect_by_kind(AppKind::Files) {
            let fl = files_layout(window_content_rect(rect));
            self.synthetic_click(fl.paste.center_x(), fl.paste.center_y());
        }
        let cut_pasted = !self.home.join("cut-src.txt").exists()
            && self.home.join("New Folder/cut-src.txt").exists();
        let files_clipboard_ok = created_copy_src
            && copied
            && made_folder
            && entered
            && copy_pasted
            && created_cut_src
            && cut_copied
            && entered_again
            && cut_pasted;
        self.log(&format!(
            "RUSTYOS_SELFTEST_FILES_CLIPBOARD ok={files_clipboard_ok}"
        ));
        if files_clipboard_ok {
            passed += 1;
        }

        // 17. Notifications: screenshot entry, Do Not Disturb, Clear, and close.
        total += 1;
        let mb = self.menu_bar();
        self.synthetic_click(mb.clock.center_x(), mb.clock.center_y());
        let mut notifications_ok = self.notifications_open
            && self
                .notifications
                .iter()
                .any(|entry| entry.title == "Screenshot saved");
        let nl = notifications_layout(self.width);
        self.synthetic_click(nl.dnd_toggle.center_x(), nl.dnd_toggle.center_y());
        let dnd_on = self.do_not_disturb;
        let before = self.notifications.len();
        let _ = self.take_screenshot();
        let suppressed = self.notifications.len() == before;
        let nl = notifications_layout(self.width);
        self.synthetic_click(nl.clear.center_x(), nl.clear.center_y());
        let cleared = self.notifications.is_empty();
        let nl = notifications_layout(self.width);
        self.synthetic_click(nl.dnd_toggle.center_x(), nl.dnd_toggle.center_y());
        let dnd_off = !self.do_not_disturb;
        let _ = self.synthetic_key(Key::Escape, Modifiers::default());
        notifications_ok = notifications_ok && dnd_on && suppressed && cleared && dnd_off;
        self.log(&format!(
            "RUSTYOS_SELFTEST_NOTIFICATIONS ok={notifications_ok}"
        ));
        if notifications_ok {
            passed += 1;
        }

        // 18. Launcher global search: a Settings page and a home file.
        total += 1;
        let mb = self.menu_bar();
        self.synthetic_click(mb.search.center_x(), mb.search.center_y());
        self.synthetic_type("display");
        let found_setting = self
            .launcher_results
            .iter()
            .any(|result| matches!(result, LauncherResult::Setting(SettingsPage::Display)));
        let _ = self.synthetic_key(Key::Escape, Modifiers::default());
        let mb = self.menu_bar();
        self.synthetic_click(mb.search.center_x(), mb.search.center_y());
        self.synthetic_type("untitled");
        let found_file = self.launcher_results.iter().any(|result| {
            matches!(result, LauncherResult::File(path) if path.ends_with("Documents/Untitled.txt"))
        });
        let _ = self.synthetic_key(Key::Escape, Modifiers::default());
        let search_ok = found_setting && found_file && !self.launcher_open;
        self.log(&format!("RUSTYOS_SELFTEST_SEARCH ok={search_ok}"));
        if search_ok {
            passed += 1;
        }

        // 19. Clipboard, Full Screen, and the Alt+Tab switcher overlay.
        total += 1;
        let ctrl = Modifiers {
            ctrl: true,
            shift: false,
            alt: false,
        };
        let alt = Modifiers {
            ctrl: false,
            shift: false,
            alt: true,
        };
        let (cx, cy) = dock_icon_center(&dock, AppKind::Calculator.dock_index());
        self.synthetic_click(cx, cy);
        let _ = self.synthetic_key(Key::Char('c'), ctrl);
        let copied_display = self.clipboard == "42";
        for window in &mut self.windows {
            if let AppState::Reminders(reminders) = &mut window.state {
                reminders.input.clear();
            }
        }
        let (rx, ry) = dock_icon_center(&dock, AppKind::Reminders.dock_index());
        self.synthetic_click(rx, ry);
        let _ = self.synthetic_key(Key::Char('v'), ctrl);
        let pasted_clipboard = self.windows.iter().any(|window| match &window.state {
            AppState::Reminders(reminders) => reminders.input == "42",
            _ => false,
        });
        for window in &mut self.windows {
            if let AppState::Reminders(reminders) = &mut window.state {
                reminders.input.clear();
            }
        }
        let before_rect = self.window_rect_by_kind(AppKind::Reminders);
        let mb = self.menu_bar();
        self.synthetic_click(mb.app.center_x(), mb.app.center_y());
        let (_, items) = app_menu_layout(mb.app);
        if let Some((_, fullscreen)) = items
            .iter()
            .find(|(item, _)| *item == AppMenuItem::Fullscreen)
        {
            self.synthetic_click(fullscreen.center_x(), fullscreen.center_y());
        }
        let ws = workspace_rect(self.width, self.height);
        let full_ok = self
            .window_rect_by_kind(AppKind::Reminders)
            .is_some_and(|rect| {
                (rect.x - ws.x).abs() < 0.5
                    && (rect.y - ws.y).abs() < 0.5
                    && (rect.w - ws.w).abs() < 0.5
                    && (rect.h - ws.h).abs() < 0.5
            });
        let mb = self.menu_bar();
        self.synthetic_click(mb.app.center_x(), mb.app.center_y());
        let (_, items) = app_menu_layout(mb.app);
        if let Some((_, fullscreen)) = items
            .iter()
            .find(|(item, _)| *item == AppMenuItem::Fullscreen)
        {
            self.synthetic_click(fullscreen.center_x(), fullscreen.center_y());
        }
        let restored_ok = match (before_rect, self.window_rect_by_kind(AppKind::Reminders)) {
            (Some(before), Some(restored)) => {
                (before.x - restored.x).abs() < 0.5 && (before.w - restored.w).abs() < 0.5
            }
            _ => false,
        };
        let _ = self.synthetic_key(Key::Tab, alt);
        let switched =
            self.focused_index().map(|index| self.windows[index].kind) == Some(AppKind::Calculator);
        let overlay_on = self.alt_switcher_until.is_some();
        let _ = self.synthetic_key(Key::Escape, Modifiers::default());
        let overlay_off = self.alt_switcher_until.is_none();
        let desktop_polish_ok = copied_display
            && pasted_clipboard
            && full_ok
            && restored_ok
            && switched
            && overlay_on
            && overlay_off;
        self.log(&format!(
            "RUSTYOS_SELFTEST_DESKTOP_POLISH ok={desktop_polish_ok}"
        ));
        if desktop_polish_ok {
            passed += 1;
        }

        // 20. Compose a frame to prove layers render.
        total += 1;
        let width = self.width;
        let height = self.height;
        let canvas = self.frame();
        let render_ok =
            canvas.is_visually_nonempty() && canvas.width() == width && canvas.height() == height;
        self.log(&format!("RUSTYOS_SELFTEST_RENDER ok={render_ok}"));
        if render_ok {
            passed += 1;
        }

        let all_ok = passed == total;
        self.log(&format!(
            "RUSTYOS_SELFTEST_RESULT passed={passed} total={total} ok={all_ok}"
        ));
        if all_ok {
            self.log("RUSTYOS_SELFTEST_OK");
        } else {
            self.log("RUSTYOS_SELFTEST_FAILED");
        }
        (DesktopAction::PowerOff, all_ok)
    }
}

/// Draw whichever popover, menu, or dialog is open onto `target`.
#[allow(clippy::too_many_arguments)]
fn draw_overlays(
    target: &mut Canvas,
    width: u32,
    height: u32,
    confirm: Option<ConfirmKind>,
    about_open: bool,
    system_menu_open: bool,
    hover_system: Option<SystemMenuItem>,
    app_menu_open: bool,
    app_menu_anchor: RectF,
    hover_app: Option<AppMenuItem>,
    control_center_open: bool,
    notifications_open: bool,
    notifications: &[DesktopNotification],
    do_not_disturb: bool,
    alt_tab: Option<&[(String, String, bool)]>,
    launcher_open: bool,
    launcher_query: &str,
    launcher_results: &[LauncherResult],
    settings: &SessionSettings,
    theme: &Theme,
    fonts: &Fonts,
) {
    if let Some(kind) = confirm {
        render::draw_confirm_dialog(target, width, height, kind, theme, fonts);
    } else if about_open {
        render::draw_about_dialog(target, width, height, theme, fonts, settings);
    } else {
        if system_menu_open {
            render::draw_system_menu(target, theme, fonts, hover_system);
        }
        if app_menu_open {
            render::draw_app_menu(target, app_menu_anchor, theme, fonts, hover_app);
        }
        if control_center_open {
            render::draw_control_center(target, width, settings, theme, fonts);
        }
        if notifications_open {
            render::draw_notifications(target, width, notifications, do_not_disturb, theme, fonts);
        }
        if launcher_open {
            render::draw_launcher(
                target,
                width,
                height,
                launcher_query,
                launcher_results,
                theme,
                fonts,
            );
        }
    }
    if let Some(entries) = alt_tab {
        render::draw_alt_tab_switcher(target, width, height, entries, theme, fonts);
    }
}

#[cfg(test)]
mod tests_extra;

#[cfg(test)]
mod tests {
    use super::*;

    fn test_desktop(name: &str) -> (Desktop, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rustyos-shell-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Documents")).unwrap();
        fs::create_dir_all(dir.join(".config/rustyos")).unwrap();
        let desktop = Desktop::new(1280, 800, dir.clone(), "12:00".to_string(), false);
        (desktop, dir)
    }

    fn click(desktop: &mut Desktop, x: f32, y: f32) -> Option<DesktopAction> {
        let nx = x / desktop.width() as f32;
        let ny = y / desktop.height() as f32;
        let _ = desktop.handle_input(DesktopInput::PointerAbs { x: nx, y: ny });
        let press = desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: true,
        });
        let _ = desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: false,
        });
        press
    }

    #[test]
    fn desktop_opens_terminal_runs_command_and_uses_shutdown_dialog() {
        let (mut desktop, dir) = test_desktop("flow");
        let dock = dock_layout(desktop.width(), desktop.height());
        let (x, y) = dock_icon_center(&dock, AppKind::Terminal.dock_index());
        click(&mut desktop, x, y);
        assert_eq!(desktop.window_count(), 1);
        for ch in "echo hello-desktop".chars() {
            let _ = desktop.handle_input(DesktopInput::Key {
                key: Key::Char(ch),
                mods: Modifiers::default(),
            });
        }
        let _ = desktop.handle_input(DesktopInput::Key {
            key: Key::Enter,
            mods: Modifiers::default(),
        });
        let has_hello = desktop.windows.iter().any(|window| {
            matches!(&window.state, AppState::Terminal(terminal) if terminal.lines.iter().any(|line| line == "hello-desktop"))
        });
        assert!(has_hello);
        let canvas = desktop.frame();
        assert!(canvas.is_visually_nonempty());

        // System menu -> Shut Down -> confirmation dialog -> confirm.
        let mb = menu_bar_layout(
            desktop.width(),
            &desktop.fonts,
            &desktop.active_app_label(),
            &desktop.clock,
        );
        click(&mut desktop, mb.system.center_x(), mb.system.center_y());
        assert!(desktop.system_menu_open);
        let (_, items) = system_menu_layout();
        let (_, shutdown_rect) = items
            .iter()
            .find(|(item, _)| *item == SystemMenuItem::Shutdown)
            .unwrap();
        click(
            &mut desktop,
            shutdown_rect.center_x(),
            shutdown_rect.center_y(),
        );
        assert_eq!(desktop.confirm, Some(ConfirmKind::ShutDown));
        let cl = render::confirm_dialog_rects(desktop.width(), desktop.height());
        let action = click(&mut desktop, cl.confirm.center_x(), cl.confirm.center_y());
        assert_eq!(action, Some(DesktopAction::PowerOff));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pointer_motion_redraws_only_cursor_and_matches_full_compose() {
        let (mut desktop, dir) = test_desktop("cursor-damage");
        desktop.open_app(AppKind::Settings);
        desktop.open_app(AppKind::Notes);
        let _ = desktop.frame();
        desktop.handle_input(DesktopInput::PointerAbs {
            x: 500.0 / 1280.0,
            y: 350.0 / 800.0,
        });
        let _ = desktop.frame();
        desktop.handle_input(DesktopInput::PointerAbs {
            x: 504.0 / 1280.0,
            y: 353.0 / 800.0,
        });
        let _ = desktop.frame();
        let damage = desktop.last_damage();
        assert!(
            damage.2 <= 120 && damage.3 <= 120,
            "cursor damage was {damage:?}"
        );
        let incremental = desktop.scene.data().to_vec();
        desktop.base_dirty = true;
        desktop.dirty = true;
        let (_, damage_full) = desktop.frame_with_damage();
        assert_eq!(desktop.scene.data(), incremental.as_slice());
        assert_eq!(damage_full, (0, 0, 1280, 800));

        // Pressed large-pointer frames change only the cursor shape and area.
        desktop.settings.large_pointer = true;
        desktop.mark_all_layers_dirty();
        let _ = desktop.frame();
        let rect = desktop.windows.last().unwrap().rect;
        desktop.handle_input(DesktopInput::PointerAbs {
            x: (rect.x + 300.0) / 1280.0,
            y: (rect.y + 20.0) / 800.0,
        });
        let _ = desktop.frame();
        desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: true,
        });
        let _ = desktop.frame();
        let press_damage = desktop.last_damage();
        assert!(press_damage.2 <= 160 && press_damage.3 <= 160);
        let pressed = desktop.scene.data().to_vec();
        desktop.base_dirty = true;
        desktop.dirty = true;
        let _ = desktop.frame();
        assert_eq!(desktop.scene.data(), pressed.as_slice());
        desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: false,
        });
        let _ = desktop.frame();
        let released = desktop.scene.data().to_vec();
        desktop.base_dirty = true;
        desktop.dirty = true;
        let _ = desktop.frame();
        assert_eq!(desktop.scene.data(), released.as_slice());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lock_screen_blocks_desktop_until_password_matches() {
        let (mut desktop, dir) = test_desktop("lock");
        desktop.open_app(AppKind::Files);
        let before = desktop.window_count();
        desktop.lock_screen();
        assert!(desktop.is_locked());
        let canvas = desktop.frame();
        assert!(canvas.is_visually_nonempty());
        // Clicking the dock or typing desktop shortcuts has no effect while locked.
        let dock = dock_layout(desktop.width(), desktop.height());
        let (x, y) = dock_icon_center(&dock, AppKind::Terminal.dock_index());
        click(&mut desktop, x, y);
        desktop.type_text("echo hidden");
        assert!(desktop.is_locked());
        assert_eq!(desktop.window_count(), before);
        let action = desktop.handle_input(DesktopInput::Key {
            key: Key::Char('x'),
            mods: Modifiers::default(),
        });
        assert_eq!(action, None);
        assert_eq!(desktop.lock_input, "echo hiddenx");
        // Reset the field, reject a wrong password, then unlock with `rusty`.
        desktop.lock_screen();
        desktop.type_text("wrong");
        desktop.press_key(Key::Enter);
        assert!(desktop.is_locked());
        assert!(desktop.lock_error);
        assert!(desktop.lock_input.is_empty());
        desktop.type_text("rusty");
        desktop.press_key(Key::Enter);
        assert!(!desktop.is_locked());
        assert!(!desktop.lock_error);
        assert!(desktop.lock_input.is_empty());
        let _ = desktop.frame();
        // System menu -> Lock Screen locks the desktop again.
        let mb = menu_bar_layout(
            desktop.width(),
            &desktop.fonts,
            &desktop.active_app_label(),
            &desktop.clock,
        );
        click(&mut desktop, mb.system.center_x(), mb.system.center_y());
        assert!(desktop.system_menu_open);
        let (_, items) = system_menu_layout();
        let (_, lock_rect) = items
            .iter()
            .find(|(item, _)| *item == SystemMenuItem::Lock)
            .unwrap();
        click(&mut desktop, lock_rect.center_x(), lock_rect.center_y());
        assert!(desktop.is_locked());
        assert!(!desktop.system_menu_open);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn animations_progress_and_settle_for_windows_dock_and_overlays() {
        let (mut desktop, dir) = test_desktop("animations");
        desktop.enable_animations();
        desktop.open_app(AppKind::Calculator);
        assert!(desktop.is_animating(), "open should animate");
        assert!(
            desktop.dock_bounce.is_some(),
            "Dock launch bounce should run"
        );
        assert_eq!(desktop.windows[0].open_t, 0.0);
        let _ = desktop.frame();
        assert!(desktop.tick_animations(80.0));
        assert!(desktop.windows[0].open_t > 0.0 && desktop.windows[0].open_t < 1.0);
        let mid = desktop.frame().checksum();
        let settled_checksum = {
            for _ in 0..16 {
                desktop.tick_animations(250.0);
            }
            assert!(!desktop.is_animating(), "animations should settle");
            assert_eq!(desktop.windows[0].open_t, 1.0);
            assert!(desktop.dock_bounce.is_none());
            desktop.frame().checksum()
        };
        assert_ne!(
            mid, settled_checksum,
            "mid-animation frame differs from settled"
        );

        // Hover magnification animates in and settles.
        let dock = dock_layout(desktop.width(), desktop.height());
        let (dx, dy) = dock_icon_center(&dock, AppKind::Calendar.dock_index());
        let _ = desktop.handle_input(DesktopInput::PointerAbs {
            x: dx / desktop.width() as f32,
            y: dy / desktop.height() as f32,
        });
        assert!(desktop.dock_hover == Some(AppKind::Calendar.dock_index()));
        assert!(desktop.is_animating(), "Dock hover should magnify smoothly");
        for _ in 0..8 {
            desktop.tick_animations(60.0);
        }
        assert!(!desktop.is_animating());
        assert!(desktop.dock_magnify >= 0.999);

        // Control Center appears with a pop animation and settles.
        let mb = desktop.menu_bar();
        click(&mut desktop, mb.control.center_x(), mb.control.center_y());
        assert!(desktop.is_animating(), "Control Center should animate open");
        assert_eq!(desktop.overlay_t, 0.0);
        let intro_checksum = desktop.frame().checksum();
        desktop.tick_animations(45.0);
        let mid_overlay = desktop.frame().checksum();
        assert_ne!(
            intro_checksum, mid_overlay,
            "overlay should be visible mid-pop"
        );
        for _ in 0..8 {
            desktop.tick_animations(60.0);
        }
        assert!(!desktop.is_animating());
        assert_eq!(desktop.overlay_t, 1.0);
        let settled_overlay = desktop.frame().checksum();
        assert_ne!(
            mid_overlay, settled_overlay,
            "overlay should settle crisply"
        );
        desktop.press_key(Key::Escape);
        assert_eq!(desktop.overlay_kind(), OverlayKind::None);

        // Minimize shrinks toward the app's Dock icon, and restoring pops in.
        let controls = window_control_centers(desktop.window_rect_of(AppKind::Calculator).unwrap());
        click(&mut desktop, controls[1].1, controls[1].2);
        assert!(desktop.windows[0].minimized);
        assert_eq!(desktop.ghosts.len(), 1, "minimize ghost should exist");
        let dock = dock_layout(desktop.width(), desktop.height());
        let target = dock_icon_center(&dock, AppKind::Calculator.dock_index());
        assert!((desktop.ghosts[0].target_center.0 - target.0).abs() < 0.01);
        assert!((desktop.ghosts[0].target_center.1 - target.1).abs() < 0.01);
        for _ in 0..4 {
            desktop.tick_animations(80.0);
        }
        assert!(desktop.ghosts.is_empty());
        desktop.open_app(AppKind::Calculator);
        assert!(!desktop.windows[0].minimized);
        assert_eq!(desktop.windows[0].open_t, 0.0);
        assert!(desktop.is_animating(), "restored window should pop in");
        for _ in 0..16 {
            desktop.tick_animations(250.0);
        }
        assert!(!desktop.is_animating());
        let _ = desktop.frame();

        // Closing a drawn window leaves a short fading ghost.
        let controls = window_control_centers(desktop.window_rect_of(AppKind::Calculator).unwrap());
        click(&mut desktop, controls[0].1, controls[0].2);
        assert_eq!(desktop.window_count(), 0);
        assert_eq!(desktop.ghosts.len(), 1, "close ghost should exist");
        for _ in 0..4 {
            desktop.tick_animations(80.0);
        }
        assert!(desktop.ghosts.is_empty());
        assert!(!desktop.is_animating());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zoom_motion_uses_frozen_layer_and_reduce_motion_skips_animation() {
        let (mut desktop, dir) = test_desktop("zoom-motion");
        desktop.enable_animations();
        desktop.open_app(AppKind::Calculator);
        for _ in 0..12 {
            desktop.tick_animations(250.0);
        }
        let _ = desktop.frame();
        let rect = desktop.window_rect_of(AppKind::Calculator).unwrap();
        let zoom = window_control_centers(rect)[2];
        click(&mut desktop, zoom.1, zoom.2);
        let zoomed = desktop.window_rect_of(AppKind::Calculator).unwrap();
        assert!(zoomed.w > rect.w + 50.0, "logical rect changes at once");
        assert!(desktop.windows[0].motion_layer.is_some());
        let _ = desktop.frame();
        desktop.tick_animations(250.0);
        desktop.tick_animations(250.0);
        assert!(desktop.windows[0].motion_layer.is_none());
        assert!(!desktop.is_animating());
        let _ = desktop.frame();

        desktop.change_settings(SettingsChange::ReduceMotion(true));
        desktop.open_app(AppKind::Notes);
        assert!(!desktop.is_animating(), "Reduce Motion disables animation");
        assert_eq!(desktop.windows.last().unwrap().open_t, 1.0);
        desktop.change_settings(SettingsChange::ReduceMotion(false));
        desktop.open_app(AppKind::Calendar);
        assert!(desktop.is_animating());
        for _ in 0..16 {
            desktop.tick_animations(250.0);
        }
        assert!(!desktop.is_animating());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_move_resize_zoom_and_close() {
        let (mut desktop, dir) = test_desktop("window");
        // Desktop Home icon opens Files.
        let icons = desktop_icon_rects();
        click(&mut desktop, icons[0].1.center_x(), icons[0].1.center_y());
        assert_eq!(desktop.window_count(), 1);
        let rect0 = desktop.windows[0].rect;
        // Drag the toolbar.
        let start_x = rect0.x + 150.0;
        let start_y = rect0.y + 26.0;
        let _ = desktop.handle_input(DesktopInput::PointerAbs {
            x: start_x / desktop.width() as f32,
            y: start_y / desktop.height() as f32,
        });
        let _ = desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: true,
        });
        let _ = desktop.handle_input(DesktopInput::PointerRel { dx: 40.0, dy: 30.0 });
        let _ = desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: false,
        });
        let rect1 = desktop.windows[0].rect;
        assert!(
            (rect1.x - (rect0.x + 40.0)).abs() < 0.01,
            "rect0={rect0:?} rect1={rect1:?}"
        );
        assert!(
            (rect1.y - (rect0.y + 30.0)).abs() < 0.01,
            "rect0={rect0:?} rect1={rect1:?}"
        );

        // Resize from bottom-right grip.
        let grip = resize_grip_rect(rect1);
        let _ = desktop.handle_input(DesktopInput::PointerAbs {
            x: grip.right() / desktop.width() as f32,
            y: grip.bottom() / desktop.height() as f32,
        });
        let _ = desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: true,
        });
        let _ = desktop.handle_input(DesktopInput::PointerRel {
            dx: -30.0,
            dy: -20.0,
        });
        let _ = desktop.handle_input(DesktopInput::PointerButton {
            button: MouseButton::Left,
            pressed: false,
        });
        let rect2 = desktop.windows[0].rect;
        assert!(rect2.w < rect1.w && rect2.h < rect1.h);

        // Zoom control fills the workspace; click again restores.
        let zoom_xy = window_control_centers(rect2)[2];
        click(&mut desktop, zoom_xy.1, zoom_xy.2);
        let zoomed = desktop.windows[0].rect;
        assert!(zoomed.w > rect2.w + 50.0);
        let zoom_xy2 = window_control_centers(zoomed)[2];
        click(&mut desktop, zoom_xy2.1, zoom_xy2.2);
        let restored = desktop.windows[0].rect;
        assert!(
            (restored.w - rect2.w).abs() < 0.01,
            "restored={restored:?} rect2={rect2:?} zoomed={zoomed:?}"
        );

        // Close control removes the window.
        let close_xy = window_control_centers(restored)[0];
        click(&mut desktop, close_xy.1, close_xy.2);
        assert_eq!(desktop.window_count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scripted_self_test_opens_apps_and_verifies_files() {
        let (mut desktop, dir) = test_desktop("selftest");
        let (action, ok) = desktop.run_self_test();
        assert_eq!(action, DesktopAction::PowerOff);
        assert!(ok);
        assert!(desktop.window_count() >= 8);
        assert_eq!(desktop.settings().theme, ThemePreset::DarkGlass);
        assert_eq!(desktop.settings().wallpaper, WallpaperStyle::Tide);
        assert_eq!(
            fs::read_to_string(dir.join("Documents/Untitled.txt")).unwrap(),
            "RustyOS desktop self test"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_lifecycle_stress_keeps_state_consistent() {
        let (mut desktop, dir) = test_desktop("stress");
        for round in 0..8 {
            for kind in AppKind::ALL {
                desktop.open_app(kind);
            }
            assert_eq!(desktop.window_count(), AppKind::ALL.len(), "round {round}");
            let _ = desktop.frame();

            // Minimize the top window, then restore it through open_app.
            let top = desktop.windows.last().unwrap();
            let top_kind = top.kind;
            let controls = window_control_centers(top.rect);
            click(&mut desktop, controls[1].1, controls[1].2);
            assert!(desktop.windows.last().unwrap().minimized, "round {round}");
            desktop.open_app(top_kind);
            assert!(!desktop.windows.last().unwrap().minimized, "round {round}");

            // Close every window through its close control.
            while desktop.window_count() > 0 {
                let rect = desktop.windows.last().unwrap().rect;
                let close = window_control_centers(rect)[0];
                click(&mut desktop, close.1, close.2);
            }
            assert_eq!(desktop.window_count(), 0, "round {round}");
            assert!(desktop.focused.is_none(), "round {round}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn many_files_in_home_are_listed_and_scrollable() {
        let (mut desktop, dir) = test_desktop("many-files");
        for index in 0..150 {
            fs::write(dir.join(format!("file-{index:03}.txt")), b"x").unwrap();
        }
        desktop.open_app(AppKind::Files);
        {
            let window = desktop
                .windows
                .iter_mut()
                .find(|window| matches!(window.state, AppState::Files(_)))
                .expect("Files window");
            let AppState::Files(files) = &mut window.state else {
                unreachable!();
            };
            assert!(files.entries.len() >= 150);
            assert_eq!(files.status, format!("{} items", files.entries.len()));
            assert!(files
                .entries
                .iter()
                .any(|entry| entry.name == "file-000.txt"));
            assert!(files
                .entries
                .iter()
                .any(|entry| entry.name == "file-149.txt"));
            // A refresh clamps a stale scroll offset to the last item.
            files.scroll = usize::MAX;
            files.refresh();
            assert_eq!(files.scroll, files.entries.len() - 1);
        }
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_pages_change_live_values_and_persist() {
        let (mut desktop, dir) = test_desktop("settings-pages");
        desktop.set_clock_time(13 * 3600 + 5 * 60);
        assert_eq!(desktop.clock(), "Thu 1 Jan  1:05 PM");
        desktop.open_app(AppKind::Settings);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Settings).unwrap());

        // Desktop page: hide desktop icons and the Dock, and show hidden files.
        let tabs = settings_layout(content).tabs;
        click(&mut desktop, tabs[1].center_x(), tabs[1].center_y());
        let sl = settings_layout(content);
        click(
            &mut desktop,
            sl.show_icons_toggle.center_x(),
            sl.show_icons_toggle.center_y(),
        );
        click(
            &mut desktop,
            sl.show_dock_toggle.center_x(),
            sl.show_dock_toggle.center_y(),
        );
        click(
            &mut desktop,
            sl.show_hidden_toggle.center_x(),
            sl.show_hidden_toggle.center_y(),
        );
        assert!(!desktop.settings().show_desktop_icons);
        assert!(!desktop.settings().show_dock);
        assert!(desktop.settings().show_hidden_files);
        // Hidden desktop icons and Dock do not respond to clicks.
        let open_windows = desktop.window_count();
        let icons = desktop_icon_rects();
        click(&mut desktop, icons[0].1.center_x(), icons[0].1.center_y());
        let dock = dock_layout(desktop.width(), desktop.height());
        let (dock_x, dock_y) = dock_icon_center(&dock, AppKind::Terminal.dock_index());
        click(&mut desktop, dock_x, dock_y);
        assert_eq!(desktop.window_count(), open_windows);
        // Rendering with icons and Dock hidden still composes a frame.
        let _ = desktop.frame();

        // Display page: low brightness and Night Light.
        click(&mut desktop, tabs[2].center_x(), tabs[2].center_y());
        click(
            &mut desktop,
            sl.brightness_buttons[0].center_x(),
            sl.brightness_buttons[0].center_y(),
        );
        click(
            &mut desktop,
            sl.night_light_toggle.center_x(),
            sl.night_light_toggle.center_y(),
        );
        assert_eq!(desktop.settings().brightness, Brightness::Low);
        assert!(desktop.settings().night_light);

        // Accessibility page: Reduce Motion, Increase Contrast, Larger Pointer.
        click(&mut desktop, tabs[3].center_x(), tabs[3].center_y());
        click(
            &mut desktop,
            sl.reduce_motion_toggle.center_x(),
            sl.reduce_motion_toggle.center_y(),
        );
        click(
            &mut desktop,
            sl.high_contrast_toggle.center_x(),
            sl.high_contrast_toggle.center_y(),
        );
        click(
            &mut desktop,
            sl.large_pointer_toggle.center_x(),
            sl.large_pointer_toggle.center_y(),
        );
        assert!(desktop.settings().reduce_motion);
        assert!(desktop.settings().high_contrast);
        assert!(desktop.settings().large_pointer);
        assert!(desktop.theme.reduce_motion);
        assert!(desktop.theme.reduce_transparency);

        // Date & Time page: 24-hour clock without a date.
        click(&mut desktop, tabs[4].center_x(), tabs[4].center_y());
        click(
            &mut desktop,
            sl.clock_24h_toggle.center_x(),
            sl.clock_24h_toggle.center_y(),
        );
        click(
            &mut desktop,
            sl.clock_show_date_toggle.center_x(),
            sl.clock_show_date_toggle.center_y(),
        );
        assert!(desktop.settings().clock_24h);
        assert!(!desktop.settings().clock_show_date);
        assert_eq!(desktop.clock(), "13:05");
        let _ = desktop.frame();

        let saved = fs::read_to_string(dir.join(".config/rustyos/settings.toml")).unwrap();
        assert!(saved.contains("show_desktop_icons = false"));
        assert!(saved.contains("show_dock = false"));
        assert!(saved.contains("show_hidden_files = true"));
        assert!(saved.contains("brightness = \"low\""));
        assert!(saved.contains("night_light = true"));
        assert!(saved.contains("reduce_motion = true"));
        assert!(saved.contains("high_contrast = true"));
        assert!(saved.contains("large_pointer = true"));
        assert!(saved.contains("clock_24h = true"));
        assert!(saved.contains("clock_show_date = false"));
        assert_eq!(SessionSettings::from_toml(&saved), *desktop.settings());

        // System page: Reset All Settings restores every default and the clock.
        click(&mut desktop, tabs[5].center_x(), tabs[5].center_y());
        let sl = settings_layout(content);
        click(
            &mut desktop,
            sl.reset_all_button.center_x(),
            sl.reset_all_button.center_y(),
        );
        assert_eq!(*desktop.settings(), SessionSettings::default());
        assert_eq!(desktop.clock(), "Thu 1 Jan  1:05 PM");
        let reset = fs::read_to_string(dir.join(".config/rustyos/settings.toml")).unwrap();
        assert!(reset.contains("show_dock = true"));
        assert!(reset.contains("clock_24h = false"));

        // Reset Appearance keeps non-appearance options.
        desktop.change_settings(SettingsChange::ShowDock(false));
        desktop.change_settings(SettingsChange::NightLight(true));
        desktop.change_settings(SettingsChange::Theme(ThemePreset::LightGlass));
        desktop.reset_appearance();
        assert_eq!(desktop.settings().theme, ThemePreset::DarkGlass);
        assert!(!desktop.settings().show_dock);
        assert!(desktop.settings().night_light);
        let kept = fs::read_to_string(dir.join(".config/rustyos/settings.toml")).unwrap();
        assert!(kept.contains("show_dock = false"));
        assert!(kept.contains("night_light = true"));
        assert!(kept.contains("theme = \"dark-glass\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hidden_files_are_filtered_until_the_setting_is_on() {
        let (mut desktop, dir) = test_desktop("hidden-files");
        fs::write(dir.join(".secret"), b"x").unwrap();
        desktop.open_app(AppKind::Files);
        let window = desktop
            .windows
            .iter()
            .find(|window| matches!(window.state, AppState::Files(_)))
            .expect("Files window");
        let AppState::Files(files) = &window.state else {
            unreachable!();
        };
        assert!(files.entries.iter().any(|entry| entry.name == ".secret"));
        assert!(!files
            .visible_entry_indices(false)
            .iter()
            .any(|index| files.entries[*index].name == ".secret"));
        assert!(files
            .visible_entry_indices(true)
            .iter()
            .any(|index| files.entries[*index].name == ".secret"));
        desktop.change_settings(SettingsChange::ShowHiddenFiles(true));
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_all_pages_render_at_minimum_window_size() {
        let dir =
            std::env::temp_dir().join(format!("rustyos-shell-{}-min-size", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Documents")).unwrap();
        fs::create_dir_all(dir.join(".config/rustyos")).unwrap();
        let mut desktop = Desktop::new(800, 638, dir.clone(), "12:00".to_string(), false);
        desktop.open_app(AppKind::Settings);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Settings).unwrap());
        let sl = settings_layout(content);
        // At the minimum height the footer card is only 40 px high.
        assert!((sl.about_card.h - 40.0).abs() < 0.01);
        for tab in sl.tabs {
            click(&mut desktop, tab.center_x(), tab.center_y());
            let canvas = desktop.frame();
            assert!(canvas.is_visually_nonempty());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_overlays_and_focusing_existing_apps_marks_full_frame() {
        fn assert_matches_full(desktop: &mut Desktop, label: &str) {
            assert_eq!(
                desktop.last_damage(),
                (0, 0, 1280, 800),
                "{label}: expected full-frame damage"
            );
            let incremental = desktop.scene.data().to_vec();
            desktop.base_dirty = true;
            desktop.dirty = true;
            let (_, damage) = desktop.frame_with_damage();
            assert_eq!(damage, (0, 0, 1280, 800));
            assert_eq!(
                desktop.scene.data(),
                incremental.as_slice(),
                "{label}: incremental frame matched full recompose"
            );
        }

        let (mut desktop, dir) = test_desktop("stale-overlays");
        let mb = menu_bar_layout(
            desktop.width(),
            &desktop.fonts,
            &desktop.active_app_label(),
            &desktop.clock,
        );

        // Closing the Control Center by clicking the already-selected theme
        // changes no settings, so the close itself must mark the frame dirty.
        click(&mut desktop, mb.control.center_x(), mb.control.center_y());
        assert!(desktop.control_center_open);
        let _ = desktop.frame();
        let cl = control_center_layout(desktop.width());
        let selected = ThemePreset::ALL
            .iter()
            .position(|preset| *preset == desktop.settings.theme)
            .unwrap();
        click(
            &mut desktop,
            cl.theme_buttons[selected].center_x(),
            cl.theme_buttons[selected].center_y(),
        );
        assert!(!desktop.control_center_open);
        let (_, damage) = desktop.frame_with_damage();
        assert_matches_full(&mut desktop, "control-center selected theme");
        assert_eq!(damage, (0, 0, 1280, 800));

        // Opening Gallery from the Control Center while Gallery is already
        // focused closes the overlay and keeps the window focused.
        desktop.open_app(AppKind::Gallery);
        let _ = desktop.frame();
        click(&mut desktop, mb.control.center_x(), mb.control.center_y());
        assert!(desktop.control_center_open);
        let _ = desktop.frame();
        click(
            &mut desktop,
            cl.gallery_button.center_x(),
            cl.gallery_button.center_y(),
        );
        assert!(!desktop.control_center_open);
        let _ = desktop.frame_with_damage();
        assert_matches_full(&mut desktop, "control-center existing Gallery");

        // Clicking the Documents desktop icon redirects an already-focused
        // Files window and must redraw its list.
        desktop.open_app(AppKind::Files);
        let _ = desktop.frame();
        let documents = desktop_icon_rects()
            .iter()
            .find(|(action, _)| *action == DesktopIconAction::Documents)
            .unwrap()
            .1;
        click(&mut desktop, documents.center_x(), documents.center_y());
        let _ = desktop.frame_with_damage();
        assert_matches_full(&mut desktop, "existing Files redirected");
        let files = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Files(files) => Some(files),
                _ => None,
            })
            .expect("Files window");
        assert_eq!(files.cwd, dir.join("Documents"));

        // Opening a note reuses the focused Notes window and updates its
        // content and title.
        desktop.open_app(AppKind::Notes);
        let _ = desktop.frame();
        let note_path = dir.join("Documents/opened.txt");
        fs::write(&note_path, "opened note").unwrap();
        desktop.open_file_notes_window(note_path, "opened note".to_string());
        let _ = desktop.frame_with_damage();
        assert_matches_full(&mut desktop, "existing Notes opened file");
        assert!(desktop.windows.iter().any(|window| {
            window.kind == AppKind::Notes && window.title.contains("opened.txt")
        }));

        // Pressing Enter in the launcher for the already-focused app closes
        // the launcher and redraws the base scene.
        click(&mut desktop, mb.search.center_x(), mb.search.center_y());
        assert!(desktop.launcher_open);
        let _ = desktop.frame();
        desktop.type_text("Notes");
        desktop.press_key(Key::Enter);
        assert!(!desktop.launcher_open);
        let _ = desktop.frame_with_damage();
        assert_matches_full(&mut desktop, "launcher Enter existing Notes");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn calendar_app_navigates_months_and_selects_days() {
        let (mut desktop, dir) = test_desktop("calendar");
        desktop.set_clock_time(1_797_638_400); // Sat 19 Dec 2026 00:00 UTC
        desktop.open_app(AppKind::Calendar);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Calendar).unwrap());
        let cl = calendar_layout(content);
        click(&mut desktop, cl.next.center_x(), cl.next.center_y());
        let (year, month) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calendar(calendar) => Some((calendar.view_year, calendar.view_month)),
                _ => None,
            })
            .unwrap();
        assert_eq!((year, month), (2027, 1));
        click(&mut desktop, cl.prev.center_x(), cl.prev.center_y());
        // Select day 15 from the December 2026 grid.
        let grid = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calendar(calendar) => Some(calendar.month_grid()),
                _ => None,
            })
            .unwrap();
        let index = grid.iter().position(|day| *day == Some(15)).unwrap();
        let cell = cl.cells[index / 7][index % 7];
        click(&mut desktop, cell.center_x(), cell.center_y());
        let selected = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calendar(calendar) => calendar.selected,
                _ => None,
            });
        assert_eq!(selected, Some((2026, 12, 15)));
        let _ = desktop.frame();
        // Today returns to 19 Dec 2026.
        click(&mut desktop, cl.today.center_x(), cl.today.center_y());
        let selected = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calendar(calendar) => calendar.selected,
                _ => None,
            });
        assert_eq!(selected, Some((2026, 12, 19)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reminders_ui_adds_toggles_and_deletes_reminders() {
        let (mut desktop, dir) = test_desktop("reminders-ui");
        desktop.open_app(AppKind::Reminders);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Reminders).unwrap());
        let rl = reminders_layout(content);
        desktop.type_text("Review RustyOS");
        desktop.press_key(Key::Enter);
        let path = dir.join(crate::apps::REMINDERS_RELATIVE_PATH);
        assert_eq!(fs::read_to_string(&path).unwrap(), "[ ] Review RustyOS\n");
        desktop.type_text("Second task");
        click(&mut desktop, rl.add.center_x(), rl.add.center_y());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[ ] Review RustyOS\n[ ] Second task\n"
        );
        let row = rl.row_rect(0);
        click(&mut desktop, row.center_x(), row.center_y());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[x] Review RustyOS\n[ ] Second task\n"
        );
        let delete = rl.delete_rect(1);
        click(&mut desktop, delete.center_x(), delete.center_y());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[x] Review RustyOS\n");
        let reminders = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Reminders(reminders) => Some(reminders),
                _ => None,
            })
            .expect("Reminders window");
        assert_eq!(reminders.items.len(), 1);
        assert!(reminders.items[0].done);
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reminders_ui_scrolls_and_clamps_after_delete() {
        let (mut desktop, dir) = test_desktop("reminders-scroll");
        desktop.open_app(AppKind::Reminders);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Reminders).unwrap());
        let rl = reminders_layout(content);
        let visible = rl.visible_rows();
        assert!(visible >= 2);
        for i in 0..=visible {
            desktop.type_text(&format!("Task {}", i + 1));
            desktop.press_key(Key::Enter);
        }
        let list = rl.list;
        let _ = desktop.handle_input(DesktopInput::PointerAbs {
            x: list.center_x() / desktop.width() as f32,
            y: list.center_y() / desktop.height() as f32,
        });
        let _ = desktop.handle_input(DesktopInput::Wheel { delta: -1 });
        let reminders = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Reminders(reminders) => Some(reminders),
                _ => None,
            })
            .expect("Reminders window");
        assert_eq!(reminders.items.len(), visible + 1);
        assert_eq!(reminders.scroll, 1);

        // Delete the first visible row (Task 2) at scroll 1; the rest fits on one page.
        let delete = rl.delete_rect(0);
        click(&mut desktop, delete.center_x(), delete.center_y());
        let reminders = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Reminders(reminders) => Some(reminders),
                _ => None,
            })
            .expect("Reminders window");
        assert_eq!(reminders.items.len(), visible);
        assert_eq!(reminders.scroll, 0);
        let saved = fs::read_to_string(dir.join(crate::apps::REMINDERS_RELATIVE_PATH)).unwrap();
        assert!(!saved.contains("Task 2\n"));
        assert!(saved.starts_with("[ ] Task 1\n"));
        assert!(saved.contains(&format!("[ ] Task {}\n", visible + 1)));
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_ui_creates_renames_and_trashes_a_file() {
        let (mut desktop, dir) = test_desktop("files-ops");
        desktop.open_app(AppKind::Files);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Files).unwrap());
        let fl = files_layout(content);
        click(&mut desktop, fl.new_file.center_x(), fl.new_file.center_y());
        desktop.type_text("ui-note.txt");
        desktop.press_key(Key::Enter);
        assert!(dir.join("ui-note.txt").exists());
        let fl = files_layout(content);
        click(&mut desktop, fl.rename.center_x(), fl.rename.center_y());
        desktop.type_text("renamed-ui.txt");
        desktop.press_key(Key::Enter);
        assert!(!dir.join("ui-note.txt").exists());
        assert!(dir.join("renamed-ui.txt").exists());
        let fl = files_layout(content);
        click(&mut desktop, fl.trash.center_x(), fl.trash.center_y());
        assert!(!dir.join("renamed-ui.txt").exists());
        assert!(dir.join(".local/share/Trash/files/renamed-ui.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn activity_monitor_refreshes_and_control_center_saves_png() {
        let (mut desktop, dir) = test_desktop("monitor-shot");
        desktop.open_app(AppKind::Activity);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Activity).unwrap());
        let ml = monitor_layout(content);
        click(&mut desktop, ml.refresh.center_x(), ml.refresh.center_y());
        let refreshes = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Activity(monitor) => Some(monitor.refresh_count),
                _ => None,
            });
        assert!(refreshes.unwrap_or(0) >= 2);
        let mb = desktop.menu_bar();
        click(&mut desktop, mb.control.center_x(), mb.control.center_y());
        let cc = control_center_layout(desktop.width());
        click(
            &mut desktop,
            cc.screenshot_button.center_x(),
            cc.screenshot_button.center_y(),
        );
        let picture = fs::read_dir(dir.join("Pictures"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("Screenshot-")
            })
            .expect("screenshot file");
        let png = fs::read(&picture).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let canvas = glass_render::Canvas::load_png(&picture).unwrap();
        assert_eq!((canvas.width(), canvas.height()), (1280, 800));
        // The saved image is the clean desktop, without overlays or pointer.
        assert_eq!(canvas.checksum(), desktop.scene_base.checksum());
        assert!(!desktop.control_center_open);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reloading_restored_settings_updates_clock_format() {
        let (mut desktop, dir) = test_desktop("restore-clock");
        desktop.set_clock_time(13 * 3600 + 5 * 60);
        assert_eq!(desktop.clock(), "Thu 1 Jan  1:05 PM");
        let restored = SessionSettings {
            clock_24h: true,
            clock_show_date: false,
            ..SessionSettings::default()
        };
        restored.save(&desktop.settings_path).unwrap();
        desktop.reload_settings_from_disk();
        assert_eq!(desktop.clock(), "13:05");
        assert!(desktop.settings().clock_24h);
        assert!(!desktop.settings().clock_show_date);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clock_ui_controls_stopwatch_and_timer() {
        let (mut desktop, dir) = test_desktop("clock-ui");
        desktop.open_app(AppKind::Clock);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Clock).unwrap());
        let cl = clock_layout(content);
        assert_eq!(desktop.next_tick_ms(), None);
        click(
            &mut desktop,
            cl.stopwatch_toggle.center_x(),
            cl.stopwatch_toggle.center_y(),
        );
        assert_eq!(desktop.next_tick_ms(), Some(250));
        std::thread::sleep(std::time::Duration::from_millis(25));
        desktop.tick_live();
        click(
            &mut desktop,
            cl.stopwatch_toggle.center_x(),
            cl.stopwatch_toggle.center_y(),
        );
        let (paused, elapsed) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Clock(clock_state) => Some((
                    !clock_state.stopwatch.running,
                    clock_state.stopwatch_elapsed_ms(),
                )),
                _ => None,
            })
            .expect("Clock window");
        assert!(paused, "second click pauses the stopwatch");
        assert!(elapsed > 0, "stopwatch measured elapsed time");
        assert_eq!(desktop.next_tick_ms(), None);

        click(
            &mut desktop,
            cl.timer_plus.center_x(),
            cl.timer_plus.center_y(),
        );
        click(
            &mut desktop,
            cl.timer_toggle.center_x(),
            cl.timer_toggle.center_y(),
        );
        let (duration, running) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Clock(clock_state) => {
                    Some((clock_state.timer.duration_secs(), clock_state.timer.running))
                }
                _ => None,
            })
            .expect("Clock window");
        assert_eq!(duration, 360);
        assert!(running);
        assert_eq!(desktop.next_tick_ms(), Some(250));
        let _ = desktop.frame();
        click(
            &mut desktop,
            cl.timer_reset.center_x(),
            cl.timer_reset.center_y(),
        );
        click(
            &mut desktop,
            cl.stopwatch_reset.center_x(),
            cl.stopwatch_reset.center_y(),
        );
        assert_eq!(desktop.next_tick_ms(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn calculator_ui_records_history_and_recalls_results() {
        let (mut desktop, dir) = test_desktop("calc-history-ui");
        desktop.open_app(AppKind::Calculator);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Calculator).unwrap());
        for ch in "6*7".chars() {
            desktop.type_text(&ch.to_string());
        }
        desktop.press_key(Key::Enter);
        for ch in "9+3".chars() {
            desktop.type_text(&ch.to_string());
        }
        desktop.press_key(Key::Enter);
        let (display, history) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calculator(calc) => Some((calc.display(), calc.history.clone())),
                _ => None,
            })
            .expect("Calculator window");
        assert_eq!(display, "12");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].expr, "9+3");
        assert_eq!(history[1].expr, "6*7");

        let cl = calc_layout(content);
        let row = cl.history_rows[1];
        click(&mut desktop, row.center_x(), row.center_y());
        let (display, history_len) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calculator(calc) => Some((calc.display(), calc.history.len())),
                _ => None,
            })
            .expect("Calculator window");
        assert_eq!(display, "42", "clicking a history row recalls its result");
        assert_eq!(history_len, 2);

        let clear = cl.clear_history;
        click(&mut desktop, clear.center_x(), clear.center_y());
        let history_len = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calculator(calc) => Some(calc.history.len()),
                _ => None,
            })
            .expect("Calculator window");
        assert_eq!(history_len, 0);
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn calculator_history_scrolls_and_recalls_visible_rows() {
        let (mut desktop, dir) = test_desktop("calc-history-scroll-ui");
        desktop.open_app(AppKind::Calculator);
        for value in 1..=8 {
            for ch in format!("{value}+1").chars() {
                desktop.type_text(&ch.to_string());
            }
            desktop.press_key(Key::Enter);
        }
        let content = window_content_rect(desktop.window_rect_of(AppKind::Calculator).unwrap());
        let cl = calc_layout(content);
        let _ = desktop.handle_input(DesktopInput::PointerAbs {
            x: cl.history.center_x() / desktop.width() as f32,
            y: cl.history.center_y() / desktop.height() as f32,
        });
        let _ = desktop.handle_input(DesktopInput::Wheel { delta: -2 });
        let scroll = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calculator(calc) => Some(calc.history_scroll),
                _ => None,
            })
            .expect("Calculator window");
        assert_eq!(scroll, 2, "8 entries with 6 visible scroll to entry 2");
        // Newest first: 8+1=9, 7+1=8, 6+1=7, 5+1=6, ...; row 0 now shows index 2.
        let row = cl.history_rows[0];
        click(&mut desktop, row.center_x(), row.center_y());
        let display = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calculator(calc) => Some(calc.display()),
                _ => None,
            })
            .expect("Calculator window");
        assert_eq!(display, "7");

        // Wheel up by one returns to index 1; row 0 then recalls 8.
        let _ = desktop.handle_input(DesktopInput::Wheel { delta: 1 });
        let row = cl.history_rows[0];
        click(&mut desktop, row.center_x(), row.center_y());
        let display = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Calculator(calc) => Some(calc.display()),
                _ => None,
            })
            .expect("Calculator window");
        assert_eq!(display, "8");
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_opens_png_in_preview_and_reports_broken_images() {
        let (mut desktop, dir) = test_desktop("preview-files");
        let png = Canvas::new(64, 40, design_tokens::Color::hex(0x3366CC))
            .encode_png()
            .unwrap();
        fs::write(dir.join("Documents/Picture.png"), &png).unwrap();
        fs::write(dir.join("Documents/broken.png"), b"not a png").unwrap();
        desktop.open_app(AppKind::Files);
        let content = window_content_rect(desktop.window_rect_of(AppKind::Files).unwrap());
        let fl = files_layout(content);
        click(
            &mut desktop,
            fl.documents.center_x(),
            fl.documents.center_y(),
        );
        let row_y = |desktop: &Desktop, name: &str| -> f32 {
            let files = desktop
                .windows
                .iter()
                .find_map(|window| match &window.state {
                    AppState::Files(files) => Some(files),
                    _ => None,
                })
                .expect("Files window");
            let visible = files.visible_entry_indices(false);
            let row = visible
                .iter()
                .position(|index| files.entries[*index].name == name)
                .unwrap_or_else(|| panic!("missing row {name}"));
            let list = files_layout(content).list;
            list.y + row as f32 * fl.row_height + fl.row_height * 0.5
        };
        let list_x = fl.list.x + 60.0;
        let picture_y = row_y(&desktop, "Picture.png");
        click(&mut desktop, list_x, picture_y);
        let (dimensions, file_name, title) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Preview(preview) => Some((
                    preview.dimensions(),
                    preview.file_name.clone(),
                    window.title.clone(),
                )),
                _ => None,
            })
            .expect("Preview window");
        assert_eq!(dimensions, Some((64, 40)));
        assert_eq!(file_name, "Picture.png");
        assert_eq!(title, "Preview - Picture.png");

        let preview_content =
            window_content_rect(desktop.window_rect_of(AppKind::Preview).unwrap());
        let pl = preview_layout(preview_content);
        click(&mut desktop, pl.zoom_in.center_x(), pl.zoom_in.center_y());
        let zoom = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Preview(preview) => Some(preview.zoom_label()),
                _ => None,
            });
        assert_eq!(zoom.as_deref(), Some("100%"));
        click(&mut desktop, pl.fit.center_x(), pl.fit.center_y());
        let zoom = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Preview(preview) => Some(preview.zoom_label()),
                _ => None,
            });
        assert_eq!(zoom.as_deref(), Some("Fit"));
        click(&mut desktop, pl.zoom_out.center_x(), pl.zoom_out.center_y());
        let zoom = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Preview(preview) => Some(preview.zoom_label()),
                _ => None,
            });
        assert_eq!(zoom.as_deref(), Some("Fit"), "zoom-out stops at Fit");
        let _ = desktop.frame();

        // A broken PNG reports an error in Files and keeps the open image.
        desktop.open_app(AppKind::Files);
        let broken_y = row_y(&desktop, "broken.png");
        click(&mut desktop, list_x, broken_y);
        let (status, preview_dims) = desktop
            .windows
            .iter()
            .find_map(|window| match &window.state {
                AppState::Files(files) => Some(files.status.clone()),
                _ => None,
            })
            .map(|status| {
                let dims = desktop
                    .windows
                    .iter()
                    .find_map(|window| match &window.state {
                        AppState::Preview(preview) => preview.dimensions(),
                        _ => None,
                    });
                (status, dims)
            })
            .expect("Files window");
        assert!(status.starts_with("Cannot preview:"), "{status}");
        assert_eq!(preview_dims, Some((64, 40)));
        assert_eq!(desktop.window_count(), 2, "Files and one Preview window");
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn alt_tab_cycles_focus_between_open_windows() {
        let (mut desktop, dir) = test_desktop("alt-tab");
        desktop.open_app(AppKind::Calculator);
        desktop.open_app(AppKind::Notes);
        desktop.open_app(AppKind::Calendar);
        let focused_kind = |desktop: &Desktop| {
            desktop
                .focused_index()
                .map(|index| desktop.windows[index].kind)
        };
        assert_eq!(focused_kind(&desktop), Some(AppKind::Calendar));
        let alt = Modifiers {
            shift: false,
            ctrl: false,
            alt: true,
        };
        // Alt+Tab goes to the previously focused window (Notes), then toggles
        // back to Calendar; Shift+Alt+Tab moves the other way to Calculator.
        let _ = desktop.handle_input(DesktopInput::Key {
            key: Key::Tab,
            mods: alt,
        });
        assert_eq!(focused_kind(&desktop), Some(AppKind::Notes));
        let _ = desktop.handle_input(DesktopInput::Key {
            key: Key::Tab,
            mods: alt,
        });
        assert_eq!(focused_kind(&desktop), Some(AppKind::Calendar));
        let alt_shift = Modifiers { shift: true, ..alt };
        let _ = desktop.handle_input(DesktopInput::Key {
            key: Key::Tab,
            mods: alt_shift,
        });
        assert_eq!(focused_kind(&desktop), Some(AppKind::Calculator));
        // Without Alt, Tab does not switch windows.
        let _ = desktop.handle_input(DesktopInput::Key {
            key: Key::Tab,
            mods: Modifiers::default(),
        });
        assert_eq!(focused_kind(&desktop), Some(AppKind::Calculator));
        let _ = desktop.frame();
        let _ = fs::remove_dir_all(&dir);
    }
}
