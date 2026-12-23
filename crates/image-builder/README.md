# rustyos-image-builder

Reproducible RustyOS desktop preview image builder. It downloads pinned
third-party inputs into a cache, verifies their SHA-256 digests, rebuilds the
initramfs in Rust, generates deterministic MBR-partitioned FAT16 data
images, and writes a BIOS- and UEFI-bootable ISO 9660 / El Torito image
(`test.iso` by default) plus a JSON summary (`test.json`).

## Commands

```sh
# One-command build from the repository root (builds rustyos-init first):
bash image/build-iso.sh

# Fetch and verify pinned inputs only:
cargo run --release --locked -p rustyos-image-builder -- assets

# Create a blank MBR/FAT16 home/settings data disk (optional; sizes 8..=1024 MiB):
cargo run --release --locked -p rustyos-image-builder -- data \
  --out rustyos-data.img --size-mib 64

# Read-only structural check of a data image:
cargo run --release --locked -p rustyos-image-builder -- check \
  --image rustyos-data.img

# Build an ISO from an existing static init binary, with a custom cmdline:
cargo run --release --locked -p rustyos-image-builder -- iso \
  --init-bin target/x86_64-unknown-linux-musl/release/rustyos-init \
  --out test.iso --cmdline "console=ttyS0 quiet loglevel=3 rdinit=/init"
```

`iso` options: `--init-bin`, `--out` (default `test.iso`), `--cache-dir`,
`--work-dir`, `--cmdline` (override the Limine kernel command line),
`--no-download`, `--json`. `data` options: `--out` (default
`rustyos-data.img`) and `--size-mib` (8..=1024, default 64). `check` takes
`--image` (default `rustyos-data.img`) and validates the MBR partition and
FAT16 BPB/geometry without writing. `image/build-iso.sh` creates
`rustyos-data.img` only when it is absent, so an existing user data disk is
never overwritten. Attach it as a virtio-blk disk in QEMU to persist
`/home/rusty` and settings; init mounts `/dev/vda1` (legacy `/dev/vda`
superfloppy fallback, exercised by `tests/qemu-boot-modes.mjs`) with
`rustyos.reset=1` available to back up and clear `/home/rusty` before seeding
defaults; the guest `rustyos-restore` command restores those backups.

## Pinned inputs

`src/assets.rs` pins each URL, SHA-256, and license; `build/cache/` holds
verified copies and is never treated as source. URLs point at this
repository's `pinned-inputs-2026-12-23` release, which mirrors the unmodified
upstream files: Alpine keeps only the latest package version in each rolling
branch, and `linux-virt-7.3.9-r0.apk` was removed upstream on 2026-12-23.
Upstream sources, versions, and licenses are listed in `docs/licenses.md`.

- Alpine Linux `vmlinuz-virt` 7.3.9-0-virt kernel
- Alpine `initramfs-virt` (source of the base `virtio-gpu`, input, and
  persistence module closure and `modules.dep`)
- Alpine `busybox-static-1.38.0-r13.apk` (source of `/bin/busybox`)
- Limine 12.12.0 binary archive (source of `limine-uefi-cd.bin`,
  `limine-bios-cd.bin`, and `limine-bios.sys`)
- Alpine `linux-virt-7.3.9-r0.apk` (source of `evdev.ko`, `psmouse.ko`,
  the ext4 closure, and display fallback drivers `bochs`, `cirrus-qemu`,
  `vboxvideo`, `vmwgfx`, `hyperv_drm`, `qxl`, and `simpledrm`, which are not
  in the minimal `initramfs-virt`; the builder gunzips the APK dependency
  closure for these roots and adds normalized `modules.dep` entries)
- Alpine 3.25 `e2fsprogs-1.47.4-r0.apk` plus six library APKs (`e2fsprogs-libs`,
  `libblkid`, `libuuid`, `libcom_err`, `libeconf`, `musl`) for `mke2fs`,
  `e2fsck`, the musl loader, and their libraries
- Alpine 3.25 `xz-5.8.5-r0.apk` and `xz-libs-5.8.5-r0.apk` (source of
  `/usr/bin/xz` and `liblzma.so.5` for xz-compressed `.deb`/`.rpm` payloads)
- Alpine 3.25 `wine-11.21-r0.apk` plus eight shared-library APKs (`libgcc`,
  `libx11`, `libxext`, `libxcb`, `libxau`, `libxdmcp`, `libbsd`, `libmd`) for
  the bundled 64-bit Wine runtime (`/usr/bin/wine`, `/usr/lib/wine`, and
  `/usr/share/wine`); 32-bit `i386-windows` builtins and optional Unix modules
  are skipped

The initramfs also includes the `virtio_blk`, `vfat`, and `nls_*` module
closure so init can mount the FAT16 data disk, plus BusyBox `su` and `chown`
applets (the desktop session runs as non-root directly; `su` is a fallback)
and an empty-password `rusty` account. The builder verifies all 23 pinned
assets before building; `test.json` records `xz_sha256` and `wine_sha256`
with the other input digests.

## Data image layout

`src/fat.rs` writes an MBR with one partition entry of type `0x0E` starting
at LBA 2048, followed by a FAT16 BPB with 2048 hidden sectors. Geometry is
derived from the requested size (8..=1024 MiB) and validated before writing;
the output is deterministic for a given size. Unit tests check FAT16
geometry across 8..=1024 MiB and build/verify images through 128 MiB. The
repository seed is 64 MiB: partition LBA 2048..131072, 32,184 clusters, 126
FAT sectors, 4 sectors per cluster. `verify_data_image` in the same module
powers `check`.
The image is plain unencrypted, unjournaled FAT16 with no Unix permissions or
fsck repair; there is no installer.

## Layout

- El Torito BIOS boot image (`RUSTYOSB.IMG`): Limine 12.12.0
  `limine-bios-cd.bin`, with the El Torito Boot Information Table written at
  offset 8 (PVD LBA, boot image LBA, length, and checksum). It is the BIOS
  initial catalog entry (4 x 512-byte sectors) and reads the rest of itself
  plus `limine-bios.sys` from the ISO.
- El Torito EFI boot image (`RUSTYOS.IMG`): Limine 12.12.0
  `limine-uefi-cd.bin` as an EFI section entry (platform `0xEF`).
- ISO 9660 root: `README.TXT`, `limine.conf`, `vmlinuz.bin`, `initrd.bin`,
  `limine-bios.sys`, `RUSTYOS.IMG`, and `RUSTYOSB.IMG`. Limine reads
  `/limine.conf` and the payload from the ISO volume, not from the boot image.
- `initrd.bin`: deterministic newc cpio archive with `/init`
  (`rustyos-init`, static musl), `/bin/busybox` plus applet symlinks,
  `/bin/rustyos-restore` -> `../init`, the base DRM/input/persistence module
  dependency closure, the `linux-virt` APK closure (`evdev`, `psmouse`,
  ext4, and display fallback drivers shared with the base DRM core), a
  filtered `modules.dep`, minimal `/etc` files (`passwd`, `group`, `shadow`,
  `hostname`, `rustyos-release`), e2fsprogs tools and libraries, `/usr/bin/xz`
  with liblzma, and the bundled 64-bit Wine runtime (`/usr/bin/wine`,
  `/usr/lib/wine`, `/usr/share/wine`, and shared libraries).
- `rustyos-data.img` (repository root, optional): blank 64 MiB
  MBR-partitioned FAT16 disk built by `fat.rs`; init mounts `/dev/vda1`
  read/write as `/home`.
- The config name must be exactly `limine.conf`; an 8.3 name such as
  `LIMINE.CON` does not match Limine's `/limine.conf` lookup.

Modules: `assets`, `initramfs`, `cpio`, `iso` (ISO 9660 + El Torito BIOS/EFI), `fat`,
and the library entry point `build_iso`. Every target uses
`#![forbid(unsafe_code)]`.

Owner: RustyOS platform team.
