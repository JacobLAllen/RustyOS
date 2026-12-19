# rustyos-bench

Benchmark harness for the M0 software renderer. It measures the headless
compositor first frame and steady-state follow-up frames at 1280x800 RGBA8
and reports min, mean, p95, and max frame cost.

## Usage

```sh
cargo run --release --locked -p rustyos-bench -- --frames 30 --json
```

Each frame re-renders the reference desktop scene with `glass-render` through
`HeadlessCompositor`. The harness warms the font parser once, then records the
first committed frame and follow-up frames. It reports only what it measures:
software CPU rendering with no GPU or display. Boot timing is measured
separately by `tests/qemu-smoke.mjs` from serial markers.

Owner: RustyOS platform team (M0: lead systems engineer).
