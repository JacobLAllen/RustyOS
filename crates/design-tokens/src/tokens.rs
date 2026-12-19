//! Scalar design tokens: spacing, shape, blur, type, motion, and layout.

/// 4 px base spacing grid.
pub mod spacing {
    pub const BASE: u32 = 4;
    pub const XS: u32 = 4;
    pub const SM: u32 = 8;
    pub const MD: u32 = 12;
    pub const LG: u32 = 16;
    pub const XL: u32 = 24;
    pub const XXL: u32 = 32;
    pub const XXXL: u32 = 48;
}

/// Window, sheet, and control corner radii in logical pixels.
pub mod radii {
    pub const SMALL: u32 = 12;
    pub const REGULAR: u32 = 16;
    pub const LARGE: u32 = 26;
    pub const CONTROL: u32 = 8;
    pub const PILL: u32 = 999;
    /// Icon tiles use a continuous-curvature squircle with this exponent.
    pub const ICON_SQUIRCLE_EXPONENT: f32 = 4.5;
    /// Corner radius as a fraction of icon size (22.5%).
    pub const ICON_CORNER_FRACTION: f32 = 0.225;

    /// Concentric nested radius: inner radius = outer radius - padding.
    pub const fn concentric(outer: u32, padding: u32) -> u32 {
        outer.saturating_sub(padding)
    }
}

/// Backdrop blur tiers in logical pixels.
pub mod blur {
    pub const CLEAR: f32 = 12.0;
    pub const REGULAR: f32 = 24.0;
    pub const THICK: f32 = 48.0;
}

/// Fixed surface dimensions from the visual specification.
pub mod layout {
    pub const MENU_BAR_HEIGHT: u32 = 28;
    pub const TOOLBAR_HEIGHT: u32 = 52;
    pub const DOCK_ICON_SIZE: u32 = 56;
    pub const DOCK_ICON_DEFAULT: u32 = 48;
    pub const DOCK_BOTTOM_MARGIN: u32 = 16;
    pub const DOCK_RADIUS: u32 = 22;
    pub const DOCK_PADDING_X: u32 = 14;
    pub const DOCK_PADDING_Y: u32 = 10;
    pub const DOCK_GAP: u32 = 10;
    pub const SIDEBAR_WIDTH: u32 = 196;
    pub const REFERENCE_WIDTH: u32 = 1280;
    pub const REFERENCE_HEIGHT: u32 = 800;
}

/// Spring parameters for compositor-driven motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

/// Motion tokens. Durations are milliseconds.
pub mod motion {
    use super::Spring;

    /// Critically damped spring for position and size changes.
    pub const POSITION: Spring = Spring {
        stiffness: 220.0,
        damping: 29.66,
        mass: 1.0,
    };
    /// Lightly bouncy spring for scale, open, and close transitions.
    pub const SCALE: Spring = Spring {
        stiffness: 320.0,
        damping: 23.0,
        mass: 1.0,
    };

    pub const DURATION_FAST_MS: u32 = 180;
    pub const DURATION_REGULAR_MS: u32 = 260;
    pub const DURATION_SLOW_MS: u32 = 350;
    /// Reduce Motion replaces movement with a short cross-fade.
    pub const REDUCED_CROSSFADE_MS: u32 = 100;
}

/// Elevation shadow tiers (blur values are Gaussian sigma in logical pixels).
pub mod elevation {
    pub const LOW_BLUR: f32 = 10.0;
    pub const REGULAR_BLUR: f32 = 28.0;
    pub const HIGH_BLUR: f32 = 56.0;
    pub const CONTACT_BLUR: f32 = 5.0;
}

/// Font weights mapped to bundled Inter files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontWeight {
    Regular,
    Medium,
    SemiBold,
}

/// A named typography role from the design specification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeRole {
    pub name: &'static str,
    pub size: f32,
    pub line_height: f32,
    pub weight: FontWeight,
    pub tracking: f32,
}

/// Typography roles. Default UI size is 13 px.
pub mod typography {
    use super::{FontWeight, TypeRole};

    pub const LARGE_TITLE: TypeRole = TypeRole {
        name: "Large Title",
        size: 34.0,
        line_height: 41.0,
        weight: FontWeight::SemiBold,
        tracking: -0.4,
    };
    pub const TITLE: TypeRole = TypeRole {
        name: "Title",
        size: 28.0,
        line_height: 34.0,
        weight: FontWeight::SemiBold,
        tracking: -0.3,
    };
    pub const HEADLINE: TypeRole = TypeRole {
        name: "Headline",
        size: 15.0,
        line_height: 20.0,
        weight: FontWeight::SemiBold,
        tracking: -0.1,
    };
    pub const BODY: TypeRole = TypeRole {
        name: "Body",
        size: 13.0,
        line_height: 18.0,
        weight: FontWeight::Regular,
        tracking: 0.0,
    };
    pub const CALLOUT: TypeRole = TypeRole {
        name: "Callout",
        size: 12.0,
        line_height: 16.0,
        weight: FontWeight::Regular,
        tracking: 0.0,
    };
    pub const SUBHEADLINE: TypeRole = TypeRole {
        name: "Subheadline",
        size: 12.0,
        line_height: 16.0,
        weight: FontWeight::Medium,
        tracking: 0.0,
    };
    pub const FOOTNOTE: TypeRole = TypeRole {
        name: "Footnote",
        size: 11.0,
        line_height: 14.0,
        weight: FontWeight::Regular,
        tracking: 0.1,
    };
    pub const CAPTION: TypeRole = TypeRole {
        name: "Caption",
        size: 10.0,
        line_height: 13.0,
        weight: FontWeight::Medium,
        tracking: 0.2,
    };

    pub const DEFAULT_SIZE: f32 = BODY.size;
    /// Clock and status-item size used in the menu bar.
    pub const SUBTEXT_SIZE: f32 = 12.5;

    pub const ALL: [TypeRole; 8] = [
        LARGE_TITLE,
        TITLE,
        HEADLINE,
        BODY,
        CALLOUT,
        SUBHEADLINE,
        FOOTNOTE,
        CAPTION,
    ];
}

/// Brand colors for the original RustyOS identity.
pub mod brand {
    use crate::Color;

    pub const COPPER: Color = Color::hex(0xE8875A);
    pub const COPPER_DEEP: Color = Color::hex(0xC2603A);
    pub const ICE: Color = Color::hex(0x7DD3FC);
    pub const INK: Color = Color::hex(0x07101E);
}

/// Gradient shaping constants for generated icon tiles.
pub mod icon_style {
    pub const GRADIENT_LIGHTEN: f32 = 0.18;
    pub const GRADIENT_DARKEN: f32 = 0.16;
    pub const SPECULAR_TOP: f32 = 0.28;
    pub const SPECULAR_BOTTOM: f32 = 0.0;
    /// Icon tiles brighter than this luminance get a dark glyph.
    pub const DARK_GLYPH_LUMINANCE: f32 = 0.42;
}

#[cfg(test)]
mod tests {
    use super::{motion, radii, spacing, typography};

    #[test]
    fn nested_radii_stay_concentric() {
        assert_eq!(radii::concentric(16, 4), 12);
        assert_eq!(radii::concentric(12, 20), 0);
    }

    #[test]
    fn spacing_grid_is_four_pixels() {
        for value in [
            spacing::BASE,
            spacing::XS,
            spacing::SM,
            spacing::MD,
            spacing::LG,
            spacing::XL,
            spacing::XXL,
            spacing::XXXL,
        ] {
            assert_eq!(value % spacing::BASE, 0);
        }
    }

    #[test]
    fn type_scale_is_ordered() {
        let mut previous = f32::INFINITY;
        for role in typography::ALL {
            assert!(
                role.size <= previous,
                "{} must not be larger than {previous}",
                role.name
            );
            assert!(role.line_height >= role.size);
            previous = role.size;
        }
        assert_eq!(typography::DEFAULT_SIZE, 13.0);
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn springs_are_stable() {
        // A spring with positive stiffness, damping, and mass must settle.
        assert!(motion::POSITION.stiffness > 0.0);
        assert!(motion::POSITION.damping > 0.0);
        assert!(motion::SCALE.stiffness > 0.0);
        assert!(motion::SCALE.damping > 0.0);
        assert!(super::motion::DURATION_FAST_MS < super::motion::DURATION_REGULAR_MS);
        assert!(super::motion::DURATION_REGULAR_MS < super::motion::DURATION_SLOW_MS);
    }
}
