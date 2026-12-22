//! Assemble the RustyOS initramfs from a pinned Alpine module tree, a static
//! BusyBox binary, and the Rust `/init` (desktop preview).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Read;

use flate2::read::{GzDecoder, MultiGzDecoder};

use crate::cpio::{parse_newc_gz, write_newc_gz, CpioEntry};

/// Release string of the pinned Alpine `linux-virt` kernel.
pub const KERNEL_RELEASE: &str = "7.3.9-0-virt";

/// Module for QEMU's virtio-gpu device (primary test and launcher display).
pub const GPU_MODULE: &str = "kernel/drivers/gpu/drm/virtio/virtio-gpu.ko";

/// Display modules for common virtual-machine GPUs, loaded after virtio-gpu:
/// QEMU std VGA (bochs), Cirrus, VirtualBox (vboxvideo and VMSVGA through
/// vmwgfx), VMware (vmwgfx), Hyper-V (hyperv_drm), QXL, and the generic
/// UEFI/simple-framebuffer driver (simpledrm). All come from the linux-virt
/// APK because initramfs-virt has only virtio-gpu.
pub const DISPLAY_FALLBACK_MODULES: [&str; 7] = [
    "kernel/drivers/gpu/drm/tiny/bochs.ko",
    "kernel/drivers/gpu/drm/tiny/cirrus-qemu.ko",
    "kernel/drivers/gpu/drm/vboxvideo/vboxvideo.ko",
    "kernel/drivers/gpu/drm/vmwgfx/vmwgfx.ko",
    "kernel/drivers/gpu/drm/hyperv/hyperv_drm.ko",
    "kernel/drivers/gpu/drm/qxl/qxl.ko",
    "kernel/drivers/gpu/drm/sysfb/simpledrm.ko",
];

/// Input modules for virtio keyboard/tablet and USB HID devices. The initramfs
/// includes the transitive dependency closure of these roots.
pub const INPUT_MODULES: [&str; 7] = [
    "kernel/drivers/virtio/virtio_input.ko",
    "kernel/drivers/hid/usbhid/usbhid.ko",
    "kernel/drivers/hid/hid-generic.ko",
    "kernel/drivers/usb/host/xhci-pci.ko",
    "kernel/drivers/usb/host/ehci-pci.ko",
    "kernel/drivers/usb/host/ohci-pci.ko",
    "kernel/drivers/usb/host/uhci-hcd.ko",
];

/// Modules needed for the optional FAT16 persistent `/home` data disk.
/// `virtio_blk` exposes `/dev/vda`; `vfat`/`fat` and the NLS tables implement
/// the filesystem.
pub const PERSISTENCE_MODULES: [&str; 5] = [
    "kernel/drivers/block/virtio_blk.ko",
    "kernel/fs/fat/vfat.ko",
    "kernel/fs/nls/nls_cp437.ko",
    "kernel/fs/nls/nls_iso8859-1.ko",
    "kernel/fs/nls/nls_utf8.ko",
];

/// Extra module roots extracted from the full Alpine `linux-virt` APK (final
/// uncompressed module paths). Their dependency closure comes from the APK's
/// `modules.dep`; modules already in the base initramfs closure (DRM core,
/// fb helpers, i2c-core) are shared instead of duplicated. The input event
/// handler `evdev`, the PS/2 mouse driver, the ext4 journal closure, and the
/// display fallback drivers are not in initramfs-virt's minimal tree.
pub const APK_MODULES: [&str; 10] = [
    "kernel/drivers/input/evdev.ko",
    "kernel/drivers/input/mouse/psmouse.ko",
    "kernel/fs/ext4/ext4.ko",
    "kernel/drivers/gpu/drm/tiny/bochs.ko",
    "kernel/drivers/gpu/drm/tiny/cirrus-qemu.ko",
    "kernel/drivers/gpu/drm/vboxvideo/vboxvideo.ko",
    "kernel/drivers/gpu/drm/vmwgfx/vmwgfx.ko",
    "kernel/drivers/gpu/drm/hyperv/hyperv_drm.ko",
    "kernel/drivers/gpu/drm/qxl/qxl.ko",
    "kernel/drivers/gpu/drm/sysfb/simpledrm.ko",
];

const MODULES_PREFIX: &str = "usr/lib/modules/7.3.9-0-virt";
const TARGET_MODULES_PREFIX: &str = "lib/modules/7.3.9-0-virt";

/// Extract the statically linked BusyBox binary from Alpine's `.apk` archive.
pub fn extract_busybox(apk_gz: &[u8]) -> Result<Vec<u8>, String> {
    // Alpine APKs are concatenated gzip members; GzDecoder stops after the first.
    let decoder = MultiGzDecoder::new(apk_gz);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("cannot read busybox APK tar: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("cannot read busybox APK entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("bad path in busybox APK: {e}"))?
            .to_string_lossy()
            .replace('\\', "/");
        if path.ends_with("bin/busybox.static") {
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| format!("cannot read busybox.static: {e}"))?;
            if data.len() < 4 || &data[..4] != b"\x7fELF" {
                return Err("busybox.static from APK is not an ELF binary".to_string());
            }
            return Ok(data);
        }
    }
    Err("busybox.static was not found in the Alpine APK".to_string())
}

/// Extract one file from Alpine's `linux-virt` APK by its suffix and gunzip it
/// when the package stores it as `.gz`.
pub fn extract_apk_module(apk_gz: &[u8], gz_module: &str) -> Result<Vec<u8>, String> {
    let decoder = MultiGzDecoder::new(apk_gz);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("cannot read linux-virt APK tar: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("cannot read linux-virt APK entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("bad path in linux-virt APK: {e}"))?
            .to_string_lossy()
            .replace('\\', "/");
        if path.ends_with(gz_module) {
            let mut compressed = Vec::new();
            entry
                .read_to_end(&mut compressed)
                .map_err(|e| format!("cannot read {gz_module}: {e}"))?;
            let mut module = Vec::new();
            GzDecoder::new(compressed.as_slice())
                .read_to_end(&mut module)
                .map_err(|e| format!("cannot gunzip {gz_module}: {e}"))?;
            return Ok(module);
        }
    }
    Err(format!("{gz_module} was not found in the linux-virt APK"))
}

/// Extract the `modules.dep` text from Alpine's `linux-virt` APK.
pub fn extract_apk_modules_dep(apk_gz: &[u8]) -> Result<String, String> {
    let decoder = MultiGzDecoder::new(apk_gz);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("cannot read linux-virt APK tar: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("cannot read linux-virt APK entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("bad path in linux-virt APK: {e}"))?
            .to_string_lossy()
            .replace('\\', "/");
        if path.ends_with("lib/modules/7.3.9-0-virt/modules.dep") {
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| format!("cannot read linux-virt modules.dep: {e}"))?;
            return String::from_utf8(data)
                .map_err(|e| format!("linux-virt modules.dep is not UTF-8: {e}"));
        }
    }
    Err("modules.dep was not found in the linux-virt APK".to_string())
}

/// Parse the linux-virt APK's `modules.dep`, normalizing `.ko.gz` paths to the
/// uncompressed `.ko` names installed in the initramfs.
pub fn parse_apk_modules_dep(text: &str) -> BTreeMap<String, Vec<String>> {
    fn strip_gz(module: &str) -> String {
        module.trim().trim_end_matches(".gz").to_string()
    }
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((module, deps)) = line.split_once(':') {
            let deps = deps
                .split_whitespace()
                .map(strip_gz)
                .filter(|dep| !dep.is_empty())
                .collect();
            map.insert(strip_gz(module), deps);
        }
    }
    map
}

/// Parse a `modules.dep` file into module path -> dependency list.
pub fn parse_modules_dep(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((module, deps)) = line.split_once(':') {
            let deps = deps
                .split_whitespace()
                .map(|dep| dep.trim().to_string())
                .filter(|dep| !dep.is_empty())
                .collect();
            map.insert(module.trim().to_string(), deps);
        }
    }
    map
}

/// Dependency closure for `roots`, sorted for deterministic output. Returns an
/// error when a root or dependency is absent from `modules.dep`.
pub fn module_closure(
    modules: &BTreeMap<String, Vec<String>>,
    roots: &[&str],
) -> Result<Vec<String>, String> {
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    let mut queue: VecDeque<String> = roots.iter().map(|root| root.to_string()).collect();
    while let Some(module) = queue.pop_front() {
        if !modules.contains_key(&module) {
            return Err(format!("module '{module}' is missing from modules.dep"));
        }
        if !seen.insert(module.clone()) {
            continue;
        }
        order.push(module.clone());
        for dep in &modules[&module] {
            if !seen.contains(dep) {
                queue.push_back(dep.clone());
            }
        }
    }
    order.sort();
    Ok(order)
}

fn validate_x86_64_elf(data: &[u8], label: &str) -> Result<(), String> {
    if data.len() < 64 {
        return Err(format!("{label} is too small to be an ELF binary"));
    }
    if &data[0..4] != b"\x7fELF" {
        return Err(format!("{label} is not an ELF binary"));
    }
    if data[4] != 2 {
        return Err(format!("{label} is not a 64-bit ELF binary"));
    }
    if data[5] != 1 {
        return Err(format!("{label} is not little-endian"));
    }
    let machine = u16::from_le_bytes([data[18], data[19]]);
    if machine != 62 {
        return Err(format!(
            "{label} has ELF machine {machine}, expected x86-64 (62)"
        ));
    }
    Ok(())
}

fn add_parent_dirs(dirs: &mut BTreeSet<String>, path: &str) {
    // Only parent directories: the last path component is a file or symlink.
    let parts: Vec<&str> = path.split('/').collect();
    let mut current = String::new();
    for part in &parts[..parts.len().saturating_sub(1)] {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(part);
        if current.contains('/') {
            dirs.insert(current.clone());
        }
    }
}

/// Extract selected regular files and symlinks from an Alpine APK into cpio
/// entries. Paths are matched against `wanted` (exact path or suffix).
fn extract_apk_files(
    apk_gz: &[u8],
    wanted: &[&str],
    files: &mut Vec<CpioEntry>,
    dirs: &mut BTreeSet<String>,
) -> Result<usize, String> {
    extract_apk_files_mode(apk_gz, wanted, true, &[], files, dirs)
}

/// Extract selected APK entries. With `flatten_usr` the leading `usr/` is
/// dropped (the compact layout used by e2fsprogs); Wine needs the standard
/// `/usr/...` paths that its loader and shared libraries expect. Entries whose
/// file name is in `skip_names` are ignored.
fn extract_apk_files_mode(
    apk_gz: &[u8],
    wanted: &[&str],
    flatten_usr: bool,
    skip_names: &[&str],
    files: &mut Vec<CpioEntry>,
    dirs: &mut BTreeSet<String>,
) -> Result<usize, String> {
    let decoder = MultiGzDecoder::new(apk_gz);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|e| format!("cannot read Alpine APK tar: {e}"))?;
    let mut extracted = 0usize;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("cannot read APK entry: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("bad APK path: {e}"))?
            .to_string_lossy()
            .replace('\\', "/");
        let matches = wanted.iter().any(|wanted_path| {
            path == *wanted_path
                || path.ends_with(&format!("/{wanted_path}"))
                || path.starts_with(&format!("{wanted_path}/"))
        });
        if !matches {
            continue;
        }
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let leaf = path.rsplit('/').next().unwrap_or(&path);
        if skip_names.contains(&leaf) {
            continue;
        }
        let target = if flatten_usr {
            if let Some(prefix) = path.strip_prefix("usr/") {
                prefix.to_string()
            } else {
                path.clone()
            }
        } else {
            path.clone()
        };
        add_parent_dirs(dirs, &target);
        if kind.is_symlink() {
            let link = entry
                .link_name()
                .map_err(|e| format!("cannot read symlink target for {path}: {e}"))?
                .ok_or_else(|| format!("symlink {path} has no target"))?
                .to_string_lossy()
                .replace('\\', "/");
            files.push(CpioEntry::symlink(&target, &link));
            extracted += 1;
        } else if kind.is_file() {
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| format!("cannot read {path}: {e}"))?;
            let mode = entry.header().mode().unwrap_or(0o644) & 0o777;
            files.push(CpioEntry::file(&target, mode, data));
            extracted += 1;
        }
    }
    Ok(extracted)
}

/// Unix-side Wine modules that need large optional libraries (sound, video,
/// USB, printing, OpenCL, Kerberos) not included in the initramfs. Wine loads
/// them only for those features, so omitting them is safe for console apps.
const WINE_UNIX_SKIP: [&str; 12] = [
    "gphoto2.so",
    "kerberos.so",
    "opencl.so",
    "sane.so",
    "winealsa.so",
    "winebus.so",
    "winegstreamer.so",
    "winepulse.so",
    "wineusb.so",
    "winewayland.so",
    "winscard.so",
    "wpcap.so",
];

/// Add the Alpine xz tool and liblzma for xz-compressed package payloads.
/// `xz_apks[0]` is the xz package with `/usr/bin/xz`; the next package is
/// xz-libs with `liblzma.so.5` and its target.
fn extract_xz_runtime(
    xz_apks: &[&[u8]],
    files: &mut Vec<CpioEntry>,
    dirs: &mut BTreeSet<String>,
) -> Result<(), String> {
    let xz = xz_apks
        .first()
        .ok_or_else(|| "missing xz package".to_string())?;
    extract_apk_files_mode(xz, &["usr/bin/xz"], false, &[], files, dirs)?;
    for apk in xz_apks.iter().skip(1) {
        extract_apk_files_mode(
            apk,
            &["usr/lib/liblzma.so.5", "usr/lib/liblzma.so.5.8.5"],
            false,
            &[],
            files,
            dirs,
        )?;
    }
    let names: BTreeSet<&str> = files.iter().map(|entry| entry.name.as_str()).collect();
    if !names.contains("usr/bin/xz") {
        return Err("xz runtime is missing usr/bin/xz".to_string());
    }
    if xz_apks.len() > 1 {
        for required in ["usr/lib/liblzma.so.5", "usr/lib/liblzma.so.5.8.5"] {
            if !names.contains(required) {
                return Err(format!("xz runtime is missing {required}"));
            }
        }
    }
    Ok(())
}

/// Add the 64-bit Wine runtime files to the initramfs. `wine_apks[0]` is the
/// Alpine `wine` package; the remaining APKs supply shared libraries in
/// `/usr/lib`. The 32-bit Windows builtins are not extracted.
fn extract_wine_runtime(
    wine_apks: &[&[u8]],
    files: &mut Vec<CpioEntry>,
    dirs: &mut BTreeSet<String>,
) -> Result<(), String> {
    let wine_apk = wine_apks
        .first()
        .ok_or_else(|| "missing Wine package".to_string())?;
    extract_apk_files_mode(
        wine_apk,
        &[
            "usr/bin",
            "usr/lib/wine/x86_64-unix",
            "usr/lib/wine/x86_64-windows",
            "usr/share/wine",
        ],
        false,
        &WINE_UNIX_SKIP,
        files,
        dirs,
    )?;
    for apk in wine_apks.iter().skip(1) {
        extract_apk_files_mode(apk, &["usr/lib"], false, &[], files, dirs)?;
    }
    let names: BTreeSet<&str> = files.iter().map(|entry| entry.name.as_str()).collect();
    for required in [
        "usr/bin/wine",
        "usr/bin/wineserver",
        "usr/lib/wine/x86_64-unix/ntdll.so",
        "usr/lib/wine/x86_64-unix/win32u.so",
        "usr/lib/wine/x86_64-windows/ntdll.dll",
        "usr/lib/wine/x86_64-windows/kernel32.dll",
        "usr/share/wine/wine.inf",
    ] {
        if !names.contains(required) {
            return Err(format!("Wine runtime is missing {required}"));
        }
    }
    if wine_apks.len() > 1 && !names.contains("usr/lib/libgcc_s.so.1") {
        return Err("Wine runtime is missing usr/lib/libgcc_s.so.1".to_string());
    }
    Ok(())
}

/// Build the RustyOS initramfs.
///
/// Inputs:
/// - `init_bin`: static x86-64 ELF of `rustyos-init`
/// - `base_initramfs_gz`: Alpine `initramfs-virt` (source of DRM and input modules)
/// - `busybox_apk_gz`: Alpine `busybox-static` package (source of `/bin/busybox`)
/// - `linux_virt_apk_gz`: Alpine `linux-virt` package (source of `evdev.ko`,
///   `psmouse.ko`, the ext4 module closure, and the display fallback drivers,
///   with their `modules.dep` closure)
pub fn build_initramfs(
    init_bin: &[u8],
    base_initramfs_gz: &[u8],
    busybox_apk_gz: &[u8],
    linux_virt_apk_gz: &[u8],
) -> Result<Vec<u8>, String> {
    build_initramfs_with_e2fs(
        init_bin,
        base_initramfs_gz,
        busybox_apk_gz,
        linux_virt_apk_gz,
        &[],
    )
}

/// Build the initramfs with the optional Alpine e2fsprogs and musl APKs.
/// The production ISO passes [`crate::assets::E2FS_ASSETS`] so `/sbin/mke2fs`,
/// `/sbin/e2fsck`, the musl loader, and shared libraries are available for
/// ext4 install and fsck.
pub fn build_initramfs_with_e2fs(
    init_bin: &[u8],
    base_initramfs_gz: &[u8],
    busybox_apk_gz: &[u8],
    linux_virt_apk_gz: &[u8],
    e2fs_apks: &[&[u8]],
) -> Result<Vec<u8>, String> {
    build_initramfs_with_packages(
        init_bin,
        base_initramfs_gz,
        busybox_apk_gz,
        linux_virt_apk_gz,
        e2fs_apks,
        &[],
        &[],
    )
}

/// Build the initramfs with the optional e2fsprogs and musl APKs, the xz tool
/// (xz package first, then xz-libs), plus the 64-bit Wine runtime (wine
/// package first, then shared-library APKs).
pub fn build_initramfs_with_packages(
    init_bin: &[u8],
    base_initramfs_gz: &[u8],
    busybox_apk_gz: &[u8],
    linux_virt_apk_gz: &[u8],
    e2fs_apks: &[&[u8]],
    xz_apks: &[&[u8]],
    wine_apks: &[&[u8]],
) -> Result<Vec<u8>, String> {
    validate_x86_64_elf(init_bin, "rustyos-init")?;
    let busybox = extract_busybox(busybox_apk_gz)?;
    validate_x86_64_elf(&busybox, "busybox.static")?;

    let base_entries = parse_newc_gz(base_initramfs_gz)?;
    let mut base_map: BTreeMap<String, CpioEntry> = BTreeMap::new();
    for entry in base_entries {
        base_map.insert(entry.name.clone(), entry);
    }

    let dep_path = format!("{MODULES_PREFIX}/modules.dep");
    let dep_entry = base_map
        .get(&dep_path)
        .ok_or_else(|| format!("base initramfs does not contain {dep_path}"))?;
    let dep_text = String::from_utf8_lossy(&dep_entry.data);
    let modules = parse_modules_dep(&dep_text);
    let mut roots: Vec<&str> = vec![GPU_MODULE];
    roots.extend(INPUT_MODULES.iter().copied());
    roots.extend(PERSISTENCE_MODULES.iter().copied());
    let closure = module_closure(&modules, &roots)?;
    if !closure.iter().any(|m| m == GPU_MODULE) {
        return Err("virtio-gpu module missing from dependency closure".to_string());
    }
    for input_root in INPUT_MODULES {
        if !closure.iter().any(|m| m == input_root) {
            return Err(format!(
                "input module '{input_root}' missing from dependency closure"
            ));
        }
    }
    for persistence_root in PERSISTENCE_MODULES {
        if !closure.iter().any(|m| m == persistence_root) {
            return Err(format!(
                "persistence module '{persistence_root}' missing from dependency closure"
            ));
        }
    }
    let apk_dep_text = extract_apk_modules_dep(linux_virt_apk_gz)?;
    let apk_modules = parse_apk_modules_dep(&apk_dep_text);
    let apk_closure = module_closure(&apk_modules, &APK_MODULES)?;
    let closure_set: BTreeSet<&str> = closure.iter().map(String::as_str).collect();

    let mut dirs: BTreeSet<String> = [
        "bin",
        "dev",
        "etc",
        "lib",
        "lib/modules",
        "proc",
        "root",
        "run",
        "sbin",
        "sys",
        "tmp",
        "usr",
        "usr/lib",
        "var",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    dirs.insert(format!("lib/modules/{KERNEL_RELEASE}"));

    let mut files: Vec<CpioEntry> = Vec::new();
    for module in &closure {
        let source = format!("{MODULES_PREFIX}/{module}");
        let entry = base_map
            .get(&source)
            .ok_or_else(|| format!("module '{module}' missing from base initramfs"))?;
        if !entry.is_file() {
            return Err(format!("module '{module}' is not a regular file"));
        }
        let target = format!("{TARGET_MODULES_PREFIX}/{module}");
        add_parent_dirs(&mut dirs, &target);
        files.push(CpioEntry::file(
            &target,
            entry.mode & 0o777,
            entry.data.clone(),
        ));
    }

    // Filter modules.dep so BusyBox modprobe sees exactly the included closure.
    let mut filtered_dep = String::new();
    for line in dep_text.lines() {
        let Some((module, _)) = line.split_once(':') else {
            continue;
        };
        if closure_set.contains(module.trim()) {
            filtered_dep.push_str(line.trim_end());
            filtered_dep.push('\n');
        }
    }
    // Extra modules from the full linux-virt APK (evdev, psmouse, ext4, and
    // display fallback drivers) using the APK's own modules.dep closure.
    // Modules already in the base closure are shared, not duplicated.
    for module in &apk_closure {
        if closure_set.contains(module.as_str()) {
            continue;
        }
        let gz_module = format!("{module}.gz");
        let data = extract_apk_module(linux_virt_apk_gz, &gz_module)?;
        validate_x86_64_elf(&data, &gz_module)?;
        let target = format!("{TARGET_MODULES_PREFIX}/{module}");
        add_parent_dirs(&mut dirs, &target);
        files.push(CpioEntry::file(&target, 0o644, data));
        let deps = apk_modules
            .get(module)
            .ok_or_else(|| format!("module '{module}' missing from APK modules.dep"))?;
        filtered_dep.push_str(module);
        filtered_dep.push(':');
        for dep in deps {
            filtered_dep.push(' ');
            filtered_dep.push_str(dep);
        }
        filtered_dep.push('\n');
    }

    files.push(CpioEntry::file(
        &format!("{TARGET_MODULES_PREFIX}/modules.dep"),
        0o644,
        filtered_dep.into_bytes(),
    ));

    files.push(CpioEntry::executable("init", init_bin.to_vec()));
    files.push(CpioEntry::executable("bin/busybox", busybox));
    files.push(CpioEntry::symlink("bin/sh", "busybox"));
    files.push(CpioEntry::symlink("bin/rustyos-restore", "../init"));
    files.push(CpioEntry::symlink("bin/rustyos-install", "../init"));
    files.push(CpioEntry::symlink("bin/rustyos-run", "../init"));

    if !e2fs_apks.is_empty() {
        // [e2fsprogs, e2fsprogs-libs, libblkid, libuuid, libcom_err, libeconf, musl]
        let mut extracted = 0usize;
        let first = e2fs_apks
            .first()
            .ok_or_else(|| "missing e2fsprogs APK".to_string())?;
        extracted += extract_apk_files(
            first,
            &["sbin/mke2fs", "sbin/e2fsck", "etc/mke2fs.conf"],
            &mut files,
            &mut dirs,
        )?;
        for apk in e2fs_apks.iter().skip(1) {
            // Shared libraries live under usr/lib; musl's loader lives under lib/.
            extracted += extract_apk_files(apk, &["usr/lib", "lib"], &mut files, &mut dirs)?;
        }
        if extracted < 8 {
            return Err(format!(
                "e2fsprogs extraction incomplete: only {extracted} files"
            ));
        }
    }
    if !xz_apks.is_empty() {
        extract_xz_runtime(xz_apks, &mut files, &mut dirs)?;
    }
    if !wine_apks.is_empty() {
        extract_wine_runtime(wine_apks, &mut files, &mut dirs)?;
    }
    for applet in [
        "[", "ash", "cat", "chmod", "chown", "clear", "cp", "cut", "date", "df", "dmesg", "du",
        "echo", "env", "false", "find", "free", "grep", "head", "hostname", "id", "kill", "less",
        "ln", "ls", "mkdir", "mount", "mv", "poweroff", "printf", "ps", "pwd", "reboot", "rm",
        "rmdir", "sleep", "sort", "stty", "su", "sync", "tail", "test", "touch", "tr", "true",
        "umount", "uname", "uniq", "uptime", "wc", "which", "whoami",
    ] {
        files.push(CpioEntry::symlink(&format!("bin/{applet}"), "busybox"));
    }
    files.push(CpioEntry::symlink("sbin/modprobe", "../bin/busybox"));
    files.push(CpioEntry::symlink("sbin/poweroff", "../bin/busybox"));
    files.push(CpioEntry::symlink("sbin/reboot", "../bin/busybox"));

    let release = format!(
        "NAME=\"RustyOS\"\nVERSION=\"0.2.0\"\nID=rustyos\nPRETTY_NAME=\"RustyOS 0.2.0 (Desktop Preview)\"\nKERNEL_RELEASE=\"{KERNEL_RELEASE}\"\n"
    );
    files.push(CpioEntry::file(
        "etc/rustyos-release",
        0o644,
        release.into_bytes(),
    ));
    files.push(CpioEntry::file(
        "etc/hostname",
        0o644,
        b"rustyos\n".to_vec(),
    ));
    files.push(CpioEntry::file(
        "etc/passwd",
        0o644,
        b"root:x:0:0:root:/root:/bin/sh\nrusty::1000:1000:RustyOS user:/home/rusty:/bin/sh\n"
            .to_vec(),
    ));
    files.push(CpioEntry::file(
        "etc/shadow",
        0o600,
        b"root:*:20000:0:99999:7:::\nrusty::20000:0:99999:7:::\n".to_vec(),
    ));
    files.push(CpioEntry::file(
        "etc/group",
        0o644,
        b"root:x:0:\nrusty:x:1000:\n".to_vec(),
    ));

    let mut entries = Vec::new();
    for dir in &dirs {
        entries.push(CpioEntry::dir(dir));
    }
    entries.extend(files);
    // Deterministic ordering: dirs and files sorted by path. Directories sort
    // before their children because the prefix is shorter.
    entries.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.is_dir().cmp(&b.is_dir()).reverse())
    });

    write_newc_gz(&entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    #[test]
    fn dependency_closure_resolves_transitive_modules() {
        let map = parse_modules_dep(
            "kernel/a.ko: kernel/b.ko kernel/c.ko\nkernel/b.ko: kernel/c.ko\nkernel/c.ko:\nkernel/d.ko:\n",
        );
        let closure = module_closure(&map, &["kernel/a.ko"]).expect("closure");
        assert_eq!(closure, vec!["kernel/a.ko", "kernel/b.ko", "kernel/c.ko"]);
    }

    #[test]
    fn dependency_closure_rejects_missing_root() {
        let map = parse_modules_dep("kernel/a.ko:\n");
        assert!(module_closure(&map, &["kernel/missing.ko"]).is_err());
    }

    #[test]
    fn dependency_closure_rejects_missing_dependency() {
        let map = parse_modules_dep("kernel/a.ko: kernel/missing.ko\n");
        assert!(module_closure(&map, &["kernel/a.ko"]).is_err());
    }

    fn fake_elf() -> Vec<u8> {
        let mut data = vec![0u8; 128];
        data[0..4].copy_from_slice(b"\x7fELF");
        data[4] = 2;
        data[5] = 1;
        data[18..20].copy_from_slice(&62u16.to_le_bytes());
        data
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        std::io::Write::write_all(&mut enc, data).expect("gz write");
        enc.finish().expect("gz finish")
    }

    fn fake_busybox_apk() -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let data = fake_elf();
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "bin/busybox.static", data.as_slice())
                .expect("append");
            builder.finish().expect("finish tar");
        }
        gzip(&tar_bytes)
    }

    fn append_fake_module<W: std::io::Write>(builder: &mut tar::Builder<W>, module: &str) {
        let data = gzip(&fake_elf());
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(
                &mut header,
                format!("lib/modules/7.3.9-0-virt/{module}"),
                data.as_slice(),
            )
            .expect("append module");
    }

    fn fake_linux_virt_apk() -> Vec<u8> {
        const BOCHS: &str = "kernel/drivers/gpu/drm/tiny/bochs.ko";
        const SHARED: &str = "kernel/drivers/gpu/drm/drm.ko";
        const HELPER: &str = "kernel/drivers/gpu/drm/drm_ttm_helper.ko";
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let mut dep = String::new();
            for module in APK_MODULES {
                if module == BOCHS {
                    // The display driver depends on one base-closure module
                    // (shared, not duplicated) and one APK-only module.
                    dep.push_str(&format!("{module}.gz: {SHARED}.gz {HELPER}.gz\n"));
                } else {
                    dep.push_str(&format!("{module}.gz:\n"));
                }
                append_fake_module(&mut builder, &format!("{module}.gz"));
            }
            dep.push_str(&format!("{SHARED}.gz:\n{HELPER}.gz:\n"));
            append_fake_module(&mut builder, &format!("{SHARED}.gz"));
            append_fake_module(&mut builder, &format!("{HELPER}.gz"));
            let mut header = tar::Header::new_gnu();
            header.set_size(dep.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "lib/modules/7.3.9-0-virt/modules.dep",
                    dep.as_bytes(),
                )
                .expect("append modules.dep");
            builder.finish().expect("finish tar");
        }
        gzip(&tar_bytes)
    }

    #[test]
    fn apk_modules_dep_normalizes_gz_and_resolves_closure() {
        let map = parse_apk_modules_dep(
            "kernel/a.ko.gz: kernel/b.ko.gz\nkernel/b.ko.gz:\nkernel/c.ko.gz:\n",
        );
        let closure = module_closure(&map, &["kernel/a.ko"]).expect("closure");
        assert_eq!(closure, vec!["kernel/a.ko", "kernel/b.ko"]);
    }

    #[test]
    fn build_initramfs_includes_init_busybox_and_module_closure() {
        let mut dep = String::from(
            "kernel/drivers/gpu/drm/virtio/virtio-gpu.ko: kernel/drivers/gpu/drm/drm.ko\nkernel/drivers/gpu/drm/drm.ko:\n",
        );
        for input_root in INPUT_MODULES {
            dep.push_str(&format!("{input_root}:\n"));
        }
        for persistence_root in PERSISTENCE_MODULES {
            dep.push_str(&format!("{persistence_root}:\n"));
        }
        dep.push_str("kernel/unused.ko:\n");
        let mut base = vec![
            CpioEntry::dir("usr/lib/modules/7.3.9-0-virt"),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/modules.dep",
                0o644,
                dep.into_bytes(),
            ),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/virtio/virtio-gpu.ko",
                0o644,
                b"gpu-module".to_vec(),
            ),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/drm.ko",
                0o644,
                b"drm-module".to_vec(),
            ),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/kernel/unused.ko",
                0o644,
                b"unused".to_vec(),
            ),
        ];
        for input_root in INPUT_MODULES {
            base.push(CpioEntry::file(
                &format!("usr/lib/modules/7.3.9-0-virt/{input_root}"),
                0o644,
                b"input-module".to_vec(),
            ));
        }
        for persistence_root in PERSISTENCE_MODULES {
            base.push(CpioEntry::file(
                &format!("usr/lib/modules/7.3.9-0-virt/{persistence_root}"),
                0o644,
                b"persistence-module".to_vec(),
            ));
        }
        let base_gz = write_newc_gz(&base).expect("base initramfs");
        let apk = fake_busybox_apk();
        let kernel_apk = fake_linux_virt_apk();
        let init = fake_elf();
        let out = build_initramfs(&init, &base_gz, &apk, &kernel_apk).expect("initramfs");
        let parsed = parse_newc_gz(&out).expect("parse out");
        let names: Vec<&str> = parsed.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"init"));
        assert!(names.contains(&"bin/busybox"));
        assert!(names.contains(&"bin/sh"));
        let run_tool = parsed
            .iter()
            .find(|e| e.name == "bin/rustyos-run")
            .expect("bin/rustyos-run");
        assert!(run_tool.is_symlink());
        assert_eq!(run_tool.data, b"../init");
        let restore = parsed
            .iter()
            .find(|e| e.name == "bin/rustyos-restore")
            .expect("restore command");
        assert!(restore.is_symlink());
        assert_eq!(restore.data, b"../init");
        assert!(names.contains(&"bin/ls"));
        assert!(names.contains(&"bin/echo"));
        assert!(names.contains(&"sbin/poweroff"));
        assert!(
            names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/virtio/virtio-gpu.ko")
        );
        let drm_module = "lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/drm.ko";
        let drm_entries: Vec<_> = parsed
            .iter()
            .filter(|e| e.name == drm_module && !e.is_dir())
            .collect();
        assert_eq!(
            drm_entries.len(),
            1,
            "shared DRM module must not be duplicated"
        );
        assert_eq!(drm_entries[0].data, b"drm-module");
        assert!(
            names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/drm_ttm_helper.ko")
        );
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/virtio/virtio_input.ko"));
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/hid/usbhid/usbhid.ko"));
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/input/evdev.ko"));
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/input/mouse/psmouse.ko"));
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/drivers/block/virtio_blk.ko"));
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/fs/fat/vfat.ko"));
        assert!(names.contains(&"lib/modules/7.3.9-0-virt/kernel/fs/nls/nls_cp437.ko"));
        assert!(names.contains(&"bin/chown"));
        assert!(names.contains(&"bin/su"));
        assert!(names.contains(&"etc/shadow"));
        let shadow = parsed
            .iter()
            .find(|e| e.name == "etc/shadow")
            .expect("shadow");
        assert_eq!(shadow.mode & 0o777, 0o600);
        assert!(!names.iter().any(|n| n.ends_with("unused.ko")));
        let dep = parsed
            .iter()
            .find(|e| e.name == "lib/modules/7.3.9-0-virt/modules.dep")
            .expect("modules.dep");
        let dep_text = String::from_utf8_lossy(&dep.data);
        assert!(dep_text.contains("virtio-gpu.ko"));
        assert!(dep_text.contains("kernel/drivers/input/evdev.ko:"));
        assert!(dep_text.contains("kernel/drivers/input/mouse/psmouse.ko:"));
        assert!(dep_text.contains("kernel/drivers/block/virtio_blk.ko:"));
        assert!(dep_text.contains("kernel/fs/fat/vfat.ko:"));
        assert!(dep_text.contains(
            "kernel/drivers/gpu/drm/tiny/bochs.ko: kernel/drivers/gpu/drm/drm.ko kernel/drivers/gpu/drm/drm_ttm_helper.ko"
        ));
        assert!(dep_text.contains("kernel/drivers/gpu/drm/drm_ttm_helper.ko:\n"));
        assert!(!dep_text.contains(".gz"));
        for module in APK_MODULES {
            let target = format!("lib/modules/7.3.9-0-virt/{module}");
            assert!(names.contains(&target.as_str()), "missing {module}");
            assert!(
                dep_text.contains(&format!("{module}:")),
                "missing dep line for {module}"
            );
        }
        for module in DISPLAY_FALLBACK_MODULES {
            let target = format!("lib/modules/7.3.9-0-virt/{module}");
            assert!(
                names.contains(&target.as_str()),
                "missing display module {module}"
            );
        }
        assert!(!dep_text.contains("unused.ko"));
        let init_entry = parsed.iter().find(|e| e.name == "init").expect("init");
        assert_eq!(init_entry.data, init);
        assert_eq!(init_entry.mode & 0o777, 0o755);
    }

    fn fake_wine_apk() -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let entries: [(&str, &[u8]); 7] = [
                ("usr/bin/wineserver", b"wineserver"),
                ("usr/lib/wine/x86_64-unix/ntdll.so", b""),
                ("usr/lib/wine/x86_64-unix/win32u.so", b""),
                ("usr/lib/wine/x86_64-unix/gphoto2.so", b"skipped"),
                ("usr/lib/wine/x86_64-windows/ntdll.dll", b"MZntdll"),
                ("usr/lib/wine/x86_64-windows/kernel32.dll", b"MZkernel32"),
                ("usr/share/wine/wine.inf", b"[Version]\n"),
            ];
            for (path, data) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                builder
                    .append_data(&mut header, path, data)
                    .expect("append wine file");
            }
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            builder
                .append_link(&mut header, "usr/bin/wine64", "wine")
                .expect("append wine symlink");
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(4);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "usr/bin/wine", b"wine".as_slice())
                .expect("append wine loader");
            // 32-bit Windows builtins and Wine's desktop entry stay out.
            for path in [
                "usr/lib/wine/i386-windows/ntdll.dll",
                "usr/share/applications/wine.desktop",
            ] {
                let data = b"skip";
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder
                    .append_data(&mut header, path, data.as_slice())
                    .expect("append skipped file");
            }
            builder.finish().expect("finish wine tar");
        }
        gzip(&tar_bytes)
    }

    fn fake_wine_lib_apk() -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let data = b"libgcc";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "usr/lib/libgcc_s.so.1", data.as_slice())
                .expect("append libgcc");
            builder.finish().expect("finish lib tar");
        }
        gzip(&tar_bytes)
    }

    fn minimal_base_initramfs_gz() -> Vec<u8> {
        let mut dep = String::from("kernel/drivers/gpu/drm/virtio/virtio-gpu.ko:\n");
        for root in INPUT_MODULES.iter().chain(PERSISTENCE_MODULES.iter()) {
            dep.push_str(&format!("{root}:\n"));
        }
        let mut base = vec![
            CpioEntry::dir("usr/lib/modules/7.3.9-0-virt"),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/modules.dep",
                0o644,
                dep.into_bytes(),
            ),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/virtio/virtio-gpu.ko",
                0o644,
                b"gpu".to_vec(),
            ),
        ];
        for root in INPUT_MODULES.iter().chain(PERSISTENCE_MODULES.iter()) {
            base.push(CpioEntry::file(
                &format!("usr/lib/modules/7.3.9-0-virt/{root}"),
                0o644,
                b"module".to_vec(),
            ));
        }
        write_newc_gz(&base).expect("minimal base initramfs")
    }

    #[test]
    fn build_initramfs_includes_64bit_wine_runtime_and_skips_32bit() {
        let base_gz = minimal_base_initramfs_gz();
        let init = fake_elf();
        let busybox = fake_busybox_apk();
        let kernel_apk = fake_linux_virt_apk();
        let wine = fake_wine_apk();
        let lib = fake_wine_lib_apk();
        let out = build_initramfs_with_packages(
            &init,
            &base_gz,
            &busybox,
            &kernel_apk,
            &[],
            &[],
            &[&wine, &lib],
        )
        .expect("initramfs with wine");
        let parsed = parse_newc_gz(&out).expect("parse wine initramfs");
        let names: Vec<&str> = parsed.iter().map(|e| e.name.as_str()).collect();
        for wanted in [
            "usr",
            "usr/bin",
            "usr/lib",
            "usr/lib/wine",
            "usr/lib/wine/x86_64-windows",
            "usr/bin/wine",
            "usr/bin/wineserver",
            "usr/lib/wine/x86_64-unix/ntdll.so",
            "usr/lib/wine/x86_64-unix/win32u.so",
            "usr/lib/wine/x86_64-windows/ntdll.dll",
            "usr/lib/wine/x86_64-windows/kernel32.dll",
            "usr/share/wine/wine.inf",
            "usr/lib/libgcc_s.so.1",
        ] {
            assert!(names.contains(&wanted), "missing {wanted}");
        }
        assert!(!names.iter().any(|name| name.contains("i386-windows")));
        assert!(!names.iter().any(|name| name.ends_with("gphoto2.so")));
        assert!(!names.iter().any(|name| name.ends_with("wine.desktop")));
        let wine64 = parsed
            .iter()
            .find(|entry| entry.name == "usr/bin/wine64")
            .expect("wine64 symlink");
        assert!(
            wine64.is_symlink(),
            "mode={:o} data={:?}",
            wine64.mode,
            wine64.data
        );
        assert_eq!(wine64.data, b"wine");
        let loader = parsed
            .iter()
            .find(|entry| entry.name == "usr/bin/wine")
            .expect("wine loader");
        assert_eq!(loader.mode & 0o777, 0o755);
    }

    fn fake_xz_apk() -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let data = b"xz-binary";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "usr/bin/xz", data.as_slice())
                .expect("append xz binary");
            builder.finish().expect("finish xz tar");
        }
        gzip(&tar_bytes)
    }

    fn fake_xz_libs_apk() -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            let data = b"liblzma";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "usr/lib/liblzma.so.5.8.5", data.as_slice())
                .expect("append liblzma");
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            builder
                .append_link(&mut header, "usr/lib/liblzma.so.5", "liblzma.so.5.8.5")
                .expect("append liblzma symlink");
            builder.finish().expect("finish xz-libs tar");
        }
        gzip(&tar_bytes)
    }

    #[test]
    fn build_initramfs_includes_xz_tool_and_liblzma() {
        let base_gz = minimal_base_initramfs_gz();
        let init = fake_elf();
        let busybox = fake_busybox_apk();
        let kernel_apk = fake_linux_virt_apk();
        let xz = fake_xz_apk();
        let xz_libs = fake_xz_libs_apk();
        let out = build_initramfs_with_packages(
            &init,
            &base_gz,
            &busybox,
            &kernel_apk,
            &[],
            &[&xz, &xz_libs],
            &[],
        )
        .expect("initramfs with xz");
        let parsed = parse_newc_gz(&out).expect("parse xz initramfs");
        let xz_entry = parsed
            .iter()
            .find(|entry| entry.name == "usr/bin/xz")
            .expect("usr/bin/xz");
        assert_eq!(xz_entry.mode & 0o777, 0o755);
        let lib = parsed
            .iter()
            .find(|entry| entry.name == "usr/lib/liblzma.so.5.8.5")
            .expect("liblzma.so.5.8.5");
        assert_eq!(lib.data, b"liblzma");
        let link = parsed
            .iter()
            .find(|entry| entry.name == "usr/lib/liblzma.so.5")
            .expect("liblzma.so.5 symlink");
        assert!(link.is_symlink(), "mode={:o}", link.mode);
        assert_eq!(link.data, b"liblzma.so.5.8.5");
    }

    #[test]
    fn build_initramfs_rejects_wrong_elf_machine() {
        let base = vec![
            CpioEntry::dir("usr/lib/modules/7.3.9-0-virt"),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/modules.dep",
                0o644,
                b"kernel/drivers/gpu/drm/virtio/virtio-gpu.ko:\n".to_vec(),
            ),
            CpioEntry::file(
                "usr/lib/modules/7.3.9-0-virt/kernel/drivers/gpu/drm/virtio/virtio-gpu.ko",
                0o644,
                b"gpu".to_vec(),
            ),
        ];
        let base_gz = write_newc_gz(&base).expect("base");
        let mut bad = fake_elf();
        bad[18..20].copy_from_slice(&183u16.to_le_bytes()); // AArch64
        let err = build_initramfs(&bad, &base_gz, &fake_busybox_apk(), &fake_linux_virt_apk())
            .expect_err("must fail");
        assert!(err.contains("x86-64"), "unexpected error: {err}");
    }
}
