# ADR 0006 — Interactive Software Desktop on fbdev with evdev Input

- Status: Accepted; presentation, persistence, and Terminal privilege parts
  superseded by ADR 0007
- Date: 2026-12-17
- Owner: RustyOS platform and desktop teams

> Follow-up (2026-12-18): ADR 0007 replaces the fbdev-only presentation with
> a DRM/KMS dumb-buffer backend (keeping fbdev as fallback), adds an optional
> persistent FAT16 data disk for `/home`, runs Terminal commands as non-root
> `rusty`, and moves mounts/module loading to direct syscalls. The desktop
> shell, apps, window manager, and evdev input decisions in this ADR still
> apply.

## Context

M0 proved the boot chain, a Rust PID 1, a software renderer, and a static
first frame on `/dev/fb0`. The next request is a working desktop with all
basic features (multiple apps, windows, menus, settings, input) that can run
from `test.iso` in a VM now. A full Wayland + DRM compositor and GPU shader
pipeline are not ready, and the brief forbids GTK, Qt, Electron, and web UIs.
The verification host has no GPU acceleration for QEMU and only TCG.

## Decision

- Draw the interactive desktop with the existing safe Rust CPU renderer
  (`glass-render`) into the Linux fbdev `/dev/fb0` framebuffer. Windows use
  alpha-preserving layers cached per window; the desktop, menu bar, and Dock
  have their own cached layers, recomposed only when dirty.
- Add `crates/shell` (`#![forbid(unsafe_code)]`) for desktop state, window
  manager, menus, overlays, and six built-in apps: Files, Terminal (BusyBox
  `sh`), Notes, Calculator, Settings, and Wallpaper Gallery. Settings and
  notes save into `/home/rusty`, a tmpfs seeded by init.
- Add `crates/linux-input` as a marked hardware FFI boundary with
  `// SAFETY:` comments to read `/dev/input/event*` and `EVIOCGABS`. Init's
  input hub normalizes keyboard (US keymap), absolute tablet, and relative
  mouse events into `DesktopInput` messages.
- Load `virtio_input`, `evdev`, and `psmouse` from the initramfs. Because
  Alpine's minimal `initramfs-virt` does not contain `evdev.ko` or
  `psmouse.ko`, pin the full Alpine `linux-virt` APK as a fifth asset and
  extract/gunzip those modules with `modules.dep` entries during the build.
- Make the event loop fully event-driven: block in `recv_timeout` until input
  or the next minute boundary; no polling or animation timer.
- Require an explicit confirmation dialog before Restart or Shut Down; only
  the dialog's confirm button returns a `DesktopAction` to init.
- Keep M0 compatibility modes: `rustyos.desktop=off` starts a BusyBox shell,
  and `rustyos.test=1` runs a scripted desktop self-test in the VM and powers
  off.

## Alternatives

- Build the Wayland/DRM/Vulkan compositor first: closer to the long-term
  design, but much larger and would not produce a usable desktop in this
  iteration on the available host.
- Use an existing toolkit or web view: forbidden by the brief, heavier, and
  visually generic.
- Use X11 or SDL for presentation/input: adds a display server dependency and
  moves away from the Rust-first framebuffer path; fbdev + evdev stays small
  and matches the M0 boot chain.
- Ship only a host preview renderer: not a real VM desktop and would not
  satisfy the request for a bootable `test.iso`.

## Consequences

- Real keyboard, tablet, mouse, and PS/2 input work in QEMU, and the desktop
  is usable from `test.iso` today.
- The desktop is **not** Wayland/DRM, has no GPU backdrop blur or refraction,
  and will be slower under TCG, especially on full theme/wallpaper redraws
  with several open windows. The software renderer remains the fallback when
  the GPU backend arrives.
- `/home/rusty` and settings are RAM-only and reset on reboot; persistence
  needs a later disk-image design.
- `linux-input` becomes the second marked FFI crate besides `framebuffer`;
  all other crates and binaries keep `#![forbid(unsafe_code)]`.
- The ISO grows by the `evdev`/`psmouse` modules and the Linux desktop code;
  the build remains deterministic from five pinned inputs.
