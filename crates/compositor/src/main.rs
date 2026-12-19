//! Headless compositor CLI: commits the M0 reference frame to a PNG.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use design_tokens::theme::Accent;
use design_tokens::Theme;
use rustyos_compositor::HeadlessCompositor;

struct Cli {
    width: u32,
    height: u32,
    out: PathBuf,
    splash_out: Option<PathBuf>,
    theme: Theme,
    json: bool,
    help: bool,
}

fn default_cli() -> Cli {
    Cli {
        width: design_tokens::tokens::layout::REFERENCE_WIDTH,
        height: design_tokens::tokens::layout::REFERENCE_HEIGHT,
        out: PathBuf::from("artifacts/first-frame.png"),
        splash_out: None,
        theme: Theme::dark_glass(),
        json: false,
        help: false,
    }
}

fn parse_args() -> Result<Cli, String> {
    let mut cli = default_cli();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" => {}
            "--json" => cli.json = true,
            "-h" | "--help" => cli.help = true,
            "--width" => {
                let v = args.next().ok_or("--width needs a value")?;
                cli.width = v.parse().map_err(|_| "invalid --width")?;
            }
            "--height" => {
                let v = args.next().ok_or("--height needs a value")?;
                cli.height = v.parse().map_err(|_| "invalid --height")?;
            }
            "--out" => {
                cli.out = PathBuf::from(args.next().ok_or("--out needs a path")?);
            }
            "--splash-out" => {
                cli.splash_out = Some(PathBuf::from(
                    args.next().ok_or("--splash-out needs a path")?,
                ));
            }
            "--theme" => {
                let v = args.next().ok_or("--theme needs a value")?;
                cli.theme = match v.as_str() {
                    "dark" => Theme::dark_glass(),
                    "light" => Theme::light_glass(),
                    "classic" => Theme::classic_dark(),
                    _ => return Err(format!("unknown theme '{v}' (use dark, light, or classic)")),
                };
            }
            "--accent" => {
                let v = args.next().ok_or("--accent needs a value")?;
                let accent = match v.as_str() {
                    "blue" => Accent::Blue,
                    "purple" => Accent::Purple,
                    "pink" => Accent::Pink,
                    "red" => Accent::Red,
                    "orange" => Accent::Orange,
                    "yellow" => Accent::Yellow,
                    "green" => Accent::Green,
                    "graphite" => Accent::Graphite,
                    _ => return Err(format!("unknown accent '{v}'")),
                };
                let appearance = cli.theme.appearance;
                cli.theme = cli.theme.with_accent(accent.color(appearance));
            }
            "--reduce-transparency" => {
                cli.theme = cli.theme.with_reduce_transparency(true);
            }
            "--reduce-motion" => {
                cli.theme = cli.theme.with_reduce_motion(true);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    if cli.width == 0 || cli.height == 0 || cli.width > 8192 || cli.height > 8192 {
        return Err("width and height must be in 1..=8192".to_string());
    }
    Ok(cli)
}

fn usage() {
    println!(
        "rustyos-compositor — M0 headless compositor\n\
         \n\
         USAGE:\n  rustyos-compositor --headless [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --headless                 Render one frame and exit (only mode in M0)\n\
           --width <px>               Frame width (default 1280)\n\
           --height <px>              Frame height (default 800)\n\
           --out <path>               Output PNG (default artifacts/first-frame.png)\n\
           --splash-out <path>        Also write the boot splash PNG\n\
           --theme <dark|light|classic>  Theme (default dark)\n\
           --accent <name>            blue, purple, pink, red, orange, yellow, green, graphite\n\
           --reduce-transparency      Solid accessible fallback for glass\n\
           --reduce-motion            Disable movement tokens (reported in stats)\n\
           --json                     Print a single JSON object\n\
           -h, --help                 Show this help\n\
         \n\
         The headless compositor commits one frame and exits. It starts no timers."
    );
}

fn main() -> ExitCode {
    let cli = match parse_args() {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("error: {error}\n");
            usage();
            return ExitCode::from(2);
        }
    };
    if cli.help {
        usage();
        return ExitCode::SUCCESS;
    }

    let mut compositor = HeadlessCompositor::with_theme(cli.width, cli.height, cli.theme);
    let frame = compositor.commit_first_frame();
    if let Err(error) = frame.canvas.write_png(&cli.out) {
        eprintln!("error: {error}");
        return ExitCode::FAILURE;
    }
    if let Some(path) = &cli.splash_out {
        let splash = compositor.renderer().render_splash(cli.width, cli.height);
        if let Err(error) = splash.write_png(path) {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    }

    if cli.json {
        println!(
            "{{\"mode\":\"{}\",\"renderer\":\"{}\",\"frame_id\":{},\"width\":{},\"height\":{},\"render_time_us\":{},\"damage_pixels\":{},\"checksum\":\"{}\",\"out\":\"{}\",\"splash_out\":{}}}",
            frame.stats.mode,
            compositor.renderer_name(),
            frame.stats.frame_id,
            frame.stats.width,
            frame.stats.height,
            frame.stats.render_time_us,
            frame.stats.damage_pixels,
            frame.stats.checksum_hex,
            cli.out.to_string_lossy().replace('\\', "/"),
            match &cli.splash_out {
                Some(path) => format!("\"{}\"", path.to_string_lossy().replace('\\', "/")),
                None => "null".to_string(),
            }
        );
    } else {
        println!(
            "committed frame {} ({}×{}, {}) in {:.2} ms; damage {} px; checksum {}",
            frame.stats.frame_id,
            frame.stats.width,
            frame.stats.height,
            frame.stats.mode,
            frame.stats.render_time_us as f64 / 1000.0,
            frame.stats.damage_pixels,
            frame.stats.checksum_hex
        );
        println!("wrote {}", cli.out.display());
        if let Some(path) = &cli.splash_out {
            println!("wrote {}", path.display());
        }
    }
    ExitCode::SUCCESS
}
