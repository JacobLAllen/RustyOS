# ADR 0007 — DRM/KMS Dumb Buffer, Persistent FAT16 Home, Non-Root Terminal

- Status: Accepted
- Date: 2026-12-18
- Owner: RustyOS platform and desktop teams
- Supersedes in part: ADR 0006 (presentation backend, persistence, Terminal
  privilege)
- Superseded in part by: ADR 0008 (non-root desktop session, MBR-partitioned
  resettable data image, automated boot-mode verification) and ADR 0009
  (Landlock/seccomp session sandbox, reset backup, timer workaround removal).
  See ADR 0008, ADR 0009, and `docs/reports/0.2-desktop-preview.md` for the
  current state.

## Context

The 0.2 desktop preview worked in QEMU, but its final report listed several
limits that could be reduced on the available Windows TCG verification host:

- The desktop was output only through `/dev/fb0`, with no DRM/KMS path.
- `/home` and settings lived only in RAM and reset on every reboot.
- Terminal commands ran as root inside the PID 1 process.
- Init spawned BusyBox processes for mounts, hostname, and module loading,
  and desktop startup waited for the full splash hold before constructing the
  desktop.
- Boot-to-desktop under TCG measured about 18.2 s, still above the 5 s target.

The host has no KVM/WHPX acceleration, so the 5 s target and real-hardware
verification cannot be reached here. A full Wayland + GPU shader compositor
is also out of scope for this iteration.

## Decision

1. **DRM/KMS presentation with fbdev fallback.** Extend `crates/framebuffer`
   to open `/dev/dri/card0` first. It selects a connected connector and
   preferred mode, creates a 32-bit XRGB8888 dumb buffer (`CREATE_DUMB`,
   `MAP_DUMB`, `mmap`), registers it (`ADDFB2`), sets the CRTC (`SETCRTC`),
   and marks the full screen dirty on flush (`DIRTYFB`). If any DRM step
   fails, `Framebuffer::open_default` falls back to `/dev/fb0`. The renderer
   stays the safe Rust CPU software renderer; this is direct scanout, not
   Wayland and not GPU acceleration.
2. **Optional persistent FAT16 data disk.** Add `crates/image-builder/src/fat.rs`
   and the `rustyos-image-builder data` subcommand to generate a
   deterministic blank 64 MiB FAT16 superfloppy (`rustyos-data.img`).
   `image/build-iso.sh` creates it only when missing so existing user data is
   never overwritten. Init mounts `/dev/vda` on `/home` with
   `uid=1000,gid=1000,umask=022,shortname=mixed,iocharset=utf8` when present
   and `rustyos.persistence` is not off; otherwise it mounts tmpfs. Init seeds
   missing welcome files/settings and sets tmpfs ownership to `1000:1000`.
   The initramfs includes the `virtio_blk`/`vfat`/`nls_*` module closure and
   BusyBox `su`/`chown`. `rustyos.persistence=off` forces the RAM home and
   `rustyos.display=fbdev` forces the `/dev/fb0` fallback, so both fallback
   paths can be verified in QEMU.
3. **Non-root Terminal.** Add `/etc/shadow` with a locked `root` entry and an
   empty-password `rusty` account (uid/gid 1000). Terminal runs commands
   through `su -s /bin/sh rusty -c <cmd>` and shows the prompt
   `rusty@rustyos:<cwd> $`; logs record `RUSTYOS_TERMINAL_EXEC user=rusty`.
   The desktop shell remains in the root PID 1 process; there is no namespace,
   seccomp, or session sandbox yet. No installer exists in this version.
4. **Direct init syscalls.** Add the marked FFI crate `crates/sys`
   (`rustyos-sys`) wrapping `mount(2)`, `sethostname(2)`, `finit_module(2)`,
   and `sync(2)` with `// SAFETY:` comments and non-Linux stubs. Init uses it
   for mounts, hostname, module loading, and shutdown sync. Modules load in
   `modules.dep` dependency order with `finit_module`, with BusyBox `modprobe`
   as fallback.
5. **Overlap splash and desktop startup.** Init constructs `Desktop` after the
   splash is drawn and sleeps only for the remainder of `rustyos.splash_ms`,
   so desktop setup overlaps the minimum splash display time.
6. **Verification.** Extend `tests/qemu-smoke.mjs` to assert `backend=drm`,
   `RUSTYOS_HOME mode=disk`, non-root Terminal checks, raw data-disk bytes,
   and a second boot on the same data disk that verifies restored settings.
   Keep `rustyos.test=1` self-test and `rustyos.desktop=off` compatibility
   modes.

## Alternatives

- **Wayland + DRM/KMS compositor with GPU shaders:** closer to the long-term
  goal, but much larger and not feasible on a TCG-only Windows host in this
  iteration. Direct KMS dumb-buffer scanout gives a real DRM path now without
  claiming a Wayland server.
- **ext4 disk image:** supports Unix permissions and journaling, but needs
  `mkfs.ext4`/e2fsprogs or a much larger Rust filesystem implementation. A
  generated FAT16 superfloppy is small, deterministic, and mountable by the
  already pinned kernel `vfat` module. It is explicitly unencrypted and
  unjournaled.
- **Drop privileges for the whole desktop process:** the natural next step,
  but requires a supervisor/display/input broker and a non-root session
  design. Running Terminal commands via `su` addresses the shell privilege
  limit without pretending to provide full isolation.
- **Spawn BusyBox for mounts/modprobe:** works (and remains the fallback),
  but adds process spawns and shell parsing to the boot path. Small marked
  syscall wrappers keep the boot path direct while preserving
  `#![forbid(unsafe_code)]` in init and other crates.

## Consequences

- The VM boots with `backend=drm` at 1280x800 and the desktop is presented
  from an XRGB8888 KMS dumb buffer. fbdev remains available as fallback but
  final VM runs did not need it.
- Notes and settings survive a reboot when `rustyos-data.img` is attached;
  without the disk or with `rustyos.persistence=off`, `/home` is RAM again.
  The FAT16 disk has no encryption, permissions, journaling, or installer.
- Terminal commands can no longer write root-owned paths such as
  `/etc/passwd`; they share the kernel/filesystem with the root desktop, so
  this is not a security boundary yet (B-008).
- Desktop-ready wall time under TCG dropped from 18,191 ms in the earlier
  fbdev smoke build to 12,123 ms in the final DRM smoke run, and a persistence
  reboot reached desktop-ready at 11,778 ms. A fallback self-test run with
  `rustyos.display=fbdev rustyos.persistence=off` verified `backend=fbdev` and
  `RUSTYOS_HOME mode=ram` with 7/7 checks. The 5 s target is still blocked by
  TCG firmware/kernel startup (B-001).
- `rustyos-sys` becomes the third marked FFI crate besides `framebuffer` and
  `linux-input`; all other crates and binaries keep
  `#![forbid(unsafe_code)]`. The ISO remains a deterministic build from the
  same five pinned inputs; `rustyos-data.img` is generated locally and is not
  embedded in the ISO.
- No Wayland server, GPU shaders/backdrop refraction, custom kernel, remote
  CI run, installer, Wine, or packages are added; those remain in
  `docs/backlog.md`.

## Follow-up (ADR 0008, 2026-12-18)

The decision above is historical for this ADR. ADR 0008 supersedes it in
part: the default desktop now runs in a separate non-root session process
(uid/gid 1000) under a root PID 1 supervisor; Terminal runs directly as that
session user with `su` only as a privileged fallback; the data image is now
MBR-partitioned FAT16 mounted at `/dev/vda1` (legacy `/dev/vda` fallback),
configurable 8..=1024 MiB, with a read-only `check` command and
`rustyos.reset=1`; the self-test has 8 checks including Reset Appearance;
and `tests/qemu-boot-modes.mjs` automates five boots: DRM/disk, fbdev/RAM,
reset, legacy `/dev/vda` superfloppy, and `desktop=off`. Final measured
desktop-ready wall time is 12,227 ms in the DRM smoke run and 12,032 ms on
the persistence reboot, still blocked by TCG startup (B-001). See ADR 0008
and `docs/reports/0.2-desktop-preview.md` for current verified results.

## Follow-up (ADR 0009, 2026-12-18)

The session now also applies `PR_SET_NO_NEW_PRIVS`, Landlock (read-only root;
read/write `/dev`, `/home/rusty`, and `/tmp`) and a seccomp-bpf denylist, and
fails closed on sandbox error; `rustyos.reset=1` copies `/home/rusty` to
`/home/.rustyos-backups/reset-<ms>` before clearing it; and `no_timer_check`
was removed from the default kernel command line after clean QEMU boots. See
ADR 0009.
