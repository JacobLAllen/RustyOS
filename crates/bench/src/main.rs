//! RustyOS software render benchmark harness.
//!
//! Measures software-rendered frame cost against the M0 reference scene.
//! It reports what it measures and nothing else. Boot timings are measured
//! separately by tests/qemu-smoke.mjs from serial markers.
//!
//! Owner: RustyOS platform team (M0: lead systems engineer).

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::time::Instant;

use rustyos_compositor::HeadlessCompositor;

struct Args {
    frames: u32,
    width: u32,
    height: u32,
    json: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        frames: 30,
        width: design_tokens::tokens::layout::REFERENCE_WIDTH,
        height: design_tokens::tokens::layout::REFERENCE_HEIGHT,
        json: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--frames" => {
                let value = it.next().ok_or("--frames needs a value")?;
                args.frames = value.parse().map_err(|_| "invalid --frames")?;
            }
            "--width" => {
                let value = it.next().ok_or("--width needs a value")?;
                args.width = value.parse().map_err(|_| "invalid --width")?;
            }
            "--height" => {
                let value = it.next().ok_or("--height needs a value")?;
                args.height = value.parse().map_err(|_| "invalid --height")?;
            }
            "--json" => args.json = true,
            "-h" | "--help" => {
                println!(
                    "rustyos-bench [--frames N] [--width W] [--height H] [--json]\n\
                     Measures first-frame and steady-state software render cost in milliseconds."
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    if args.frames == 0 || args.frames > 1000 {
        return Err("--frames must be in 1..=1000".to_string());
    }
    if args.width == 0 || args.height == 0 || args.width > 8192 || args.height > 8192 {
        return Err("width and height must be in 1..=8192".to_string());
    }
    Ok(args)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };

    let mut compositor = HeadlessCompositor::new(args.width, args.height);
    let mut samples_us = Vec::with_capacity(args.frames as usize);

    // Warm the font parser once before measuring the first committed frame.
    let warm_started = Instant::now();
    let _warm = compositor.commit_follow_up_frame();
    let _warmup_ms = warm_started.elapsed().as_secs_f64() * 1000.0;

    let first = compositor.commit_first_frame();
    samples_us.push(first.stats.render_time_us);

    for _ in 1..args.frames {
        let frame = compositor.commit_follow_up_frame();
        samples_us.push(frame.stats.render_time_us);
    }

    let mut sorted_ms: Vec<f64> = samples_us.iter().map(|us| *us as f64 / 1000.0).collect();
    sorted_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let first_ms = samples_us[0] as f64 / 1000.0;
    let mean_ms = sorted_ms.iter().sum::<f64>() / sorted_ms.len() as f64;
    let p95_ms = percentile(&sorted_ms, 0.95);
    let min_ms = sorted_ms.first().copied().unwrap_or(0.0);
    let max_ms = sorted_ms.last().copied().unwrap_or(0.0);

    if args.json {
        println!(
            "{{\"mode\":\"headless-software\",\"width\":{},\"height\":{},\"frames\":{},\"first_frame_ms\":{:.3},\"mean_frame_ms\":{:.3},\"p95_frame_ms\":{:.3},\"min_frame_ms\":{:.3},\"max_frame_ms\":{:.3},\"warmup_ms\":{:.3},\"checksum\":\"{}\"}}",
            args.width,
            args.height,
            args.frames,
            first_ms,
            mean_ms,
            p95_ms,
            min_ms,
            max_ms,
            _warmup_ms,
            first.stats.checksum_hex
        );
    } else {
        println!("RustyOS M0 software render benchmark");
        println!("  surface:      {}×{} RGBA8", args.width, args.height);
        println!("  frames:       {}", args.frames);
        println!("  first frame:  {:.3} ms", first_ms);
        println!("  mean frame:   {:.3} ms", mean_ms);
        println!("  p95 frame:    {:.3} ms", p95_ms);
        println!("  min / max:    {:.3} / {:.3} ms", min_ms, max_ms);
        println!(
            "  warmup:       {:.3} ms (font parse + shader/font cache fill)",
            _warmup_ms
        );
        println!("  note:         software renderer only; no GPU or display present.");
    }
    ExitCode::SUCCESS
}
