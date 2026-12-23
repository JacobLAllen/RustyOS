//! Pinned third-party inputs. Every asset is fetched at build time and checked
//! against a SHA-256 digest. Assets are never vendored into the source tree.
//!
//! URLs point at the `pinned-inputs-2026-12-23` release of this repository,
//! which mirrors the unmodified upstream files. Alpine keeps only the latest
//! package version in each branch, so the upstream `linux-virt-7.3.9-r0.apk`
//! URL returned 404 on 2026-12-23. Upstream sources and licenses are listed in
//! `docs/licenses.md`.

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
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/vmlinuz-virt-7.3.9-0",
    sha256: "e0d2b6564c86a6979191387635e362b980ae948046dc0e4c85112064245adea2",
    license: "GPL-2.0-only (Linux kernel)",
};

/// Alpine initramfs-virt, used as the source of the base DRM, input, and
/// persistence module dependency closure and `modules.dep`.
pub const BASE_INITRAMFS: Asset = Asset {
    filename: "initramfs-virt-7.3.9-0",
    url:
        "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/initramfs-virt-7.3.9-0",
    sha256: "229a8c43670fb2bebcfa8d8970cd91db64475b96ac00e7b949f6b681ff61c878",
    license: "GPL-2.0-only (Linux modules and Alpine tooling)",
};

/// BusyBox static binary from Alpine main, used for shell and modprobe.
pub const BUSYBOX_APK: Asset = Asset {
    filename: "busybox-static-1.38.0-r13.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/busybox-static-1.38.0-r13.apk",
    sha256: "5822fd18865b838db1b7a803084e9c54c72055d6d471d2482ac2444315a6a41d",
    license: "GPL-2.0-only (BusyBox)",
};

/// Limine bootloader binaries (`limine-bios-cd.bin`, `limine-bios.sys`, and
/// `limine-uefi-cd.bin` for the hybrid BIOS + UEFI ISO).
pub const LIMINE: Asset = Asset {
    filename: "limine-binary-12.12.0.tar.gz",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/limine-binary-12.12.0.tar.gz",
    sha256: "c79f417dbda8f431c6907f1306da83205fe4200130d7d5011786d290e860ff40",
    license: "BSD-2-Clause (Limine)",
};

/// Alpine `linux-virt` kernel package (x86_64). It supplies `evdev.ko`,
/// `psmouse.ko`, the ext4 module closure, and display fallback drivers
/// (bochs, cirrus-qemu, vboxvideo, vmwgfx, hyperv_drm, qxl, simpledrm),
/// which are not in the minimal initramfs-virt module tree.
pub const LINUX_VIRT_APK: Asset = Asset {
    filename: "linux-virt-7.3.9-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/linux-virt-7.3.9-r0.apk",
    sha256: "e773b4a1143447d6df88c716e9e4cc54c96edba3c7eb622849bdb5d88dcc8310",
    license: "GPL-2.0-only (Linux kernel modules)",
};

/// Alpine e2fsprogs and the musl runtime needed by `mke2fs` and `e2fsck`
/// inside the initramfs. The installer formats ext4 data disks and fsck
/// checks them before mounting.
pub const E2FSPROGS_APK: Asset = Asset {
    filename: "e2fsprogs-1.47.4-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/e2fsprogs-1.47.4-r0.apk",
    sha256: "36aee186fa374692a3450e36da5aad3c89730a26bed9c12721514ba76c07b8d9",
    license: "GPL-2.0-or-later AND LGPL-2.0-or-later AND BSD-3-Clause AND MIT",
};

pub const E2FSPROGS_LIBS_APK: Asset = Asset {
    filename: "e2fsprogs-libs-1.47.4-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/e2fsprogs-libs-1.47.4-r0.apk",
    sha256: "fcb06a8568fda76828ce397e9b521cb30161adb9d9aebb93fd32784caaf810d5",
    license: "GPL-2.0-or-later AND LGPL-2.0-or-later AND BSD-3-Clause AND MIT",
};

pub const LIBBLKID_APK: Asset = Asset {
    filename: "libblkid-2.42.4-r3.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libblkid-2.42.4-r3.apk",
    sha256: "8d8dba04a09fb82112933432d3e254b6a11a4f12022da3845eb4a50772a7e03a",
    license: "LGPL-2.1-or-later",
};

pub const LIBUUID_APK: Asset = Asset {
    filename: "libuuid-2.42.4-r3.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libuuid-2.42.4-r3.apk",
    sha256: "d1a8276a8f57514f5a35dc8fca7b6ecea109ce5f6e228ebd6278eca5aa8ec561",
    license: "BSD-3-Clause",
};

pub const LIBCOM_ERR_APK: Asset = Asset {
    filename: "libcom_err-1.47.4-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libcom_err-1.47.4-r0.apk",
    sha256: "cabba48c794d9cf74f74b6d2455c3337ccda190aa328e3ddc51f3c920b72a1cf",
    license: "GPL-2.0-or-later AND LGPL-2.0-or-later AND BSD-3-Clause AND MIT",
};

pub const LIBECONF_APK: Asset = Asset {
    filename: "libeconf-0.8.8-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libeconf-0.8.8-r0.apk",
    sha256: "fc55659af035ee48370ec45d60e14d4c5d4aa332fd9836663216e96663fce587",
    license: "MIT",
};

pub const MUSL_APK: Asset = Asset {
    filename: "musl-1.2.6-r7.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/musl-1.2.6-r7.apk",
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

/// Wine 11.21 (Alpine community, musl/x86-64). The initramfs keeps the
/// 64-bit Windows builtins, the Unix loader modules, and Wine's data files;
/// the 32-bit Windows builtins are dropped, so this runtime runs x86-64
/// Windows console apps only.
pub const WINE_APK: Asset = Asset {
    filename: "wine-11.21-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/wine-11.21-r0.apk",
    sha256: "d852caaff02feefb52277c42e45add6181665b2f6b78ca269709c265ecd9baaa",
    license: "LGPL-2.0-or-later (Wine)",
};

/// Shared libraries needed by the bundled Wine loader and its X11 driver.
pub const LIBGCC_APK: Asset = Asset {
    filename: "libgcc-15.2.0-r9.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libgcc-15.2.0-r9.apk",
    sha256: "fa47fc50c5b1e8d99a4419203b64042d8c022e2d51d53c3770e3931a0ee68c16",
    license: "GPL-2.0-or-later AND LGPL-2.1-or-later (GCC runtime library)",
};

pub const LIBX11_APK: Asset = Asset {
    filename: "libx11-1.8.14-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libx11-1.8.14-r0.apk",
    sha256: "72b12f1a2b00d1741ee61de41abbb4e48bb890d72a3e41448c78eb530d84adb6",
    license: "X11 (libX11)",
};

pub const LIBXEXT_APK: Asset = Asset {
    filename: "libxext-1.3.7-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libxext-1.3.7-r0.apk",
    sha256: "291216ac62b4885a7af342391fe3a59c394a2147f0d22cf3fa52eed4a82ea265",
    license: "MIT (libXext)",
};

pub const LIBXCB_APK: Asset = Asset {
    filename: "libxcb-1.17.0-r2.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libxcb-1.17.0-r2.apk",
    sha256: "993fc68886a069c074e87ac3b8182b97af7635d21ccac6105f9ef0dc0fac96d9",
    license: "MIT (libxcb)",
};

pub const LIBXAU_APK: Asset = Asset {
    filename: "libxau-1.0.12-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libxau-1.0.12-r0.apk",
    sha256: "ddb80dec5642b0367352488e0e938a12709b48ba07c9c52be805c02e841140b1",
    license: "MIT (libXau)",
};

pub const LIBXDMCP_APK: Asset = Asset {
    filename: "libxdmcp-1.1.5-r1.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libxdmcp-1.1.5-r1.apk",
    sha256: "a47c6bf18785807495076f3295c0efc9c98b1dfdd0bec24590ffd2f4072db9c5",
    license: "MIT (libXdmcp)",
};

pub const LIBBSD_APK: Asset = Asset {
    filename: "libbsd-0.12.2-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libbsd-0.12.2-r0.apk",
    sha256: "8a28201f388942e81159dd804cf5910a73adae4c3c7ad41a6aa60b2569b4f748",
    license: "BSD-3-Clause (libbsd)",
};

pub const LIBMD_APK: Asset = Asset {
    filename: "libmd-1.3.0-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/libmd-1.3.0-r0.apk",
    sha256: "a85a24f8be31a5d61426325864a884c5c9c2684a0557e8b4fb1375f06a3dcaf4",
    license: "BSD-3-Clause AND BSD-2-Clause AND ISC AND Beerware AND Public Domain (libmd)",
};

/// Alpine `xz` tool and `liblzma` needed to unpack xz-compressed `.deb` and
/// `.rpm` payloads at run time (`xz` first, then its library package).
pub const XZ_APK: Asset = Asset {
    filename: "xz-5.8.5-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/xz-5.8.5-r0.apk",
    sha256: "700aabbf527fd9e0b80fb261c693fdd6eb58c832ec8fe3de3e48fd056544026b",
    license: "GPL-2.0-or-later AND 0BSD AND Public-Domain AND LGPL-2.1-or-later (xz)",
};

pub const XZ_LIBS_APK: Asset = Asset {
    filename: "xz-libs-5.8.5-r0.apk",
    url: "https://github.com/JacobLAllen/RustyOS/releases/download/pinned-inputs-2026-12-23/xz-libs-5.8.5-r0.apk",
    sha256: "b83186e63e847012ac95f2edd34e61ccf8a6e117079902d576df775846884d5b",
    license: "GPL-2.0-or-later AND 0BSD AND Public-Domain AND LGPL-2.1-or-later (liblzma)",
};

pub const XZ_ASSETS: [Asset; 2] = [XZ_APK, XZ_LIBS_APK];

/// Wine runtime assets in initramfs extraction order (Wine first, then libs).
pub const WINE_ASSETS: [Asset; 9] = [
    WINE_APK,
    LIBGCC_APK,
    LIBX11_APK,
    LIBXEXT_APK,
    LIBXCB_APK,
    LIBXAU_APK,
    LIBXDMCP_APK,
    LIBBSD_APK,
    LIBMD_APK,
];

pub const ALL_ASSETS: [Asset; 23] = [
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
    XZ_APK,
    XZ_LIBS_APK,
    WINE_APK,
    LIBGCC_APK,
    LIBX11_APK,
    LIBXEXT_APK,
    LIBXCB_APK,
    LIBXAU_APK,
    LIBXDMCP_APK,
    LIBBSD_APK,
    LIBMD_APK,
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
