# ADR 0008 — Non-Root Desktop Session, Partitioned Resettable Home, Boot-Mode Verification

- Status: Accepted
- Date: 2026-12-18
- Owner: RustyOS platform and desktop teams
- Supersedes in part: ADR 0007 (session privilege separation, data image
  layout/reset flow, automated boot-mode verification)
- Superseded in part by: ADR 0009 (Landlock/seccomp session sandbox, reset
  backup, timer workaround removal)

## Context

ADR 0007 delivered DRM/KMS presentation, a persistent FAT16 data image, and
non-root Terminal commands, but its report still listed open limits that
could be reduced on the available Windows TCG host:

- The desktop shell, window manager, and settings code ran as root inside the
  root PID 1 process.
- The data image was a fixed-size FAT16 superfloppy with no partition table,
  no read-only structural check, and no reset-to-defaults flow.
- QEMU coverage for fallback, reset, and `rustyos.desktop=off` boot modes was
  manual/temporary; the compatibility shell printed BusyBox
  `sh: can't access tty; job control turned off`.
- A smoke retry could close the Launcher overlay after it had already opened.

The 5 s boot target, Wayland/GPU stack, installer, ext4/journaling/fsck,
seccomp/Landlock/app sandbox, login manager, real hardware, and remote CI
remain outside what this host can deliver.

## Decision

1. **Root PID 1 supervisor plus non-root desktop session.** `rustyos-init`
   keeps privileged boot work in PID 1: mounts, module loading, `/home`
   preparation, splash, and device permission grants. PID 1 makes `/tmp` mode
   `1777`, grants group access (`root:rusty`, mode `0660`) to
   `/dev/dri/card0`, `/dev/dri/renderD128`, `/dev/fb0`, and
   `/dev/input/event*`, then spawns the same static binary with `--session`,
   using `std::os::unix::process::CommandExt::uid(1000)` / `gid(1000)`.
   `/tmp/rustyos-session.ready` and    `/tmp/rustyos-session.go` coordinate startup: the session builds the desktop and signals ready; PID 1 closes
   its framebuffer, writes `go`, and waits. The splash stays scanned out
   until the session takes over. Session exit codes carry confirmed actions
   (`10` PowerOff, `11` Reboot, `12` no display, `13` failed self-test); PID 1
   syncs and powers off/reboots for 10/11, powers off after logging failure
   for 13, and starts the compatibility shell (or shell self-test in test
   mode) if the session crashes, times out, or exits without a power action.
   The session logs `RUSTYOS_SESSION_START user=rusty uid=1000`.
2. **Terminal follows the session identity.** The Terminal checks its
   effective UID from `/proc/self/status`. When already non-root it runs
   `/bin/busybox sh -c <cmd>` directly; BusyBox `su -s /bin/sh rusty -c ...`
   remains only as a fallback when the shell is launched privileged. Prompt
   is unchanged and the execution log now names the path:
   `RUSTYOS_TERMINAL_EXEC user=rusty mode=direct` (or `mode=su`). A unit test
   covers distinct real/effective UIDs (`Uid:\t0\t1000\t1000\t1000`). This
   is not an app sandbox or namespace boundary.
3. **MBR-partitioned, configurable, resettable FAT16 home image.** Rewrite
   the generator in `crates/image-builder/src/fat.rs` to write an MBR with
   partition type `0x0E` at LBA 2048 and a FAT16 BPB with 2048 hidden
   sectors. Sizes are configurable from 8 to 1024 MiB (`--size-mib`, default
   64), with dynamic sector/cluster/FAT geometry and deterministic output.
   Add `rustyos-image-builder check --image <path>` for a read-only
   structural check. Unit tests cover geometry across all advertised sizes
   and build/verify images through 128 MiB. Init mounts `/dev/vda1` on
   `/home` when present and falls back to `/dev/vda` for legacy superfloppy
   images, verified in QEMU. Add boot option `rustyos.reset=1` to remove
   `/home/rusty` contents before seeding defaults (logging
   `RUSTYOS_HOME_RESET removed=<n> path=/home/rusty`) and a Settings
   **Reset Appearance** button that restores default appearance and writes
   `settings.toml`. The build script still never overwrites an existing data
   image.
4. **Automated boot-mode coverage.** Add `tests/qemu-boot-modes.mjs`. It
   builds temporary ISOs with `rustyos-image-builder iso --cmdline ...` and
   boots five cases in QEMU: DRM + disk self-test, fbdev + RAM fallback,
   reset-on-existing-disk self-test, a legacy FAT16 superfloppy mounted as
   `/dev/vda`, and interactive `rustyos.desktop=off` serial shell
   (`echo`/`uname`, exit, poweroff, waiting for the shell prompt rather than
   a fixed sleep). The self-test grows from 7 to 8 checks by verifying the
   Reset Appearance control.
5. **Compatibility shell tty fix.** Launch the `desktop=off` rescue shell as
   `busybox setsid busybox cttyhack busybox sh -i` so it owns a controlling
   terminal; keep the direct `sh -i` spawn fallback. The rescue shell remains
   root by design.
6. **Deterministic Launcher test state.** Log `RUSTYOS_LAUNCHER_OPEN` when
   the menu-bar search action opens the Launcher. The smoke script waits for
   that marker and only retries lost clicks, so a slow redraw cannot cause a
   second click to close the overlay.
7. **Accurate self-test completion markers.** `Desktop::run_self_test()`
   returns pass/fail. `RUSTYOS_TEST_DONE uptime_ms=<ms> ok=<bool>` is logged
   only after a completed self-test (or shell test); a failed check run exits
   with code 13 and powers off after the failure log. Crash, timeout, and
   no-display paths do not emit a false completion marker.

## Alternatives

- **Drop privileges without a supervisor handoff:** the session cannot open
  DRM/KMS or evdev nodes that root `devtmpfs` created with restrictive modes.
  Having PID 1 grant explicit group access and release the framebuffer before
  the session opens it keeps the split small and deterministic.
- **Use a full display/input broker or Wayland compositor:** stronger
  isolation, but a separate protocol and much larger scope not feasible in
  this iteration. Direct device group access is documented as coarse and
  not an app sandbox.
- **Mount a partitioned disk directly on `/dev/vda`:** fails for MBR images.
  Init checks `/dev/vda1` first and keeps `/dev/vda` as a legacy fallback.
- **Use ext4 for the data image:** would add journaling and Unix permissions
  but requires `mkfs.ext4`/e2fsprogs or a large Rust filesystem
  implementation. MBR + FAT16 remains deterministic, small, and mountable
  with the pinned kernel's `vfat` module; limits are explicit.
- **Reformat the whole disk for reset:** deleting `/home/rusty` before seeding
  resets user files/settings without rebuilding filesystem metadata, and is
  verified by counting removed entries and re-running the 8-check self-test.
  Backup/restore and installer semantics remain future work.

## Consequences

- The default desktop session runs as uid/gid 1000 in a separate process
  from the root PID 1 supervisor; Terminal commands run directly as the
  session user (`mode=direct` in logs) and cannot write root-owned
  `/etc/passwd`. PID 1 grants only the listed display/input device group
  access and keeps `desktop=off` as a root rescue escape hatch. A session
  crash/timeout falls back to that shell (or shell self-test in test mode)
  instead of powering off silently. There is still no login manager, mount
  namespace, display/input broker, or per-app sandbox (ADR 0009 adds
  session-wide Landlock + seccomp), and `/home/rusty` is shared by all
  desktop apps.
- Persistence now uses `/dev/vda1` on an MBR FAT16 image (LBA 2048..131072 on
  the 64 MiB seed; 32,184 clusters, 126 FAT sectors, 4 sectors/cluster) and
  remains readable through the legacy `/dev/vda` fallback. The image has no
  encryption, Unix permissions, journaling, or fsck repair; at the time
  `rustyos.reset=1` deleted `/home/rusty` without backup (ADR 0009 now copies
  it to `/home/.rustyos-backups` first); there is still no installer.
- QEMU boot-mode coverage is automated: DRM/disk self-test, fbdev/RAM
  fallback, reset-on-disk, legacy `/dev/vda` superfloppy, and `desktop=off`
  all pass (5/5). The final 8-check self-test logs `RUSTYOS_TEST_DONE ...
  ok=true` and the 5-mode run is recorded in
  `docs/reports/0.2-desktop-preview.md`.
- Desktop-ready time remains about 12.2 s under TCG (final 12,227 ms wall
  clock; pre-init floor 6,359 ms), so the 5 s target is still blocked on this
  host (B-001). No Wayland server, GPU shaders, custom kernel, remote CI,
  installer, Wine, or packages are added.

## Follow-up (ADR 0009, 2026-12-18)

The session now applies Landlock + seccomp and fails closed with exit code 14
if the policy or probes fail; `rustyos.reset=1` backs up `/home/rusty` to
`/home/.rustyos-backups/reset-<ms>` and skips reset if the backup fails; and
`no_timer_check` was removed from the default kernel command line after clean
QEMU boots in all five boot modes and both smoke boots. The sandbox and reset
backup are asserted by the boot-mode and smoke scripts. See ADR 0009.
