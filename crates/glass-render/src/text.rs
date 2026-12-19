//! Text layout and rasterization with the bundled Inter family.

use design_tokens::Color;
use fontdue::{Font, FontSettings};

use crate::Canvas;

pub use design_tokens::tokens::FontWeight;

const INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/Inter/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter/Inter-SemiBold.ttf");

/// Bundled UI fonts, parsed once per renderer.
pub struct Fonts {
    regular: Font,
    medium: Font,
    semibold: Font,
}

impl Fonts {
    /// Parse the bundled fonts. A parse failure is a build packaging bug.
    pub fn load() -> Self {
        let settings = FontSettings::default();
        Self {
            regular: Font::from_bytes(INTER_REGULAR, settings)
                .expect("bundled Inter Regular font failed to parse"),
            medium: Font::from_bytes(INTER_MEDIUM, settings)
                .expect("bundled Inter Medium font failed to parse"),
            semibold: Font::from_bytes(INTER_SEMIBOLD, settings)
                .expect("bundled Inter SemiBold font failed to parse"),
        }
    }

    fn font(&self, weight: FontWeight) -> &Font {
        match weight {
            FontWeight::Regular => &self.regular,
            FontWeight::Medium => &self.medium,
            FontWeight::SemiBold => &self.semibold,
        }
    }

    /// Width of `text` in pixels at `px` size, including tracking.
    pub fn width(&self, weight: FontWeight, text: &str, px: f32) -> f32 {
        self.width_tracked(weight, text, px, 0.0)
    }

    /// Width of tracked text. Tracking adds pixels between adjacent characters.
    pub fn width_tracked(&self, weight: FontWeight, text: &str, px: f32, tracking: f32) -> f32 {
        let font = self.font(weight);
        let mut width = 0.0f32;
        let mut count = 0usize;
        for ch in text.chars() {
            let metrics = font.metrics(ch, px);
            width += metrics.advance_width;
            count += 1;
        }
        if count > 1 {
            width += tracking * (count - 1) as f32;
        }
        width
    }

    /// Draw text with the pen at `(x, baseline_y)`. Returns the advance width.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        x: f32,
        baseline_y: f32,
        px: f32,
        color: Color,
    ) -> f32 {
        self.draw_tracked(canvas, weight, text, x, baseline_y, px, color, 0.0)
    }

    /// Draw text with letter tracking in pixels. Returns the total width.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_tracked(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        x: f32,
        baseline_y: f32,
        px: f32,
        color: Color,
        tracking: f32,
    ) -> f32 {
        let font = self.font(weight);
        let mut pen = x;
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != ' ' {
                let (metrics, bitmap) = font.rasterize(ch, px);
                if metrics.width > 0 && metrics.height > 0 {
                    let gx = pen.round() as i32 + metrics.xmin;
                    let gy = baseline_y.round() as i32 - (metrics.ymin + metrics.height as i32);
                    let mut bit = 0usize;
                    for row in 0..metrics.height {
                        for col in 0..metrics.width {
                            let coverage = bitmap[bit] as f32 / 255.0;
                            bit += 1;
                            if coverage > 0.0 {
                                canvas.blend_coverage(
                                    gx + col as i32,
                                    gy + row as i32,
                                    color,
                                    coverage,
                                );
                            }
                        }
                    }
                }
                pen += font.metrics(ch, px).advance_width;
            } else {
                pen += font.metrics(ch, px).advance_width;
            }
            if chars.peek().is_some() {
                pen += tracking;
            }
        }
        pen - x
    }

    /// Draw text centered horizontally around `center_x` at the given baseline.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_center(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        center_x: f32,
        baseline_y: f32,
        px: f32,
        color: Color,
    ) -> f32 {
        let width = self.width(weight, text, px);
        self.draw(
            canvas,
            weight,
            text,
            center_x - width * 0.5,
            baseline_y,
            px,
            color,
        );
        width
    }

    /// Draw tracked text centered horizontally around `center_x`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_center_tracked(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        center_x: f32,
        baseline_y: f32,
        px: f32,
        color: Color,
        tracking: f32,
    ) -> f32 {
        let width = self.width_tracked(weight, text, px, tracking);
        self.draw_tracked(
            canvas,
            weight,
            text,
            center_x - width * 0.5,
            baseline_y,
            px,
            color,
            tracking,
        );
        width
    }

    /// Draw text right-aligned to `right_x` at the given baseline.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_right(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        right_x: f32,
        baseline_y: f32,
        px: f32,
        color: Color,
    ) -> f32 {
        let width = self.width(weight, text, px);
        self.draw(canvas, weight, text, right_x - width, baseline_y, px, color);
        width
    }

    /// Draw text centered vertically on `center_y` with its left edge at `x`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_middle(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        x: f32,
        center_y: f32,
        px: f32,
        color: Color,
    ) -> f32 {
        self.draw(
            canvas,
            weight,
            text,
            x,
            baseline_for_middle(center_y, px),
            px,
            color,
        )
    }

    /// Draw text centered on both axes.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_center_middle(
        &self,
        canvas: &mut Canvas,
        weight: FontWeight,
        text: &str,
        center_x: f32,
        center_y: f32,
        px: f32,
        color: Color,
    ) -> f32 {
        let width = self.width(weight, text, px);
        self.draw(
            canvas,
            weight,
            text,
            center_x - width * 0.5,
            baseline_for_middle(center_y, px),
            px,
            color,
        );
        width
    }
}

/// Baseline offset that visually centers Inter capitals on `center_y`.
pub fn baseline_for_middle(center_y: f32, px: f32) -> f32 {
    center_y + px * 0.36
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_load_and_measure_text() {
        let fonts = Fonts::load();
        let w = fonts.width(FontWeight::SemiBold, "RustyOS", 34.0);
        assert!(w > 80.0 && w < 220.0, "unexpected width {w}");
        assert!(fonts.width(FontWeight::Regular, "i", 13.0) < 8.0);
        assert_eq!(fonts.width(FontWeight::Regular, "", 13.0), 0.0);
    }

    #[test]
    fn drawing_text_changes_pixels() {
        let fonts = Fonts::load();
        let mut c = Canvas::new(160, 48, Color::hex(0x000000));
        let before = c.checksum();
        let w = fonts.draw(
            &mut c,
            FontWeight::SemiBold,
            "RustyOS",
            10.0,
            32.0,
            24.0,
            Color::WHITE,
        );
        assert!(w > 50.0);
        assert_ne!(before, c.checksum());
        assert!(c.is_visually_nonempty());
    }

    #[test]
    fn centered_text_stays_inside_canvas() {
        let fonts = Fonts::load();
        let mut c = Canvas::new(200, 40, Color::BLACK);
        fonts.draw_center_middle(
            &mut c,
            FontWeight::Medium,
            "Hello",
            100.0,
            20.0,
            13.0,
            Color::WHITE,
        );
        let mut left = 200u32;
        let mut right = 0u32;
        for x in 0..200 {
            for y in 0..40 {
                if c.pixel(x, y).r > 0 {
                    left = left.min(x);
                    right = right.max(x);
                }
            }
        }
        assert!(left > 20 && right < 180, "text bounds {left}..{right}");
        let center = (left + right) as f32 / 2.0;
        assert!((center - 100.0).abs() <= 3.0, "center was {center}");
    }
}
