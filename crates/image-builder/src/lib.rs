//! RustyOS image builder library (desktop preview).
//!
//! One command assembles a reproducible BIOS- and UEFI-bootable ISO from
//! pinned inputs: Rust init + Alpine DRM/input modules + static BusyBox ->
//! initramfs; Limine El Torito BIOS and EFI images, kernel, initramfs, config,
//! and BIOS stage 3 -> ISO 9660 root; ISO 9660 / El Torito image booted by
//! legacy BIOS or UEFI firmware.
//!
//! The config file in the ISO 9660 root must be named `limine.conf`. Limine
//! asks for `/limine.conf`; an 8.3-truncated `LIMINE.CON` does not match.
//!
//! Owner: RustyOS platform team.

#![forbid(unsafe_code)]

pub mod assets;
pub mod cpio;
pub mod fat;
pub mod initramfs;
pub mod iso;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::MultiGzDecoder;

/// Limine boot configuration, compiled into the builder from the checked-in
/// template so the ISO always matches the repository.
pub const LIMINE_CONFIG: &str = include_str!("../../../boot/limine/limine.conf");

/// Limine configuration for the experimental custom kernel. The kernel is a
/// separate Limine-protocol executable; the Linux desktop ISO is unchanged.
pub const KERNEL_LIMINE_CONFIG: &str =
    "timeout: 0\n/RustyOS Kernel\n    protocol: limine\n    path: boot():/rustyos-kernel\n";

/// Render the custom-kernel config with one `module_path` line per module.
pub fn kernel_limine_config(module_names: &[&str]) -> String {
    let mut config = String::from(KERNEL_LIMINE_CONFIG);
    for name in module_names {
        config.push_str("    module_path: boot():/");
        config.push_str(name);
        config.push('\n');
    }
    config
}

fn kernel_module_name(path: &Path) -> Result<String, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("kernel module {} has no file name", path.display()))?;
    if name.is_empty() || name.len() > 30 {
        return Err(format!("kernel module name '{name}' must be 1..=30 bytes"));
    }
    if !name.bytes().all(|byte| {
        byte.is_ascii_uppercase()
            || byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || matches!(byte, b'_' | b'-' | b'.' | b';')
    }) {
        return Err(format!(
            "kernel module name '{name}' has characters outside A-Z, a-z, 0-9, '_', '-', '.', ';'"
        ));
    }
    if matches!(name, "limine.conf" | "rustyos-kernel" | "limine-bios.sys") {
        return Err(format!(
            "kernel module name '{name}' conflicts with a boot file"
        ));
    }
    Ok(name.to_string())
}

/// Inputs for one ISO build.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    pub init_bin: PathBuf,
    pub out: PathBuf,
    pub cache_dir: PathBuf,
    pub work_dir: PathBuf,
    pub no_download: bool,
    /// Optional kernel command-line override written into the ISO's
    /// `limine.conf`. `None` uses the checked-in template unchanged.
    pub cmdline: Option<String>,
}

/// Result of a successful ISO build.
#[derive(Clone, Debug)]
pub struct BuildResult {
    pub out: PathBuf,
    pub iso_bytes: usize,
    pub iso_sha256: String,
    pub initramfs_bytes: usize,
    pub initramfs_sha256: String,
    pub boot_image_bytes: usize,
    pub boot_image_sectors: u32,
    pub kernel_release: &'static str,
    pub kernel_sha256: String,
    pub busybox_sha256: String,
    pub limine_sha256: String,
    pub linux_virt_sha256: String,
    pub e2fsprogs_sha256: String,
    pub xz_sha256: String,
    pub wine_sha256: String,
}

/// Extract a file from a gzip-compressed tar archive by path suffix.
pub fn extract_from_tar_gz(archive_gz: &[u8], suffix: &str) -> Result<Vec<u8>, String> {
    let decoder = MultiGzDecoder::new(archive_gz);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("cannot read tar.gz: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("cannot read tar entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("bad tar path: {e}"))?
            .to_string_lossy()
            .replace('\\', "/");
        if path == suffix || path.ends_with(&format!("/{suffix}")) {
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| format!("cannot read {suffix}: {e}"))?;
            if data.is_empty() {
                return Err(format!("{suffix} is empty in archive"));
            }
            return Ok(data);
        }
    }
    Err(format!("{suffix} was not found in tar.gz archive"))
}

fn read_required(path: &Path, label: &str) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("cannot read {label} at {}: {e}", path.display()))
}

/// Extracted Limine boot files shared by the desktop and custom-kernel ISOs.
struct LimineImages {
    boot: Vec<u8>,
    bios_boot: Vec<u8>,
    bios_sys: Vec<u8>,
    sha256: String,
}

fn load_limine_images(cache_dir: &Path, no_download: bool) -> Result<LimineImages, String> {
    let path = assets::ensure_asset(cache_dir, &assets::LIMINE, no_download)?;
    let archive = read_required(&path, "Limine archive")?;
    let sha256 = assets::sha256_hex(&archive);
    Ok(LimineImages {
        boot: extract_from_tar_gz(&archive, "limine-uefi-cd.bin")?,
        bios_boot: extract_from_tar_gz(&archive, "limine-bios-cd.bin")?,
        bios_sys: extract_from_tar_gz(&archive, "limine-bios.sys")?,
        sha256,
    })
}

/// Render Limine config with an optional kernel command-line override.
///
/// The override replaces the single `cmdline:` line in the checked-in
/// template. It must be a single non-empty line and must not contain control
/// characters, so the rest of the boot entry stays intact.
pub fn limine_config_for(cmdline: Option<&str>) -> Result<String, String> {
    let Some(cmdline) = cmdline else {
        return Ok(LIMINE_CONFIG.to_string());
    };
    let cmdline = cmdline.trim();
    if cmdline.is_empty() {
        return Err("cmdline override is empty".to_string());
    }
    if cmdline.len() > 512 {
        return Err("cmdline override is longer than 512 bytes".to_string());
    }
    if cmdline
        .chars()
        .any(|ch| ch == '\n' || ch == '\r' || ch == '\0' || ch.is_control())
    {
        return Err("cmdline override must be one line without control characters".to_string());
    }
    let mut replaced = false;
    let mut out = String::new();
    for line in LIMINE_CONFIG.lines() {
        if line.trim_start().starts_with("cmdline:") {
            out.push_str("    cmdline: ");
            out.push_str(cmdline);
            out.push('\n');
            replaced = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !replaced {
        return Err("limine template has no cmdline line".to_string());
    }
    Ok(out)
}

/// Build the bootable desktop preview ISO. Writes the ISO to `options.out`,
/// and leaves the initramfs, FAT boot image, and Limine config in
/// `options.work_dir` for inspection. Also writes a `.json` summary beside
/// the ISO.
pub fn build_iso(options: &BuildOptions) -> Result<BuildResult, String> {
    let kernel_path =
        assets::ensure_asset(&options.cache_dir, &assets::KERNEL, options.no_download)?;
    let base_path = assets::ensure_asset(
        &options.cache_dir,
        &assets::BASE_INITRAMFS,
        options.no_download,
    )?;
    let busybox_path = assets::ensure_asset(
        &options.cache_dir,
        &assets::BUSYBOX_APK,
        options.no_download,
    )?;
    let linux_virt_path = assets::ensure_asset(
        &options.cache_dir,
        &assets::LINUX_VIRT_APK,
        options.no_download,
    )?;
    let mut e2fs_apks: Vec<Vec<u8>> = Vec::new();
    for asset in &assets::E2FS_ASSETS {
        let path = assets::ensure_asset(&options.cache_dir, asset, options.no_download)?;
        e2fs_apks.push(read_required(&path, asset.filename)?);
    }
    let mut xz_apks: Vec<Vec<u8>> = Vec::new();
    for asset in &assets::XZ_ASSETS {
        let path = assets::ensure_asset(&options.cache_dir, asset, options.no_download)?;
        xz_apks.push(read_required(&path, asset.filename)?);
    }
    let mut wine_apks: Vec<Vec<u8>> = Vec::new();
    for asset in &assets::WINE_ASSETS {
        let path = assets::ensure_asset(&options.cache_dir, asset, options.no_download)?;
        wine_apks.push(read_required(&path, asset.filename)?);
    }

    let kernel = read_required(&kernel_path, "pinned kernel")?;
    let base_initramfs = read_required(&base_path, "Alpine base initramfs")?;
    let busybox_apk = read_required(&busybox_path, "BusyBox APK")?;
    let linux_virt_apk = read_required(&linux_virt_path, "linux-virt kernel module APK")?;
    let init_bin = read_required(&options.init_bin, "rustyos-init binary")?;
    let limine = load_limine_images(&options.cache_dir, options.no_download)?;

    let kernel_sha256 = assets::sha256_hex(&kernel);
    let busybox_sha256 = assets::sha256_hex(&busybox_apk);
    let limine_sha256 = limine.sha256;
    let linux_virt_sha256 = assets::sha256_hex(&linux_virt_apk);
    let e2fsprogs_sha256 = assets::sha256_hex(&e2fs_apks[0]);
    let xz_sha256 = assets::sha256_hex(&xz_apks[0]);
    let wine_sha256 = assets::sha256_hex(&wine_apks[0]);

    // Limine's prebuilt El Torito EFI image runs BOOTX64.EFI from the El Torito
    // logical partition. The BIOS image reads its remaining sectors through
    // the El Torito Boot Information Table and loads limine-bios.sys from the
    // ISO 9660 root. Both loaders read their config and payload from the ISO
    // 9660 root through the whole-CD volume.
    let boot_bytes = limine.boot;
    let bios_boot_bytes = limine.bios_boot;
    let bios_sys_bytes = limine.bios_sys;
    let boot_total_sectors = (boot_bytes.len() / 512) as u32;
    let limine_config = limine_config_for(options.cmdline.as_deref())?;
    let e2fs_refs: Vec<&[u8]> = e2fs_apks.iter().map(Vec::as_slice).collect();
    let xz_refs: Vec<&[u8]> = xz_apks.iter().map(Vec::as_slice).collect();
    let wine_refs: Vec<&[u8]> = wine_apks.iter().map(Vec::as_slice).collect();
    let initramfs_bytes = initramfs::build_initramfs_with_packages(
        &init_bin,
        &base_initramfs,
        &busybox_apk,
        &linux_virt_apk,
        &e2fs_refs,
        &xz_refs,
        &wine_refs,
    )?;
    let initramfs_sha256 = assets::sha256_hex(&initramfs_bytes);

    let readme = format!(
        "RustyOS 0.2.0 - Interactive Desktop Preview\r\n\
         ==========================================\r\n\
         \r\n\
         This ISO boots on UEFI x86-64 systems and legacy BIOS systems. The\r\n\
         El Torito EFI boot image (RUSTYOS.IMG) is Limine's limine-uefi-cd.bin;\r\n\
         the BIOS boot image (RUSTYOSB.IMG) is limine-bios-cd.bin and loads\r\n\
         limine-bios.sys. The ISO 9660 root holds limine.conf, limine-bios.sys,\r\n\
         vmlinuz.bin (pinned Linux kernel), and initrd.bin (RustyOS initramfs\r\n\
         with rustyos-init as /init).\r\n\
         \r\n\
         The desktop is a CPU software renderer presented through DRM/KMS\r\n\
         (dumb buffer) with a /dev/fb0 fallback; it is not Wayland.\r\n\
         Input comes from /dev/input event devices (keyboard and tablet/mouse).\r\n\
         Attach rustyos-data.img as a virtio-blk disk to keep /home/rusty and\r\n\
         settings across reboots. Without a data disk, /home/rusty is RAM.\r\n\
         The data image is an MBR-partitioned FAT16 disk mounted as /dev/vda1.\r\n\
         \r\n\
         Kernel:     Linux {release} (Alpine linux-virt, pinned)\r\n\
         Bootloader: Limine 12.12.0 (BIOS and UEFI El Torito) \r\n\
         Init:       rustyos-init 0.2.0 (static x86-64 musl)\r\n\
         \r\n\
         QEMU example (see README.md for the tested host command):\r\n\
         qemu-system-x86_64 -machine q35 -m 1024 -smp 2 -nic none -vga none \\\r\n\
           -device virtio-gpu-pci -device virtio-keyboard-pci \\\r\n\
           -device virtio-tablet-pci -cdrom test.iso \\\r\n\
           -drive if=virtio,format=raw,file=rustyos-data.img \\\r\n\
           -drive if=pflash,format=raw,readonly=on,file=edk2-x86_64-code.fd\r\n\
         QEMU's default standard VGA and PS/2 input also work; the virtio\r\n\
         display/input devices above are optional.\r\n\
         \r\n\
         Kernel options: rustyos.desktop=off starts a shell without graphics.\r\n\
         rustyos.test=1 runs the scripted desktop self-test and powers off.\r\n\
         rustyos.persistence=off forces the RAM-only home.\r\n\
         rustyos.display=fbdev forces the /dev/fb0 fallback.\r\n\
         rustyos.reset=1 resets files and settings in /home/rusty to defaults.\r\n",
        release = initramfs::KERNEL_RELEASE
    );
    let root_files = [
        iso::IsoFile {
            name: "limine.conf",
            data: limine_config.as_bytes(),
        },
        iso::IsoFile {
            name: "vmlinuz.bin",
            data: &kernel,
        },
        iso::IsoFile {
            name: "initrd.bin",
            data: &initramfs_bytes,
        },
        iso::IsoFile {
            name: "limine-bios.sys",
            data: &bios_sys_bytes,
        },
    ];
    let iso_bytes = iso::build_iso(&iso::IsoOptions {
        volume_id: "RUSTYOS_DESKTOP",
        readme: &readme,
        files: &root_files,
        boot_image: &boot_bytes,
        bios_boot_image: Some(&bios_boot_bytes),
    })?;
    let iso_sha256 = assets::sha256_hex(&iso_bytes);

    // Keep intermediate artifacts for debugging and reproducibility checks.
    fs::create_dir_all(&options.work_dir)
        .map_err(|e| format!("cannot create {}: {e}", options.work_dir.display()))?;
    fs::write(
        options.work_dir.join("rustyos-initramfs.img"),
        &initramfs_bytes,
    )
    .map_err(|e| format!("cannot write initramfs: {e}"))?;
    fs::write(options.work_dir.join("rustyos-boot.img"), &boot_bytes)
        .map_err(|e| format!("cannot write boot image: {e}"))?;
    fs::write(
        options.work_dir.join("rustyos-bios-boot.img"),
        &bios_boot_bytes,
    )
    .map_err(|e| format!("cannot write BIOS boot image: {e}"))?;
    fs::write(options.work_dir.join("rustyos-bios.sys"), &bios_sys_bytes)
        .map_err(|e| format!("cannot write limine-bios.sys: {e}"))?;
    fs::write(options.work_dir.join("limine.conf"), &limine_config)
        .map_err(|e| format!("cannot write limine.conf: {e}"))?;

    if let Some(parent) = options.out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    fs::write(&options.out, &iso_bytes)
        .map_err(|e| format!("cannot write {}: {e}", options.out.display()))?;

    let result = BuildResult {
        out: options.out.clone(),
        iso_bytes: iso_bytes.len(),
        iso_sha256,
        initramfs_bytes: initramfs_bytes.len(),
        initramfs_sha256,
        boot_image_bytes: boot_bytes.len(),
        boot_image_sectors: boot_total_sectors,
        kernel_release: initramfs::KERNEL_RELEASE,
        kernel_sha256,
        busybox_sha256,
        limine_sha256,
        linux_virt_sha256,
        e2fsprogs_sha256,
        xz_sha256,
        wine_sha256,
    };

    let summary_path = options.out.with_extension("json");
    let summary = format!(
        "{{\n  \"name\": \"RustyOS 0.2 desktop preview image\",\n  \"iso\": \"{}\",\n  \"iso_bytes\": {},\n  \"iso_sha256\": \"{}\",\n  \"initramfs_bytes\": {},\n  \"initramfs_sha256\": \"{}\",\n  \"boot_image_bytes\": {},\n  \"boot_image_sectors\": {},\n  \"kernel_release\": \"{}\",\n  \"kernel_sha256\": \"{}\",\n  \"busybox_sha256\": \"{}\",\n  \"limine_sha256\": \"{}\",\n  \"linux_virt_sha256\": \"{}\",\n  \"e2fsprogs_sha256\": \"{}\",\n  \"xz_sha256\": \"{}\",\n  \"wine_sha256\": \"{}\"\n}}\n",
        options.out.to_string_lossy().replace('\\', "/"),
        result.iso_bytes,
        result.iso_sha256,
        result.initramfs_bytes,
        result.initramfs_sha256,
        result.boot_image_bytes,
        result.boot_image_sectors,
        result.kernel_release,
        result.kernel_sha256,
        result.busybox_sha256,
        result.limine_sha256,
        result.linux_virt_sha256,
        result.e2fsprogs_sha256,
        result.xz_sha256,
        result.wine_sha256
    );
    fs::write(&summary_path, summary)
        .map_err(|e| format!("cannot write {}: {e}", summary_path.display()))?;

    Ok(result)
}

/// Inputs for the experimental custom-kernel ISO build.
#[derive(Clone, Debug)]
pub struct KernelIsoOptions {
    pub kernel_bin: PathBuf,
    pub out: PathBuf,
    pub cache_dir: PathBuf,
    pub work_dir: PathBuf,
    pub no_download: bool,
    /// Limine boot modules stored in the ISO root and passed to the kernel.
    pub modules: Vec<PathBuf>,
}

/// Result of a successful custom-kernel ISO build.
#[derive(Clone, Debug)]
pub struct KernelIsoResult {
    pub out: PathBuf,
    pub iso_bytes: usize,
    pub iso_sha256: String,
    pub kernel_bytes: usize,
    pub kernel_sha256: String,
    pub limine_sha256: String,
    pub module_count: usize,
    pub module_bytes: usize,
}

/// Build a minimal BIOS- and UEFI-bootable Limine ISO for the experimental
/// custom kernel. This does not touch the Linux desktop image or its assets.
pub fn build_kernel_iso(options: &KernelIsoOptions) -> Result<KernelIsoResult, String> {
    let kernel = read_required(&options.kernel_bin, "custom kernel binary")?;
    if kernel.len() < 64
        || &kernel[..4] != b"\x7fELF"
        || kernel[4] != 2
        || u16::from_le_bytes([kernel[18], kernel[19]]) != 62
    {
        return Err(format!(
            "{} is not a 64-bit x86-64 ELF kernel",
            options.kernel_bin.display()
        ));
    }
    let limine = load_limine_images(&options.cache_dir, options.no_download)?;
    let limine_sha256 = limine.sha256;
    let boot_bytes = limine.boot;
    let bios_boot_bytes = limine.bios_boot;
    let bios_sys_bytes = limine.bios_sys;
    let kernel_sha256 = assets::sha256_hex(&kernel);
    let mut modules: Vec<(String, Vec<u8>)> = Vec::new();
    for path in &options.modules {
        let name = kernel_module_name(path)?;
        if modules.iter().any(|(existing, _)| existing == &name) {
            return Err(format!("duplicate kernel module name '{name}'"));
        }
        let data = read_required(path, "kernel module")?;
        if data.is_empty() {
            return Err(format!("kernel module {} is empty", path.display()));
        }
        modules.push((name, data));
    }
    let module_names: Vec<&str> = modules.iter().map(|(name, _)| name.as_str()).collect();
    let limine_config = kernel_limine_config(&module_names);
    let module_bytes: usize = modules.iter().map(|(_, data)| data.len()).sum();
    let readme = "RustyOS custom kernel bring-up ISO\r\n\
                  =================================\r\n\
                  This ISO boots the experimental RustyOS kernel with Limine.\r\n\
                  The desktop Linux-based RustyOS image is built separately.\r\n";
    let mut root_files = vec![
        iso::IsoFile {
            name: "limine.conf",
            data: limine_config.as_bytes(),
        },
        iso::IsoFile {
            name: "rustyos-kernel",
            data: &kernel,
        },
        iso::IsoFile {
            name: "limine-bios.sys",
            data: &bios_sys_bytes,
        },
    ];
    for (name, data) in &modules {
        root_files.push(iso::IsoFile {
            name: name.as_str(),
            data: data.as_slice(),
        });
    }
    let iso_bytes = iso::build_iso(&iso::IsoOptions {
        volume_id: "RUSTYOS_KERNEL",
        readme,
        files: &root_files,
        boot_image: &boot_bytes,
        bios_boot_image: Some(&bios_boot_bytes),
    })?;
    let iso_sha256 = assets::sha256_hex(&iso_bytes);

    fs::create_dir_all(&options.work_dir)
        .map_err(|e| format!("cannot create {}: {e}", options.work_dir.display()))?;
    fs::write(options.work_dir.join("rustyos-kernel"), &kernel)
        .map_err(|e| format!("cannot write kernel: {e}"))?;
    fs::write(options.work_dir.join("rustyos-boot.img"), &boot_bytes)
        .map_err(|e| format!("cannot write boot image: {e}"))?;
    fs::write(
        options.work_dir.join("rustyos-bios-boot.img"),
        &bios_boot_bytes,
    )
    .map_err(|e| format!("cannot write BIOS boot image: {e}"))?;
    fs::write(options.work_dir.join("rustyos-bios.sys"), &bios_sys_bytes)
        .map_err(|e| format!("cannot write limine-bios.sys: {e}"))?;
    fs::write(options.work_dir.join("limine.conf"), &limine_config)
        .map_err(|e| format!("cannot write limine.conf: {e}"))?;
    for (name, data) in &modules {
        fs::write(options.work_dir.join(name), data)
            .map_err(|e| format!("cannot write kernel module {name}: {e}"))?;
    }
    if let Some(parent) = options.out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    fs::write(&options.out, &iso_bytes)
        .map_err(|e| format!("cannot write {}: {e}", options.out.display()))?;

    Ok(KernelIsoResult {
        out: options.out.clone(),
        iso_bytes: iso_bytes.len(),
        iso_sha256,
        kernel_bytes: kernel.len(),
        kernel_sha256,
        limine_sha256,
        module_count: modules.len(),
        module_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_limine_config_names_custom_kernel() {
        assert!(KERNEL_LIMINE_CONFIG.contains("timeout: 0"));
        assert!(KERNEL_LIMINE_CONFIG.contains("protocol: limine"));
        assert!(KERNEL_LIMINE_CONFIG.contains("boot():/rustyos-kernel"));
        assert!(!KERNEL_LIMINE_CONFIG.contains("initrd"));
        assert!(KERNEL_LIMINE_CONFIG.contains("RustyOS Kernel"));
    }

    #[test]
    fn kernel_limine_config_with_modules_appends_module_paths() {
        let config = kernel_limine_config(&["programs.rfs", "second.bin"]);
        assert!(config.starts_with(KERNEL_LIMINE_CONFIG));
        assert!(config.contains("    path: boot():/rustyos-kernel\n"));
        assert!(config.contains("    module_path: boot():/programs.rfs\n"));
        assert!(config.contains("    module_path: boot():/second.bin\n"));
        assert_eq!(kernel_limine_config(&[]), KERNEL_LIMINE_CONFIG);
    }

    #[test]
    fn kernel_module_names_are_iso_safe() {
        assert_eq!(
            kernel_module_name(Path::new("a/programs.rfs")).expect("name"),
            "programs.rfs"
        );
        for path in [
            Path::new(""),
            Path::new("a/bad name.rfs"),
            Path::new("a/limine.conf"),
            Path::new("a/rustyos-kernel"),
            Path::new("a/limine-bios.sys"),
        ] {
            assert!(
                kernel_module_name(path).is_err(),
                "{} should be rejected",
                path.display()
            );
        }
        let long = format!("a/{}.rfs", "x".repeat(30));
        assert!(kernel_module_name(Path::new(&long)).is_err());
    }

    #[test]
    fn limine_config_names_required_boot_files() {
        assert!(LIMINE_CONFIG.contains("protocol: linux"));
        assert!(LIMINE_CONFIG.contains("boot():/vmlinuz.bin"));
        assert!(LIMINE_CONFIG.contains("boot():/initrd.bin"));
        assert!(LIMINE_CONFIG.contains("rdinit=/init"));
        assert!(LIMINE_CONFIG.contains("console=ttyS0"));
        assert!(!LIMINE_CONFIG.contains("no_timer_check"));
        assert!(LIMINE_CONFIG.contains("timeout: 0"));
    }

    #[test]
    fn limine_cmdline_override_replaces_only_the_cmdline() {
        let out = limine_config_for(Some("console=ttyS0 rustyos.test=1")).expect("config");
        assert!(out.contains("    cmdline: console=ttyS0 rustyos.test=1\n"));
        assert!(!out.contains("cmdline: console=ttyS0 quiet"));
        assert!(out.contains("protocol: linux"));
        assert!(limine_config_for(None).expect("default") == LIMINE_CONFIG);
        assert!(limine_config_for(Some("\n")).is_err());
        assert!(limine_config_for(Some("bad\nline")).is_err());
        assert!(limine_config_for(Some(&"x".repeat(513))).is_err());
    }

    #[test]
    fn iso_root_filenames_match_limine_paths() {
        let kernel = b"kernel";
        let initrd = b"initrd";
        let bios_sys = b"bios-stage3";
        let root_files = [
            iso::IsoFile {
                name: "limine.conf",
                data: LIMINE_CONFIG.as_bytes(),
            },
            iso::IsoFile {
                name: "vmlinuz.bin",
                data: kernel,
            },
            iso::IsoFile {
                name: "initrd.bin",
                data: initrd,
            },
            iso::IsoFile {
                name: "limine-bios.sys",
                data: bios_sys,
            },
        ];
        for file in &root_files {
            assert!(!file.name.is_empty() && file.name.len() <= 30);
        }
        assert!(LIMINE_CONFIG.contains("boot():/vmlinuz.bin"));
        assert!(LIMINE_CONFIG.contains("boot():/initrd.bin"));
    }

    #[test]
    fn extract_from_tar_gz_finds_nested_file() {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let payload = b"efi-payload";
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "limine-binary/EFI/BOOT/BOOTX64.EFI",
                    &payload[..],
                )
                .expect("append");
            builder.finish().expect("finish");
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&tar_bytes).expect("gz write");
        let archive = gz.finish().expect("gz finish");
        assert_eq!(
            extract_from_tar_gz(&archive, "BOOTX64.EFI").expect("extract"),
            b"efi-payload"
        );
        assert!(extract_from_tar_gz(&archive, "missing.bin").is_err());
    }
}
