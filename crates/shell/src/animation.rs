//! Small motion helpers for macOS-style window, Dock, and popover animation.
//!
//! Animations run only while something is moving. The init session loop wakes
//! on a short timer only when `Desktop::is_animating` is true, so an idle
//! desktop still blocks until input or the next clock minute.

use glass_render::RectF;

/// Standard macOS-style window open/restore duration.
pub const WINDOW_OPEN_MS: f32 = 320.0;
/// Window zoom and tile resize duration.
pub const WINDOW_MOTION_MS: f32 = 260.0;
/// Window close and minimize ghost duration.
pub const GHOST_MS: f32 = 240.0;
/// Dock hover magnification settle time.
pub const DOCK_MAGNIFY_MS: f32 = 150.0;
/// Dock launch bounce duration (two small hops).
pub const DOCK_BOUNCE_MS: f32 = 620.0;
/// Popover, menu, and dialog appear duration.
pub const OVERLAY_MS: f32 = 190.0;

/// Advance a 0..=1 progress value by `dt_ms` over `duration_ms`.
/// Returns true when the value changed.
pub fn advance(progress: &mut f32, dt_ms: f32, duration_ms: f32) -> bool {
    if *progress >= 1.0 || dt_ms <= 0.0 || duration_ms <= 0.0 {
        return false;
    }
    let next = (*progress + dt_ms / duration_ms).min(1.0);
    let changed = next != *progress;
    *progress = next;
    changed
}

/// Smooth ease-out curve for opacity, fades, and offsets.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Ease-out with a small overshoot, like macOS window pop-in.
pub fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    const C1: f32 = 1.2;
    const C3: f32 = C1 + 1.0;
    let u = t - 1.0;
    1.0 + C3 * u * u * u + C1 * u * u
}

/// Linear interpolation between two rectangles.
pub fn lerp_rect(from: RectF, to: RectF, t: f32) -> RectF {
    let t = t.clamp(0.0, 1.0);
    RectF::new(
        from.x + (to.x - from.x) * t,
        from.y + (to.y - from.y) * t,
        from.w + (to.w - from.w) * t,
        from.h + (to.h - from.h) * t,
    )
}

/// Vertical offset for a Dock launch bounce. Returns a negative offset (up)
/// for two decaying hops over `t` in 0..=1.
pub fn dock_bounce_offset(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let decay = 1.0 - t * 0.35;
    -(t * std::f32::consts::TAU).sin().abs() * 13.0 * decay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_clamps_and_reports_changes() {
        let mut p = 0.0;
        assert!(advance(&mut p, 100.0, 200.0));
        assert!((p - 0.5).abs() < 0.001);
        assert!(advance(&mut p, 150.0, 200.0));
        assert_eq!(p, 1.0);
        assert!(!advance(&mut p, 50.0, 200.0));
    }

    #[test]
    fn easing_endpoints_and_bounce_are_bounded() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out_back(0.0), 0.0);
        assert!((ease_out_back(1.0) - 1.0).abs() < 0.001);
        assert!(ease_out_back(0.65) > 1.0);
        for step in 0..=20 {
            let y = dock_bounce_offset(step as f32 / 20.0);
            assert!((-14.0..=0.0).contains(&y), "bounce y={y}");
        }
    }

    #[test]
    fn rect_interpolation_reaches_targets() {
        let a = RectF::new(0.0, 0.0, 100.0, 100.0);
        let b = RectF::new(200.0, 100.0, 400.0, 300.0);
        assert_eq!(lerp_rect(a, b, 0.0), a);
        assert_eq!(lerp_rect(a, b, 1.0), b);
        assert_eq!(lerp_rect(a, b, 0.5), RectF::new(100.0, 50.0, 250.0, 200.0));
    }
}
