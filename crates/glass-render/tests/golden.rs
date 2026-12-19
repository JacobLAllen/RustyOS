//! Golden-image regression tests for the M0 software renderer.
//!
//! The approved references are rendered at 1280x800 by the headless
//! compositor CLI and stored in `tests/golden/`. The tolerance catches visual
//! regressions without failing on harmless sub-pixel differences.

use glass_render::{compare_images, Canvas, Renderer};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const FIRST_FRAME_GOLDEN: &str = "tests/golden/first-frame-1280x800.png";
const SPLASH_GOLDEN: &str = "tests/golden/splash-1280x800.png";

fn assert_matches_golden(actual: &Canvas, path: &str) {
    let expected = Canvas::load_png(path).unwrap_or_else(|e| panic!("cannot load {path}: {e}"));
    let diff = compare_images(actual, &expected).expect("golden dimensions match");
    assert_eq!(diff.total_pixels, (WIDTH * HEIGHT) as usize);
    let allowed_differing = diff.total_pixels / 1000;
    assert!(
        diff.differing_pixels <= allowed_differing,
        "{path}: {} pixels differ (allowed {allowed_differing}), max channel delta {}, mean abs error {:.4}",
        diff.differing_pixels,
        diff.max_channel_delta,
        diff.mean_abs_error
    );
    assert!(
        diff.max_channel_delta <= 8,
        "{path}: max channel delta {} exceeds tolerance, mean abs error {:.4}",
        diff.max_channel_delta,
        diff.mean_abs_error
    );
    assert!(
        diff.mean_abs_error <= 0.05,
        "{path}: mean abs error {:.4} exceeds tolerance",
        diff.mean_abs_error
    );
}

#[test]
fn first_frame_matches_golden_reference() {
    let renderer = Renderer::default_dark();
    let actual = renderer.render_test_frame(WIDTH, HEIGHT);
    assert!(actual.is_visually_nonempty());
    assert_matches_golden(&actual, FIRST_FRAME_GOLDEN);
}

#[test]
fn splash_matches_golden_reference() {
    let renderer = Renderer::default_dark();
    let actual = renderer.render_splash(WIDTH, HEIGHT);
    assert!(actual.is_visually_nonempty());
    assert_matches_golden(&actual, SPLASH_GOLDEN);
}
