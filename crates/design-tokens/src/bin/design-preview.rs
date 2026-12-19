//! Generate a self-contained HTML preview of every design token.
//!
//! Usage: `cargo run -p design-tokens --bin design-preview -- docs/design-preview.html`

#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use design_tokens::color::Color;
use design_tokens::theme::{Accent, Appearance, Material};
use design_tokens::tokens::{blur, layout, motion, radii, spacing, typography};
use design_tokens::Theme;

fn main() {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("docs/design-preview.html"));
    let html = render_preview();
    if let Some(parent) = out.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(error) = fs::write(&out, html) {
        eprintln!("could not write {}: {error}", out.display());
        std::process::exit(1);
    }
    println!("wrote {}", out.display());
}

fn swatch(name: &str, color: Color) -> String {
    format!(
        "<div class=\"swatch\"><span style=\"background:{}\"></span><b>{}</b><code>{}</code></div>",
        color.to_css(),
        name,
        color.to_css()
    )
}

fn render_preview() -> String {
    let dark = Theme::dark_glass();
    let light = Theme::light_glass();
    let classic = Theme::classic_dark();
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>RustyOS Design Tokens</title>
<style>
:root {{ color-scheme: dark; }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; padding: 48px; background: #080d16; color: #f4f7fb;
  font-family: "Inter", "Segoe UI", system-ui, sans-serif; font-size: 13px; line-height: 1.5; }}
h1 {{ font-size: 34px; line-height: 41px; letter-spacing: -0.02em; margin: 0 0 4px; }}
h2 {{ font-size: 20px; margin: 48px 0 16px; letter-spacing: -0.01em; }}
h3 {{ font-size: 13px; margin: 24px 0 8px; color: #94a1b5; text-transform: uppercase; letter-spacing: .08em; }}
p.lead {{ color: #b8c2d1; margin: 0 0 8px; max-width: 70ch; }}
section {{ margin-bottom: 8px; }}
.grid {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 10px; }}
.swatch {{ display: flex; flex-direction: column; gap: 4px; padding: 10px; border-radius: 12px; background: rgba(255,255,255,.045); border: 1px solid rgba(255,255,255,.08); }}
.swatch span {{ height: 44px; border-radius: 8px; border: 1px solid rgba(255,255,255,.16); }}
.swatch b {{ font-weight: 600; }}
.swatch code, td code {{ color: #94a1b5; font-family: ui-monospace, monospace; font-size: 11px; }}
table {{ border-collapse: collapse; width: 100%; max-width: 880px; }}
td, th {{ text-align: left; padding: 8px 12px; border-bottom: 1px solid rgba(255,255,255,.08); }}
th {{ color: #94a1b5; font-weight: 500; }}
.stage {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(320px, 1fr)); gap: 18px; }}
.glass {{ position: relative; min-height: 150px; border-radius: 22px; padding: 18px; overflow: hidden;
  display: flex; flex-direction: column; justify-content: flex-end; }}
.glass .bg {{ position: absolute; inset: 0; z-index: 0; }}
.glass .fg {{ position: relative; z-index: 1; }}
.glass b {{ font-size: 15px; }}
.orb {{ position: absolute; width: 130px; height: 130px; border-radius: 50%; filter: blur(2px); }}
.arrow {{ color: #94a1b5; }}
.note {{ color: #94a1b5; max-width: 72ch; }}
</style>
</head>
<body>
<h1>RustyOS Design Tokens</h1>
<p class="lead">Generated from <code>crates/design-tokens</code>. UI code reads these values instead of hard-coding them. The palette, materials, type roles, and motion values below are the single source of truth for the desktop.</p>
"#
    );

    // Brand.
    let _ = writeln!(s, "<h2>Identity</h2><h3>Brand</h3><div class=\"grid\">");
    let _ = writeln!(
        s,
        "{}",
        swatch("Copper", design_tokens::tokens::brand::COPPER)
    );
    let _ = writeln!(
        s,
        "{}",
        swatch("Copper Deep", design_tokens::tokens::brand::COPPER_DEEP)
    );
    let _ = writeln!(s, "{}", swatch("Ice", design_tokens::tokens::brand::ICE));
    let _ = writeln!(s, "{}", swatch("Ink", design_tokens::tokens::brand::INK));
    s.push_str("</div>");

    // Accents.
    let _ = writeln!(s, "<h2>Accent Colors</h2><h3>Dark</h3><div class=\"grid\">");
    for accent in Accent::ALL {
        let name = format!("{accent:?}");
        let _ = writeln!(s, "{}", swatch(&name, accent.color(Appearance::Dark)));
    }
    let _ = writeln!(s, "</div><h3>Light</h3><div class=\"grid\">");
    for accent in Accent::ALL {
        let name = format!("{accent:?}");
        let _ = writeln!(s, "{}", swatch(&name, accent.color(Appearance::Light)));
    }
    s.push_str("</div>");

    // Palette dark and light.
    for (title, theme) in [("Dark Palette", dark), ("Light Palette", light)] {
        let _ = writeln!(s, "<h2>{title}</h2><div class=\"grid\">");
        let p = theme.palette;
        for (name, color) in [
            ("desktop", p.desktop),
            ("window_bg", p.window_bg),
            ("content_bg", p.content_bg),
            ("sidebar_bg", p.sidebar_bg),
            ("titlebar_bg", p.titlebar_bg),
            ("text_primary", p.text_primary),
            ("text_secondary", p.text_secondary),
            ("text_tertiary", p.text_tertiary),
            ("text_quaternary", p.text_quaternary),
            ("separator", p.separator),
            ("fill_subtle", p.fill_subtle),
            ("fill", p.fill),
            ("fill_strong", p.fill_strong),
            ("accent", p.accent),
            ("accent_soft", p.accent_soft),
            ("success", p.success),
            ("warning", p.warning),
            ("danger", p.danger),
            ("control_close", p.control_close),
            ("control_minimize", p.control_minimize),
            ("control_zoom", p.control_zoom),
        ] {
            let _ = writeln!(s, "{}", swatch(name, color));
        }
        s.push_str("</div>");
    }

    // Materials.
    s.push_str("<h2>Materials</h2><p class=\"note\">Glass surfaces use one of four recipes. Reduce Transparency and the Classic theme switch every material to its opaque fallback and set blur to zero.</p><div class=\"stage\">");
    let material_cases = [
        (
            "Glass Regular",
            dark.surface(Material::GlassRegular),
            dark.palette.desktop,
        ),
        (
            "Glass Clear",
            dark.surface(Material::GlassClear),
            dark.palette.desktop,
        ),
        (
            "Glass Thick",
            dark.surface(Material::GlassThick),
            dark.palette.desktop,
        ),
        (
            "Glass Tinted",
            dark.surface(Material::GlassTinted),
            dark.palette.desktop,
        ),
    ];
    for (name, surface, base) in material_cases {
        let _ = write!(
            s,
            "<div class=\"glass\" style=\"background:{}; border:1px solid {}; box-shadow: 0 {}px {}px {};\">\
             <div class=\"bg\" style=\"background: radial-gradient(circle at 18% 20%, {} 0, transparent 46%), radial-gradient(circle at 82% 76%, {} 0, transparent 50%), {};\"></div>\
             <div class=\"fg\"><b>{name}</b><div>fill {}</div><div>blur {:.0} px · fallback {}</div></div></div>",
            surface.fill.to_css(),
            surface.border.to_css(),
            surface.ambient.offset_y,
            surface.ambient.sigma,
            surface.ambient.color.to_css(),
            design_tokens::tokens::brand::COPPER.to_css(),
            design_tokens::tokens::brand::ICE.to_css(),
            base.to_css(),
            surface.fill.to_css(),
            surface.blur_radius,
            surface.fallback.to_css(),
        );
    }
    s.push_str("</div>");

    // Solid fallback.
    let solid = dark
        .with_reduce_transparency(true)
        .surface(Material::GlassRegular);
    let classic_surface = classic.surface(Material::GlassTinted);
    let _ = writeln!(
        s,
        "<h3>Accessibility and Classic fallbacks</h3><div class=\"stage\">\
         <div class=\"glass\" style=\"background:{}; border:1px solid {};\"><div class=\"fg\"><b>Reduce Transparency / Glass Regular</b><div>{} · blur {:.0} px</div></div></div>\
         <div class=\"glass\" style=\"background:{}; border:1px solid {};\"><div class=\"fg\"><b>Classic / Glass Tinted</b><div>{} · blur {:.0} px</div></div></div></div>",
        solid.effective_fill(true).to_css(),
        solid.border.to_css(),
        solid.effective_fill(true).to_css(),
        solid.blur_radius,
        classic_surface.effective_fill(true).to_css(),
        classic_surface.border.to_css(),
        classic_surface.effective_fill(true).to_css(),
        classic_surface.blur_radius,
    );

    // Typography.
    s.push_str("<h2>Typography</h2><p class=\"note\">Bundled family: Inter (SIL Open Font License 1.1). Default UI size is 13 px.</p><table><tr><th>Role</th><th>Size / line</th><th>Weight</th><th>Sample</th></tr>");
    for role in typography::ALL {
        let weight = match role.weight {
            design_tokens::tokens::FontWeight::Regular => 400,
            design_tokens::tokens::FontWeight::Medium => 500,
            design_tokens::tokens::FontWeight::SemiBold => 600,
        };
        let _ = writeln!(
            s,
            "<tr><td><code>{}</code></td><td>{} / {} px</td><td>{:?}</td><td style=\"font-size:{}px; line-height:{}px; font-weight:{weight}; letter-spacing:{}em\">RustyOS desktop {}</td></tr>",
            role.name, role.size, role.line_height, role.weight, role.size, role.line_height, role.tracking, role.name
        );
    }
    s.push_str("</table>");

    // Shape, spacing, layout, blur, motion.
    let _ = writeln!(
        s,
        "<h2>Shape, Spacing & Layout</h2><table><tr><th>Token</th><th>Value</th></tr>\
         <tr><td>Window radius</td><td>{} px small · {} px regular · {} px large sheet</td></tr>\
         <tr><td>Icon squircle</td><td>exponent {}, corner fraction {}</td></tr>\
         <tr><td>Spacing grid</td><td>{} px base; {} / {} / {} / {} / {} / {} / {} px</td></tr>\
         <tr><td>Menu bar</td><td>{} px</td></tr>\
         <tr><td>Toolbar</td><td>{} px</td></tr>\
         <tr><td>Dock</td><td>icon {} px (base), radius {} px, gap {} px, margin {} px</td></tr>\
         <tr><td>Reference frame</td><td>{} × {}</td></tr>\
         <tr><td>Blur tiers</td><td>{} / {} / {} px</td></tr>\
         <tr><td>Motion</td><td>fast {} ms · regular {} ms · slow {} ms · reduced cross-fade {} ms</td></tr>\
         <tr><td>Springs</td><td>position k={} c={} m={} · scale k={} c={} m={}</td></tr></table>",
        radii::SMALL, radii::REGULAR, radii::LARGE,
        radii::ICON_SQUIRCLE_EXPONENT, radii::ICON_CORNER_FRACTION,
        spacing::BASE, spacing::XS, spacing::SM, spacing::MD, spacing::LG, spacing::XL, spacing::XXL, spacing::XXXL,
        layout::MENU_BAR_HEIGHT, layout::TOOLBAR_HEIGHT,
        layout::DOCK_ICON_SIZE, layout::DOCK_RADIUS, layout::DOCK_GAP, layout::DOCK_BOTTOM_MARGIN,
        layout::REFERENCE_WIDTH, layout::REFERENCE_HEIGHT,
        blur::CLEAR, blur::REGULAR, blur::THICK,
        motion::DURATION_FAST_MS, motion::DURATION_REGULAR_MS, motion::DURATION_SLOW_MS, motion::REDUCED_CROSSFADE_MS,
        motion::POSITION.stiffness, motion::POSITION.damping, motion::POSITION.mass,
        motion::SCALE.stiffness, motion::SCALE.damping, motion::SCALE.mass,
    );

    s.push_str("</body></html>");
    s
}
