# rustyos-compositor

Compositor core for RustyOS. M0 provides `HeadlessCompositor`, which renders
the reference desktop frame with `glass-render`, marks damage, and commits
frame statistics. It starts no timers and does no background work.

Direct DRM/KMS dumb-buffer presentation now lives in the `framebuffer` crate
with an fbdev fallback; a Wayland display server and the full compositor
backend arrive in a later milestone. The public surface (`DamageRegion`,
`FrameStats`, `CommittedFrame`) is kept small so that backend can replace the
headless presentation path.

## Headless CLI

```sh
cargo run --release --locked -p rustyos-compositor -- \
  --headless --out artifacts/first-frame.png \
  --splash-out artifacts/splash.png --json
```

Options: `--width`, `--height`, `--theme dark|light|classic`,
`--accent blue|purple|pink|red|orange|yellow|green|graphite`,
`--reduce-transparency`, `--reduce-motion`, `--json`.

The JSON object reports mode, renderer, frame id, size, render time, damage
pixels, checksum, and output paths. M0 renderer name: `software-cpu`.

Owner: RustyOS compositor team (M0: lead systems engineer).
