//! Tests for Photos/Preview formats, Files clipboard, notifications, Launcher
//! global search, system clipboard, fullscreen, and the Alt+Tab overlay.

use std::fs;
use std::path::PathBuf;

use crate::apps::*;
use crate::keys::{DesktopInput, Key, Modifiers, MouseButton};
use crate::settings::SettingsPage;
use crate::*;

fn test_desktop(name: &str) -> (Desktop, PathBuf) {
    let dir = std::env::temp_dir().join(format!("rustyos-extra-{}-{name}", std::process::id()));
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

fn press_key(desktop: &mut Desktop, key: Key, mods: Modifiers) {
    let _ = desktop.handle_input(DesktopInput::Key { key, mods });
}

fn ctrl() -> Modifiers {
    Modifiers {
        shift: false,
        ctrl: true,
        alt: false,
    }
}

#[test]
fn preview_rotates_and_runs_slideshow_over_folder_images() {
    let (mut desktop, dir) = test_desktop("preview-slides");
    fs::create_dir_all(dir.join("Pictures")).unwrap();
    let first = glass_render::Canvas::new(4, 2, design_tokens::Color::hex(0xAA3300))
        .encode_png()
        .unwrap();
    let second = glass_render::Canvas::new(3, 5, design_tokens::Color::hex(0x00AA33))
        .encode_png()
        .unwrap();
    fs::write(dir.join("Pictures/a.png"), &first).unwrap();
    fs::write(dir.join("Pictures/b.png"), &second).unwrap();

    desktop.open_app(AppKind::Files);
    desktop.open_files_at(dir.join("Pictures"));
    let content = window_content_rect(desktop.window_rect_of(AppKind::Files).unwrap());
    let fl = files_layout(content);
    // Entries are sorted by name: a.png is row 0.
    click(
        &mut desktop,
        fl.list.x + 60.0,
        fl.list.y + fl.row_height * 0.5,
    );
    let preview_rect = desktop.window_rect_of(AppKind::Preview).unwrap();
    let pl = preview_layout(window_content_rect(preview_rect));
    let _ = desktop.frame();

    // Rotate 90 degrees clockwise twice: 180 degrees; rendered frame stays valid.
    click(&mut desktop, pl.rotate.center_x(), pl.rotate.center_y());
    click(&mut desktop, pl.rotate.center_x(), pl.rotate.center_y());
    let (rotation, slides, name, dims) = desktop
        .windows
        .iter()
        .find_map(|window| match &window.state {
            AppState::Preview(preview) => Some((
                preview.rotation,
                preview.slides.len(),
                preview.file_name.clone(),
                preview.dimensions(),
            )),
            _ => None,
        })
        .expect("Preview window");
    assert_eq!(rotation, 180);
    assert_eq!(slides, 2);
    assert_eq!(name, "a.png");
    assert_eq!(dims, Some((4, 2)));
    let _ = desktop.frame();

    // Start the slideshow, then jump past the dwell time and tick.
    click(
        &mut desktop,
        pl.slideshow.center_x(),
        pl.slideshow.center_y(),
    );
    let started = desktop.windows.iter().any(|window| match &window.state {
        AppState::Preview(preview) => preview.slideshow && preview.can_slideshow(),
        _ => false,
    });
    assert!(started, "slideshow should start with two images");
    desktop.mono_origin = std::time::Instant::now() - std::time::Duration::from_secs(10);
    for window in &mut desktop.windows {
        if let AppState::Preview(preview) = &mut window.state {
            preview.slide_started_ms = 0;
        }
    }
    desktop.tick_live();
    let (name, dims, rotation, still_running) = desktop
        .windows
        .iter()
        .find_map(|window| match &window.state {
            AppState::Preview(preview) => Some((
                preview.file_name.clone(),
                preview.dimensions(),
                preview.rotation,
                preview.slideshow,
            )),
            _ => None,
        })
        .expect("Preview window");
    assert_eq!(name, "b.png");
    assert_eq!(dims, Some((3, 5)));
    assert_eq!(rotation, 0, "new slide resets rotation");
    assert!(still_running);
    let _ = desktop.frame();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn files_copy_cut_and_paste_work_from_footer_buttons() {
    let (mut desktop, dir) = test_desktop("files-clipboard");
    fs::create_dir_all(dir.join("Documents/target")).unwrap();
    desktop.open_app(AppKind::Files);
    let content = window_content_rect(desktop.window_rect_of(AppKind::Files).unwrap());
    let fl = files_layout(content);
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
        fl.list.y + row as f32 * fl.row_height + fl.row_height * 0.5
    };
    let list_x = fl.list.x + 60.0;

    // Create alpha.txt in Home with the file prompt, copy it, and paste it
    // into Documents/target.
    click(&mut desktop, fl.new_file.center_x(), fl.new_file.center_y());
    desktop.type_text("alpha.txt");
    press_key(&mut desktop, Key::Enter, Modifiers::default());
    assert!(dir.join("alpha.txt").exists());
    click(&mut desktop, fl.copy.center_x(), fl.copy.center_y());
    assert!(desktop.file_clipboard.is_some());
    click(
        &mut desktop,
        fl.documents.center_x(),
        fl.documents.center_y(),
    );
    let y = row_y(&desktop, "target");
    click(&mut desktop, list_x, y);
    click(&mut desktop, fl.paste.center_x(), fl.paste.center_y());
    assert!(dir.join("Documents/target/alpha.txt").exists());
    assert!(dir.join("alpha.txt").exists(), "copy keeps the source");

    // Create beta.txt in Home with the file prompt, cut it, and paste it into
    // Documents/target.
    click(&mut desktop, fl.home.center_x(), fl.home.center_y());
    click(&mut desktop, fl.new_file.center_x(), fl.new_file.center_y());
    desktop.type_text("beta.txt");
    press_key(&mut desktop, Key::Enter, Modifiers::default());
    assert!(dir.join("beta.txt").exists());
    click(&mut desktop, fl.cut.center_x(), fl.cut.center_y());
    click(
        &mut desktop,
        fl.documents.center_x(),
        fl.documents.center_y(),
    );
    let y = row_y(&desktop, "target");
    click(&mut desktop, list_x, y);
    click(&mut desktop, fl.paste.center_x(), fl.paste.center_y());
    assert!(!dir.join("beta.txt").exists(), "cut removes the source");
    assert!(dir.join("Documents/target/beta.txt").exists());
    assert!(desktop.file_clipboard.is_none(), "cut clipboard clears");
    let _ = desktop.frame();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn notification_center_handles_timer_screenshot_dnd_and_clear() {
    let (mut desktop, dir) = test_desktop("notifications");
    desktop.open_app(AppKind::Clock);
    for window in &mut desktop.windows {
        if let AppState::Clock(clock_state) = &mut window.state {
            clock_state.timer.running = true;
            clock_state.timer.finished = false;
            clock_state.timer.base_remaining_ms = 0;
            clock_state.timer.started_ms = 0;
        }
    }
    desktop.tick_live();
    assert_eq!(desktop.notifications.len(), 1);
    assert_eq!(desktop.notifications[0].title, "Clock");
    assert_eq!(desktop.notifications[0].body, "Time's up!");

    let mb = desktop.menu_bar();
    click(&mut desktop, mb.control.center_x(), mb.control.center_y());
    let cc = control_center_layout(desktop.width());
    click(
        &mut desktop,
        cc.screenshot_button.center_x(),
        cc.screenshot_button.center_y(),
    );
    assert_eq!(desktop.notifications.len(), 2);
    assert_eq!(desktop.notifications[0].title, "Screenshot saved");

    // Click the menu bar clock to open the notification center.
    let mb = desktop.menu_bar();
    click(&mut desktop, mb.clock.center_x(), mb.clock.center_y());
    assert!(desktop.notifications_open);
    let _ = desktop.frame();

    // Do Not Disturb suppresses new notifications.
    let nl = notifications_layout(desktop.width());
    click(
        &mut desktop,
        nl.dnd_toggle.center_x(),
        nl.dnd_toggle.center_y(),
    );
    assert!(desktop.do_not_disturb);
    let _ = desktop.take_screenshot();
    assert_eq!(desktop.notifications.len(), 2);

    // Clear removes all visible notifications.
    let nl = notifications_layout(desktop.width());
    click(&mut desktop, nl.clear.center_x(), nl.clear.center_y());
    assert!(desktop.notifications.is_empty());
    let _ = desktop.frame();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn launcher_searches_reminders_files_and_settings() {
    let (mut desktop, dir) = test_desktop("launcher-search");
    fs::write(dir.join("Documents/budget-plan.txt"), "numbers").unwrap();
    fs::write(
        dir.join(crate::apps::REMINDERS_RELATIVE_PATH),
        "[ ] Pay rent\n[x] Old task\n",
    )
    .unwrap();

    let mb = desktop.menu_bar();
    click(&mut desktop, mb.search.center_x(), mb.search.center_y());
    assert!(desktop.launcher_open);
    desktop.type_text("rent");
    assert!(
        desktop
            .launcher_results
            .iter()
            .any(|result| matches!(result, LauncherResult::Reminder(text) if text == "Pay rent")),
        "results: {:?}",
        desktop.launcher_results
    );
    let _ = desktop.frame();
    press_key(&mut desktop, Key::Enter, Modifiers::default());
    assert!(
        desktop
            .windows
            .iter()
            .any(|window| window.kind == AppKind::Reminders),
        "Enter opens the reminder app"
    );

    let mb = desktop.menu_bar();
    click(&mut desktop, mb.search.center_x(), mb.search.center_y());
    desktop.type_text("budget");
    assert!(desktop.launcher_results.iter().any(|result| {
        matches!(result, LauncherResult::File(path) if path.ends_with("Documents/budget-plan.txt"))
    }));
    press_key(&mut desktop, Key::Enter, Modifiers::default());
    assert!(desktop.windows.iter().any(|window| {
        window.kind == AppKind::Notes && window.title.contains("budget-plan.txt")
    }));

    let mb = desktop.menu_bar();
    click(&mut desktop, mb.search.center_x(), mb.search.center_y());
    desktop.type_text("display");
    assert!(desktop.launcher_results.iter().any(|result| {
        matches!(result, LauncherResult::Setting(page) if *page == SettingsPage::Display)
    }));
    press_key(&mut desktop, Key::Enter, Modifiers::default());
    let page = desktop
        .windows
        .iter()
        .find_map(|window| match &window.state {
            AppState::Settings(settings) => Some(settings.page),
            _ => None,
        });
    assert_eq!(page, Some(SettingsPage::Display));
    let _ = desktop.frame();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clipboard_fullscreen_and_alt_tab_overlay_work_together() {
    let (mut desktop, dir) = test_desktop("clipboard-polish");
    desktop.open_app(AppKind::Calculator);
    desktop.type_text("6*7");
    press_key(&mut desktop, Key::Enter, Modifiers::default());
    press_key(&mut desktop, Key::Char('c'), ctrl());
    assert_eq!(desktop.clipboard, "42");

    // Reminders pastes from the shared shell clipboard.
    desktop.open_app(AppKind::Reminders);
    press_key(&mut desktop, Key::Char('v'), ctrl());
    let input = desktop
        .windows
        .iter()
        .find_map(|window| match &window.state {
            AppState::Reminders(reminders) => Some(reminders.input.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(input, "42");

    // Full Screen fills the workspace; a second click restores the old rect.
    let before = desktop.window_rect_of(AppKind::Reminders).unwrap();
    let mb = desktop.menu_bar();
    click(&mut desktop, mb.app.center_x(), mb.app.center_y());
    assert!(desktop.app_menu_open);
    let (_, items) = app_menu_layout(mb.app);
    let (_, fullscreen) = items
        .iter()
        .find(|(item, _)| *item == AppMenuItem::Fullscreen)
        .expect("Full Screen item");
    click(&mut desktop, fullscreen.center_x(), fullscreen.center_y());
    let ws = workspace_rect(desktop.width(), desktop.height());
    let full = desktop.window_rect_of(AppKind::Reminders).unwrap();
    assert!((full.w - ws.w).abs() < 0.5 && (full.h - ws.h).abs() < 0.5);
    let mb = desktop.menu_bar();
    click(&mut desktop, mb.app.center_x(), mb.app.center_y());
    let (_, items) = app_menu_layout(mb.app);
    let (_, fullscreen) = items
        .iter()
        .find(|(item, _)| *item == AppMenuItem::Fullscreen)
        .expect("Full Screen item");
    click(&mut desktop, fullscreen.center_x(), fullscreen.center_y());
    let restored = desktop.window_rect_of(AppKind::Reminders).unwrap();
    assert!((restored.x - before.x).abs() < 0.5 && (restored.w - before.w).abs() < 0.5);

    // Alt+Tab switches to the previous window and shows the switcher overlay;
    // the next non-Tab key closes it.
    let alt = Modifiers {
        shift: false,
        ctrl: false,
        alt: true,
    };
    press_key(&mut desktop, Key::Tab, alt);
    let focused_kind = desktop
        .focused_index()
        .map(|index| desktop.windows[index].kind);
    assert_eq!(focused_kind, Some(AppKind::Calculator));
    assert!(desktop.alt_switcher_until.is_some());
    let _ = desktop.frame();
    press_key(&mut desktop, Key::Escape, Modifiers::default());
    assert!(desktop.alt_switcher_until.is_none());
    let _ = desktop.frame();
    let _ = fs::remove_dir_all(&dir);
}
