# glass-render

Software renderer for RustyOS glass surfaces, the boot splash, and the M0
first-frame reference scene. It renders deterministic RGBA pixels on the CPU so
headless tests and QEMU framebuffer output match exactly.

- `Canvas`: opaque RGBA8 canvas with SDF rounded rectangles, gradients,
  shadows, specular borders, superellipse icon tiles, circles, lines, arcs,
  PNG read/write, and FNV-1a checksum.
- `Renderer`: resolves a `design-tokens` theme, loads the bundled Inter fonts
  once, and draws `scenes` (`render_test_frame`, `render_splash`,
  `render_splash_with_progress`).
- `compare_images`: pixel difference summary used by golden tests.

M0 has no GPU shaders and no real backdrop refraction. `draw_glass_surface`
approximates glass with translucent fills, sheen, specular rims, and soft
shadows. Shader-based Liquid Glass materials are an M1 task.

## Golden tests

`tests/golden.rs` compares 1280x800 renders of the first frame and splash with
approved references in `tests/golden/`. Regenerate references with:

```sh
cargo run --release --locked -p rustyos-compositor -- \
  --headless --out crates/glass-render/tests/golden/first-frame-1280x800.png \
  --splash-out crates/glass-render/tests/golden/splash-1280x800.png
```

Owner: RustyOS desktop team (M0: lead systems engineer).
