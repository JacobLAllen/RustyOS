//! Pinned third-party inputs. Every asset is fetched at build time and checked
//! against a SHA-256 digest. Assets are never vendored into the source tree.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

/// One pinned external input.
#[derive(Clone, Copy, Debug)]
pub struct Asset {
    pub filename: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub license: &'static str,
}

/// Alpine Linux 7.3.9-0-virt kernel image (x86_64), pinned to Alpine 3.25.1.
pub const KERNEL: Asset = Asset {
    filename: "vmlinuz-virt-7.3.9-0",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/netboot-3.25.1/vmlinuz-virt",
    sha256: "e0d2b6564c86a6979191387635e362b980ae948046dc0e4c85112064245adea2",
    license: "GPL-2.0-only (Linux kernel)",
};

/// Alpine initramfs-virt, used as the source of the base DRM, input, and
/// persistence module dependency closure and `modules.dep`.
pub const BASE_INITRAMFS: Asset = Asset {
    filename: "initramfs-virt-7.3.9-0",
    url:
        "https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/netboot-3.25.1/initramfs-virt",
    sha256: "229a8c43670fb2bebcfa8d8970cd91db64475b96ac00e7b949f6b681ff61c878",
    license: "GPL-2.0-only (Linux modules and Alpine tooling)",
};

/// BusyBox static binary from Alpine main, used for shell and modprobe.
pub const BUSYBOX_APK: Asset = Asset {
    filename: "busybox-static-1.38.0-r13.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/busybox-static-1.38.0-r13.apk",
    sha256: "5822fd18865b838db1b7a803084e9c54c72055d6d471d2482ac2444315a6a41d",
    license: "GPL-2.0-only (BusyBox)",
};

/// Limine bootloader binaries (`limine-bios-cd.bin`, `limine-bios.sys`, and
/// `limine-uefi-cd.bin` for the hybrid BIOS + UEFI ISO).
pub const LIMINE: Asset = Asset {
    filename: "limine-binary-12.12.0.tar.gz",
    url: "https://github.com/Limine-Bootloader/Limine/releases/download/v12.12.0/limine-binary.tar.gz",
    sha256: "c79f417dbda8f431c6907f1306da83205fe4200130d7d5011786d290e860ff40",
    license: "BSD-2-Clause (Limine)",
};

/// Alpine `linux-virt` kernel package (x86_64). It supplies `evdev.ko`,
/// `psmouse.ko`, the ext4 module closure, and display fallback drivers
/// (bochs, cirrus-qemu, vboxvideo, vmwgfx, hyperv_drm, qxl, simpledrm),
/// which are not in the minimal initramfs-virt module tree.
pub const LINUX_VIRT_APK: Asset = Asset {
    filename: "linux-virt-7.3.9-r0.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/linux-virt-7.3.9-r0.apk",
    sha256: "e773b4a1143447d6df88c716e9e4cc54c96edba3c7eb622849bdb5d88dcc8310",
    license: "GPL-2.0-only (Linux kernel modules)",
};

/// Alpine e2fsprogs and the musl runtime needed by `mke2fs` and `e2fsck`
/// inside the initramfs. The installer formats ext4 data disks and fsck
/// checks them before mounting.
pub const E2FSPROGS_APK: Asset = Asset {
    filename: "e2fsprogs-1.47.4-r0.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/e2fsprogs-1.47.4-r0.apk",
    sha256: "36aee186fa374692a3450e36da5aad3c89730a26bed9c12721514ba76c07b8d9",
    license: "GPL-2.0-or-later AND LGPL-2.0-or-later AND BSD-3-Clause AND MIT",
};

pub const E2FSPROGS_LIBS_APK: Asset = Asset {
    filename: "e2fsprogs-libs-1.47.4-r0.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/e2fsprogs-libs-1.47.4-r0.apk",
    sha256: "fcb06a8568fda76828ce397e9b521cb30161adb9d9aebb93fd32784caaf810d5",
    license: "GPL-2.0-or-later AND LGPL-2.0-or-later AND BSD-3-Clause AND MIT",
};

pub const LIBBLKID_APK: Asset = Asset {
    filename: "libblkid-2.42.4-r3.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/libblkid-2.42.4-r3.apk",
    sha256: "8d8dba04a09fb82112933432d3e254b6a11a4f12022da3845eb4a50772a7e03a",
    license: "LGPL-2.1-or-later",
};

pub const LIBUUID_APK: Asset = Asset {
    filename: "libuuid-2.42.4-r3.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/libuuid-2.42.4-r3.apk",
    sha256: "d1a8276a8f57514f5a35dc8fca7b6ecea109ce5f6e228ebd6278eca5aa8ec561",
    license: "BSD-3-Clause",
};

pub const LIBCOM_ERR_APK: Asset = Asset {
    filename: "libcom_err-1.47.4-r0.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/libcom_err-1.47.4-r0.apk",
    sha256: "cabba48c794d9cf74f74b6d2455c3337ccda190aa328e3ddc51f3c920b72a1cf",
    license: "GPL-2.0-or-later AND LGPL-2.0-or-later AND BSD-3-Clause AND MIT",
};

pub const LIBECONF_APK: Asset = Asset {
    filename: "libeconf-0.8.8-r0.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/libeconf-0.8.8-r0.apk",
    sha256: "fc55659af035ee48370ec45d60e14d4c5d4aa332fd9836663216e96663fce587",
    license: "MIT",
};

pub const MUSL_APK: Asset = Asset {
    filename: "musl-1.2.6-r7.apk",
    url: "https://dl-cdn.alpinelinux.org/alpine/v3.25/main/x86_64/musl-1.2.6-r7.apk",
    sha256: "0edad905e671af26699520066eef10cb49d07345fe4d9752c16aa1219f9cd664",
    license: "MIT",
};

/// Extra APKs extracted into the initramfs for ext4 formatting and fsck.
pub const E2FS_ASSETS: [Asset; 7] = [
    E2FSPROGS_APK,
    E2FSPROGS_LIBS_APK,
    LIBBLKID_APK,
    LIBUUID_APK,
    LIBCOM_ERR_APK,
    LIBECONF_APK,
    MUSL_APK,
];

pub const ALL_ASSETS: [Asset; 12] = [
    KERNEL,
    BASE_INITRAMFS,
    BUSYBOX_APK,
    LIMINE,
    LINUX_VIRT_APK,
    E2FSPROGS_APK,
    E2FSPROGS_LIBS_APK,
    LIBBLKID_APK,
    LIBUUID_APK,
    LIBCOM_ERR_APK,
    LIBECONF_APK,
    MUSL_APK,
];

/// Lowercase hex SHA-256 of a byte slice.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Read a file and return both bytes and SHA-256.
pub fn read_and_hash(path: &Path) -> Result<(Vec<u8>, String), String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let hash = sha256_hex(&bytes);
    Ok((bytes, hash))
}

/// Ensure an asset exists in `cache_dir` with the pinned digest. Downloads
/// with `curl` when missing unless `no_download` is set.
pub fn ensure_asset(cache_dir: &Path, asset: &Asset, no_download: bool) -> Result<PathBuf, String> {
    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("cannot create {}: {e}", cache_dir.display()))?;
    let final_path = cache_dir.join(asset.filename);
    if final_path.exists() {
        let (_, hash) = read_and_hash(&final_path)?;
        if hash != asset.sha256 {
            return Err(format!(
                "cache digest mismatch for {}:\n  expected {}\n  got      {}\n\
                 The cached file is not the pinned input. Remove it or choose another --cache-dir.",
                final_path.display(),
                asset.sha256,
                hash
            ));
        }
        return Ok(final_path);
    }
    if no_download {
        return Err(format!(
            "missing pinned asset {} ({}); run without --no-download to fetch it",
            asset.filename, asset.url
        ));
    }

    let part_path = cache_dir.join(format!("{}.part", asset.filename));
    let _ = fs::remove_file(&part_path);
    let status = Command::new("curl")
        .args(["-L", "--fail", "--silent", "--show-error", "-o"])
        .arg(&part_path)
        .arg(asset.url)
        .status()
        .map_err(|e| format!("cannot run curl to download {}: {e}", asset.url))?;
    if !status.success() {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "download failed for {} (curl status {status})",
            asset.url
        ));
    }
    let (_, hash) = read_and_hash(&part_path)?;
    if hash != asset.sha256 {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "downloaded digest mismatch for {}:\n  expected {}\n  got      {}\n\
             The upstream file changed. Refusing to use an unpinned input.",
            asset.url, asset.sha256, hash
        ));
    }
    fs::rename(&part_path, &final_path)
        .map_err(|e| format!("cannot move {} into place: {e}", final_path.display()))?;
    println!("fetched {} ({})", asset.filename, &asset.sha256[..12]);
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn pinned_digests_are_64_hex_chars() {
        for asset in ALL_ASSETS {
            assert_eq!(asset.sha256.len(), 64, "{}", asset.filename);
            assert!(asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }
}
