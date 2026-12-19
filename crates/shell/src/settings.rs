//! Session settings and their simple typed `toml`-style config file.

use std::fs;
use std::path::Path;

use design_tokens::theme::Accent;
use design_tokens::{Appearance, Color, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemePreset {
    DarkGlass,
    LightGlass,
    Classic,
}

impl ThemePreset {
    pub const ALL: [ThemePreset; 3] = [
        ThemePreset::DarkGlass,
        ThemePreset::LightGlass,
        ThemePreset::Classic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemePreset::DarkGlass => "Dark Glass",
            ThemePreset::LightGlass => "Light Glass",
            ThemePreset::Classic => "Classic",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            ThemePreset::DarkGlass => "Dark",
            ThemePreset::LightGlass => "Light",
            ThemePreset::Classic => "Classic",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ThemePreset::DarkGlass => "dark-glass",
            ThemePreset::LightGlass => "light-glass",
            ThemePreset::Classic => "classic",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "dark-glass" | "dark" => Some(ThemePreset::DarkGlass),
            "light-glass" | "light" => Some(ThemePreset::LightGlass),
            "classic" => Some(ThemePreset::Classic),
            _ => None,
        }
    }

    pub fn theme(self) -> Theme {
        match self {
            ThemePreset::DarkGlass => Theme::dark_glass(),
            ThemePreset::LightGlass => Theme::light_glass(),
            ThemePreset::Classic => Theme::classic_dark(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallpaperStyle {
    Aurora,
    Dune,
    Tide,
    Orchid,
}

impl WallpaperStyle {
    pub const ALL: [WallpaperStyle; 4] = [
        WallpaperStyle::Aurora,
        WallpaperStyle::Dune,
        WallpaperStyle::Tide,
        WallpaperStyle::Orchid,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WallpaperStyle::Aurora => "Aurora",
            WallpaperStyle::Dune => "Dune",
            WallpaperStyle::Tide => "Tide",
            WallpaperStyle::Orchid => "Orchid",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            WallpaperStyle::Aurora => "aurora",
            WallpaperStyle::Dune => "dune",
            WallpaperStyle::Tide => "tide",
            WallpaperStyle::Orchid => "orchid",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "aurora" => Some(WallpaperStyle::Aurora),
            "dune" => Some(WallpaperStyle::Dune),
            "tide" => Some(WallpaperStyle::Tide),
            "orchid" => Some(WallpaperStyle::Orchid),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brightness {
    Low,
    Medium,
    High,
}

impl Brightness {
    pub const ALL: [Brightness; 3] = [Brightness::Low, Brightness::Medium, Brightness::High];

    pub fn label(self) -> &'static str {
        match self {
            Brightness::Low => "Low",
            Brightness::Medium => "Medium",
            Brightness::High => "High",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Brightness::Low => "low",
            Brightness::Medium => "medium",
            Brightness::High => "high",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "low" | "dim" => Some(Brightness::Low),
            "medium" | "normal" => Some(Brightness::Medium),
            "high" | "bright" => Some(Brightness::High),
            _ => None,
        }
    }

    /// Black overlay alpha used for the software brightness filter.
    pub fn dim_alpha(self) -> u8 {
        match self {
            Brightness::Low => 64,
            Brightness::Medium => 30,
            Brightness::High => 0,
        }
    }
}

/// Pages in the System Settings app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Desktop,
    Display,
    Accessibility,
    DateTime,
    System,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 6] = [
        SettingsPage::Appearance,
        SettingsPage::Desktop,
        SettingsPage::Display,
        SettingsPage::Accessibility,
        SettingsPage::DateTime,
        SettingsPage::System,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsPage::Appearance => "Appearance",
            SettingsPage::Desktop => "Desktop",
            SettingsPage::Display => "Display",
            SettingsPage::Accessibility => "Accessibility",
            SettingsPage::DateTime => "Date & Time",
            SettingsPage::System => "System",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            SettingsPage::Appearance => "appearance",
            SettingsPage::Desktop => "desktop",
            SettingsPage::Display => "display",
            SettingsPage::Accessibility => "accessibility",
            SettingsPage::DateTime => "date-time",
            SettingsPage::System => "system",
        }
    }
}

pub fn accent_id(accent: Accent) -> &'static str {
    match accent {
        Accent::Blue => "blue",
        Accent::Purple => "purple",
        Accent::Pink => "pink",
        Accent::Red => "red",
        Accent::Orange => "orange",
        Accent::Yellow => "yellow",
        Accent::Green => "green",
        Accent::Graphite => "graphite",
    }
}

pub fn accent_from_id(text: &str) -> Option<Accent> {
    match text.trim().to_ascii_lowercase().as_str() {
        "blue" => Some(Accent::Blue),
        "purple" => Some(Accent::Purple),
        "pink" => Some(Accent::Pink),
        "red" => Some(Accent::Red),
        "orange" => Some(Accent::Orange),
        "yellow" => Some(Accent::Yellow),
        "green" => Some(Accent::Green),
        "graphite" => Some(Accent::Graphite),
        _ => None,
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Session-wide settings. Saved to a small typed TOML file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionSettings {
    // Appearance
    pub theme: ThemePreset,
    pub accent: Accent,
    pub reduce_transparency: bool,
    pub wallpaper: WallpaperStyle,
    // Desktop and Files
    pub show_desktop_icons: bool,
    pub show_dock: bool,
    pub show_hidden_files: bool,
    // Display
    pub brightness: Brightness,
    pub night_light: bool,
    // Accessibility
    pub reduce_motion: bool,
    pub high_contrast: bool,
    pub large_pointer: bool,
    // Date and time
    pub clock_24h: bool,
    pub clock_show_date: bool,
}

impl Default for SessionSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreset::DarkGlass,
            accent: Accent::Blue,
            reduce_transparency: false,
            wallpaper: WallpaperStyle::Aurora,
            show_desktop_icons: true,
            show_dock: true,
            show_hidden_files: false,
            brightness: Brightness::High,
            night_light: false,
            reduce_motion: false,
            high_contrast: false,
            large_pointer: false,
            clock_24h: false,
            clock_show_date: true,
        }
    }
}

impl SessionSettings {
    pub fn resolved_theme(&self) -> Theme {
        let base = self.theme.theme();
        let appearance = base.appearance;
        let mut theme = base
            .with_accent(self.accent.color(appearance))
            .with_reduce_transparency(self.reduce_transparency || self.high_contrast)
            .with_reduce_motion(self.reduce_motion);
        if self.high_contrast {
            let p = &mut theme.palette;
            match appearance {
                Appearance::Dark => {
                    p.desktop = Color::BLACK;
                    p.window_bg = Color::hex(0x050505);
                    p.content_bg = Color::hex(0x0A0A0A);
                    p.sidebar_bg = Color::hex(0x101010);
                    p.titlebar_bg = Color::hex(0x121212);
                    p.text_primary = Color::WHITE;
                    p.text_secondary = Color::hex(0xF2F2F2);
                    p.text_tertiary = Color::hex(0xE0E0E0);
                    p.text_quaternary = Color::hex(0xCFCFCF);
                    p.separator = Color::WHITE.with_alpha(120);
                    p.fill_subtle = Color::WHITE.with_alpha(22);
                    p.fill = Color::WHITE.with_alpha(34);
                    p.fill_strong = Color::WHITE.with_alpha(58);
                    p.highlight = Color::WHITE.with_alpha(210);
                }
                Appearance::Light => {
                    p.window_bg = Color::WHITE;
                    p.content_bg = Color::WHITE;
                    p.sidebar_bg = Color::hex(0xF2F2F2);
                    p.titlebar_bg = Color::WHITE;
                    p.text_primary = Color::BLACK;
                    p.text_secondary = Color::hex(0x111111);
                    p.text_tertiary = Color::hex(0x222222);
                    p.text_quaternary = Color::hex(0x333333);
                    p.separator = Color::BLACK.with_alpha(110);
                    p.fill_subtle = Color::BLACK.with_alpha(16);
                    p.fill = Color::BLACK.with_alpha(26);
                    p.fill_strong = Color::BLACK.with_alpha(44);
                }
            }
        }
        theme
    }

    pub fn to_toml(&self) -> String {
        format!(
            "# RustyOS settings\ntheme = \"{}\"\naccent = \"{}\"\nreduce_transparency = {}\nwallpaper = \"{}\"\nshow_desktop_icons = {}\nshow_dock = {}\nshow_hidden_files = {}\nbrightness = \"{}\"\nnight_light = {}\nreduce_motion = {}\nhigh_contrast = {}\nlarge_pointer = {}\nclock_24h = {}\nclock_show_date = {}\n",
            self.theme.id(),
            accent_id(self.accent),
            self.reduce_transparency,
            self.wallpaper.id(),
            self.show_desktop_icons,
            self.show_dock,
            self.show_hidden_files,
            self.brightness.id(),
            self.night_light,
            self.reduce_motion,
            self.high_contrast,
            self.large_pointer,
            self.clock_24h,
            self.clock_show_date,
        )
    }

    pub fn from_toml(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, raw_value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = raw_value.trim().trim_matches('"');
            match key {
                "theme" => {
                    if let Some(theme) = ThemePreset::parse(value) {
                        settings.theme = theme;
                    }
                }
                "accent" => {
                    if let Some(accent) = accent_from_id(value) {
                        settings.accent = accent;
                    }
                }
                "reduce_transparency" => {
                    if let Some(value) = parse_bool(value) {
                        settings.reduce_transparency = value;
                    }
                }
                "wallpaper" => {
                    if let Some(wallpaper) = WallpaperStyle::parse(value) {
                        settings.wallpaper = wallpaper;
                    }
                }
                "show_desktop_icons" => {
                    if let Some(value) = parse_bool(value) {
                        settings.show_desktop_icons = value;
                    }
                }
                "show_dock" => {
                    if let Some(value) = parse_bool(value) {
                        settings.show_dock = value;
                    }
                }
                "show_hidden_files" => {
                    if let Some(value) = parse_bool(value) {
                        settings.show_hidden_files = value;
                    }
                }
                "brightness" => {
                    if let Some(value) = Brightness::parse(value) {
                        settings.brightness = value;
                    }
                }
                "night_light" => {
                    if let Some(value) = parse_bool(value) {
                        settings.night_light = value;
                    }
                }
                "reduce_motion" => {
                    if let Some(value) = parse_bool(value) {
                        settings.reduce_motion = value;
                    }
                }
                "high_contrast" => {
                    if let Some(value) = parse_bool(value) {
                        settings.high_contrast = value;
                    }
                }
                "large_pointer" => {
                    if let Some(value) = parse_bool(value) {
                        settings.large_pointer = value;
                    }
                }
                "clock_24h" => {
                    if let Some(value) = parse_bool(value) {
                        settings.clock_24h = value;
                    }
                }
                "clock_show_date" => {
                    if let Some(value) = parse_bool(value) {
                        settings.clock_show_date = value;
                    }
                }
                _ => {}
            }
        }
        settings
    }

    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::write(path, self.to_toml()).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_resolve_to_dark_glass_aurora() {
        let s = SessionSettings::default();
        assert_eq!(s.theme, ThemePreset::DarkGlass);
        assert_eq!(s.accent, Accent::Blue);
        assert_eq!(s.wallpaper, WallpaperStyle::Aurora);
        assert!(!s.reduce_transparency);
        assert!(s.show_desktop_icons);
        assert!(s.show_dock);
        assert!(!s.show_hidden_files);
        assert_eq!(s.brightness, Brightness::High);
        assert!(!s.night_light);
        assert!(!s.reduce_motion);
        assert!(!s.high_contrast);
        assert!(!s.large_pointer);
        assert!(!s.clock_24h);
        assert!(s.clock_show_date);
    }

    #[test]
    fn settings_roundtrip_through_toml() {
        let s = SessionSettings {
            theme: ThemePreset::LightGlass,
            accent: Accent::Purple,
            reduce_transparency: true,
            wallpaper: WallpaperStyle::Tide,
            show_desktop_icons: false,
            show_dock: false,
            show_hidden_files: true,
            brightness: Brightness::Low,
            night_light: true,
            reduce_motion: true,
            high_contrast: true,
            large_pointer: true,
            clock_24h: true,
            clock_show_date: false,
        };
        let text = s.to_toml();
        assert!(text.contains("theme = \"light-glass\""));
        assert!(text.contains("accent = \"purple\""));
        assert!(text.contains("reduce_transparency = true"));
        assert!(text.contains("show_desktop_icons = false"));
        assert!(text.contains("show_dock = false"));
        assert!(text.contains("show_hidden_files = true"));
        assert!(text.contains("brightness = \"low\""));
        assert!(text.contains("night_light = true"));
        assert!(text.contains("reduce_motion = true"));
        assert!(text.contains("high_contrast = true"));
        assert!(text.contains("large_pointer = true"));
        assert!(text.contains("clock_24h = true"));
        assert!(text.contains("clock_show_date = false"));
        assert_eq!(SessionSettings::from_toml(&text), s);
    }

    #[test]
    fn legacy_file_keeps_new_defaults() {
        let s = SessionSettings::from_toml(
            "theme = \"classic\"\naccent = \"green\"\nreduce_transparency = true\nwallpaper = \"dune\"\n",
        );
        assert_eq!(s.theme, ThemePreset::Classic);
        assert_eq!(s.wallpaper, WallpaperStyle::Dune);
        assert!(s.show_desktop_icons);
        assert!(s.show_dock);
        assert_eq!(s.brightness, Brightness::High);
        assert!(!s.clock_24h);
        assert!(s.clock_show_date);
    }

    #[test]
    fn unknown_values_fall_back_safely() {
        let s = SessionSettings::from_toml(
            "# comment\ntheme = \"neon\"\naccent = 7\nwallpaper = \"dune\"\nreduce_transparency = maybe\nbrightness = \"ultra\"\nclock_24h = perhaps\n",
        );
        assert_eq!(s.theme, ThemePreset::DarkGlass);
        assert_eq!(s.accent, Accent::Blue);
        assert_eq!(s.wallpaper, WallpaperStyle::Dune);
        assert!(!s.reduce_transparency);
        assert_eq!(s.brightness, Brightness::High);
        assert!(!s.clock_24h);
    }

    #[test]
    fn accessibility_settings_change_the_resolved_theme() {
        let base = SessionSettings::default().resolved_theme();
        let accessible = SessionSettings {
            reduce_motion: true,
            high_contrast: true,
            ..SessionSettings::default()
        }
        .resolved_theme();
        assert!(accessible.reduce_motion);
        assert!(accessible.reduce_transparency);
        assert!(accessible.uses_opaque_surfaces());
        assert_ne!(
            accessible.palette.text_secondary,
            base.palette.text_secondary
        );
        assert_ne!(accessible.palette.separator, base.palette.separator);
    }

    #[test]
    fn brightness_ids_and_overlay_alpha_are_ordered() {
        assert_eq!(Brightness::parse("dim"), Some(Brightness::Low));
        assert_eq!(Brightness::parse("normal"), Some(Brightness::Medium));
        assert_eq!(Brightness::parse("bright"), Some(Brightness::High));
        assert!(Brightness::Low.dim_alpha() > Brightness::Medium.dim_alpha());
        assert_eq!(Brightness::High.dim_alpha(), 0);
    }
}
