//! Host preview renderer for the RustyOS desktop shell.
//!
//! Renders one or more desktop scenarios to PNG files on the host so the UI
//! can be inspected quickly without booting the VM. This is a developer tool;
//! the real desktop runs in `rustyos-init` inside the VM.

#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use glass_render::RectF;
use rustyos_shell::apps::AppKind;
use rustyos_shell::keys::Key;
use rustyos_shell::layout::{
    dock_icon_center, dock_layout, gallery_layout, installer_layout, settings_layout,
    system_menu_layout, window_content_rect, SystemMenuItem,
};
use rustyos_shell::Desktop;

struct Options {
    out: PathBuf,
    width: u32,
    height: u32,
    scenario: String,
}

fn parse_options() -> Result<Options, String> {
    let mut out = PathBuf::from("desktop-preview.png");
    let mut width = 1280u32;
    let mut height = 800u32;
    let mut scenario = "desktop".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = PathBuf::from(args.next().ok_or("--out needs a path")?),
            "--width" => {
                width = args
                    .next()
                    .ok_or("--width needs a number")?
                    .parse()
                    .map_err(|_| "bad --width")?
            }
            "--height" => {
                height = args
                    .next()
                    .ok_or("--height needs a number")?
                    .parse()
                    .map_err(|_| "bad --height")?
            }
            "--scenario" => scenario = args.next().ok_or("--scenario needs a name")?,
            "--all" => scenario = "all".to_string(),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Options {
        out,
        width,
        height,
        scenario,
    })
}

fn click_dock(desktop: &mut Desktop, index: usize) {
    let layout = dock_layout(desktop.width(), desktop.height());
    let (x, y) = dock_icon_center(&layout, index);
    desktop.click(x, y);
}

fn click_center(desktop: &mut Desktop, rect: RectF) {
    desktop.click(rect.center_x(), rect.center_y());
}

fn seed_home(home: &PathBuf) {
    let _ = fs::remove_dir_all(home);
    let _ = fs::create_dir_all(home.join("Documents"));
    let _ = fs::create_dir_all(home.join("Projects"));
    let _ = fs::create_dir_all(home.join("Music"));
    let _ = fs::create_dir_all(home.join("Pictures"));
    let _ = fs::create_dir_all(home.join(".config/rustyos"));
    let _ = fs::create_dir_all(home.join(".local/share/Trash/files"));
    let _ = fs::create_dir_all(home.join("Downloads"));
    if let Ok(sample) = rustyos_shell::compat::welcome_package() {
        let _ = fs::write(
            home.join("Downloads/Hello-RustyOS-1.0-linux.tar.gz"),
            sample,
        );
    }
    let _ = fs::write(
        home.join("README.txt"),
        "Welcome to RustyOS.\nThis desktop is a software renderer preview.\nClick a text file in Files to open it in Notes.\n",
    );
    let _ = fs::write(home.join("hello.txt"), "Hello from /home/rusty!\n");
    let _ = fs::write(
        home.join("Documents/ideas.txt"),
        "RustyOS ideas\n- Real input through evdev\n- Live theme and wallpaper\n- Tiny static init\n",
    );
}

fn render_scenario(desktop: &mut Desktop, scenario: &str) {
    match scenario {
        "desktop" => {}
        "files" => {
            let icons = rustyos_shell::layout::desktop_icon_rects();
            click_center(desktop, icons[0].1);
        }
        "terminal" => {
            click_dock(desktop, AppKind::Terminal.dock_index());
            desktop.type_text("echo hello from RustyOS");
        }
        "calculator" => {
            click_dock(desktop, AppKind::Calculator.dock_index());
            desktop.type_text("6*7");
            desktop.press_key(Key::Enter);
        }
        "notes" => {
            click_dock(desktop, AppKind::Notes.dock_index());
            desktop.type_text("RustyOS desktop preview");
            desktop.press_key(Key::Enter);
            desktop.type_text("Type here, then press Save or Ctrl+S.");
            desktop.press_key(Key::Enter);
            desktop.type_text("Notes live in /home/rusty/Documents.");
        }
        "settings" => {
            click_dock(desktop, AppKind::Settings.dock_index());
        }
        "gallery" => {
            click_dock(desktop, AppKind::Gallery.dock_index());
        }
        "calendar" => {
            click_dock(desktop, AppKind::Calendar.dock_index());
        }
        "activity" => {
            click_dock(desktop, AppKind::Activity.dock_index());
        }
        "installer" => {
            click_dock(desktop, AppKind::Installer.dock_index());
        }
        "installer-installed" => {
            click_dock(desktop, AppKind::Installer.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Installer) {
                let il = installer_layout(window_content_rect(rect));
                click_center(desktop, il.primary);
            }
        }
        "installer-runtimes" => {
            click_dock(desktop, AppKind::Installer.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Installer) {
                let il = installer_layout(window_content_rect(rect));
                click_center(desktop, il.tabs[2]);
            }
        }
        "launcher" => {
            let mb = desktop.menu_bar();
            click_center(desktop, mb.search);
            desktop.type_text("cal");
        }
        "launcher-all" => {
            let mb = desktop.menu_bar();
            click_center(desktop, mb.search);
        }
        "control" => {
            let mb = desktop.menu_bar();
            click_center(desktop, mb.control);
        }
        "system-menu" => {
            let mb = desktop.menu_bar();
            click_center(desktop, mb.system);
        }
        "about" => {
            let mb = desktop.menu_bar();
            click_center(desktop, mb.system);
            let (_, items) = system_menu_layout();
            let about = items
                .iter()
                .find(|(item, _)| *item == SystemMenuItem::About)
                .unwrap()
                .1;
            click_center(desktop, about);
        }
        "confirm" => {
            let mb = desktop.menu_bar();
            click_center(desktop, mb.system);
            let (_, items) = system_menu_layout();
            let shutdown = items
                .iter()
                .find(|(item, _)| *item == SystemMenuItem::Shutdown)
                .unwrap()
                .1;
            click_center(desktop, shutdown);
        }
        "settings-light" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.theme_buttons[1]);
                click_center(desktop, sl.wallpaper_cards[2]);
                let accent = sl.accent_centers[1];
                desktop.click(accent.0, accent.1);
            }
        }
        "settings-classic" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.theme_buttons[2]);
                click_center(desktop, sl.reduce_toggle);
            }
        }
        "settings-desktop" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.tabs[1]);
                click_center(desktop, sl.show_hidden_toggle);
            }
        }
        "settings-display" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.tabs[2]);
                click_center(desktop, sl.brightness_buttons[1]);
                click_center(desktop, sl.night_light_toggle);
            }
        }
        "settings-accessibility" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.tabs[3]);
                click_center(desktop, sl.reduce_motion_toggle);
                click_center(desktop, sl.high_contrast_toggle);
                click_center(desktop, sl.large_pointer_toggle);
            }
        }
        "settings-datetime" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.tabs[4]);
                click_center(desktop, sl.clock_24h_toggle);
                desktop.set_clock_time(13 * 3600 + 5 * 60);
            }
        }
        "settings-system" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.tabs[5]);
            }
        }
        "apps" => {
            click_dock(desktop, AppKind::Notes.dock_index());
            desktop.type_text("Meeting notes");
            desktop.press_key(Key::Enter);
            desktop.type_text("- Desktop preview works");
            click_dock(desktop, AppKind::Calculator.dock_index());
            desktop.type_text("12*12");
            desktop.press_key(Key::Enter);
            click_dock(desktop, AppKind::Terminal.dock_index());
            desktop.type_text("echo ready");
        }
        "light-apps" => {
            click_dock(desktop, AppKind::Settings.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Settings) {
                let sl = settings_layout(window_content_rect(rect));
                click_center(desktop, sl.theme_buttons[1]);
                click_center(desktop, sl.wallpaper_cards[1]);
            }
            click_dock(desktop, AppKind::Files.dock_index());
            click_dock(desktop, AppKind::Calculator.dock_index());
            desktop.type_text("7*8");
            desktop.press_key(Key::Enter);
        }
        "gallery-click" => {
            click_dock(desktop, AppKind::Gallery.dock_index());
            if let Some(rect) = desktop.window_rect_of(AppKind::Gallery) {
                let cards = gallery_layout(window_content_rect(rect));
                click_center(desktop, cards[3]);
            }
        }
        _ => {}
    }
}

fn main() {
    let options = match parse_options() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("preview error: {error}");
            std::process::exit(2);
        }
    };
    let home = std::env::temp_dir().join(format!("rustyos-preview-{}", std::process::id()));
    seed_home(&home);
    let scenarios: Vec<String> = if options.scenario == "all" {
        [
            "desktop",
            "files",
            "terminal",
            "calculator",
            "notes",
            "settings",
            "gallery",
            "calendar",
            "activity",
            "installer",
            "installer-installed",
            "installer-runtimes",
            "launcher",
            "control",
            "system-menu",
            "about",
            "confirm",
            "settings-light",
            "settings-desktop",
            "settings-display",
            "settings-accessibility",
            "settings-datetime",
            "settings-system",
            "apps",
            "light-apps",
            "gallery-click",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect()
    } else {
        vec![options.scenario.clone()]
    };
    for scenario in &scenarios {
        seed_home(&home);
        let mut desktop = Desktop::new(
            options.width,
            options.height,
            home.clone(),
            "09:41".to_string(),
            false,
        );
        render_scenario(&mut desktop, scenario);
        let canvas = desktop.frame();
        let out = if scenarios.len() == 1 {
            options.out.clone()
        } else {
            let stem = options
                .out
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "preview".to_string());
            let extension = options
                .out
                .extension()
                .map(|ext| ext.to_string_lossy().to_string())
                .unwrap_or_else(|| "png".to_string());
            options
                .out
                .with_file_name(format!("{stem}-{scenario}.{extension}"))
        };
        if let Some(parent) = out.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match canvas.write_png(&out) {
            Ok(()) => println!(
                "wrote {} ({}x{}, scenario={})",
                out.display(),
                options.width,
                options.height,
                scenario
            ),
            Err(error) => {
                eprintln!("failed to write {}: {error}", out.display());
                let _ = fs::remove_dir_all(&home);
                std::process::exit(1);
            }
        }
    }
    let _ = fs::remove_dir_all(&home);
}
