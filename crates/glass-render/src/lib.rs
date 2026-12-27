//! RustyOS software renderer.
//!
//! M0 uses a CPU renderer so the headless compositor and the framebuffer
//! splash produce the same pixels on every host. All colors, radii, shadows,
//! and type sizes come from `design-tokens`.
//!
//! Owner: RustyOS desktop team (M0: lead systems engineer).

#![forbid(unsafe_code)]

pub mod icons;
mod image_decode;
pub mod scenes;
#[cfg(test)]
mod test_fixtures;
pub mod text;

use std::path::Path;

use design_tokens::{Color, GlassSurface, Shadow};

/// Fast 64-bit checksum over a byte buffer. Four interleaved lanes hide the
/// multiply latency while keeping the result deterministic on every host.
pub fn checksum_bytes(data: &[u8]) -> u64 {
    let mut h0 = 0xcbf2_9ce4_8422_2325u64 ^ (data.len() as u64);
    let mut h1 = 0x9e37_79b9_7f4a_7c15u64;
    let mut h2 = 0x243f_6a88_85a3_08d3u64;
    let mut h3 = 0x1319_8a2e_0370_7344u64;
    let (chunks, rest) = data.as_chunks::<32>();
    for chunk in chunks {
        let a = u64::from_le_bytes([
            chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
        ]);
        let b = u64::from_le_bytes([
            chunk[8], chunk[9], chunk[10], chunk[11], chunk[12], chunk[13], chunk[14], chunk[15],
        ]);
        let c = u64::from_le_bytes([
            chunk[16], chunk[17], chunk[18], chunk[19], chunk[20], chunk[21], chunk[22], chunk[23],
        ]);
        let d = u64::from_le_bytes([
            chunk[24], chunk[25], chunk[26], chunk[27], chunk[28], chunk[29], chunk[30], chunk[31],
        ]);
        h0 = (h0 ^ a).wrapping_mul(0x1000_0000_01b3).rotate_left(13);
        h1 = (h1 ^ b).wrapping_mul(0x9e37_79b1_85eb_ca87).rotate_left(29);
        h2 = (h2 ^ c).wrapping_mul(0xc2b2_ae3d_27d4_eb4f).rotate_left(43);
        h3 = (h3 ^ d).wrapping_mul(0x1656_67b1_9e37_79f9).rotate_left(7);
    }
    let mut hash = h0 ^ h1.rotate_left(17) ^ h2.rotate_left(31) ^ h3.rotate_left(47);
    let (words, tail) = rest.as_chunks::<8>();
    for word in words {
        hash = (hash ^ u64::from_le_bytes(*word)).wrapping_mul(0x1000_0000_01b3);
    }
    for &byte in tail {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash
}

pub use scenes::{render_splash, render_test_frame, Renderer};
pub use text::{FontWeight, Fonts};

/// Floating-point rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.w * 0.5
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.h * 0.5
    }

    pub fn inset(&self, amount: f32) -> Self {
        Self {
            x: self.x + amount,
            y: self.y + amount,
            w: (self.w - amount * 2.0).max(0.0),
            h: (self.h - amount * 2.0).max(0.0),
        }
    }

    pub fn inset_xy(&self, x: f32, y: f32) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            w: (self.w - x * 2.0).max(0.0),
            h: (self.h - y * 2.0).max(0.0),
        }
    }

    pub fn translate(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..*self
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

/// 8-bit RGBA canvas. Every pixel is opaque after blending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Canvas {
    /// Create an opaque canvas filled with one color.
    pub fn new(width: u32, height: u32, background: Color) -> Self {
        let pixel = [background.r, background.g, background.b, 255];
        let mut data = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for _ in 0..(width as usize) * (height as usize) {
            data.extend_from_slice(&pixel);
        }
        Self {
            width,
            height,
            data,
        }
    }

    /// Create an opaque canvas from packed RGBA bytes (for example a frame
    /// received from the display broker). Returns `None` when the length does
    /// not match `width * height * 4`.
    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if data.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            data,
        })
    }

    /// Create a fully transparent canvas for a cached UI layer. Drawing and
    /// blending on a layer preserves straight alpha so the layer can later be
    /// composited over a moving wallpaper.
    pub fn new_layer(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; (width as usize) * (height as usize) * 4],
        }
    }

    /// Replace this canvas with a copy of `source`. Both canvases must have
    /// the same dimensions.
    pub fn copy_from_canvas(&mut self, source: &Canvas) {
        debug_assert_eq!(self.width, source.width);
        debug_assert_eq!(self.height, source.height);
        if self.width == source.width && self.height == source.height {
            self.data.copy_from_slice(&source.data);
        }
    }

    /// Composite an RGBA layer over this canvas at `(dx, dy)` with clipping.
    /// Fully opaque source pixels copy directly, and partial source pixels over
    /// an opaque canvas use integer blending without float coverage math.
    pub fn blit_layer(&mut self, layer: &Canvas, dx: i32, dy: i32) {
        let sx0 = (-dx).max(0).min(layer.width as i32);
        let sx1 = (self.width as i32 - dx).max(0).min(layer.width as i32);
        let sy0 = (-dy).max(0).min(layer.height as i32);
        let sy1 = (self.height as i32 - dy).max(0).min(layer.height as i32);
        if sx0 >= sx1 || sy0 >= sy1 {
            return;
        }
        let src_stride = layer.width as usize * 4;
        let dst_stride = self.width as usize * 4;
        let row_bytes = (sx1 - sx0) as usize * 4;
        for sy in sy0..sy1 {
            let ty = (dy + sy) as u32;
            let tx0 = (dx + sx0) as usize;
            let src_start = sy as usize * src_stride + sx0 as usize * 4;
            let dst_start = ty as usize * dst_stride + tx0 * 4;
            let src_row = &layer.data[src_start..src_start + row_bytes];
            let dst_row = &mut self.data[dst_start..dst_start + row_bytes];
            let (src_pixels, _) = src_row.as_chunks::<4>();
            let (dst_pixels, _) = dst_row.as_chunks_mut::<4>();
            for (s, d) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                let alpha = s[3];
                if alpha == 255 {
                    d[0] = s[0];
                    d[1] = s[1];
                    d[2] = s[2];
                    d[3] = 255;
                } else if alpha != 0 {
                    let da = d[3];
                    if da == 255 {
                        let sa = alpha as u32;
                        let inv = 255 - sa;
                        d[0] = ((s[0] as u32 * sa + d[0] as u32 * inv + 127) / 255) as u8;
                        d[1] = ((s[1] as u32 * sa + d[1] as u32 * inv + 127) / 255) as u8;
                        d[2] = ((s[2] as u32 * sa + d[2] as u32 * inv + 127) / 255) as u8;
                    } else if da == 0 {
                        d[0] = s[0];
                        d[1] = s[1];
                        d[2] = s[2];
                        d[3] = alpha;
                    } else {
                        let sa = alpha as u32;
                        let out_a = sa + (da as u32 * (255 - sa) + 127) / 255;
                        let src_w = sa * 255;
                        let dst_w = da as u32 * (255 - sa);
                        let denom = out_a * 255;
                        let blend = |src: u8, dst: u8| {
                            ((src as u32 * src_w + dst as u32 * dst_w + denom / 2) / denom) as u8
                        };
                        d[0] = blend(s[0], d[0]);
                        d[1] = blend(s[1], d[1]);
                        d[2] = blend(s[2], d[2]);
                        d[3] = out_a as u8;
                    }
                }
            }
        }
    }

    /// Composite a layer with scaling and opacity. `src_anchor` (in layer
    /// pixels) maps to `dst_anchor` (in this canvas), and `sx`/`sy` scale the
    /// layer around those anchors. Sampling uses bilinear filtering so scaled
    /// window and popover motion stays smooth.
    #[allow(clippy::too_many_arguments)]
    pub fn blit_layer_scaled(
        &mut self,
        layer: &Canvas,
        src_anchor: (f32, f32),
        dst_anchor: (f32, f32),
        sx: f32,
        sy: f32,
        alpha: f32,
    ) {
        if layer.width == 0
            || layer.height == 0
            || sx <= 0.0
            || sy <= 0.0
            || alpha <= 0.0
            || self.width == 0
            || self.height == 0
        {
            return;
        }
        let alpha = alpha.min(1.0);
        let dst_left = dst_anchor.0 - src_anchor.0 * sx;
        let dst_top = dst_anchor.1 - src_anchor.1 * sy;
        let dst_right = dst_left + layer.width as f32 * sx;
        let dst_bottom = dst_top + layer.height as f32 * sy;
        let x0 = dst_left.floor().max(0.0) as i32;
        let y0 = dst_top.floor().max(0.0) as i32;
        let x1 = dst_right.ceil().min(self.width as f32) as i32;
        let y1 = dst_bottom.ceil().min(self.height as f32) as i32;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let lw = layer.width as i32;
        let lh = layer.height as i32;
        let stride = layer.width as usize * 4;
        let max_u = lw - 1;
        let max_v = lh - 1;
        let sample = |ix: i32, iy: i32| -> [f32; 4] {
            let i = iy as usize * stride + ix as usize * 4;
            let a = layer.data[i + 3] as f32 / 255.0;
            [
                layer.data[i] as f32 * a,
                layer.data[i + 1] as f32 * a,
                layer.data[i + 2] as f32 * a,
                a,
            ]
        };
        for y in y0..y1 {
            let v = ((y as f32 + 0.5 - dst_top) / sy - 0.5).clamp(0.0, max_v as f32);
            let v0 = v.floor() as i32;
            let v1 = (v0 + 1).min(max_v);
            let fy = v - v0 as f32;
            for x in x0..x1 {
                let u = ((x as f32 + 0.5 - dst_left) / sx - 0.5).clamp(0.0, max_u as f32);
                let u0 = u.floor() as i32;
                let u1 = (u0 + 1).min(max_u);
                let fx = u - u0 as f32;
                let p00 = sample(u0, v0);
                let p10 = sample(u1, v0);
                let p01 = sample(u0, v1);
                let p11 = sample(u1, v1);
                let w00 = (1.0 - fx) * (1.0 - fy);
                let w10 = fx * (1.0 - fy);
                let w01 = (1.0 - fx) * fy;
                let w11 = fx * fy;
                let a = p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11;
                if a <= 0.002 {
                    continue;
                }
                let r = (p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11) / a;
                let g = (p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11) / a;
                let b = (p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11) / a;
                let out_a = (a * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                if out_a == 0 {
                    continue;
                }
                self.blend_coverage(
                    x,
                    y,
                    Color::rgba(
                        r.round().clamp(0.0, 255.0) as u8,
                        g.round().clamp(0.0, 255.0) as u8,
                        b.round().clamp(0.0, 255.0) as u8,
                        out_a,
                    ),
                    1.0,
                );
            }
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Copy a rectangular region from another canvas of the same size.
    /// Used to restore the old cursor area from the cached desktop scene.
    pub fn copy_region_from(&mut self, src: &Canvas, x: u32, y: u32, width: u32, height: u32) {
        if src.width != self.width || src.height != self.height || width == 0 || height == 0 {
            return;
        }
        let x1 = x.saturating_add(width).min(self.width);
        let y1 = y.saturating_add(height).min(self.height);
        if x >= x1 || y >= y1 {
            return;
        }
        let row_bytes = (x1 - x) as usize * 4;
        for row in y..y1 {
            let start = (row as usize * self.width as usize + x as usize) * 4;
            let end = start + row_bytes;
            self.data[start..end].copy_from_slice(&src.data[start..end]);
        }
    }

    /// Pack a rectangular region into tightly packed RGBA row-major bytes.
    pub fn copy_region_to(&self, dst: &mut Vec<u8>, x: u32, y: u32, width: u32, height: u32) {
        dst.clear();
        if width == 0 || height == 0 {
            return;
        }
        let x1 = x.saturating_add(width).min(self.width);
        let y1 = y.saturating_add(height).min(self.height);
        if x >= x1 || y >= y1 {
            return;
        }
        let row_bytes = (x1 - x) as usize * 4;
        dst.reserve(row_bytes.saturating_mul((y1 - y) as usize));
        for row in y..y1 {
            let start = (row as usize * self.width as usize + x as usize) * 4;
            dst.extend_from_slice(&self.data[start..start + row_bytes]);
        }
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    pub fn pixel(&self, x: u32, y: u32) -> Color {
        if x >= self.width || y >= self.height {
            return Color::TRANSPARENT;
        }
        let i = ((y * self.width + x) * 4) as usize;
        Color::rgba(
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        )
    }

    /// Composite a straight-alpha color onto an opaque pixel.
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, color: Color) {
        self.blend_coverage(x, y, color, 1.0);
    }

    /// Composite a color with an additional 0..=1 coverage factor.
    #[inline]
    pub fn blend_coverage(&mut self, x: i32, y: i32, color: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || coverage <= 0.0 {
            return;
        }
        let sa = if coverage >= 1.0 {
            color.a as u32
        } else {
            (color.a as f32 * coverage.clamp(0.0, 1.0)).round() as u32
        };
        if sa == 0 {
            return;
        }
        let i = ((y as u32 * self.width + x as u32) * 4) as usize;
        if sa >= 255 {
            self.data[i] = color.r;
            self.data[i + 1] = color.g;
            self.data[i + 2] = color.b;
            self.data[i + 3] = 255;
            return;
        }
        let da = self.data[i + 3] as u32;
        let inv = 255 - sa;
        if da == 0 {
            self.data[i] = color.r;
            self.data[i + 1] = color.g;
            self.data[i + 2] = color.b;
            self.data[i + 3] = sa as u8;
            return;
        }
        if da == 255 {
            let blend = |src: u8, dst: u8| ((src as u32 * sa + dst as u32 * inv + 127) / 255) as u8;
            self.data[i] = blend(color.r, self.data[i]);
            self.data[i + 1] = blend(color.g, self.data[i + 1]);
            self.data[i + 2] = blend(color.b, self.data[i + 2]);
            self.data[i + 3] = 255;
            return;
        }
        // Straight-alpha source-over on a translucent layer pixel.
        let out_a = sa + (da * inv + 127) / 255;
        if out_a == 0 {
            return;
        }
        let src_w = sa * 255;
        let dst_w = da * inv;
        let denom = out_a * 255;
        let recip = (1u64 << 32) / denom as u64;
        let half = denom / 2;
        let blend = |src: u8, dst: u8| {
            let num = src as u64 * src_w as u64 + dst as u64 * dst_w as u64 + half as u64;
            let mut q = (num * recip) >> 32;
            if num - q * denom as u64 >= denom as u64 {
                q += 1;
            }
            q as u8
        };
        self.data[i] = blend(color.r, self.data[i]);
        self.data[i + 1] = blend(color.g, self.data[i + 1]);
        self.data[i + 2] = blend(color.b, self.data[i + 2]);
        self.data[i + 3] = out_a as u8;
    }

    /// Fill an axis-aligned rectangle. Integer-aligned rectangles use a fast
    /// full-coverage path; fractional edges keep the anti-aliased slow path.
    pub fn fill_rect(&mut self, rect: RectF, color: Color) {
        let x0 = rect.x.floor() as i32;
        let y0 = rect.y.floor() as i32;
        let x1 = rect.right().ceil() as i32;
        let y1 = rect.bottom().ceil() as i32;
        let aligned = rect.x.fract() == 0.0
            && rect.y.fract() == 0.0
            && rect.right().fract() == 0.0
            && rect.bottom().fract() == 0.0;
        if aligned {
            let x0 = x0.clamp(0, self.width as i32) as usize;
            let y0 = y0.clamp(0, self.height as i32) as usize;
            let x1 = x1.clamp(0, self.width as i32) as usize;
            let y1 = y1.clamp(0, self.height as i32) as usize;
            let sa = color.a as u32;
            if sa == 0 || x0 >= x1 || y0 >= y1 {
                return;
            }
            let row_stride = self.width as usize * 4;
            let start_col = x0 * 4;
            let end_col = x1 * 4;
            if sa >= 255 {
                for y in y0..y1 {
                    let row = &mut self.data[y * row_stride + start_col..y * row_stride + end_col];
                    let (pixels, _) = row.as_chunks_mut::<4>();
                    for px in pixels {
                        px[0] = color.r;
                        px[1] = color.g;
                        px[2] = color.b;
                        px[3] = 255;
                    }
                }
                return;
            }
            let inv = 255 - sa;
            let mut cached_da = 0u8;
            let mut src_w = 0u64;
            let mut dst_w = 0u64;
            let mut denom = 0u64;
            let mut recip = 0u64;
            let mut out_a = 0u32;
            for y in y0..y1 {
                let row = &mut self.data[y * row_stride + start_col..y * row_stride + end_col];
                let (pixels, _) = row.as_chunks_mut::<4>();
                for px in pixels {
                    match px[3] {
                        255 => {
                            px[0] = ((color.r as u32 * sa + px[0] as u32 * inv + 127) / 255) as u8;
                            px[1] = ((color.g as u32 * sa + px[1] as u32 * inv + 127) / 255) as u8;
                            px[2] = ((color.b as u32 * sa + px[2] as u32 * inv + 127) / 255) as u8;
                        }
                        0 => {
                            px[0] = color.r;
                            px[1] = color.g;
                            px[2] = color.b;
                            px[3] = sa as u8;
                        }
                        da => {
                            if da != cached_da {
                                cached_da = da;
                                let da = da as u32;
                                out_a = sa + (da * inv + 127) / 255;
                                src_w = sa as u64 * 255;
                                dst_w = da as u64 * inv as u64;
                                denom = out_a as u64 * 255;
                                recip = (1u64 << 32) / denom;
                            }
                            let half = denom / 2;
                            let blend = |src: u8, dst: u8| {
                                let num = src as u64 * src_w + dst as u64 * dst_w + half;
                                let mut q = (num * recip) >> 32;
                                if num - q * denom >= denom {
                                    q += 1;
                                }
                                q as u8
                            };
                            px[0] = blend(color.r, px[0]);
                            px[1] = blend(color.g, px[1]);
                            px[2] = blend(color.b, px[2]);
                            px[3] = out_a as u8;
                        }
                    }
                }
            }
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let cx = (x as f32 + 0.5).clamp(rect.x, rect.right());
                let cy = (y as f32 + 0.5).clamp(rect.y, rect.bottom());
                let cov_x = 1.0 - ((x as f32 + 0.5) - cx).abs().min(1.0);
                let cov_y = 1.0 - ((y as f32 + 0.5) - cy).abs().min(1.0);
                let cov = if rect.contains(x as f32 + 0.5, y as f32 + 0.5) {
                    1.0
                } else {
                    cov_x * cov_y
                };
                if cov > 0.0 {
                    self.blend_coverage(x, y, color, cov);
                }
            }
        }
    }

    /// Fill a rectangle with a vertical gradient.
    pub fn fill_rect_gradient(&mut self, rect: RectF, top: Color, bottom: Color) {
        let x0 = rect.x.floor() as i32;
        let y0 = rect.y.floor() as i32;
        let x1 = rect.right().ceil() as i32;
        let y1 = rect.bottom().ceil() as i32;
        for y in y0..y1 {
            let cy = y as f32 + 0.5;
            let cov_y = if cy < rect.y {
                1.0 - (rect.y - cy).min(1.0)
            } else if cy > rect.bottom() {
                1.0 - (cy - rect.bottom()).min(1.0)
            } else {
                1.0
            };
            let t = ((cy - rect.y) / rect.h.max(1.0)).clamp(0.0, 1.0);
            let color = top.mix(bottom, t);
            for x in x0..x1 {
                let cx = x as f32 + 0.5;
                let cov_x = if cx < rect.x {
                    1.0 - (rect.x - cx).min(1.0)
                } else if cx > rect.right() {
                    1.0 - (cx - rect.right()).min(1.0)
                } else {
                    1.0
                };
                self.blend_coverage(x, y, color, cov_x * cov_y);
            }
        }
    }

    /// Fill a rounded rectangle with one color.
    pub fn fill_round_rect(&mut self, rect: RectF, radius: f32, color: Color) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let x0 = ((rect.x - 1.0).floor() as i32).max(0);
        let y0 = ((rect.y - 1.0).floor() as i32).max(0);
        let x1 = ((rect.right() + 1.0).ceil() as i32).min(self.width as i32);
        let y1 = ((rect.bottom() + 1.0).ceil() as i32).min(self.height as i32);
        let ix0 = ((rect.x + radius + 1.0).ceil() as i32).clamp(0, self.width as i32);
        let ix1 = ((rect.right() - radius - 1.0).floor() as i32).clamp(0, self.width as i32);
        let iy0 = ((rect.y + radius + 1.0).ceil() as i32).clamp(0, self.height as i32);
        let iy1 = ((rect.bottom() - radius - 1.0).floor() as i32).clamp(0, self.height as i32);
        let has_inner = ix0 < ix1 && iy0 < iy1;
        if has_inner {
            self.fill_rect(
                RectF::new(
                    ix0 as f32,
                    iy0 as f32,
                    (ix1 - ix0) as f32,
                    (iy1 - iy0) as f32,
                ),
                color,
            );
        }
        for y in y0..y1 {
            let inner_row = has_inner && y >= iy0 && y < iy1;
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                if inner_row && x >= ix0 && x < ix1 {
                    continue;
                }
                let px = x as f32 + 0.5;
                let sd = sd_round_rect(px, py, rect, radius);
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                self.blend_coverage(x, y, color, cov);
            }
        }
    }

    /// Fill a vertical-gradient panel clipped to a rounded rectangle. Used for
    /// window sidebars and content panes whose outer corners follow the window.
    pub fn fill_rect_clipped_round(
        &mut self,
        panel: RectF,
        clip: RectF,
        clip_radius: f32,
        top: Color,
        bottom: Color,
    ) {
        let x0 = panel.x.floor() as i32;
        let y0 = panel.y.floor() as i32;
        let x1 = panel.right().ceil() as i32;
        let y1 = panel.bottom().ceil() as i32;
        let clip_radius = clip_radius.min(clip.w * 0.5).min(clip.h * 0.5);
        // Safe interior where both the straight panel and rounded clip have
        // full coverage: fill whole rows without per-pixel distance math.
        let ix0 = (panel.x + 1.0).max(clip.x + clip_radius + 1.0).ceil() as i32;
        let ix1 = (panel.right() - 1.0)
            .min(clip.right() - clip_radius - 1.0)
            .floor() as i32;
        let iy0 = (panel.y + 1.0).max(clip.y + clip_radius + 1.0).ceil() as i32;
        let iy1 = (panel.bottom() - 1.0)
            .min(clip.bottom() - clip_radius - 1.0)
            .floor() as i32;
        let ix0 = ix0.clamp(0, self.width as i32);
        let ix1 = ix1.clamp(0, self.width as i32);
        let iy0 = iy0.clamp(0, self.height as i32);
        let iy1 = iy1.clamp(0, self.height as i32);
        let has_inner = ix0 < ix1 && iy0 < iy1;
        if has_inner {
            for y in iy0..iy1 {
                let py = y as f32 + 0.5;
                let t = ((py - panel.y) / panel.h.max(1.0)).clamp(0.0, 1.0);
                let color = top.mix(bottom, t);
                self.fill_rect(
                    RectF::new(ix0 as f32, y as f32, (ix1 - ix0) as f32, 1.0),
                    color,
                );
            }
        }
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                if has_inner && x >= ix0 && x < ix1 && y >= iy0 && y < iy1 {
                    continue;
                }
                let px = x as f32 + 0.5;
                let panel_sd = sd_round_rect(px, py, panel, 0.0);
                let panel_cov = (0.5 - panel_sd).clamp(0.0, 1.0);
                if panel_cov <= 0.0 {
                    continue;
                }
                let clip_sd = sd_round_rect(px, py, clip, clip_radius);
                let clip_cov = (0.5 - clip_sd).clamp(0.0, 1.0);
                if clip_cov <= 0.0 {
                    continue;
                }
                let t = ((py - panel.y) / panel.h.max(1.0)).clamp(0.0, 1.0);
                self.blend_coverage(x, y, top.mix(bottom, t), panel_cov * clip_cov);
            }
        }
    }

    /// Fill a rounded rectangle with a horizontal gradient.
    pub fn fill_round_rect_hgradient(
        &mut self,
        rect: RectF,
        radius: f32,
        left: Color,
        right: Color,
    ) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5);
        let x0 = (rect.x - 1.0).floor() as i32;
        let y0 = (rect.y - 1.0).floor() as i32;
        let x1 = (rect.right() + 1.0).ceil() as i32;
        let y1 = (rect.bottom() + 1.0).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let sd = sd_round_rect(px, py, rect, radius);
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let t = ((px - rect.x) / rect.w).clamp(0.0, 1.0);
                self.blend_coverage(x, y, left.mix(right, t), cov);
            }
        }
    }

    /// Fill a rounded rectangle with a vertical gradient.
    pub fn fill_round_rect_gradient(
        &mut self,
        rect: RectF,
        radius: f32,
        top: Color,
        bottom: Color,
    ) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let x0 = ((rect.x - 1.0).floor() as i32).max(0);
        let y0 = ((rect.y - 1.0).floor() as i32).max(0);
        let x1 = ((rect.right() + 1.0).ceil() as i32).min(self.width as i32);
        let y1 = ((rect.bottom() + 1.0).ceil() as i32).min(self.height as i32);
        let ix0 = ((rect.x + radius + 1.0).ceil() as i32).clamp(0, self.width as i32);
        let ix1 = ((rect.right() - radius - 1.0).floor() as i32).clamp(0, self.width as i32);
        let iy0 = ((rect.y + radius + 1.0).ceil() as i32).clamp(0, self.height as i32);
        let iy1 = ((rect.bottom() - radius - 1.0).floor() as i32).clamp(0, self.height as i32);
        let has_inner = ix0 < ix1 && iy0 < iy1;
        if has_inner {
            for y in iy0..iy1 {
                let py = y as f32 + 0.5;
                let t = ((py - rect.y) / rect.h.max(1.0)).clamp(0.0, 1.0);
                self.fill_rect(
                    RectF::new(ix0 as f32, y as f32, (ix1 - ix0) as f32, 1.0),
                    top.mix(bottom, t),
                );
            }
        }
        for y in y0..y1 {
            let inner_row = has_inner && y >= iy0 && y < iy1;
            let py = y as f32 + 0.5;
            let t = ((py - rect.y) / rect.h.max(1.0)).clamp(0.0, 1.0);
            let row_color = top.mix(bottom, t);
            for x in x0..x1 {
                if inner_row && x >= ix0 && x < ix1 {
                    continue;
                }
                let px = x as f32 + 0.5;
                let sd = sd_round_rect(px, py, rect, radius);
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                self.blend_coverage(x, y, row_color, cov);
            }
        }
    }

    /// Draw a soft additive-style glow clipped to `bounds`.
    pub fn fill_radial_glow(&mut self, bounds: RectF, cx: f32, cy: f32, radius: f32, color: Color) {
        if radius <= 0.0 {
            return;
        }
        let x0 = bounds.x.max(0.0).floor() as i32;
        let y0 = bounds.y.max(0.0).floor() as i32;
        let x1 = bounds.right().min(self.width as f32).ceil() as i32;
        let y1 = bounds.bottom().min(self.height as f32).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let d = (dx * dx + dy * dy).sqrt() / radius;
                if d >= 1.0 {
                    continue;
                }
                let falloff = (1.0 - d).powi(2);
                self.blend_coverage(x, y, color, falloff);
            }
        }
    }

    /// Draw a two-layer soft shadow under a rounded rectangle.
    pub fn shadow_round_rect(&mut self, rect: RectF, radius: f32, shadow: Shadow, opacity: f32) {
        if shadow.color.a == 0 || opacity <= 0.0 || shadow.sigma <= 0.01 {
            return;
        }
        let moved = rect.translate(0.0, shadow.offset_y);
        let sigma = shadow.sigma.max(0.5);
        let margin = sigma * 3.0 + 2.0;
        let radius = radius.min(moved.w * 0.5).min(moved.h * 0.5);
        // The shadow body inside the shape has full coverage: fill its safe
        // interior with a flat rectangle, then compute the exact rounded/Gaussian
        // formula only on the boundary band and outside.
        let inv_two_sigma_sq = 1.0 / (2.0 * sigma * sigma);
        let x0 = ((moved.x - margin).floor() as i32).max(0);
        let y0 = ((moved.y - margin).floor() as i32).max(0);
        let x1 = ((moved.right() + margin).ceil() as i32).min(self.width as i32);
        let y1 = ((moved.bottom() + margin).ceil() as i32).min(self.height as i32);
        let ix0 = ((moved.x + radius + 1.0).ceil() as i32).clamp(0, self.width as i32);
        let ix1 = ((moved.right() - radius - 1.0).floor() as i32).clamp(0, self.width as i32);
        let iy0 = ((moved.y + radius + 1.0).ceil() as i32).clamp(0, self.height as i32);
        let iy1 = ((moved.bottom() - radius - 1.0).floor() as i32).clamp(0, self.height as i32);
        let has_inner = ix0 < ix1 && iy0 < iy1;
        if has_inner {
            self.fill_rect(
                RectF::new(
                    ix0 as f32,
                    iy0 as f32,
                    (ix1 - ix0) as f32,
                    (iy1 - iy0) as f32,
                ),
                shadow.color.fade(opacity),
            );
        }
        for y in y0..y1 {
            let inner_row = has_inner && y >= iy0 && y < iy1;
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                if inner_row && x >= ix0 && x < ix1 {
                    continue;
                }
                let px = x as f32 + 0.5;
                let sd = sd_round_rect(px, py, moved, radius);
                let cov = if sd <= 0.0 {
                    1.0
                } else {
                    let outside = sd;
                    (-(outside * outside) * inv_two_sigma_sq).exp()
                };
                if cov < 0.003 {
                    continue;
                }
                let color = shadow.color.fade(opacity * cov);
                self.blend(x, y, color);
            }
        }
    }

    /// Draw a full glass surface: shadows, translucent fill, sheen, border.
    ///
    /// When `surface` is already resolved by `Theme::surface`, blur is handled
    /// by the caller's material model. In M0 the backdrop is flat or a simple
    /// gradient, so the translucent tint over the solid backdrop is exact.
    pub fn draw_glass_surface(
        &mut self,
        rect: RectF,
        radius: f32,
        surface: &GlassSurface,
        opaque: bool,
        sheen_opacity: f32,
    ) {
        self.shadow_round_rect(rect, radius, surface.ambient, 1.0);
        self.shadow_round_rect(rect, radius, surface.contact, 1.0);
        let fill = surface.effective_fill(opaque);
        let top = fill.lighten(0.045);
        let bottom = fill.darken(0.045);
        self.fill_round_rect_gradient(rect, radius, top, bottom);
        if !opaque && surface.sheen.a > 0 && sheen_opacity > 0.0 {
            self.fill_round_rect_sheen(rect, radius, surface.sheen.fade(sheen_opacity));
        }
        let inset = rect.inset(0.5);
        self.stroke_round_rect_specular(
            inset,
            (radius - 0.5).max(0.0),
            1.0,
            surface.border,
            surface.highlight,
        );
    }

    /// Inner top sheen clipped to a rounded rectangle.
    pub fn fill_round_rect_sheen(&mut self, rect: RectF, radius: f32, sheen: Color) {
        if rect.w <= 0.0 || rect.h <= 0.0 || sheen.a == 0 {
            return;
        }
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
        let x0 = ((rect.x - 1.0).floor() as i32).max(0);
        let y0 = ((rect.y - 1.0).floor() as i32).max(0);
        let x1 = ((rect.right() + 1.0).ceil() as i32).min(self.width as i32);
        let y1 = ((rect.bottom() + 1.0).ceil() as i32).min(self.height as i32);
        let ix0 = ((rect.x + radius + 1.0).ceil() as i32).clamp(0, self.width as i32);
        let ix1 = ((rect.right() - radius - 1.0).floor() as i32).clamp(0, self.width as i32);
        let iy0 = ((rect.y + radius + 1.0).ceil() as i32).clamp(0, self.height as i32);
        let iy1 = ((rect.bottom() - radius - 1.0).floor() as i32).clamp(0, self.height as i32);
        let has_inner = ix0 < ix1 && iy0 < iy1;
        for y in y0..y1 {
            let inner_row = has_inner && y >= iy0 && y < iy1;
            let py = y as f32 + 0.5;
            let t = ((py - rect.y) / rect.h.max(1.0)).clamp(0.0, 1.0);
            let falloff = (1.0 - (t / 0.62).min(1.0)).powi(2);
            if falloff <= 0.0 {
                continue;
            }
            let row_color = sheen.with_alpha((sheen.a as f32 * falloff).round() as u8);
            if inner_row {
                self.fill_rect(
                    RectF::new(ix0 as f32, y as f32, (ix1 - ix0) as f32, 1.0),
                    row_color,
                );
            }
            for x in x0..x1 {
                if inner_row && x >= ix0 && x < ix1 {
                    continue;
                }
                let px = x as f32 + 0.5;
                let sd = sd_round_rect(px, py, rect, radius);
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                self.blend_coverage(x, y, row_color, cov);
            }
        }
    }

    /// 1 px specular border: light arrives from the top-left.
    pub fn stroke_round_rect_specular(
        &mut self,
        rect: RectF,
        radius: f32,
        thickness: f32,
        border: Color,
        highlight: Color,
    ) {
        if rect.w <= 0.0 || rect.h <= 0.0 || thickness <= 0.0 {
            return;
        }
        let radius = radius.min(rect.w * 0.5).min(rect.h * 0.5);
        let margin = thickness * 0.5 + 1.5;
        let x0 = ((rect.x - margin).floor() as i32).max(0);
        let y0 = ((rect.y - margin).floor() as i32).max(0);
        let x1 = ((rect.right() + margin).ceil() as i32).min(self.width as i32);
        let y1 = ((rect.bottom() + margin).ceil() as i32).min(self.height as i32);
        let band = thickness * 0.5 + 1.5;
        let ix0 = ((rect.x + radius + band + 1.0).ceil() as i32).clamp(0, self.width as i32);
        let ix1 = ((rect.right() - radius - band - 1.0).floor() as i32).clamp(0, self.width as i32);
        let iy0 = ((rect.y + radius + band + 1.0).ceil() as i32).clamp(0, self.height as i32);
        let iy1 =
            ((rect.bottom() - radius - band - 1.0).floor() as i32).clamp(0, self.height as i32);
        let has_inner = ix0 < ix1 && iy0 < iy1;
        for y in y0..y1 {
            let inner_row = has_inner && y >= iy0 && y < iy1;
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                if inner_row && x >= ix0 && x < ix1 {
                    continue;
                }
                let px = x as f32 + 0.5;
                let sd = sd_round_rect(px, py, rect, radius);
                let cov = (0.5 + thickness * 0.5 - sd.abs()).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let nx = ((px - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
                let ny = ((py - rect.y) / rect.h.max(1.0)).clamp(0.0, 1.0);
                let light = (1.0 - (0.55 * ny + 0.45 * nx)).clamp(0.0, 1.0);
                let color = border.mix(highlight, light * 0.72);
                self.blend_coverage(x, y, color, cov);
            }
        }
    }

    /// Stroke a rounded rectangle with a solid color.
    pub fn stroke_round_rect(&mut self, rect: RectF, radius: f32, thickness: f32, color: Color) {
        self.stroke_round_rect_specular(rect, radius, thickness, color, color);
    }

    /// Fill a circle with a vertical gradient.
    pub fn fill_circle_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        top: Color,
        bottom: Color,
    ) {
        if radius <= 0.0 {
            return;
        }
        let x0 = (cx - radius - 1.0).floor() as i32;
        let y0 = (cy - radius - 1.0).floor() as i32;
        let x1 = (cx + radius + 1.0).ceil() as i32;
        let y1 = (cy + radius + 1.0).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - radius;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let t = ((py - (cy - radius)) / (radius * 2.0)).clamp(0.0, 1.0);
                self.blend_coverage(x, y, top.mix(bottom, t), cov);
            }
        }
    }

    /// Fill a circle with a solid color.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color) {
        self.fill_circle_gradient(cx, cy, radius, color, color);
    }

    /// Stroke a circle ring.
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, radius: f32, thickness: f32, color: Color) {
        if radius <= 0.0 || thickness <= 0.0 {
            return;
        }
        let outer = radius + thickness * 0.5 + 1.0;
        let x0 = (cx - outer).floor() as i32;
        let y0 = (cy - outer).floor() as i32;
        let x1 = (cx + outer).ceil() as i32;
        let y1 = (cy + outer).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let cov = (0.5 + thickness * 0.5 - (d - radius).abs()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_coverage(x, y, color, cov);
                }
            }
        }
    }

    /// Fill a continuous-curvature superellipse (used for icon tiles).
    #[allow(clippy::too_many_arguments)]
    pub fn fill_superellipse(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        exponent: f32,
        top: Color,
        bottom: Color,
    ) {
        if rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let n = exponent.max(2.0);
        let rmin = rx.min(ry);
        let x0 = (cx - rx - 1.0).floor() as i32;
        let y0 = (cy - ry - 1.0).floor() as i32;
        let x1 = (cx + rx + 1.0).ceil() as i32;
        let y1 = (cy + ry + 1.0).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let u = ((px - cx).abs() / rx).powf(n);
                let v = ((py - cy).abs() / ry).powf(n);
                let f = (u + v).powf(1.0 / n);
                let cov = (0.5 - (f - 1.0) * rmin).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let t = ((py - (cy - ry)) / (ry * 2.0)).clamp(0.0, 1.0);
                self.blend_coverage(x, y, top.mix(bottom, t), cov);
            }
        }
    }

    /// Stroke a thin band inside a superellipse edge (glass tile rim).
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_superellipse(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        exponent: f32,
        thickness: f32,
        top: Color,
        bottom: Color,
    ) {
        if rx <= 0.0 || ry <= 0.0 || thickness <= 0.0 {
            return;
        }
        let n = exponent.max(2.0);
        let rmin = rx.min(ry);
        let x0 = (cx - rx - 1.5).floor() as i32;
        let y0 = (cy - ry - 1.5).floor() as i32;
        let x1 = (cx + rx + 1.5).ceil() as i32;
        let y1 = (cy + ry + 1.5).ceil() as i32;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let u = ((px - cx).abs() / rx).powf(n);
                let v = ((py - cy).abs() / ry).powf(n);
                let f = (u + v).powf(1.0 / n);
                let d = (f - 1.0) * rmin;
                let cov = (0.5 + thickness * 0.5 - d.abs()).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let t = ((py - (cy - ry)) / (ry * 2.0)).clamp(0.0, 1.0);
                self.blend_coverage(x, y, top.mix(bottom, t), cov);
            }
        }
    }

    /// Draw a line with round caps.
    pub fn draw_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: Color) {
        if thickness <= 0.0 {
            return;
        }
        let half = thickness * 0.5;
        let x0 = (x1.min(x2) - half - 1.5).floor() as i32;
        let y0 = (y1.min(y2) - half - 1.5).floor() as i32;
        let xe = (x1.max(x2) + half + 1.5).ceil() as i32;
        let ye = (y1.max(y2) + half + 1.5).ceil() as i32;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len_sq = dx * dx + dy * dy;
        for y in y0..ye {
            let py = y as f32 + 0.5;
            for x in x0..xe {
                let px = x as f32 + 0.5;
                let t = if len_sq <= f32::EPSILON {
                    0.0
                } else {
                    (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0)
                };
                let cx = x1 + t * dx;
                let cy = y1 + t * dy;
                let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let cov = (0.5 + half - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_coverage(x, y, color, cov);
                }
            }
        }
    }

    /// Stroke a circular arc. Angles are degrees, counter-clockwise from +X
    /// with +Y up; 90° points up on screen.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thickness: f32,
        start_deg: f32,
        end_deg: f32,
        color: Color,
    ) {
        if radius <= 0.0 || thickness <= 0.0 || end_deg <= start_deg {
            return;
        }
        let half = thickness * 0.5;
        let outer = radius + half + 1.5;
        let x0 = (cx - outer).floor() as i32;
        let y0 = (cy - outer).floor() as i32;
        let x1 = (cx + outer).ceil() as i32;
        let y1 = (cy + outer).ceil() as i32;
        let full = (end_deg - start_deg) >= 359.9;
        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let dx = px - cx;
                let dy = py - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                let ring = (0.5 + half - (dist - radius).abs()).clamp(0.0, 1.0);
                if ring <= 0.0 {
                    continue;
                }
                let cov = if full {
                    ring
                } else {
                    let angle = (-dy).atan2(dx).to_degrees();
                    let mut delta = angle - start_deg;
                    while delta < 0.0 {
                        delta += 360.0;
                    }
                    let span = end_deg - start_deg;
                    let pixel_angle = (1.0 / dist.max(1.0)).to_degrees();
                    let start_cov = (delta / pixel_angle + 0.5).clamp(0.0, 1.0);
                    let end_cov = ((span - delta) / pixel_angle + 0.5).clamp(0.0, 1.0);
                    ring * start_cov * end_cov
                };
                if cov > 0.0 {
                    self.blend_coverage(x, y, color, cov);
                }
            }
        }
    }

    /// 64-bit checksum of the RGBA buffer. Runs word-at-a-time with four
    /// interleaved lanes so frame verification stays cheap on CPU renderers.
    pub fn checksum(&self) -> u64 {
        checksum_bytes(&self.data)
    }

    /// True when at least two distinct pixel colors exist.
    pub fn is_visually_nonempty(&self) -> bool {
        let Some(&r) = self.data.first() else {
            return false;
        };
        let (g, b) = (self.data[1], self.data[2]);
        self.data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] != r || p[1] != g || p[2] != b)
    }

    /// Encode the canvas as 8-bit RGBA PNG bytes.
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut png_writer = encoder
                .write_header()
                .map_err(|e| format!("cannot write PNG header: {e}"))?;
            png_writer
                .write_image_data(&self.data)
                .map_err(|e| format!("cannot write PNG data: {e}"))?;
            png_writer
                .finish()
                .map_err(|e| format!("cannot finish PNG: {e}"))?;
        }
        Ok(out)
    }

    /// Write the canvas as an 8-bit RGBA PNG.
    pub fn write_png(&self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
        }
        let bytes = self.encode_png()?;
        std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// Read a PNG file into an opaque RGBA canvas.
    pub fn load_png(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let bytes =
            std::fs::read(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        Self::load_png_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Decode PNG bytes into an opaque RGBA canvas. 8-bit grayscale, gray plus
    /// alpha, RGB, and RGBA images are accepted, as are indexed and 16-bit
    /// images after the PNG crate expands or strips them. The dimension limit
    /// stops a hostile header from requesting a huge buffer.
    pub fn load_png_bytes(bytes: &[u8]) -> Result<Self, String> {
        const MAX_SIDE: u32 = 4096;
        const MAX_PIXELS: u64 = 8_000_000;
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("cannot read PNG header: {e}"))?;
        let (width, height) = {
            let info = reader.info();
            (info.width, info.height)
        };
        if width == 0
            || height == 0
            || width > MAX_SIDE
            || height > MAX_SIDE
            || u64::from(width) * u64::from(height) > MAX_PIXELS
        {
            return Err(format!(
                "PNG is too large ({width}x{height}; limit {MAX_SIDE} per side and {MAX_PIXELS} pixels)"
            ));
        }
        let mut buffer = vec![0u8; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut buffer)
            .map_err(|e| format!("cannot decode PNG: {e}"))?;
        if info.bit_depth != png::BitDepth::Eight {
            return Err(format!("unsupported PNG bit depth: {:?}", info.bit_depth));
        }
        let bytes = &buffer[..info.buffer_size()];
        let pixels = (info.width as usize) * (info.height as usize);
        let data = match info.color_type {
            png::ColorType::Rgba => {
                if bytes.len() != pixels * 4 {
                    return Err("unexpected PNG buffer size".to_string());
                }
                bytes.to_vec()
            }
            png::ColorType::Rgb => {
                if bytes.len() != pixels * 3 {
                    return Err("unexpected PNG buffer size".to_string());
                }
                let mut out = Vec::with_capacity(pixels * 4);
                for pixel in bytes.as_chunks::<3>().0 {
                    out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
                }
                out
            }
            png::ColorType::Grayscale => {
                if bytes.len() != pixels {
                    return Err("unexpected PNG buffer size".to_string());
                }
                let mut out = Vec::with_capacity(pixels * 4);
                for &gray in bytes {
                    out.extend_from_slice(&[gray, gray, gray, 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                if bytes.len() != pixels * 2 {
                    return Err("unexpected PNG buffer size".to_string());
                }
                let mut out = Vec::with_capacity(pixels * 4);
                for pixel in bytes.as_chunks::<2>().0 {
                    out.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
                }
                out
            }
            png::ColorType::Indexed => {
                return Err("indexed PNG was not expanded".to_string());
            }
        };
        Ok(Self {
            width: info.width,
            height: info.height,
            data,
        })
    }

    /// Decode PNG, JPEG, GIF (first frame), or WebP (lossy, lossless, or the
    /// first animation frame) bytes into an opaque RGBA canvas. The same
    /// dimension limits as PNG apply: at most 4096 pixels per side and
    /// 8,000,000 pixels.
    pub fn load_image_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Self::load_png_bytes(bytes);
        }
        let (label, width, height, data) = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            let (width, height, data) = image_decode::decode_jpeg(bytes)?;
            ("JPEG", width, height, data)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            let (width, height, data) = image_decode::decode_gif(bytes)?;
            ("GIF", width, height, data)
        } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
            let (width, height, data) = image_decode::decode_webp(bytes)?;
            ("WebP", width, height, data)
        } else {
            return Err("unsupported image format (expected PNG, JPEG, GIF, or WebP)".to_string());
        };
        Self::from_rgba(width, height, data)
            .ok_or_else(|| format!("{label} decoder returned an unexpected buffer size"))
    }
}

/// Signed distance from a point to a rounded rectangle (negative inside).
pub fn sd_round_rect(px: f32, py: f32, rect: RectF, radius: f32) -> f32 {
    let hx = rect.w * 0.5;
    let hy = rect.h * 0.5;
    let r = radius.min(hx).min(hy).max(0.0);
    let qx = (px - (rect.x + hx)).abs() - (hx - r);
    let qy = (py - (rect.y + hy)).abs() - (hy - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Pixel difference summary between two canvases, used by golden tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageDiff {
    pub total_pixels: usize,
    pub differing_pixels: usize,
    pub max_channel_delta: u8,
    pub mean_abs_error: f32,
}

/// Compare two RGBA canvases. Returns `Err` when dimensions differ.
pub fn compare_images(actual: &Canvas, expected: &Canvas) -> Result<ImageDiff, String> {
    if actual.width != expected.width || actual.height != expected.height {
        return Err(format!(
            "dimension mismatch: actual {}x{}, expected {}x{}",
            actual.width, actual.height, expected.width, expected.height
        ));
    }
    let mut differing = 0usize;
    let mut max_delta = 0u8;
    let mut total_error = 0u64;
    let total_pixels = (actual.width as usize) * (actual.height as usize);
    for (a, e) in actual
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.data.as_chunks::<4>().0.iter())
    {
        let dr = (a[0] as i16 - e[0] as i16).unsigned_abs() as u8;
        let dg = (a[1] as i16 - e[1] as i16).unsigned_abs() as u8;
        let db = (a[2] as i16 - e[2] as i16).unsigned_abs() as u8;
        let da = (a[3] as i16 - e[3] as i16).unsigned_abs() as u8;
        let m = dr.max(dg).max(db).max(da);
        if m > 0 {
            differing += 1;
        }
        max_delta = max_delta.max(m);
        total_error += dr as u64 + dg as u64 + db as u64 + da as u64;
    }
    let mean_abs_error = if total_pixels == 0 {
        0.0
    } else {
        total_error as f32 / (total_pixels as f32 * 4.0)
    };
    Ok(ImageDiff {
        total_pixels,
        differing_pixels: differing,
        max_channel_delta: max_delta,
        mean_abs_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_starts_opaque_with_requested_color() {
        let c = Canvas::new(4, 3, Color::hex(0x112233));
        assert_eq!(c.width(), 4);
        assert_eq!(c.height(), 3);
        assert_eq!(c.pixel(0, 0), Color::hex(0x112233));
        assert_eq!(c.pixel(3, 2).a, 255);
    }

    #[test]
    fn blend_is_clipped_to_bounds() {
        let mut c = Canvas::new(8, 8, Color::hex(0x000000));
        c.blend(-1, 0, Color::WHITE);
        c.blend(8, 0, Color::WHITE);
        c.blend(0, -1, Color::WHITE);
        c.blend(0, 8, Color::WHITE);
        assert_eq!(
            c.checksum(),
            Canvas::new(8, 8, Color::hex(0x000000)).checksum()
        );
    }

    #[test]
    fn opaque_blend_replaces_pixel() {
        let mut c = Canvas::new(2, 2, Color::hex(0x000000));
        c.blend(1, 1, Color::hex(0xABCDEF));
        assert_eq!(c.pixel(1, 1), Color::hex(0xABCDEF));
    }

    #[test]
    fn rounded_rect_is_transparent_outside_corners() {
        let mut c = Canvas::new(40, 40, Color::hex(0x000000));
        c.fill_round_rect(RectF::new(4.0, 4.0, 32.0, 32.0), 12.0, Color::WHITE);
        assert_eq!(c.pixel(4, 4), Color::hex(0x000000), "corner stays clear");
        assert_eq!(c.pixel(20, 20), Color::WHITE, "center is filled");
        assert_eq!(c.pixel(4, 20), Color::WHITE, "straight edge is filled");
    }

    #[test]
    fn shadow_darkens_near_shape_and_not_far_away() {
        let bg = Color::hex(0x808080);
        let mut c = Canvas::new(120, 120, bg);
        c.shadow_round_rect(
            RectF::new(35.0, 35.0, 50.0, 50.0),
            10.0,
            Shadow {
                color: Color::rgba(0, 0, 0, 200),
                offset_y: 10.0,
                sigma: 8.0,
            },
            1.0,
        );
        assert!(c.pixel(60, 100).r < bg.r, "shadow below shape is darker");
        assert_eq!(c.pixel(2, 2), bg, "far corner is unchanged");
    }

    #[test]
    fn checksum_changes_when_pixels_change() {
        let a = Canvas::new(4, 4, Color::BLACK);
        let mut b = a.clone();
        b.blend(2, 2, Color::WHITE);
        assert_ne!(a.checksum(), b.checksum());
        assert!(!a.is_visually_nonempty());
        assert!(b.is_visually_nonempty());
    }

    #[test]
    fn checksum_bytes_matches_canvas_and_detects_small_changes() {
        let a = Canvas::new(9, 7, Color::hex(0x102030));
        assert_eq!(checksum_bytes(a.data()), a.checksum());
        let mut data = a.data().to_vec();
        let last = data.len() - 1;
        data[last] ^= 1;
        assert_ne!(checksum_bytes(&data), a.checksum());
    }

    #[test]
    fn compare_images_reports_dimension_mismatch() {
        let a = Canvas::new(2, 2, Color::BLACK);
        let b = Canvas::new(3, 2, Color::BLACK);
        assert!(compare_images(&a, &b).is_err());
    }

    #[test]
    fn transparent_layer_keeps_alpha_and_blits_over_background() {
        let mut layer = Canvas::new_layer(4, 4);
        assert_eq!(layer.pixel(0, 0).a, 0);
        layer.fill_rect(RectF::new(0.0, 0.0, 2.0, 4.0), Color::rgba(255, 0, 0, 128));
        assert!(layer.pixel(0, 0).a > 120 && layer.pixel(0, 0).a < 135);
        assert_eq!(layer.pixel(3, 0).a, 0);
        let mut target = Canvas::new(4, 4, Color::hex(0x0000FF));
        target.blit_layer(&layer, -1, 0);
        assert!(target.pixel(0, 0).r > 100 && target.pixel(0, 0).b > 80);
        assert_eq!(target.pixel(3, 0), Color::hex(0x0000FF));
    }

    #[test]
    fn scaled_blit_centers_scales_and_fades() {
        let mut layer = Canvas::new_layer(8, 8);
        layer.fill_rect(RectF::new(2.0, 2.0, 4.0, 4.0), Color::WHITE);
        let mut target = Canvas::new(16, 16, Color::hex(0x000000));
        target.blit_layer_scaled(&layer, (4.0, 4.0), (8.0, 8.0), 2.0, 2.0, 1.0);
        assert_eq!(target.pixel(8, 8), Color::WHITE);
        assert_eq!(target.pixel(0, 0), Color::hex(0x000000));
        let mut faded = Canvas::new(16, 16, Color::hex(0x000000));
        faded.blit_layer_scaled(&layer, (4.0, 4.0), (8.0, 8.0), 1.0, 1.0, 0.5);
        let center = faded.pixel(8, 8);
        assert!(center.r > 100 && center.r < 160, "center={center:?}");
    }

    #[test]
    fn png_bytes_decode_rgba_rgb_grayscale_and_reject_oversized_headers() {
        let source = Canvas::new(4, 3, Color::hex(0x3366CC));
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 4, 3);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[0x33, 0x66, 0xCC].repeat(12))
                .unwrap();
            writer.finish().unwrap();
        }
        let decoded = Canvas::load_png_bytes(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 3));
        assert_eq!(decoded.pixel(2, 1), Color::hex(0x3366CC));
        let rgba = source.encode_png().unwrap();
        assert_eq!(Canvas::load_png_bytes(&rgba).unwrap(), source);

        let mut gray = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut gray, 2, 1);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0x40, 0xC0]).unwrap();
            writer.finish().unwrap();
        }
        let decoded = Canvas::load_png_bytes(&gray).unwrap();
        assert_eq!(decoded.pixel(0, 0), Color::hex(0x404040));
        assert_eq!(decoded.pixel(1, 0), Color::hex(0xC0C0C0));

        let mut gray_alpha = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut gray_alpha, 2, 1);
            encoder.set_color(png::ColorType::GrayscaleAlpha);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[0x80, 0x00, 0x80, 0x80]).unwrap();
            writer.finish().unwrap();
        }
        let decoded = Canvas::load_png_bytes(&gray_alpha).unwrap();
        assert_eq!(decoded.pixel(0, 0).a, 0);
        assert_eq!(decoded.pixel(1, 0).r, 0x80);
        assert_eq!(decoded.pixel(1, 0).a, 0x80);
        assert!(Canvas::load_png_bytes(b"not a png").is_err());

        // A header with huge dimensions must fail before allocating output.
        let mut huge = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut huge, 5000, 4);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&vec![0u8; 5000 * 4 * 3]).unwrap();
            writer.finish().unwrap();
        }
        let error = Canvas::load_png_bytes(&huge).unwrap_err();
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn image_bytes_decode_jpeg_gif_webp_and_png() {
        // JPEG baseline 2x2 fixture (blue-ish, lossy).
        let baseline = test_fixtures::decode_hex(test_fixtures::JPEG_BASELINE_HEX);
        let decoded = Canvas::load_image_bytes(&baseline).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let pixel = decoded.pixel(x, y);
            assert!(pixel.a == 255, "{pixel:?}");
            assert!(
                (0x20..=0x50).contains(&pixel.r)
                    && (0x50..=0x90).contains(&pixel.g)
                    && (0xA0..=0xF0).contains(&pixel.b),
                "unexpected JPEG pixel {pixel:?}"
            );
        }

        // JPEG progressive 1x1 fixture.
        let progressive = test_fixtures::decode_hex(test_fixtures::JPEG_PROGRESSIVE_HEX);
        let decoded = Canvas::load_image_bytes(&progressive).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1, 1));
        assert_eq!(decoded.pixel(0, 0).a, 255);

        // GIF first frame: 1x1 blue pixel.
        let gif = test_fixtures::decode_hex(test_fixtures::GIF_1X1_HEX);
        let decoded = Canvas::load_image_bytes(&gif).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1, 1));
        assert_eq!(decoded.pixel(0, 0), Color::hex(0x3366CC));

        // WebP lossless 2x2 fixture with alpha.
        let lossless = test_fixtures::decode_hex(test_fixtures::WEBP_LOSSLESS_HEX);
        let decoded = Canvas::load_image_bytes(&lossless).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
        assert_eq!(decoded.pixel(0, 0), Color::hex(0x3366CC));
        assert_eq!(decoded.pixel(1, 0), Color::hex(0xCC6633));
        assert_eq!(decoded.pixel(0, 1), Color::hex(0x3366CC));
        assert_eq!(decoded.pixel(1, 1), Color::hex(0xCC6633));

        // WebP lossy 2x2 fixture (approximate colors, opaque alpha).
        let lossy = test_fixtures::decode_hex(test_fixtures::WEBP_LOSSY_HEX);
        let decoded = Canvas::load_image_bytes(&lossy).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let pixel = decoded.pixel(x, y);
            assert_eq!(pixel.a, 255, "{pixel:?}");
            assert!(pixel.r > 10 && pixel.g > 10 && pixel.b > 10, "{pixel:?}");
        }

        // PNG is accepted through the same entry point.
        let source = Canvas::new(3, 2, Color::hex(0x112233));
        let png = source.encode_png().unwrap();
        assert_eq!(Canvas::load_image_bytes(&png).unwrap(), source);

        assert!(Canvas::load_image_bytes(b"not an image").is_err());
        assert!(Canvas::load_image_bytes(&[]).is_err());
    }

    #[test]
    fn image_bytes_reject_oversized_dimensions() {
        // Replace the JPEG SOF dimensions with 5000x4.
        let mut huge_jpeg = test_fixtures::decode_hex(test_fixtures::JPEG_BASELINE_HEX);
        let sof = huge_jpeg
            .windows(9)
            .position(|window| window == [0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x02, 0x00, 0x02])
            .expect("JPEG SOF marker");
        huge_jpeg[sof + 5..sof + 7].copy_from_slice(&4u16.to_be_bytes());
        huge_jpeg[sof + 7..sof + 9].copy_from_slice(&5000u16.to_be_bytes());
        let error = Canvas::load_image_bytes(&huge_jpeg).unwrap_err();
        assert!(error.contains("too large"), "{error}");

        // GIF logical screen 5000x4.
        let mut huge_gif = test_fixtures::decode_hex(test_fixtures::GIF_1X1_HEX);
        huge_gif[6..8].copy_from_slice(&5000u16.to_le_bytes());
        huge_gif[8..10].copy_from_slice(&4u16.to_le_bytes());
        let error = Canvas::load_image_bytes(&huge_gif).unwrap_err();
        assert!(error.contains("too large"), "{error}");

        // Minimal VP8 header with a 5000x4 frame.
        let mut huge_webp = b"RIFF".to_vec();
        huge_webp.extend_from_slice(&22u32.to_le_bytes());
        huge_webp.extend_from_slice(b"WEBPVP8 ");
        huge_webp.extend_from_slice(&10u32.to_le_bytes());
        huge_webp.extend_from_slice(&[0x10, 0x00, 0x00, 0x9D, 0x01, 0x2A]);
        huge_webp.extend_from_slice(&5000u16.to_le_bytes());
        huge_webp.extend_from_slice(&4u16.to_le_bytes());
        let error = Canvas::load_image_bytes(&huge_webp).unwrap_err();
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn opaque_blit_copies_exactly_and_clips() {
        let mut source = Canvas::new(2, 2, Color::hex(0x123456));
        source.blend(0, 0, Color::WHITE);
        let mut target = Canvas::new(4, 4, Color::BLACK);
        target.blit_layer(&source, 3, -1);
        assert_eq!(target.pixel(3, 0), Color::hex(0x123456));
        assert_eq!(target.pixel(0, 0), Color::BLACK);
    }
}
