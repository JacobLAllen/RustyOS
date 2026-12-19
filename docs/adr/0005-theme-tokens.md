# ADR 0005 — Design Tokens and Original Liquid Glass-Inspired Theme

- Status: Accepted
- Date: 2026-12-17
- Owner: lead systems engineer

## Context

The brief requires a macOS-inspired Liquid Glass look without Apple assets,
fonts, icons, or trademarks, with light and dark appearances, multiple accent
colors, Reduce Transparency and Reduce Motion fallbacks, and a single source
of truth for visual values. M0 needs enough visual identity for a credible
splash and first frame while keeping all UI values consistent and testable.

## Decision

- `crates/design-tokens` is the single source of truth for palette, accent
  colors, glass materials (`glass-regular`, `glass-clear`, `glass-thick`,
  `glass-tinted`), shadow tiers, radii (window 12/16 px, sheets 26 px),
  blur tiers (12/24/48 px), spacing, typography roles (default 13 px),
  motion springs and durations, and layout measurements.
- Default theme: **dark "Glass"** with an original copper/ice brand and blue
  accent. Provide `light_glass` and `classic_dark` variants; classic resolves
  opaque surfaces for low-end/accessibility use.
- `reduce_transparency` resolves glass surfaces to opaque tinted panels;
  `reduce_motion` is represented in theme state. The headless CLI exposes
  `--theme`, `--accent`, `--reduce-transparency`, and `--reduce-motion`.
- Typography: bundle **Inter** Regular/Medium/SemiBold under SIL OFL 1.1.
  Do not use SF Pro, SF Mono, or any Apple font.
- Icons: original glyph and app icon shapes drawn procedurally in
  `glass-render` (squircle tiles, layered symbols), not copied assets.
- `cargo run -p design-tokens --bin design-preview -- docs/design-preview.html`
  generates the token preview page.

## Alternatives

- Hard-code values per crate: rejected; drifts and blocks theming.
- Import an existing design system or icon set: adds third-party visual
  identity and license constraints; M0 uses original values and procedural
  art.
- Use CSS or a web UI for theming: forbidden by the brief.

## Consequences

- All M0 UI rendering goes through design tokens; the golden tests catch
  visual regressions.
- Real blurred glass shaders, chromatic aberration, icon styles, live theme
  switching, and a settings persistence service are still M1+ work. The
  current renderer approximates glass with translucent gradients, sheen,
  specular rims, and shadows.
- Font license text ships with the repository in `assets/fonts/Inter/OFL.txt`.
