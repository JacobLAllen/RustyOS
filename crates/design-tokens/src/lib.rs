//! RustyOS design tokens.
//!
//! Every color, radius, blur tier, shadow, motion curve, and type role used by
//! RustyOS UI lives here. UI crates must read values from this crate instead
//! of hard-coding them.
//!
//! Owner: RustyOS desktop team (M0: lead systems engineer).

#![forbid(unsafe_code)]

pub mod color;
pub mod theme;
pub mod tokens;

pub use color::Color;
pub use theme::{
    Appearance, GlassSurface, IconPalette, Material, MaterialTokens, Palette, Shadow, Theme,
    ThemeVariant,
};
