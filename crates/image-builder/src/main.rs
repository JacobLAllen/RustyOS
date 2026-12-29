//! `rustyos-image-builder` CLI.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustyos_image_builder::assets::{self, ALL_ASSETS};
use rustyos_image_builder::fat;
use rustyos_image_builder::{build_iso, build_kernel_iso, BuildOptions, KernelIsoOptions};

fn usage() {
    println!(
        r#"rustyos-image-builder — RustyOS desktop preview image builder

USAGE:
  rustyos-image-builder iso [OPTIONS]      Build test.iso
  rustyos-image-builder kernel-iso [OPTIONS] Build experimental custom-kernel ISO
  rustyos-image-builder data [OPTIONS]     Build a blank home disk or ext4 install target
  rustyos-image-builder check [OPTIONS]    Read-only check of a FAT16 data disk
  rustyos-image-builder assets [OPTIONS]   Fetch and verify pinned inputs

OPTIONS (iso):
  --init-bin <path>    Static x86-64 rustyos-init ELF
                       (default target/x86_64-unknown-linux-musl/release/rustyos-init)
  --out <path>         ISO output (default test.iso)
  --cache-dir <dir>    Pinned asset cache (default build/cache)
  --work-dir <dir>     Intermediate files (default build/image)
  --cmdline <string>   Override the Limine kernel command line
  --no-download        Fail if a pinned asset is not cached
  --json               Print a one-line JSON build summary

OPTIONS (kernel-iso):
  --kernel-bin <path>  Static x86-64 Limine-protocol ELF kernel
                       (default target/x86_64-unknown-none/release/rustyos-kernel)
  --module <path>      Limine module file (repeatable; for example programs.rfs)
  --out <path>         ISO output (default rustyos-kernel.iso)
  --cache-dir <dir>    Pinned asset cache (default build/cache)
  --work-dir <dir>     Intermediate files (default build/kernel-image)
  --no-download        Fail if a pinned asset is not cached
  --json               Print a one-line JSON build summary

OPTIONS (data):
  --out <path>         MBR/FAT16 image output (default rustyos-data.img;
                       existing user data is never overwritten by the build script)
  --size-mib <n>       Image size in MiB, 8..=1024 (default 64)
  --layout <layout>    Data image layout: fat16 (default) or ext4
                       (ext4 writes a blank MBR type 0x83 install target)

OPTIONS (check):
  --image <path>       Data image to check (default rustyos-data.img)

OPTIONS (assets):
  --cache-dir <dir>    Pinned asset cache (default build/cache)
  --no-download        Only verify the cache

One-command build from the repository root:
  bash image/build-iso.sh

The ISO boots on UEFI x86-64 and legacy BIOS (Limine + El Torito BIOS/EFI).
The ISO root holds limine.conf, limine-bios.sys, vmlinuz.bin, and initrd.bin."#
    );
}

fn default_init_bin() -> PathBuf {
    let plain = PathBuf::from("target/x86_64-unknown-linux-musl/release/rustyos-init");
    if plain.exists() {
        return plain;
    }
    let exe = PathBuf::from("target/x86_64-unknown-linux-musl/release/rustyos-init.exe");
    if exe.exists() {
        return exe;
    }
    plain
}

fn default_kernel_bin() -> PathBuf {
    let plain = PathBuf::from("target/x86_64-unknown-none/release/rustyos-kernel");
    if plain.exists() {
        return plain;
    }
    let exe = PathBuf::from("target/x86_64-unknown-none/release/rustyos-kernel.exe");
    if exe.exists() {
        return exe;
    }
    plain
}

fn take_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next().ok_or_else(|| format!("{flag} needs a value"))
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        usage();
        return ExitCode::from(2);
    };
    if command == "--help" || command == "-h" || command == "help" {
        usage();
        return ExitCode::SUCCESS;
    }
    if command == "--version" {
        println!("rustyos-image-builder {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let mut cache_dir = PathBuf::from("build/cache");
    let mut work_dir = PathBuf::from("build/image");
    let mut out = PathBuf::from("test.iso");
    let mut out_set = false;
    let mut init_bin: Option<PathBuf> = None;
    let mut kernel_bin: Option<PathBuf> = None;
    let mut modules: Vec<PathBuf> = Vec::new();
    let mut size_mib: Option<u32> = None;
    let mut layout: Option<String> = None;
    let mut check_image: Option<PathBuf> = None;
    let mut cmdline: Option<String> = None;
    let mut no_download = false;
    let mut json = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--cache-dir" => match take_value(&mut args, "--cache-dir") {
                Ok(v) => cache_dir = PathBuf::from(v),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--work-dir" => match take_value(&mut args, "--work-dir") {
                Ok(v) => work_dir = PathBuf::from(v),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--out" => match take_value(&mut args, "--out") {
                Ok(v) => {
                    out = PathBuf::from(v);
                    out_set = true;
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--init-bin" => match take_value(&mut args, "--init-bin") {
                Ok(v) => init_bin = Some(PathBuf::from(v)),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--kernel-bin" => match take_value(&mut args, "--kernel-bin") {
                Ok(v) => kernel_bin = Some(PathBuf::from(v)),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--module" => match take_value(&mut args, "--module") {
                Ok(v) => modules.push(PathBuf::from(v)),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--size-mib" => match take_value(&mut args, "--size-mib") {
                Ok(v) => match v.parse::<u32>() {
                    Ok(mib) => size_mib = Some(mib),
                    Err(_) => {
                        eprintln!("error: --size-mib needs an integer number of MiB");
                        return ExitCode::from(2);
                    }
                },
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--layout" => match take_value(&mut args, "--layout") {
                Ok(v) => layout = Some(v),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--image" => match take_value(&mut args, "--image") {
                Ok(v) => check_image = Some(PathBuf::from(v)),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--cmdline" => match take_value(&mut args, "--cmdline") {
                Ok(v) => cmdline = Some(v),
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            },
            "--no-download" => no_download = true,
            "--json" => json = true,
            "-h" | "--help" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("error: unknown argument '{other}'");
                usage();
                return ExitCode::from(2);
            }
        }
    }

    match command.as_str() {
        "assets" => {
            for asset in ALL_ASSETS {
                match assets::ensure_asset(&cache_dir, &asset, no_download) {
                    Ok(path) => println!(
                        "ok {} {} {}",
                        asset.filename,
                        &asset.sha256[..16],
                        path.display()
                    ),
                    Err(error) => {
                        eprintln!("error: {error}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        "data" => {
            let out = if out_set {
                out
            } else {
                PathBuf::from("rustyos-data.img")
            };
            let total_bytes = match size_mib {
                Some(mib) => fat::data_image_size_mib(mib),
                None => Ok(fat::DATA_IMAGE_BYTES),
            };
            let layout = layout.as_deref().unwrap_or("fat16");
            let built = match layout {
                "fat16" => total_bytes.and_then(fat::build_data_image),
                "ext4" => total_bytes.and_then(fat::build_ext4_target_image),
                other => Err(format!("unknown --layout '{other}' (use fat16 or ext4)")),
            };
            let bytes = match built {
                Ok(bytes) => bytes,
                Err(error) => {
                    eprintln!("error: {error}");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(parent) = out.parent() {
                if !parent.as_os_str().is_empty() {
                    if let Err(error) = std::fs::create_dir_all(parent) {
                        eprintln!("error: cannot create {}: {error}", parent.display());
                        return ExitCode::FAILURE;
                    }
                }
            }
            if let Err(error) = std::fs::write(&out, &bytes) {
                eprintln!("error: cannot write {}: {error}", out.display());
                return ExitCode::FAILURE;
            }
            let digest = assets::sha256_hex(&bytes);
            if layout == "ext4" {
                println!("RustyOS blank MBR-partitioned ext4 install target built");
                println!("  Boot with rustyos.install=1 to format it as ext4.");
            } else {
                println!("RustyOS blank MBR-partitioned FAT16 data image built");
            }
            println!("  image:   {} ({} bytes)", out.display(), bytes.len());
            println!("  SHA-256: {digest}");
            ExitCode::SUCCESS
        }
        "check" => {
            let image = check_image.unwrap_or_else(|| PathBuf::from("rustyos-data.img"));
            let bytes = match std::fs::read(&image) {
                Ok(bytes) => bytes,
                Err(error) => {
                    eprintln!("error: cannot read {}: {error}", image.display());
                    return ExitCode::FAILURE;
                }
            };
            match fat::verify_data_image(&bytes) {
                Ok(info) => {
                    println!(
                        "OK: {} is a valid MBR-partitioned FAT16 data image",
                        image.display()
                    );
                    println!(
                        "  bytes: {} partition1: LBA {}..{} clusters: {} fat_sectors: {} sectors_per_cluster: {}",
                        info.total_bytes,
                        info.partition_start_lba,
                        info.partition_start_lba + info.partition_sectors,
                        info.clusters,
                        info.fat_sectors,
                        info.sectors_per_cluster
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("FAIL: {}: {error}", image.display());
                    ExitCode::FAILURE
                }
            }
        }
        "kernel-iso" => {
            let kernel_bin = kernel_bin.unwrap_or_else(default_kernel_bin);
            if !kernel_bin.exists() {
                eprintln!(
                    "error: custom kernel binary not found at {}\n\
                     Build it first with:\n  cargo build --release --manifest-path kernel/Cargo.toml --target x86_64-unknown-none",
                    kernel_bin.display()
                );
                return ExitCode::FAILURE;
            }
            let options = KernelIsoOptions {
                kernel_bin,
                out: if out_set {
                    out
                } else {
                    PathBuf::from("rustyos-kernel.iso")
                },
                cache_dir,
                work_dir: if work_dir == Path::new("build/image") {
                    PathBuf::from("build/kernel-image")
                } else {
                    work_dir
                },
                no_download,
                modules,
            };
            match build_kernel_iso(&options) {
                Ok(result) => {
                    if json {
                        println!(
                            "{{\"iso\":\"{}\",\"iso_bytes\":{},\"iso_sha256\":\"{}\",\"kernel_bytes\":{},\"kernel_sha256\":\"{}\",\"limine_sha256\":\"{}\",\"module_count\":{},\"module_bytes\":{}}}",
                            result.out.to_string_lossy().replace('\\', "/"),
                            result.iso_bytes,
                            result.iso_sha256,
                            result.kernel_bytes,
                            result.kernel_sha256,
                            result.limine_sha256,
                            result.module_count,
                            result.module_bytes
                        );
                    } else {
                        println!("RustyOS custom kernel bring-up ISO built");
                        println!(
                            "  ISO:         {} ({} bytes)",
                            result.out.display(),
                            result.iso_bytes
                        );
                        println!("  ISO SHA-256: {}", result.iso_sha256);
                        println!(
                            "  kernel:      {} bytes (sha256 {})",
                            result.kernel_bytes, result.kernel_sha256
                        );
                        println!(
                            "  modules:     {} ({} bytes)",
                            result.module_count, result.module_bytes
                        );
                        println!("  intermediates: {}", options.work_dir.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "iso" => {
            let init_bin = init_bin.unwrap_or_else(default_init_bin);
            if !init_bin.exists() {
                eprintln!(
                    "error: rustyos-init binary not found at {}\n\
                     Build it first with:\n  cargo build --release --locked --target x86_64-unknown-linux-musl -p rustyos-init\n\
                     or run the one-command build: bash image/build-iso.sh",
                    init_bin.display()
                );
                return ExitCode::FAILURE;
            }
            let options = BuildOptions {
                init_bin,
                out,
                cache_dir,
                work_dir,
                no_download,
                cmdline,
            };
            match build_iso(&options) {
                Ok(result) => {
                    if json {
                        println!(
                            "{{\"iso\":\"{}\",\"iso_bytes\":{},\"iso_sha256\":\"{}\",\"initramfs_bytes\":{},\"initramfs_sha256\":\"{}\",\"boot_image_bytes\":{},\"boot_image_sectors\":{},\"kernel_release\":\"{}\"}}",
                            result.out.to_string_lossy().replace('\\', "/"),
                            result.iso_bytes,
                            result.iso_sha256,
                            result.initramfs_bytes,
                            result.initramfs_sha256,
                            result.boot_image_bytes,
                            result.boot_image_sectors,
                            result.kernel_release
                        );
                    } else {
                        println!("RustyOS desktop preview image built");
                        println!(
                            "  ISO:           {} ({} bytes)",
                            result.out.display(),
                            result.iso_bytes
                        );
                        println!("  ISO SHA-256:   {}", result.iso_sha256);
                        println!(
                            "  initramfs:     {} bytes (sha256 {})",
                            result.initramfs_bytes, result.initramfs_sha256
                        );
                        println!(
                            "  El Torito image: {} bytes, {} sectors",
                            result.boot_image_bytes, result.boot_image_sectors
                        );
                        println!(
                            "  kernel:        Linux {} (sha256 {})",
                            result.kernel_release, result.kernel_sha256
                        );
                        println!(
                            "  summary:       {}",
                            result.out.with_extension("json").display()
                        );
                        println!("  intermediates: {}", options.work_dir.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        other => {
            eprintln!("error: unknown command '{other}'");
            usage();
            ExitCode::from(2)
        }
    }
}
