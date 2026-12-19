# design-tokens

Single source of truth for RustyOS visual values: palette, accent colors, glass
materials, accessibility fallbacks, radii, blur tiers, typography, spacing,
elevation, motion springs, and layout measurements.

Owner: RustyOS desktop team (M0: lead systems engineer).

## Use

```sh
cargo test -p design-tokens
cargo run -p design-tokens --bin design-preview -- docs/design-preview.html
```

UI crates read colors, radii, shadows, and durations from this crate. Do not
hard-code visual values in a UI crate.
