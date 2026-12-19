# ADR 0011 — ext4 install target, recovery shell, lock screen, and Terminal app sandbox

- Status: accepted for 0.2 follow-up work; partly extended by ADR 0012
- Date: 2026-12-18

> Follow-up: ADR 0012 adds double-buffered DRM page flips, a uid 1001
display/input broker, per-app Landlock profiles beyond Terminal, off-disk
backups with retention/boot restore, a home schema v2 marker, and a Settings
restore button. Statements below that these items do not exist describe the
state at ADR 0011.

## Context

B-007 still had no journaling filesystem, installer, fsck step, or recovery
environment. B-008 still had no login/lock screen or per-app sandbox. B-004
(Wayland/GPU stack and real-hardware verification) remains blocked by the
verification environment and is not solved by this ADR.

The image must stay buildable from pinned inputs, deterministic, and testable
under QEMU TCG without a network in the guest.

## Decisions

### B-007: ext4 install target, fsck, and recovery shell

1. Pin Alpine 3.25 `e2fsprogs` 1.47.4-r0 with its runtime libraries and the
   musl dynamic loader in the initramfs. The initramfs contains `mke2fs`,
   `e2fsck`, `libe2p`, `libext2fs`, `libss`, `libblkid`, `libuuid`,
   `libcom_err`, `libeconf`, `/lib/ld-musl-x86_64.so.1`, and
   `/etc/mke2fs.conf`.
2. Extend the persistence module closure with `mbcache`, `crc16`, `jbd2`, and
   `ext4` so an ext4 partition can be checked and mounted.
3. Add `rustyos.install=1`: PID 1 validates that `/dev/vda` is a block
   device, accepts an existing RustyOS MBR layout (`0x83` at LBA 2048), or
   writes an MBR only when the first sector is all zero and requires
   `BLKRRPART` to succeed; a foreign partition table is refused. It formats
   the Linux partition as ext4, logs `RUSTYOS_INSTALL device=... partition=...
   fs=ext4 status=ok`, then runs `e2fsck` before mounting. Add
   `rustyos-install [block-device]` and the
   `/bin/rustyos-install` alias for root use in the recovery shell. The
   `rustyos-image-builder data --layout ext4 --size-mib <n>` command creates a
   deterministic blank MBR disk with one Linux (`0x83`) partition for this
   path; it does not overwrite the legacy FAT16 fixture unless requested.
4. Init detects ext4 by superblock magic, runs `e2fsck -p` (falling back to
   `-y` if needed), and mounts ext4 with Unix permissions
   (`MS_NOSUID | MS_NODEV`) only when fsck reports 0 or 1. If fsck fails, it
   logs `RUSTYOS_HOME_EXT4_SKIPPED device=... fs=ext4
   reason=fsck-failed action=no-rw-mount` and uses a RAM `/home`; manual
   `e2fsck` in the root recovery shell is then required. Existing FAT16 and
   superfloppy persistence paths remain unchanged. `/home/.rustyos-auth` is
   seeded as a `0644` file on `/home`, outside `/home/rusty`: root-owned on
   ext4/tmpfs, while the vfat mount option `uid=1000` presents it as uid 1000
   on the FAT16 data disk.
5. `rustyos.recovery=1` loads persistence modules, prepares `/home` (including
   ext4 fsck), logs `RUSTYOS_RECOVERY_READY mode=rescue`, and starts the root
   BusyBox shell without graphics. This is the documented recovery environment
   for offline home checks and root-only install commands.
6. `rustyos-reset` backups, restore, and pruning from the sandboxed desktop
   session are unchanged: `/home/.rustyos-backups` remains read-only to the
   session and is readable by Terminal's app profile so `rustyos-restore`
   works.

### B-008: lock screen and Terminal per-app sandbox

1. Add a lock screen in `rustyos-shell` (`auth` module):
   - Password record: `/home/.rustyos-auth`, fields `version=1`, `salt`,
     `iterations`, `hash`. The hash is iterated SHA-256 (4096 rounds by
     default) with a per-file salt. A fresh image uses password `rusty`; the
     file stores only the salt, iteration count, and hash.
   - The normal desktop session starts locked (`rustyos.lock=0` disables this
     for automated or debug boots). `RUSTYOS_LOCK_SCREEN shown=true` is logged
     before `RUSTYOS_DESKTOP_READY`.
   - While locked, pointer events and desktop key shortcuts are ignored. A
     wrong password logs `RUSTYOS_LOCK_DENIED` and keeps the desktop hidden;
     the matching password logs `RUSTYOS_LOCK_UNLOCKED`. System menu → **Lock
     Screen** locks again. Passwords are never logged.
   - The lock is a session UI gate, not a secure boot credential: the
     password file is readable by uid 1000 and the guest console is trusted.
     The locked frame paints an opaque dark cover so desktop icons, wallpaper,
     and windows are not visible behind it. Full disk encryption and a
     separate authentication service remain open.
2. Add a per-app sandbox profile for Terminal:
   - `rustyos-init --app-sandbox terminal <command...>` accepts only uid 1000,
     sets `PR_SET_NO_NEW_PRIVS`, applies a second stricter Landlock layer on
     top of the inherited session policy, probes `/dev/zero` to prove the new
     layer blocks it, writes status to `/tmp/rustyos-app-sandbox.status`, and
     execs the command. It does not add a second seccomp filter; the session
     seccomp filter is inherited.
   - The Terminal app launches `/bin/busybox` through this helper in the
     normal VM path. The parent logs the helper result as
     `RUSTYOS_APP_SANDBOX app=terminal landlock_abi=<n>
     probe=/dev/zero:blocked`.
   - Terminal's Landlock layer allows execute under `/`, read/execute on
     `/init` (the target of `/bin/rustyos-restore` and `/bin/rustyos-install`),
     `/bin`, `/sbin`, `/usr`, `/lib`, read on `/etc`, `/proc`, `/sys`,
     read/write on `/home/rusty` and `/tmp`, read on existing
     `/home/.rustyos-backups`, and read/write on `/dev/null` only. Raw device
     nodes such as `/dev/zero`, `/dev/dri/card0`, and `/dev/input/event*` are
     denied to Terminal commands even though the desktop session can use
     them. A probe open error other than `PermissionDenied` is reported as
     `probe=/dev/zero:error` and fails the helper.
   - The desktop app-sandbox self-test runs the helper as uid 1000 during
     `rustyos.test=*` and logs `RUSTYOS_APP_SANDBOX_SELFTEST ok=true` only
     when the helper probe and wrapped command succeed.

## Consequences

- A blank ext4 install target boots through `rustyos.install=1`, is checked
  with `e2fsck` on first and later boots, and retains Unix permissions for
  `/home/rusty` and root-owned `/home/.rustyos-auth` (the FAT16 data disk
  mount still presents the auth file as uid 1000).
- Recovery shell operations run as root with `/home` mounted; the default
  `rustyos.desktop=off` shell still skips persistence and graphics.
- The lock screen blocks casual desktop access in the preview and is covered
  by QEMU smoke input; it is not a defense against a hostile local user or
  offline disk access.
- Terminal is the first app with a stricter per-app profile. Files, Notes,
  Calculator, Settings, Gallery, and the shell process still share the
  session policy; a display/input broker, mount namespaces, and per-app
  profiles for the other apps remain open. B-004 (Wayland, GPU shaders,
  real-hardware GPU verification) remains open.

## Verification

- Unit tests cover ext4 target geometry, auth hashing/parsing, lock-screen
  input blocking, menu locking, and Terminal Landlock rules.
- QEMU boot modes cover ext4 install, ext4 reboot with fsck, recovery rescue
  shell, lock/app-sandbox markers, and existing modes.
- QEMU smoke covers the lock screen (wrong password denied, correct password
  unlocks), Terminal app sandbox denial of `/dev/zero` and `/dev/dri/card0`,
  allowed `/dev/null`, `rustyos-restore list` exit 0 through the app-sandbox
  helper, home writes, and existing desktop flows.

## Open items kept honest

- B-004: no Wayland protocol stack, GPU shader pipeline, XWayland, vblank
  frame pacing, or real-hardware GPU test; B-004 is not complete.
- B-007: no disk encryption/key management, off-disk backup, restore UI,
  retention/delete policy, or upgrade semantics. The lock password file is
  not encrypted. The `rustyos-install` recovery wrapper shares the verified
  install function but was not run directly in QEMU, and the fsck-failure
  no-mount path has no QEMU mode (it is code-inspected and unit-level only).
- B-008: no display/input broker, mount namespaces, per-app sandboxes beyond
  Terminal, or service supervision; no login manager beyond the single-user
  lock screen.
