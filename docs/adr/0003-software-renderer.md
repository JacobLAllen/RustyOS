# ADR 0003 — Deterministic CPU Software Renderer for M0

- Status: Accepted
- Date: 2026-12-17
- Owner: lead systems engineer

## Context

M0 must render a rounded, shadowed test window over a solid background, a
boot splash with wordmark and progress indicator, and run in QEMU with
software rendering. The same scene must also render headlessly for CI golden
images. A real GPU stack (Vulkan/OpenGL ES, DRM/KMS, Wayland, shaders) is a
Milestone 1+ effort, and QEMU TCG has no hardware acceleration on the
verification host.

## Decision

- Write `crates/glass-render`, a safe Rust CPU renderer over an RGBA8 canvas:
  SDF rounded rectangles, superellipses, circles, lines, arcs, two-layer soft
  shadows, specular borders, gradients, PNG I/O, and fast 64-bit
  word-at-a-time checksums.
- Read every color, radius, shadow, blur tier, and type role from
  `design-tokens`. The default theme is dark Liquid Glass-inspired; light and
  classic variants exist in tokens.
- Bundle Inter (OFL 1.1) for UI text and parse it once per `Renderer`.
- Share the renderer between `rustyos-compositor --headless` and
  `rustyos-init` framebuffer output so the headless checksum matches what the
  VM shows.
- Add golden-image tests for the 1280x800 first frame and splash with a small
  pixel tolerance.
- Defer real backdrop blur shaders, refraction, chromatic aberration, frame
  callbacks, and damage-limited GPU redraw to M1.

## Alternatives

- GPU rendering through llvmpipe/Vulkan: closer to the final design, but
  adds a large dependency and driver stack before the boot path is stable.
- Existing UI toolkits or web views: forbidden by the brief and add generic
  visuals and heavy dependencies.
- Bitmap assets for glass surfaces: rejected; tokens and procedural drawing
  keep the look consistent and original.

## Consequences

- M0 pixels are deterministic across hosts and match between the headless
  compositor and QEMU framebuffer. Headless first frame measured 73.5 ms;
  30-frame mean 75.5 ms on the verification host.
- Glass in M0 is an approximation (translucent gradient, sheen, rim, soft
  shadows); there is no real blurred backdrop or refraction yet.
- Under QEMU TCG, rendering the splash and first frame is a large part of the
  roughly 5 s init stage. The software renderer stays as the fallback and
  reference path when the GPU backend arrives in M1.
