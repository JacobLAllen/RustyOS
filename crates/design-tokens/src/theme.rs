//! Theme palettes, glass materials, and accessibility fallbacks.

use crate::color::Color;
use crate::tokens::{blur, elevation, spacing};

/// Light or dark appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

/// Visual theme variant. Glass is the default; Classic is the low-end fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeVariant {
    Glass,
    Classic,
}

/// Named glass materials from the visual specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    GlassRegular,
    GlassClear,
    GlassThick,
    GlassTinted,
}

/// Soft shadow recipe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Color,
    pub offset_y: f32,
    pub sigma: f32,
}

/// Resolved material appearance for one theme and appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassSurface {
    /// Translucent fill composited over the backdrop.
    pub fill: Color,
    /// Opaque fill used for Reduce Transparency and Classic themes.
    pub fallback: Color,
    /// Backdrop blur tier in logical pixels; 0 means no blur.
    pub blur_radius: f32,
    /// 1 px inner highlight tint.
    pub highlight: Color,
    /// Thin outer border tint.
    pub border: Color,
    /// Top sheen tint used for the specular edge.
    pub sheen: Color,
    /// Wide, low-opacity ambient shadow.
    pub ambient: Shadow,
    /// Tight contact shadow.
    pub contact: Shadow,
}

impl GlassSurface {
    /// Render fill. Solid when Reduce Transparency or Classic disables glass.
    pub fn effective_fill(&self, opaque: bool) -> Color {
        if opaque {
            self.fallback.with_alpha(255)
        } else {
            self.fill
        }
    }

    /// Effective blur radius. Zero when glass is disabled.
    pub fn effective_blur(&self) -> f32 {
        self.blur_radius
    }
}

/// Opaque and translucent colors for one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub desktop: Color,
    pub splash_from: Color,
    pub splash_to: Color,
    pub splash_glow_warm: Color,
    pub splash_glow_cool: Color,
    pub window_bg: Color,
    pub content_bg: Color,
    pub sidebar_bg: Color,
    pub titlebar_bg: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_tertiary: Color,
    pub text_quaternary: Color,
    pub text_on_accent: Color,
    pub separator: Color,
    pub fill_subtle: Color,
    pub fill: Color,
    pub fill_strong: Color,
    pub selection: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub accent_border: Color,
    pub control_close: Color,
    pub control_minimize: Color,
    pub control_zoom: Color,
    pub dock_indicator: Color,
    pub highlight: Color,
    pub scrollbar: Color,
    pub scrim: Color,
    pub shadow_tint: Color,
    pub icon_glyph: Color,
    pub icon_glyph_dark: Color,
}

/// Base colors for the original RustyOS app icon set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconPalette {
    pub files: Color,
    pub terminal: Color,
    pub notes: Color,
    pub settings: Color,
    pub photos: Color,
    pub music: Color,
    pub calculator: Color,
    pub activity: Color,
    pub calendar: Color,
    pub installer: Color,
    pub reminders: Color,
    pub clock: Color,
    pub preview: Color,
    pub trash: Color,
    pub folder: Color,
}

/// Glass recipes for each material, before accessibility fallback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialTokens {
    pub regular: GlassSurface,
    pub clear: GlassSurface,
    pub thick: GlassSurface,
    pub tinted: GlassSurface,
}

/// Complete resolved theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub appearance: Appearance,
    pub variant: ThemeVariant,
    pub accent: Color,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
    pub palette: Palette,
    pub materials: MaterialTokens,
    pub icons: IconPalette,
}

impl Theme {
    /// Default RustyOS look: dark appearance, Liquid Glass materials, blue accent.
    pub fn dark_glass() -> Self {
        Self::from_parts(Appearance::Dark, ThemeVariant::Glass, Accent::Blue)
    }

    /// Light appearance with Liquid Glass materials.
    pub fn light_glass() -> Self {
        Self::from_parts(Appearance::Light, ThemeVariant::Glass, Accent::Blue)
    }

    /// Flat dark theme for low-end hardware.
    pub fn classic_dark() -> Self {
        Self::from_parts(Appearance::Dark, ThemeVariant::Classic, Accent::Blue)
    }

    /// Flat light theme for low-end hardware.
    pub fn classic_light() -> Self {
        Self::from_parts(Appearance::Light, ThemeVariant::Classic, Accent::Blue)
    }

    fn from_parts(appearance: Appearance, variant: ThemeVariant, accent: Accent) -> Self {
        let accent_color = accent.color(appearance);
        let (mut palette, materials, icons) = match appearance {
            Appearance::Dark => (
                dark_palette(accent_color),
                dark_materials(accent_color),
                dark_icons(),
            ),
            Appearance::Light => (
                light_palette(accent_color),
                light_materials(accent_color),
                light_icons(),
            ),
        };
        palette.accent = accent_color;
        Self {
            appearance,
            variant,
            accent: accent_color,
            reduce_transparency: false,
            reduce_motion: false,
            palette,
            materials,
            icons,
        }
    }

    /// Replace the accent color (picker or one of the named accents).
    pub fn with_accent(mut self, accent: Color) -> Self {
        let opaque_accent = accent.with_alpha(255);
        self.accent = opaque_accent;
        self.palette.accent = opaque_accent;
        let soft_alpha = match self.appearance {
            Appearance::Dark => 46,
            Appearance::Light => 36,
        };
        self.palette.accent_soft = opaque_accent.with_alpha(soft_alpha);
        self.palette.accent_border = opaque_accent.lighten(0.18).with_alpha(150);
        self.palette.selection = match self.appearance {
            Appearance::Dark => opaque_accent.with_alpha(78),
            Appearance::Light => opaque_accent.with_alpha(58),
        };
        let fill_alpha = match self.appearance {
            Appearance::Dark => 56,
            Appearance::Light => 46,
        };
        self.materials.tinted = GlassSurface {
            fill: opaque_accent.with_alpha(fill_alpha),
            fallback: opaque_accent.mix(self.palette.window_bg, 0.72),
            highlight: opaque_accent.lighten(0.45).with_alpha(120),
            border: opaque_accent.lighten(0.2).with_alpha(150),
            ..self.materials.tinted
        };
        self
    }

    /// Enable the accessible opaque fallback for all glass surfaces.
    pub fn with_reduce_transparency(mut self, enabled: bool) -> Self {
        self.reduce_transparency = enabled;
        self
    }

    /// Replace movement with short cross-fades.
    pub fn with_reduce_motion(mut self, enabled: bool) -> Self {
        self.reduce_motion = enabled;
        self
    }

    /// True when glass surfaces must render as opaque tinted panels.
    pub fn uses_opaque_surfaces(&self) -> bool {
        self.reduce_transparency || self.variant == ThemeVariant::Classic
    }

    /// Resolve a material with the current accessibility and theme rules.
    pub fn surface(&self, material: Material) -> GlassSurface {
        let base = match material {
            Material::GlassRegular => self.materials.regular,
            Material::GlassClear => self.materials.clear,
            Material::GlassThick => self.materials.thick,
            Material::GlassTinted => self.materials.tinted,
        };
        if self.uses_opaque_surfaces() {
            GlassSurface {
                fill: base.fallback.with_alpha(255),
                fallback: base.fallback.with_alpha(255),
                blur_radius: 0.0,
                highlight: base.highlight.with_alpha(base.highlight.a / 3),
                border: base.border.with_alpha(base.border.a.clamp(40, 255)),
                sheen: base.sheen.with_alpha(0),
                ambient: Shadow {
                    color: base.ambient.color.with_alpha(base.ambient.color.a / 2),
                    offset_y: base.ambient.offset_y.min(8.0),
                    sigma: base.ambient.sigma.min(elevation::LOW_BLUR),
                },
                contact: Shadow {
                    color: base.contact.color.with_alpha(base.contact.color.a / 2),
                    offset_y: base.contact.offset_y.min(2.0),
                    sigma: base.contact.sigma.min(3.0),
                },
            }
        } else {
            base
        }
    }

    /// Primary text color for content on a window.
    pub fn text_primary(&self) -> Color {
        self.palette.text_primary
    }

    /// Opaque color behind primary text; used for contrast checks.
    pub fn base_window_color(&self) -> Color {
        self.palette.window_bg.with_alpha(255)
    }
}

/// Named system accents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 8] = [
        Accent::Blue,
        Accent::Purple,
        Accent::Pink,
        Accent::Red,
        Accent::Orange,
        Accent::Yellow,
        Accent::Green,
        Accent::Graphite,
    ];

    pub fn color(self, appearance: Appearance) -> Color {
        match (self, appearance) {
            (Accent::Blue, Appearance::Dark) => Color::hex(0x0A84FF),
            (Accent::Blue, Appearance::Light) => Color::hex(0x007AFF),
            (Accent::Purple, Appearance::Dark) => Color::hex(0xBF5AF2),
            (Accent::Purple, Appearance::Light) => Color::hex(0xAF52DE),
            (Accent::Pink, Appearance::Dark) => Color::hex(0xFF5C8A),
            (Accent::Pink, Appearance::Light) => Color::hex(0xE63E74),
            (Accent::Red, Appearance::Dark) => Color::hex(0xFF5B50),
            (Accent::Red, Appearance::Light) => Color::hex(0xD92F2A),
            (Accent::Orange, Appearance::Dark) => Color::hex(0xFF9F0A),
            (Accent::Orange, Appearance::Light) => Color::hex(0xC96A00),
            (Accent::Yellow, Appearance::Dark) => Color::hex(0xFFD60A),
            (Accent::Yellow, Appearance::Light) => Color::hex(0x9A7000),
            (Accent::Green, Appearance::Dark) => Color::hex(0x30D158),
            (Accent::Green, Appearance::Light) => Color::hex(0x1F8A3B),
            (Accent::Graphite, Appearance::Dark) => Color::hex(0xA1A9B8),
            (Accent::Graphite, Appearance::Light) => Color::hex(0x5C6677),
        }
    }
}

fn dark_palette(accent: Color) -> Palette {
    Palette {
        desktop: Color::hex(0x0B1220),
        splash_from: Color::hex(0x06101D),
        splash_to: Color::hex(0x10263C),
        splash_glow_warm: Color::hex(0xC2603A),
        splash_glow_cool: Color::hex(0x2563EB),
        window_bg: Color::hex(0x141925),
        content_bg: Color::hex(0x0F141F),
        sidebar_bg: Color::hex(0x181F2E),
        titlebar_bg: Color::hex(0x171D2B),
        text_primary: Color::hex(0xF4F7FB),
        text_secondary: Color::hex(0xB8C2D1),
        text_tertiary: Color::hex(0x94A1B5),
        text_quaternary: Color::hex(0x6C788C),
        text_on_accent: Color::WHITE,
        separator: Color::rgba(255, 255, 255, 26),
        fill_subtle: Color::rgba(255, 255, 255, 16),
        fill: Color::rgba(255, 255, 255, 28),
        fill_strong: Color::rgba(255, 255, 255, 46),
        selection: accent.with_alpha(78),
        success: Color::hex(0x32D74B),
        warning: Color::hex(0xFFD60A),
        danger: Color::hex(0xFF6B61),
        accent,
        accent_soft: accent.with_alpha(46),
        accent_border: accent.lighten(0.18).with_alpha(150),
        control_close: Color::hex(0xFF5F57),
        control_minimize: Color::hex(0xFEBC2E),
        control_zoom: Color::hex(0x28C840),
        dock_indicator: Color::hex(0xF4F7FB),
        highlight: Color::WHITE,
        scrollbar: Color::rgba(255, 255, 255, 64),
        scrim: Color::rgba(4, 8, 16, 150),
        shadow_tint: Color::hex(0x02040A),
        icon_glyph: Color::hex(0xF8FAFC),
        icon_glyph_dark: Color::hex(0x121722),
    }
}

fn light_palette(accent: Color) -> Palette {
    Palette {
        desktop: Color::hex(0xDDE8F6),
        splash_from: Color::hex(0xEAF2FC),
        splash_to: Color::hex(0xBFD6F2),
        splash_glow_warm: Color::hex(0xF2B18F),
        splash_glow_cool: Color::hex(0x9BC5FF),
        window_bg: Color::hex(0xF8F9FC),
        content_bg: Color::hex(0xFCFDFF),
        sidebar_bg: Color::hex(0xEDF1F8),
        titlebar_bg: Color::hex(0xF2F5FA),
        text_primary: Color::hex(0x151922),
        text_secondary: Color::hex(0x475162),
        text_tertiary: Color::hex(0x5E6A7C),
        text_quaternary: Color::hex(0x8490A2),
        text_on_accent: Color::WHITE,
        separator: Color::rgba(15, 23, 42, 24),
        fill_subtle: Color::rgba(15, 23, 42, 12),
        fill: Color::rgba(15, 23, 42, 20),
        fill_strong: Color::rgba(15, 23, 42, 34),
        selection: accent.with_alpha(58),
        success: Color::hex(0x177A33),
        warning: Color::hex(0x8A5A00),
        danger: Color::hex(0xC02A24),
        accent,
        accent_soft: accent.with_alpha(36),
        accent_border: accent.lighten(0.1).with_alpha(140),
        control_close: Color::hex(0xF0524B),
        control_minimize: Color::hex(0xD99A1A),
        control_zoom: Color::hex(0x1FA53B),
        dock_indicator: Color::hex(0x141925),
        highlight: Color::WHITE,
        scrollbar: Color::rgba(15, 23, 42, 70),
        scrim: Color::rgba(15, 23, 42, 90),
        shadow_tint: Color::hex(0x1B2433),
        icon_glyph: Color::hex(0xF8FAFC),
        icon_glyph_dark: Color::hex(0x121722),
    }
}

fn dark_materials(accent: Color) -> MaterialTokens {
    let ambient = Shadow {
        color: Color::rgba(2, 4, 10, 112),
        offset_y: 16.0,
        sigma: 30.0,
    };
    let contact = Shadow {
        color: Color::rgba(2, 4, 10, 102),
        offset_y: 2.0,
        sigma: elevation::CONTACT_BLUR,
    };
    MaterialTokens {
        regular: GlassSurface {
            fill: Color::rgba(28, 36, 54, 158),
            fallback: Color::hex(0x1B2333),
            blur_radius: blur::REGULAR,
            highlight: Color::rgba(255, 255, 255, 78),
            border: Color::rgba(255, 255, 255, 36),
            sheen: Color::rgba(255, 255, 255, 24),
            ambient,
            contact,
        },
        clear: GlassSurface {
            fill: Color::rgba(255, 255, 255, 18),
            fallback: Color::hex(0x202A3D),
            blur_radius: blur::CLEAR,
            highlight: Color::rgba(255, 255, 255, 96),
            border: Color::rgba(255, 255, 255, 46),
            sheen: Color::rgba(255, 255, 255, 30),
            ambient: Shadow {
                color: Color::rgba(2, 4, 10, 74),
                offset_y: 10.0,
                sigma: elevation::REGULAR_BLUR,
            },
            contact,
        },
        thick: GlassSurface {
            fill: Color::rgba(20, 25, 37, 220),
            fallback: Color::hex(0x141925),
            blur_radius: blur::THICK,
            highlight: Color::rgba(255, 255, 255, 62),
            border: Color::rgba(255, 255, 255, 40),
            sheen: Color::rgba(255, 255, 255, 16),
            ambient,
            contact,
        },
        tinted: GlassSurface {
            fill: accent.with_alpha(56),
            fallback: accent.mix(Color::hex(0x141925), 0.72),
            blur_radius: blur::REGULAR,
            highlight: accent.lighten(0.45).with_alpha(120),
            border: accent.lighten(0.2).with_alpha(150),
            sheen: accent.lighten(0.35).with_alpha(32),
            ambient,
            contact,
        },
    }
}

fn light_materials(accent: Color) -> MaterialTokens {
    let ambient = Shadow {
        color: Color::rgba(27, 36, 51, 42),
        offset_y: 14.0,
        sigma: 28.0,
    };
    let contact = Shadow {
        color: Color::rgba(27, 36, 51, 46),
        offset_y: 2.0,
        sigma: elevation::CONTACT_BLUR,
    };
    MaterialTokens {
        regular: GlassSurface {
            fill: Color::rgba(255, 255, 255, 170),
            fallback: Color::hex(0xF3F6FA),
            blur_radius: blur::REGULAR,
            highlight: Color::rgba(255, 255, 255, 230),
            border: Color::rgba(15, 23, 42, 28),
            sheen: Color::rgba(255, 255, 255, 150),
            ambient,
            contact,
        },
        clear: GlassSurface {
            fill: Color::rgba(255, 255, 255, 92),
            fallback: Color::hex(0xEDF2F9),
            blur_radius: blur::CLEAR,
            highlight: Color::rgba(255, 255, 255, 240),
            border: Color::rgba(15, 23, 42, 30),
            sheen: Color::rgba(255, 255, 255, 170),
            ambient,
            contact,
        },
        thick: GlassSurface {
            fill: Color::rgba(248, 250, 253, 226),
            fallback: Color::hex(0xF8F9FC),
            blur_radius: blur::THICK,
            highlight: Color::rgba(255, 255, 255, 235),
            border: Color::rgba(15, 23, 42, 32),
            sheen: Color::rgba(255, 255, 255, 120),
            ambient,
            contact,
        },
        tinted: GlassSurface {
            fill: accent.with_alpha(46),
            fallback: accent.mix(Color::hex(0xF8F9FC), 0.78),
            blur_radius: blur::REGULAR,
            highlight: accent.lighten(0.65).with_alpha(170),
            border: accent.lighten(0.15).with_alpha(140),
            sheen: accent.lighten(0.6).with_alpha(60),
            ambient,
            contact,
        },
    }
}

fn dark_icons() -> IconPalette {
    IconPalette {
        files: Color::hex(0x3B8CFF),
        terminal: Color::hex(0x2A3446),
        notes: Color::hex(0xF2B84B),
        settings: Color::hex(0x7C8BA6),
        photos: Color::hex(0xEC5FA0),
        music: Color::hex(0xEF5B5B),
        calculator: Color::hex(0x5E5CE6),
        activity: Color::hex(0x1B9E77),
        calendar: Color::hex(0xD9534F),
        installer: Color::hex(0x1394A6),
        reminders: Color::hex(0xE87832),
        clock: Color::hex(0x3F6FD8),
        preview: Color::hex(0x8E5BD9),
        trash: Color::hex(0x66758C),
        folder: Color::hex(0xF2B84B),
    }
}

fn light_icons() -> IconPalette {
    IconPalette {
        files: Color::hex(0x2F7DF6),
        terminal: Color::hex(0x283142),
        notes: Color::hex(0xE8A92C),
        settings: Color::hex(0x74839E),
        photos: Color::hex(0xE64E92),
        music: Color::hex(0xE5484D),
        calculator: Color::hex(0x5452D9),
        activity: Color::hex(0x168F6C),
        calendar: Color::hex(0xC94641),
        installer: Color::hex(0x0F8596),
        reminders: Color::hex(0xD96A22),
        clock: Color::hex(0x3562C4),
        preview: Color::hex(0x7E4DC8),
        trash: Color::hex(0x6B7A90),
        folder: Color::hex(0xE8A92C),
    }
}

/// Space reserved around floating surfaces for shadows.
pub const SHADOW_MARGIN: u32 = spacing::XL;

#[cfg(test)]
mod tests {
    use super::{Accent, Appearance, Material, Theme, ThemeVariant};

    fn composite_on_window(theme: &Theme, role: crate::Color) -> f32 {
        role.with_alpha(255)
            .contrast_ratio(theme.base_window_color())
    }

    #[test]
    fn dark_text_roles_meet_wcag_on_window() {
        let theme = Theme::dark_glass();
        assert!(composite_on_window(&theme, theme.palette.text_primary) >= 12.0);
        assert!(composite_on_window(&theme, theme.palette.text_secondary) >= 7.0);
        assert!(composite_on_window(&theme, theme.palette.text_tertiary) >= 4.5);
    }

    #[test]
    fn light_text_roles_meet_wcag_on_window() {
        let theme = Theme::light_glass();
        assert!(composite_on_window(&theme, theme.palette.text_primary) >= 12.0);
        assert!(composite_on_window(&theme, theme.palette.text_secondary) >= 7.0);
        assert!(composite_on_window(&theme, theme.palette.text_tertiary) >= 4.5);
    }

    #[test]
    fn semantic_colors_are_readable_in_both_appearances() {
        for theme in [Theme::dark_glass(), Theme::light_glass()] {
            for role in [
                theme.palette.success,
                theme.palette.warning,
                theme.palette.danger,
            ] {
                assert!(
                    composite_on_window(&theme, role) >= 4.5,
                    "role {role:?} failed in {:?}",
                    theme.appearance
                );
            }
        }
    }

    #[test]
    fn every_accent_is_opaque_and_resolvable() {
        for accent in Accent::ALL {
            for appearance in [Appearance::Dark, Appearance::Light] {
                let color = accent.color(appearance);
                assert_eq!(color.a, 255);
            }
        }
    }

    #[test]
    fn reduce_transparency_forces_opaque_solid_surfaces() {
        let theme = Theme::dark_glass().with_reduce_transparency(true);
        for material in [
            Material::GlassRegular,
            Material::GlassClear,
            Material::GlassThick,
            Material::GlassTinted,
        ] {
            let surface = theme.surface(material);
            assert_eq!(surface.effective_fill(true).a, 255);
            assert_eq!(surface.effective_blur(), 0.0);
        }
    }

    #[test]
    fn classic_theme_is_solid_and_keeps_wallpaper_tokens() {
        let glass = Theme::dark_glass();
        let classic = Theme::classic_dark();
        assert_eq!(classic.variant, ThemeVariant::Classic);
        assert_eq!(classic.palette.desktop, glass.palette.desktop);
        let surface = classic.surface(Material::GlassRegular);
        assert_eq!(surface.fill.a, 255);
        assert_eq!(surface.blur_radius, 0.0);
    }

    #[test]
    fn glass_theme_keeps_translucent_fill() {
        let theme = Theme::dark_glass();
        let surface = theme.surface(Material::GlassRegular);
        assert!(surface.fill.a < 255);
        assert!(surface.blur_radius >= 12.0);
    }

    #[test]
    fn accent_override_updates_tinted_material() {
        let theme = Theme::dark_glass().with_accent(Accent::Purple.color(Appearance::Dark));
        let surface = theme.surface(Material::GlassTinted);
        assert!(surface.fill.a > 0 && surface.fill.a < 255);
        assert_eq!(surface.fallback.a, 255);
        assert_eq!(theme.palette.accent, Accent::Purple.color(Appearance::Dark));
    }
}
