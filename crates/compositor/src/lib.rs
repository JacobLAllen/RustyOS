//! RustyOS compositor core (M0).
//!
//! M0 provides a headless compositor that commits its first frame with the
//! software renderer and tracks damage regions. Direct DRM/KMS dumb-buffer
//! presentation lives in the `framebuffer` crate; a Wayland display server
//! backend lands in a later milestone, and the public surface here stays small
//! so a backend can replace the headless presentation path without changing
//! stats or tests.
//!
//! Owner: RustyOS compositor team (M0: lead systems engineer).

#![forbid(unsafe_code)]

use std::time::Instant;

use design_tokens::Theme;
use glass_render::{Canvas, Renderer};

/// Axis-aligned damage rectangle in surface pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    pub fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    pub fn area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// True when rectangles overlap or touch along an edge.
    pub fn touches(&self, other: &Rect) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    /// Smallest rectangle that contains both inputs.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Rect::new(x, y, right - x, bottom - y)
    }
}

/// Coalesced damage region. Overlapping and edge-touching rectangles merge so
/// the future GPU path can scissor once per rectangle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DamageRegion {
    rects: Vec<Rect>,
}

impl DamageRegion {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a damage rectangle, coalescing with any rectangles it touches.
    pub fn add(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let mut merged = rect;
        let mut keep = Vec::with_capacity(self.rects.len() + 1);
        let mut changed = true;
        while changed {
            changed = false;
            keep.clear();
            for existing in self.rects.drain(..) {
                if existing.touches(&merged) {
                    merged = existing.union(&merged);
                    changed = true;
                } else {
                    keep.push(existing);
                }
            }
            self.rects.append(&mut keep);
        }
        self.rects.push(merged);
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    /// Sum of damaged pixel counts. Merged rectangles never double-count.
    pub fn area(&self) -> u64 {
        self.rects.iter().map(Rect::area).sum()
    }
}

/// Static description of one committed frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameStats {
    pub frame_id: u64,
    pub width: u32,
    pub height: u32,
    pub render_time_us: u64,
    pub damage_pixels: u64,
    pub checksum_hex: String,
    pub mode: &'static str,
}

/// A frame that has been fully rendered, damaged, and committed.
#[derive(Clone, Debug)]
pub struct CommittedFrame {
    pub canvas: Canvas,
    pub damage: DamageRegion,
    pub stats: FrameStats,
}

/// Headless compositor used by CI, benchmarks, and the QEMU reference image.
pub struct HeadlessCompositor {
    width: u32,
    height: u32,
    renderer: Renderer,
    frame_id: u64,
    last_damage: DamageRegion,
    renderer_name: &'static str,
}

impl HeadlessCompositor {
    /// Create a headless compositor at the requested pixel size.
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_theme(width, height, Theme::dark_glass())
    }

    /// Create a headless compositor with a specific theme.
    pub fn with_theme(width: u32, height: u32, theme: Theme) -> Self {
        Self {
            width,
            height,
            renderer: Renderer::new(theme),
            frame_id: 0,
            last_damage: DamageRegion::new(),
            renderer_name: "software-cpu",
        }
        .with_name("software-cpu")
    }

    fn with_name(mut self, name: &'static str) -> Self {
        self.renderer_name = name;
        self
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn frame_id(&self) -> u64 {
        self.frame_id
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// Render the desktop test frame, mark the full surface damaged, and
    /// commit it. No timers or background work are started.
    pub fn commit_first_frame(&mut self) -> CommittedFrame {
        let mut damage = DamageRegion::new();
        damage.add(Rect::new(0, 0, self.width, self.height));
        self.commit_frame(damage)
    }

    /// Render another frame of the same scene with a smaller damage rectangle.
    /// Used by the benchmark harness to measure steady-state frame cost.
    pub fn commit_follow_up_frame(&mut self) -> CommittedFrame {
        let mut damage = DamageRegion::new();
        let x = self.width / 8;
        let y = self.height / 10;
        let w = self.width.saturating_sub(x * 2).max(1);
        let h = self.height.saturating_sub(y * 2).max(1);
        damage.add(Rect::new(x, y, w, h));
        self.commit_frame(damage)
    }

    fn commit_frame(&mut self, damage: DamageRegion) -> CommittedFrame {
        let started = Instant::now();
        let canvas = self.renderer.render_test_frame(self.width, self.height);
        let render_time_us = started.elapsed().as_micros() as u64;
        self.frame_id += 1;
        let stats = FrameStats {
            frame_id: self.frame_id,
            width: self.width,
            height: self.height,
            render_time_us,
            damage_pixels: damage.area(),
            checksum_hex: format!("{:016x}", canvas.checksum()),
            mode: "headless",
        };
        self.last_damage = damage.clone();
        CommittedFrame {
            canvas,
            damage,
            stats,
        }
    }

    /// Damage from the most recent commit.
    pub fn last_damage(&self) -> &DamageRegion {
        &self.last_damage
    }

    /// Renderer identifier reported in stats.
    pub fn renderer_name(&self) -> &'static str {
        self.renderer_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_merges_touching_rectangles() {
        let mut d = DamageRegion::new();
        d.add(Rect::new(0, 0, 10, 10));
        d.add(Rect::new(10, 0, 10, 10));
        assert_eq!(d.rects().len(), 1);
        assert_eq!(d.rects()[0], Rect::new(0, 0, 20, 10));
        assert_eq!(d.area(), 200);
    }

    #[test]
    fn damage_keeps_disjoint_rectangles_separate() {
        let mut d = DamageRegion::new();
        d.add(Rect::new(0, 0, 10, 10));
        d.add(Rect::new(40, 40, 5, 5));
        assert_eq!(d.rects().len(), 2);
        assert_eq!(d.area(), 125);
    }

    #[test]
    fn bridge_rectangle_coalesces_neighbours() {
        let mut d = DamageRegion::new();
        d.add(Rect::new(0, 0, 10, 10));
        d.add(Rect::new(20, 0, 10, 10));
        assert_eq!(d.rects().len(), 2);
        d.add(Rect::new(10, 0, 10, 10));
        assert_eq!(d.rects().len(), 1);
        assert_eq!(d.area(), 300);
    }

    #[test]
    fn empty_rectangles_are_ignored() {
        let mut d = DamageRegion::new();
        d.add(Rect::new(5, 5, 0, 10));
        d.add(Rect::new(5, 5, 10, 0));
        assert!(d.is_empty());
        assert_eq!(d.area(), 0);
        d.add(Rect::new(0, 0, 2, 2));
        d.clear();
        assert!(d.is_empty());
    }

    #[test]
    fn first_frame_commits_full_damage_and_valid_stats() {
        let mut c = HeadlessCompositor::new(320, 200);
        let frame = c.commit_first_frame();
        assert_eq!(frame.stats.frame_id, 1);
        assert_eq!(frame.stats.width, 320);
        assert_eq!(frame.stats.height, 200);
        assert_eq!(frame.stats.damage_pixels, 64_000);
        assert_eq!(frame.stats.mode, "headless");
        assert_eq!(
            frame.stats.checksum_hex,
            format!("{:016x}", frame.canvas.checksum())
        );
        assert_eq!(frame.damage.area(), 64_000);
        assert!(frame.canvas.is_visually_nonempty());
    }

    #[test]
    fn follow_up_frame_increments_id_and_damages_smaller_area() {
        let mut c = HeadlessCompositor::new(320, 200);
        let first = c.commit_first_frame();
        let second = c.commit_follow_up_frame();
        assert_eq!(second.stats.frame_id, 2);
        assert!(second.stats.damage_pixels < first.stats.damage_pixels);
        assert_eq!(c.frame_id(), 2);
        assert_eq!(c.last_damage().area(), second.stats.damage_pixels);
    }
}
