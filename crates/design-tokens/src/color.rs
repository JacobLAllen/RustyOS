//! Color type and color math shared by all UI crates.

/// Straight-alpha sRGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const BLACK: Self = Self::rgb(0, 0, 0);

    /// Opaque color from 8-bit channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Color with an explicit alpha channel.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Opaque color from `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Self {
        Self::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    /// Return the same color with a new alpha value.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Return the same color with its alpha multiplied by `opacity` (0..=1).
    pub fn fade(self, opacity: f32) -> Self {
        let a = (self.a as f32 * opacity.clamp(0.0, 1.0)).round();
        self.with_alpha(a.clamp(0.0, 255.0) as u8)
    }

    /// Linear interpolation between two colors in sRGB space, including alpha.
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }

    /// Move a color toward white by `amount` (0..=1), preserving alpha.
    pub fn lighten(self, amount: f32) -> Self {
        let a = amount.clamp(0.0, 1.0);
        Self {
            r: (self.r as f32 + (255.0 - self.r as f32) * a).round() as u8,
            g: (self.g as f32 + (255.0 - self.g as f32) * a).round() as u8,
            b: (self.b as f32 + (255.0 - self.b as f32) * a).round() as u8,
            a: self.a,
        }
    }

    /// Move a color toward black by `amount` (0..=1), preserving alpha.
    pub fn darken(self, amount: f32) -> Self {
        let a = 1.0 - amount.clamp(0.0, 1.0);
        Self {
            r: (self.r as f32 * a).round() as u8,
            g: (self.g as f32 * a).round() as u8,
            b: (self.b as f32 * a).round() as u8,
            a: self.a,
        }
    }

    /// Composite `self` over an opaque `background` (source-over).
    /// Returns an opaque color.
    pub fn over(self, background: Self) -> Self {
        if self.a == 255 || background.a == 0 {
            return Self::rgb(self.r, self.g, self.b);
        }
        if self.a == 0 {
            return Self::rgb(background.r, background.g, background.b);
        }
        let sa = self.a as f32 / 255.0;
        let ba = background.a as f32 / 255.0;
        let out_a = sa + ba * (1.0 - sa);
        if out_a <= f32::EPSILON {
            return Self::BLACK;
        }
        let ch = |src: u8, dst: u8| {
            ((src as f32 * sa + dst as f32 * ba * (1.0 - sa)) / out_a).round() as u8
        };
        Self::rgb(
            ch(self.r, background.r),
            ch(self.g, background.g),
            ch(self.b, background.b),
        )
    }

    /// WCAG 2.x relative luminance. Alpha is ignored; use opaque colors.
    pub fn relative_luminance(self) -> f32 {
        fn linear(channel: u8) -> f32 {
            let c = channel as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// WCAG contrast ratio between two colors, from 1.0 to 21.0.
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// CSS `rgba(...)` representation for preview pages.
    pub fn to_css(self) -> String {
        if self.a == 255 {
            format!("rgb({}, {}, {})", self.r, self.g, self.b)
        } else {
            format!(
                "rgba({}, {}, {}, {:.3})",
                self.r,
                self.g,
                self.b,
                self.a as f32 / 255.0
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Color;

    #[test]
    fn hex_and_alpha_constructors_agree() {
        assert_eq!(Color::hex(0x0A84FF), Color::rgb(10, 132, 255));
        assert_eq!(Color::hex(0x0A84FF).with_alpha(128).a, 128);
    }

    #[test]
    fn opaque_source_over_replaces_background() {
        let fg = Color::hex(0xF4F7FB);
        let bg = Color::hex(0x0B1220);
        assert_eq!(fg.over(bg), Color::rgb(0xF4, 0xF7, 0xFB));
    }

    #[test]
    fn half_transparent_white_over_black_is_mid_gray() {
        let out = Color::WHITE.with_alpha(128).over(Color::BLACK);
        assert!((out.r as i32 - 128).abs() <= 1);
        assert_eq!(out.r, out.g);
        assert_eq!(out.g, out.b);
    }

    #[test]
    fn contrast_of_black_and_white_is_twenty_one() {
        let ratio = Color::BLACK.contrast_ratio(Color::WHITE);
        assert!((ratio - 21.0).abs() < 0.01, "ratio was {ratio}");
    }

    #[test]
    fn mix_reaches_both_endpoints() {
        let a = Color::hex(0x102030);
        let b = Color::hex(0xA0B0C0);
        assert_eq!(a.mix(b, 0.0), a);
        assert_eq!(a.mix(b, 1.0), b);
        assert_eq!(a.mix(b, 0.5), Color::rgb(0x58, 0x68, 0x78));
    }
}
