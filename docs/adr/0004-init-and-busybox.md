# ADR 0004 — Rust PID 1 Init with Static BusyBox in a Rust-Built Initramfs

- Status: Accepted
- Date: 2026-12-17
- Owner: lead systems engineer

## Context

M0 needs a Rust init that acts as PID 1, mounts base filesystems, loads the
graphics driver, shows the Rust splash and first frame, and starts a usable
compatibility shell. The pinned Alpine kernel ships `virtio-gpu` as a module
with dependencies in `initramfs-virt`. A full Alpine initramfs is large,
includes tooling RustyOS does not need yet, and is harder to reason about for
reproducibility.

## Decision

- `/init` is `rustyos-init`, a static `x86_64-unknown-linux-musl` Rust binary
  with `#![forbid(unsafe_code)]`.
- Build the initramfs in Rust (`rustyos-image-builder`) as a deterministic
  gzip-compressed newc cpio archive:
  - Rust init
  - static BusyBox 1.38.0-r13 from the pinned Alpine APK, with `/bin/sh` and
    common applet symlinks plus `/sbin/modprobe`, `/sbin/poweroff`,
    `/sbin/reboot`
  - only the `virtio-gpu` module dependency closure extracted from Alpine's
    pinned `initramfs-virt`, with a filtered `modules.dep`
  - minimal `/etc` files
- PID 1 mounts `proc`, `sysfs`, `devtmpfs`, `devpts`, and `tmpfs`, runs
  BusyBox `modprobe virtio-gpu`, waits for `/dev/fb0`, renders the splash and
  frame, then starts a BusyBox shell via `cttyhack`.
- Keep `rustyos.desktop=off` as the compatibility escape hatch and
  `rustyos.test=1` as an automated shell/poweroff mode.
- Keep BusyBox invocations with inherited stdin: redirecting stdin to
  `/dev/null` through `Stdio::null()` fails before devtmpfs is mounted because
  `/dev/null` does not exist yet. That bug blocked all early mounts and
  modprobe calls and was fixed in M0.

## Alternatives

- Use Alpine's full initramfs as the runtime root: larger, slower, and pulls
  in unneeded services and tooling.
- Write a shell in Rust: too large for M0; the brief asks for a compatibility
  shell, and BusyBox gives a real one quickly.
- Build a full glibc/musl base userland now: deferred; M0 deliberately
  contains only the shell and module loader plus the Rust init.

## Consequences

- The M0 shell is BusyBox ash with a limited applet set. BusyBox prints
  `sh: can't access tty; job control turned off` on the serial console, but
  commands, redirection, `/dev/fb0` checks, and `poweroff -f` work.
- The initramfs contains GPL-2.0 kernel modules and BusyBox; license and
  source availability are recorded in `docs/licenses.md`.
- The normal Linux package set, services, and userland required by the brief
  arrive in later milestones; `rustyos-init` remains the PID 1 entry point.
- **0.2 update:** init now also prepares `/home` (optional persistent FAT16
  data disk or fallback tmpfs), loads `virtio_input`, `evdev`, `psmouse`, USB
  HID, and persistence modules, runs an evdev input hub and the interactive
  desktop loop, and keeps the BusyBox shell as `rustyos.desktop=off`.
  `evdev.ko` and `psmouse.ko` come from the pinned `linux-virt` APK; see
  ADR 0006, ADR 0007, and `docs/architecture.md`. Direct `mount(2)`,
  `sethostname(2)`, and `finit_module(2)` calls and non-root Terminal
  commands were added after ADR 0006 (ADR 0007).
