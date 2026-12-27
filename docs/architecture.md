# RustyOS Architecture — 0.2 Desktop Preview

Version 0.2 builds an interactive desktop on the M0 boot foundation. A pinned
Linux kernel boots a static Rust PID 1 (`rustyos-init`), which loads the GPU,
input, and persistence modules, prepares `/home`, shows a Rust-rendered splash,
grants device access, and starts a **uid 1001 display/input broker** and a
separate **non-root desktop session** (uid/gid 1000). The broker drives a
**DRM/KMS double-buffered dumb buffer** (`/dev/dri/card0`,
`DRM_IOCTL_MODE_PAGE_FLIP` with vblank completion events; `SETCRTC`+`DIRTYFB`
and `/dev/fb0` fbdev fallbacks). The session renders with a CPU software
renderer, writes frames to a shared frame file, and talks to the broker over
Unix sockets under `/run/rustyos`; it has no broad `/dev` rule. Input comes
from Linux evdev devices (`virtio-keyboard`, `virtio-tablet`, PS/2, USB HID)
read by the broker. An optional MBR-partitioned FAT16 data disk
(`rustyos-data.img`, attached as virtio-blk `/dev/vda`, mounted from
`/dev/vda1`) is mounted as `/home` so notes and settings persist across
reboots. The non-root session applies a Landlock filesystem policy and a
seccomp-bpf denylist before it builds the desktop; `rustyos.reset=1` backs up
`/home/rusty` before clearing it (ADR 0009), and `rustyos-restore` restores a
reset backup into `/home/rusty` from Terminal (ADR 0010). ADR 0011 added the
lock screen, blank ext4 install target (`rustyos.install=1`/`e2fsck`), and
`rustyos.recovery=1` rescue shell. ADR 0012 adds DRM page flips, the
broker, per-app Landlock profiles (now seven including Reminders), off-disk
ext4 backup mirror/retention, boot-time restore, a home schema v2 marker,
and a Settings restore button. The App Installer and compatibility engine
(`crates/shell/src/compat/`, `/bin/rustyos-run`, and the `compat` app-sandbox
profile)
install Linux apps and packages under `/home/rusty/Applications/<id>/`, launch
them natively, run 64-bit Windows console `.exe` apps with a bundled Wine
runtime, and validate/stage `.msi`, macOS `.dmg`, and Android `.apk` packages
for pluggable runtime adapters.

This is **not** a Wayland compositor and has no GPU shader stack. Direct
DRM/KMS presentation is a CPU-rendered dumb buffer with page-flip/vblank
completion events but no hardware acceleration, damage tracking, or GPU
buffers. The long-term architecture (custom kernel fork, Wayland compositor,
GPU glass shaders, `.rapp` packages, fuller Wine support) is described in
`docs/backlog.md`; this file records what exists today.

## Boot, supervisor, and session flow

```
UEFI firmware (OVMF / edk2, x86-64) or legacy BIOS
  │  El Torito EFI catalog -> RUSTYOS.IMG (Limine limine-uefi-cd.bin)
  │  El Torito BIOS catalog -> RUSTYOSB.IMG (limine-bios-cd.bin)
  │      -> limine-bios.sys from the ISO root
  ▼
Limine 12.12.0
  │  reads /limine.conf, /vmlinuz.bin, /initrd.bin from the ISO 9660 volume
  ▼
Linux 7.3.9-0-virt (pinned Alpine virt kernel, serial console ttyS0)
  │  unpacks newc cpio initramfs, runs /init as PID 1
  ▼
rustyos-init PID 1 supervisor (root, static x86-64 musl, #![forbid(unsafe_code)])
  │  parse rustyos.* options and debug
  │  mount(2) proc, sysfs, devtmpfs, devpts, tmpfs /tmp (mode 1777); sethostname(2)
  │  load display modules in modules.dep order (BusyBox fallback):
  │      virtio-gpu, bochs, cirrus-qemu, vboxvideo, vmwgfx, hyperv_drm, qxl,
  │      simpledrm; ENODEV drivers for absent virtual GPUs are skipped
  │      -> DRM /dev/dri/card0 and /dev/fb0
  │  framebuffer backend: DRM/KMS dumb buffer on /dev/dri/card0, else /dev/fb0
  │      (rustyos.display=fbdev forces /dev/fb0)
  │  glass-render splash -> display buffer, log RUSTYOS_SPLASH_READY
  │  while splash is visible:
  │      finit_module persistence closure (virtio_blk, vfat, nls_*, ext4,
  │          jbd2, mbcache, crc16)
  │      finit_module input closure (virtio_input, evdev, psmouse, xHCI/EHCI/OHCI/UHCI, usbhid, hid-generic)
  │      prepare_home():
  │          /dev/vda1 present and persistence enabled -> mount vfat with
  │            uid=1000,gid=1000,umask=022,shortname=mixed,iocharset=utf8
  │          else /dev/vda legacy superfloppy -> same mount
  │          else -> mount tmpfs
  │          rustyos.backup_install=1 -> format blank /dev/vdb as ext4, e2fsck,
  │            mount /dev/vdb1 on /mnt/backup (backup root /mnt/backup/rustyos-backups)
  │          rustyos.reset=1 -> copy /home/rusty to /home/.rustyos-backups/reset-<ms>,
  │            mirror to off-disk root if mounted, prune to rustyos.backup_keep;
  │            skip reset if backup fails; then remove contents, log RUSTYOS_HOME_RESET
  │          rustyos.restore=... -> restore from local/off-disk backup before seeding
  │          missing schema marker -> back up existing home (unless fresh/reset/restore),
  │            log RUSTYOS_HOME_UPGRADE, write /home/rusty/.rustyos-schema version=2
  │          seed missing welcome files and default settings.toml; chown 1000:1000
  │      prepare /dev/dri/card0, /dev/dri/renderD128, /dev/fb0, /dev/input/event* ->
  │          root:rusty mode 0660 (for the broker); /run/rustyos -> root:rusty 0770
  │  spawn /init --session <w> <h> desktop|test lock|unlock with uid(1000)/gid(1000)
  │      log RUSTYOS_SESSION_SPAWN user=rusty uid=1000
  │  wait for /tmp/rustyos-session.ready (session built Desktop, no display open)
  │  sleep only the remaining minimum splash hold (default 800 ms, configurable)
  │  drop supervisor framebuffer; spawn /init --broker <w> <h> drm|fbdev
  │      as uid(1001)/gid(1000), log RUSTYOS_BROKER_SPAWN; wait for
  │      /run/rustyos/broker.ready, log RUSTYOS_BROKER_READY; write
  │      /tmp/rustyos-session.go
  │  wait for session exit: 10 PowerOff, 11 Reboot, 12 no display
  │      -> reap broker, sync(2) through rustyos-sys, BusyBox poweroff -f / reboot -f
  ▼
rustyos-init --broker (uid 1001, separate process)
  │  harden_broker(): Landlock (/dev + /run/rustyos), seccomp denylist; probes
  │      /proc/self/comm blocked, unshare(0) blocked, home write blocked
  │  open framebuffer (DRM page-flip pair or fbdev) and InputHub (/dev/input/event*)
  │  bind /run/rustyos/input.sock and display.sock (SO_PEERCRED uid 1000),
  │      create /run/rustyos/frame.bin (w*h*4), write broker.ready
  │  accept session; forward input events; on FRAME <checksum> <w> <h> [x y w h]
  │      read frame.bin (full or region), verify checksum, blit both DRM buffers,
  │      flush (page flip / dirtyfb), ACK
  ▼
rustyos-init --session (uid/gid 1000, separate process)
  │  log RUSTYOS_SESSION_START user=rusty uid=<effective uid> width=<w> height=<h> test=<bool>
  │  reject any effective UID other than 1000 (exit 14 and power off)
  │  harden_session(): PR_SET_NO_NEW_PRIVS, Landlock (no broad /dev; /dev/null,
  │      /run/rustyos, /home/rusty, /tmp), seccomp denylist
  │  log RUSTYOS_SANDBOX applied=landlock+seccomp ... (exit 14 and power off on failure)
  │  Desktop::new(<w>x<h>, /home/rusty) while splash is still scanned out
  │  normal desktop: lock_screen() unless rustyos.lock=0
  │  write /tmp/rustyos-session.ready, wait for /tmp/rustyos-session.go
  │  DisplayClient/InputClient connect to broker; log RUSTYOS_DISPLAY_CLIENT ...
  │  log RUSTYOS_DESKTOP_READY
  │  event loop: blocking recv_timeout(next minute, animation frame, or Clock tick)
  │      broker input -> Desktop::handle_input -> tick_live -> if dirty, render + DisplayClient::present
  │      timeout -> update clock -> tick_live -> if dirty, render + present
  │      DesktopAction::PowerOff / Reboot -> confirm already done ->
  │          exit code 10 / 11 (PID 1 syncs and powers off/reboots)
  ▼
Interactive software desktop (framebuffer size, usually 1280x800) running as non-root user rusty
```

Boot options:

- `rustyos.desktop=off` skips graphics, input, and persistence modules and
  starts a root BusyBox rescue shell using
  `busybox setsid busybox cttyhack busybox sh -i` (direct `sh -i` spawn
  fallback) so it has a controlling terminal and no tty warning. `/home` is
  not mounted in this mode, so `rustyos-restore` needs a normal desktop boot
  (Terminal). `rustyos.poweroff_on_shell_exit=1` powers off when that shell
  exits.
- `rustyos.test=1` runs the app-sandbox self-test for all seven profiles plus
  `Desktop::run_self_test()` (15 checks) inside the non-root session, prints
  `RUSTYOS_APP_SANDBOX_SELFTEST`, `RUSTYOS_SELFTEST_*`, and `RUSTYOS_TEST_DONE`,
  then exits for poweroff. On ext4 test sessions it also seeds the hidden 0600
  private restore fixture that a later reset boot backs up for the restore
  self-test. `rustyos.test=broker-disconnect` exits the broker after frame 1,
  `rustyos.test=present-fail` rejects every presented frame, and
  `rustyos.test=present-fail-after-first` rejects frames after frame 1 (the VM
  test moves the pointer to trigger the second present), and
  `rustyos.test=present-fail-after-first-clock` uses the same broker rejection
  without input (the minute-rollover clock present triggers it); the session
  must exit with code 12 and PID 1 runs the shell self-test. `rustyos.test=restore` restores the local backup root as uid
  1000; `rustyos.test=restore-offdisk` restores `/mnt/backup/rustyos-backups`
  with `--offdisk` and checks the ext4 0600 private fixture on both paths.
- `rustyos.splash_ms=<ms>` sets the minimum splash hold (default 800 ms).
- `rustyos.persistence=off` forces the RAM-only `/home` even when a data disk
  is attached; `rustyos.display=fbdev` forces the `/dev/fb0` display fallback.
- `rustyos.install=1` validates that `/dev/vda` is a block device and either
  accepts an existing RustyOS MBR layout (`0x83` at LBA 2048) or writes an MBR
  only when the first sector is all zero and `BLKRRPART` succeeds; a foreign
  partition table is refused. It formats the Linux partition as ext4, logs
  `RUSTYOS_INSTALL device=/dev/vda partition=/dev/vda1 fs=ext4 status=ok`,
  runs `e2fsck`, and mounts ext4 with Unix permissions; later ext4 boots also
  run `e2fsck` before mount. If `e2fsck` fails, init does not mount ext4
  read-write: it logs `RUSTYOS_HOME_EXT4_SKIPPED ... action=no-rw-mount` and
  uses a RAM `/home` so an uncorrected filesystem is not modified. Boot
  `rustyos.recovery=1` to run manual `e2fsck` as root. `rustyos.recovery=1` loads persistence modules,
  prepares `/home`, logs `RUSTYOS_RECOVERY_READY mode=rescue`, and starts the
  root rescue shell with `/home` mounted. `rustyos.lock=0` skips the normal
  desktop lock screen. Create a blank target with
  `rustyos-image-builder data --layout ext4 --size-mib <n> --out <path>`.
- `rustyos.reset=1` copies `/home/rusty` to
  `/home/.rustyos-backups/reset-<uptime_ms>` on the prepared `/home`, mirrors
  it to `/mnt/backup/rustyos-backups` when mounted, prunes to
  `rustyos.backup_keep`, syncs, then removes home contents before seeding
  defaults; if the backup fails (including a read error) the reset is
  skipped and files stay in place. Run `rustyos-restore list` in Terminal to
  list local backups, `rustyos-restore --offdisk list` for the backup disk,
  and `rustyos-restore [--offdisk] latest|reset-<ms>|prune [n]|delete reset-<ms>`
  to manage them; `rustyos-init restore ...` is the same command. Prune and
  delete need root. Run restore in Terminal during a normal desktop boot,
  where `/home` is mounted; `rustyos.desktop=off` does not mount `/home`.
- `rustyos.backup_install=1` formats a blank `/dev/vdb` as ext4 (or reuses a
  RustyOS layout, refusing foreign tables), runs `e2fsck`, and mounts
  `/dev/vdb1` on `/mnt/backup`; an existing ext4 partition is never
  reformatted (`status=existing`), and `rustyos.install=1` has the same
  existing-ext4 skip. Backup trees are chowned to uid/gid 1000 on Unix so a
  uid 1000 restore can read private ext4 files; Landlock keeps backup roots
  read-only. An existing ext4 `/dev/vdb1` is mounted without the option. `rustyos.backup_keep=<n>` accepts 1..=100 (default 3).
  `rustyos.restore=<latest|reset-<ms>>` restores before the desktop, trying
  local then off-disk; `local:` and `offdisk:` force one root. A missing
  `/home/rusty/.rustyos-schema` (`version=2`) on a non-reset, non-restore boot
  with existing content triggers a pre-upgrade backup and
  `RUSTYOS_HOME_UPGRADE`; fresh/reset/restored boots stay on the fast
  `version=2 status=upgraded` marker path. Settings has a **Restore Latest
  Backup** button that runs `rustyos-restore latest` then `--offdisk latest`
  (`RUSTYOS_RESTORE_UI`), not clicked in QEMU.

Session exit codes `10` PowerOff, `11` Reboot, and `12` no display are logged
as `RUSTYOS_SESSION_EXIT code=...`; only a confirmed dialog action produces
10/11. Exit code `13` marks a failed self-test, which logs
`RUSTYOS_TEST_DONE uptime_ms=<ms> ok=false` before powering off; `ok=true` is
logged for a passing self-test. Exit code `14` marks a sandbox failure
(`RUSTYOS_SANDBOX_FAILED`) and also powers off, so the desktop session never
runs unsandboxed. If the session crashes, times out, or exits without a power
action, PID 1 starts the compatibility rescue shell (or the shell self-test
in test mode) instead of powering off silently. The session never regains
root.

## Privilege separation

The default desktop runs in a separate non-root session process under a
session-wide Landlock + seccomp kernel sandbox, with a lock screen, a uid 1001
display/input broker, and additive per-app Landlock profiles for helper file
operations:

- PID 1 remains root for boot-only work: mounts, module loading, `/home`
  preparation/seeding, splash presentation, and device permission changes.
- PID 1 makes `/tmp` mode `1777`, sets `/dev/dri/card0`,
  `/dev/dri/renderD128`, `/dev/fb0`, and `/dev/input/event*` to `root:rusty`
  mode `0660`, creates `/run/rustyos` (`0770`, `root:rusty`), and spawns the
  session with `uid(1000)`/`gid(1000)`. The session logs its effective UID
  from `/proc/self/status`.
- `/tmp/rustyos-session.ready` is written by the session after it constructs
  the desktop but before it uses the display channel. PID 1 waits out the
  splash hold, drops its framebuffer, spawns `/init --broker <w> <h>
  drm|fbdev` as uid 1001 gid 1000, waits for `/run/rustyos/broker.ready`,
  then writes `/tmp/rustyos-session.go`. The broker starts only after the
  supervisor releases the framebuffer.
- The broker applies Landlock limited to `/dev` and `/run/rustyos` plus the
  inherited seccomp denylist, probes `/proc/self/comm` and `unshare(0)`
  blocked and a home write blocked, opens the framebuffer and input devices,
  binds `/run/rustyos/display.sock` and `input.sock` (accepting only uid
  1000 via `SO_PEERCRED`), creates `/run/rustyos/frame.bin`, and writes
  `broker.ready`. On `FRAME <checksum> <w> <h>` it reads the full frame; on
  `FRAME <checksum> <w> <h> <x> <y> <w> <h>` it reads one changed rectangle.
  It verifies geometry and checksum, writes that full frame or region to both
  DRM page-flip buffers, and flushes; it forwards serialized input events on
  the input socket. Logs include `RUSTYOS_BROKER_SANDBOX`,
  `RUSTYOS_BROKER_ACCEPT`, `RUSTYOS_BROKER_FRAME ... sync=...`, and
  `RUSTYOS_BROKER_REAPED`.
- The session sets `PR_SET_NO_NEW_PRIVS`, enforces a Landlock filesystem
  policy (read/execute on `/`; read/write on `/run/rustyos` and `/dev/null`;
  read/write/execute plus create/remove/rename/truncate on `/home/rusty` and
  `/tmp`; **no broad `/dev` rule**; device-node creation and writes elsewhere
  denied), and installs a seccomp-bpf denylist (architecture check; `EPERM`
  for mount, module, reboot/kexec, ptrace/process-vm, keyring, bpf, perf,
  userfaultfd, io_uring, new mount API, namespace, and hostname/time
  syscalls; `ENOSYS` for `clone3`; `EPERM` for namespace flags on `clone`).
  The session logs `RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi=<n>
  no_new_privs=1 seccomp_mode=2 landlock_probe=blocked
  seccomp_probe=blocked`; if hardening or either probe fails it exits 14 and
  PID 1 powers off. It logs `RUSTYOS_DISPLAY_CLIENT broker=connected
  backend=... sync=... devices=<n>` after connecting.
- The lock screen loads `/home/.rustyos-auth` (salted iterated SHA-256,
  4096 rounds; fresh password `rusty`) and starts locked before
  `RUSTYOS_DESKTOP_READY` unless `rustyos.lock=0`. It hides the desktop and
  ignores pointer/shortcut input; wrong passwords log `RUSTYOS_LOCK_DENIED`,
  the correct password logs `RUSTYOS_LOCK_UNLOCKED`. System menu → **Lock
  Screen** re-locks. The password is never logged. This is a single-user UI
  gate; the hash file is readable by uid 1000 and is not a secure login
  service.
- `rustyos-init --app-sandbox <profile> <op>` supports `terminal`, `files`,
  `notes`, `settings`, `reminders`, `calculator`, `gallery`, `compat`, and
  `installed`. `compat` is a legacy alias for the Terminal Landlock rules and
  is not used by App Installer; neither `compat` nor `installed` is in the
  seven-profile boot self-test list. The static profiles accept only uid 1000, apply an
  additive Landlock layer over the session policy, keep `/dev/null` usable,
  deny raw `/dev` nodes by probe (`/dev/zero` blocked), write
  `/tmp/rustyos-app-sandbox.status`, and run the command or native op
  (`--list`, `--read`, `--mkdir`, `--write`, `--rename`, `--write-bytes`).
  Terminal may write `/home/rusty` and `/tmp` and read both backup roots;
  Files only `/home/rusty`; Notes only `Documents`/`Projects`; Settings and
  Reminders only `.config/rustyos`; Calculator and Gallery are read-only.
  `--read` returns up to 4 MiB of raw bytes (Notes uses it for text and
  Preview for PNG files); `--write-bytes` accepts at most 16 MiB of binary
  data and is used for PNG screenshots.
- `--app-sandbox installed <app-id> <program> ...` is the installed-app
  profile. It reads the manifest and approvals before restricting itself,
  creates `/tmp/rustyos-apps/<id>/{home,tmp}` (and, for Wine, the prefix and
  `/tmp/.wine-1000/server-<dev>-<ino>` when needed), then applies
  `harden_installed_app`: read-only app root and manifest, read-only system
  tools and `/etc`, `/proc`, `/sys`, writable only `Applications/<id>/files`,
  `/tmp/rustyos-apps/<id>`, the Wine prefix, and the app's own Wine server
  directory `/tmp/.wine-1000/server-<dev>-<ino>`, `/dev/null` read/write
  only, and each approved file read-only. Wine also gets directory creation
  on `/tmp` (no file read/write) and can list names in the shared base,
  because Wine 11 hard-codes `/tmp/.wine-<uid>` for wineserver sockets and
  locks. On Landlock ABI 9+ the installed-app ruleset also handles
  `RESOLVE_UNIX`, granted only by the app's writable directory rules, so
  pathname Unix socket connections to broker sockets or other Wine server
  directories are denied. Every installed app stacks a
  seccomp filter denying signal syscalls (including same-process signals) and
  `chmod`/`chown`/`utime`/xattr metadata syscalls. Native apps also deny all
  sockets; Wine and other adapters allow only AF_UNIX sockets. The helper
  probes `/dev/zero`, a home-root write, `kill`/`tgkill`, and
  `fchmodat`/`fchmodat2`/`utimensat` under the live filter (all blocked),
  writes status
  `app=<id> profile=installed ... seccomp=<strict|socket-unix> signals=blocked
  metadata=blocked ...`, and execs the app with `HOME`/`TMPDIR` inside the
  private temp folder. The QEMU `Wine-Api-Probe.exe` check shows that under
  this stricter Wine filter `SetFileTime` returns `filetime=fail:err=5` and
  `SetFileAttributesW` returns `attr=fail:err=5` (`ERROR_ACCESS_DENIED`),
  while `CreateProcessW` and `TerminateProcess` stop a live child
  (`signal=terminate-ok:pre=258:wait=0:exit=7`); no syscall was relaxed. The app
  runs in its own process, not inside the shell process. Parent/self-test logs
  use `RUSTYOS_APP_SANDBOX` and `RUSTYOS_APP_SANDBOX_SELFTEST ... profiles=7`.
  Files listing, reads, folder and file creation, renames, Trash moves, and
  screenshot writes, Notes save, Settings save, and Reminders save go through
  the static helpers; Calculator/Gallery profiles are only exercised by the
  self-test because those apps do no file I/O.
- Still missing: mount namespaces, separate app users, multi-user session
  manager, and service supervision. Installed apps have separate processes
  and per-app Landlock/seccomp policies but run as uid 1000; the shell, app
  UI, static helpers, and installed apps share uid 1000. The broker
  shares gid 1000 and `root:rusty` `0660` device DAC access; the session
  blocks raw device opens with Landlock, not device ownership, and the frame
  channel is a checksummed frame-file copy (full frames or damage rectangles).
  `rustyos.desktop=off` is a
  root rescue shell; `rustyos.recovery=1` is a root rescue shell with `/home`
  mounted.

## Display path

`crates/framebuffer` is the marked display FFI crate. `Framebuffer::open_default`
tries DRM/KMS first and falls back to `/dev/fb0`:

- **DRM/KMS** (`open_drm_path("/dev/dri/card0")`, used by the broker):
  - Opens the card node and queries `DRM_IOCTL_MODE_GETRESOURCES`.
  - Gets connectors/encoders/modes with `GETCONNECTOR`/`GETENCODER`; picks a
    connected connector (preferred mode, else first usable mode) and its CRTC
    (or a free CRTC allowed by `possible_crtcs`).
  - Creates two 32-bit XRGB8888 dumb buffers (`CREATE_DUMB`), maps them
    (`MAP_DUMB` + `mmap`), registers both (`ADDFB2`), and starts scanout with
    `SETCRTC` on buffer 0; the CPU draws into the back buffer.
  - `Framebuffer::flush` submits `DRM_IOCTL_MODE_PAGE_FLIP` with
    `DRM_MODE_PAGE_FLIP_EVENT` and a sequence cookie, then polls/reads the
    card node for up to 250 ms for the matching `DRM_EVENT_FLIP_COMPLETE`
    vblank event (`drm_event_vblank.user_data` at byte offset 8 of the event).
    On success the buffers swap. If the flip ioctl fails or the event times
    out, `flush` falls back to `SETCRTC` plus a full-screen `DIRTYFB` clip and
    records `sync=dirtyfb`. `sync_mode()` reports `page-flip`, `dirtyfb`, or
    `fbdev`; broker frame logs include the current sync mode.
  - The UAPI structures and ioctl request numbers match Linux UAPI
    (`drm.h`/`drm_mode.h`); the wrapper encodes `_IOWR('d', nr, type)` from
    each structure's size. QEMU logs `RUSTYOS_DISPLAY_CLIENT broker=connected
    backend=drm sync=page-flip` and `RUSTYOS_BROKER_FRAME frames=1 ...
    sync=page-flip`.
- **fbdev fallback** (`open_path("/dev/fb0")`): handles 16, 24, and 32 bpp
  layouts via the kernel's channel bitfields and `msync` on flush. It is used
  when DRM setup fails, or when `rustyos.display=fbdev` is set. Final smoke
  and default self-test runs exercised DRM page flips; the automated fallback
  self-test mode verified `backend=fbdev sync=fbdev`.

Presentation is still a **software renderer** (`glass-render` CPU RGBA2D
canvas); the DRM backend only provides scanout of the dumb buffers and full
frame copies pass through the broker's shared frame file. There is no
Wayland server, GPU shader pipeline, backdrop blur/refraction, XWayland,
zero-copy buffer sharing, or damage tracking. DRM page flips wait for vblank
completion events with a 250 ms timeout and `dirtyfb` fallback, verified on
QEMU virtio-gpu, standard VGA (bochs), Cirrus, and QXL under TCG, and on
VirtualBox 7.2.24 with VMSVGA and VBoxSVGA under legacy BIOS and UEFI,
including BIOS runs with 16 MB VRAM and 3D acceleration on. The DRM
simple-framebuffer (`simpledrm`), VirtualBox (`vboxvideo`, `vmwgfx`), VMware
(`vmwgfx`), and Hyper-V (`hyperv_drm`) driver modules are included
automatically. VirtualBox VMSVGA (1280x800) and VBoxSVGA (1024x768) both
reached the lock screen and unlocked desktop; VMware, Hyper-V, and generic
UEFI framebuffer paths were not available on this host for testing.

## Input path

- **`crates/linux-input`** (`rustyos-linux-input`): marked hardware FFI
  boundary. Opens `/dev/input/event*`, reads `input_event` records, reads
  absolute axis ranges with `EVIOCGABS`, and exposes safe decoding helpers.
  Every `unsafe` block has a `// SAFETY:` comment.
- **`crates/init/src/input.rs`**: `InputHub` scans `/dev/input/event*` inside
  the uid 1001 broker, classifies devices as keyboard, tablet (absolute axes),
  or mouse (relative axes) from `EVIOCGABS` axis ranges plus device-name hints,
  and spawns one reader thread per device. The broker forwards serialized
  events over `/run/rustyos/input.sock` to the session's `InputClient`. A US keymap converts
  keycodes to characters/modifiers (Ctrl, Shift, Alt). Tablet absolute
  coordinates are normalized to `0..1`; relative mouse motion is accumulated
  and clamped. Wheel, left/right buttons, and key presses are sent as
  `DesktopInput` values (key releases update modifier state only). Alt-held
  keys are dropped except Backspace, Enter, and Tab; Tab with Alt is delivered
  so the shell can switch windows. When no devices exist, boot logs extra
  diagnostics (`RUSTYOS_INPUT_DIAG*`).
- **`crates/shell`**: `Desktop::handle_input` updates overlays, windows, apps,
  and settings; returns `Option<DesktopAction>` only after the user confirms
  Restart or Shut Down in the dialog.

The smoke test uses QMP `input-send-event` (absolute pointer and buttons) and
`send-key` (US qcodes) so the guest receives real emulated device events; the
VM reports four devices: AT keyboard, QEMU Virtio Keyboard, QEMU Virtio
Tablet, and a PS/2 mouse.

## Home directory and persistence

`crates/init` prepares `/home` during the splash stage in the PID 1
supervisor:

- **Disk mode** (`/dev/vda1` present, or legacy `/dev/vda` superfloppy,
  persistence not off): the repository seed is a deterministic 64 MiB
  MBR-partitioned FAT16 image generated by `rustyos-image-builder data`
  (`src/fat.rs`). The MBR has one partition entry of type `0x0E` at LBA 2048;
  the FAT16 BPB has 2048 hidden sectors. On the 64 MiB seed the partition
  spans LBA 2048..131072 with 32,184 clusters, 126 FAT sectors, and 4
  sectors per cluster. `--size-mib` accepts 8..=1024 MiB with dynamic
  geometry; output is deterministic for a given size, and
  `rustyos-image-builder check --image <path>` validates an image read-only.
  Init mounts `/dev/vda1` on `/home` with
  `uid=1000,gid=1000,umask=022,shortname=mixed,iocharset=utf8` and logs
  `RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat`; legacy superfloppy
  images use `/dev/vda`. `image/build-iso.sh` creates the data image only
  when it is absent, so ordinary builds do not overwrite existing user data;
  the `data` subcommand itself writes the requested output path. The smoke
  and boot-mode scripts always work on temporary copies.
- **RAM fallback** (no disk or `rustyos.persistence=off`): init mounts tmpfs
  on `/home` and logs   `RUSTYOS_HOME mode=ram`. The smoke and DRM self-test
  runs used the data disk; the automated fallback self-test mode verified
  `RUSTYOS_HOME mode=ram device=tmpfs fs=tmpfs` and 15/15 checks.
- **Reset**: `rustyos.reset=1` first copies `/home/rusty` to
  `/home/.rustyos-backups/reset-<uptime_ms>`, syncs the filesystem, and logs
  `RUSTYOS_HOME_BACKUP path=... files=<n> bytes=<n>`. If the copy fails
  (including a read error), the reset is skipped, files stay in place, and it
  logs `RUSTYOS_HOME_RESET removed=0 backup=skipped`. On success it removes
  `/home/rusty` contents before seeding defaults and logs
  `RUSTYOS_HOME_RESET removed=<n> backup=<path|none> path=/home/rusty`. The
  Settings **Reset Appearance** button separately restores default appearance
  values and rewrites `settings.toml`.
- **Restore command**: `/bin/rustyos-restore` is a symlink to `../init`; the
  init binary dispatches on that name or on `rustyos-init restore`. `list`
  prints `reset-<ms> files=<n> bytes=<n> path=<path>`; no argument or
  `latest` picks the most recently modified valid backup (name tie-break).
  Explicit targets must be a `reset-<digits>[-<digits>]` directory under
  `/home/.rustyos-backups` (or a full path inside it); traversal, symlinks,
  non-directories, missing/empty backups, and missing home fail without
  touching `/home/rusty`. Restore stages the backup in a private `0700`
  directory under `/tmp`, copies current `/home/rusty` to a second `/tmp`
  rollback directory, removes home contents, copies the staged tree in,
  restores the rollback copy if any remove/copy fails, removes both temporary
  directories, and syncs. `rustyos-restore list` is also verified in QEMU
  inside Terminal through the Terminal app-sandbox helper. It logs `RUSTYOS_HOME_RESTORE backup=<path>
  path=/home/rusty files=<n> bytes=<n> removed=<n> uptime_ms=<ms>` and prints
  a summary; errors print `RUSTYOS_HOME_RESTORE_FAILED error="..."` and exit
  nonzero. The command refuses to run outside RustyOS (it requires
  `/etc/rustyos-release`). Because it reads the backups and writes only
  `/home/rusty` and `/tmp`, the non-root sandboxed session runs it without a
  policy change; the session cannot write the backup directory itself.
- Init seeds `/home/rusty` with `Documents`, `Projects`, `Music`, `Pictures`,
  `Downloads`, welcome notes, default settings, and the demo packages
  `Downloads/Hello-RustyOS-1.0-linux.tar.gz`,
  `Downloads/Hello-RustyOS-XZ-1.0-linux.deb`,
  `Downloads/Hello-RustyOS-ZSTD-1.0-linux.deb`,
  `Downloads/Hello-RustyOS-RPM-1.0-1.x86_64.rpm`,
  `Downloads/Hello-RustyOS-Alpine-1.0-r0.apk`, and
  `Downloads/Hello-Windows.exe`, plus test-only fixtures under
  `Documents/.rustyos-test/` (`bad-appimage.appimage`, `Sleep-Windows.exe`,
  `Wine-Api-Probe.exe`, `Test-Darwin.dmg`, `HelloDroid.apk`, `Test-MSI.msi`,
  and the generated `SandboxProbe-1.0-linux.tar.gz`), only when files are
  missing, so a
  populated data disk keeps user changes. The tar.gz demo
  package is generated at runtime by `compat::welcome_package()` (shell app
  `usr/bin/hello-rustyos` plus a `.desktop` entry); the xz and zstd Debian
  samples, the RPM and Alpine `.apk` samples, the Windows `.exe`, and the
  test-only fixtures are embedded fixtures. Init recursively sets tmpfs
  ownership to `1000:1000` (disk ownership comes from the vfat mount options).
- Settings and notes are written immediately to `/home/rusty`. The smoke test
  checks that `hello vm notes` and `light-glass` appear on the raw data disk,
  then reboots a second VM with the same disk and verifies restored
  `theme=light-glass accent=blue wallpaper=orchid reduce_transparency=true`.

The **ext4 install path** (ADR 0011) adds journaling, Unix permissions, and
`e2fsck -p` (with `-y` fallback) before ext4 mounts. `rustyos.install=1`
formats `/dev/vda1` from a blank MBR target, and `rustyos.recovery=1` starts
a root rescue shell with `/home` mounted. ADR 0012 adds an optional plain ext4
backup disk on `/dev/vdb1` mounted at `/mnt/backup`
(`rustyos.backup_install=1`, mirror, retention prune), root-only backup
delete/prune, boot-time restore (`rustyos.restore=...`), Settings **Restore
Latest Backup**, and a `/home/rusty/.rustyos-schema` `version=2` marker with
pre-upgrade backup. Still open: encryption/key management, a full
bootloader/partition installer, restore UI click coverage, merge restore, and
real migrations; the lock password file, both filesystems, and the backup
file remain unencrypted. The boot-mode script verifies 21 cases: reset-on-disk
and prune, restore as uid 1000 under the session sandbox, ext4 install/ext4
reboot with fsck, recovery shell, crash/timeout fallback, splash hold timing,
legacy `/dev/vda` superfloppy, off-disk install/mirror/prune, off-disk boot
restore from a fresh home disk, and `desktop=off`. Unit tests cover FAT16
geometry across 8..=1024 MiB, ext4 target MBR/partition layout,
build/verify images through 128 MiB, backup mirror/prune/delete, boot-restore
parsing, schema logic, lock/auth parsing and input blocking, per-app
Landlock rules, window lifecycle stress, 150-file Files listing, and fixed
menu-bar icon positions.

## Desktop shell and built-in apps

`crates/shell` (`#![forbid(unsafe_code)]`) owns all desktop state and runs in
the non-root session process:

- **Window manager**: floating windows with 52 px toolbar, close/minimize/
  zoom controls, title-bar drag, bottom-right resize grip, app menu with
  Minimize, Zoom, Tile Left, Tile Right, Close Window. New windows cascade
  inside the workspace above the Dock. Windows are stored back-to-front, so
  Alt+Tab focuses the previously focused non-minimized window below the
  focused one and Shift+Alt+Tab moves the other way (wrapping), logging
  `RUSTYOS_WINDOW_SWITCH app=<id>`; init delivers `Key::Tab` while Alt is held.
- **Chrome**: menu bar (RustyOS system menu, focused app menu, Launcher search,
  Control Center, clock), Dock (Files, Terminal, Notes, Calculator, Clock,
  Preview, Settings, Gallery, Calendar, Activity Monitor, App Installer,
  Reminders, Trash; hover labels, running indicators), desktop icons (Home,
  Documents, Trash).
- **Overlays**: system menu (About, Settings, Gallery, Restart, Shut Down),
  app menu, Launcher with substring app filter and a 4-column tile grid (three
  rows for twelve apps), Control
  Center (theme, accent, Reduce Transparency, Gallery/Settings shortcuts,
  **Take Screenshot**), About dialog, and a confirmation dialog for
  Restart/Shut Down.
- **Built-in apps**:
  - **Files**: home/Documents/root navigation, folder creation, row selection,
    **New File** and **Rename** with an inline name prompt, **Move to Trash**
    (unique names under `/home/rusty/.local/share/Trash/files`), text-file
    opening into Notes, and `.png` opening into Preview through
    `app_sandbox::read_bytes("files", ..)` (4 MiB cap).
  - **Terminal**: checks its effective UID from `/proc/self/status`. In the
    default non-root session it runs commands through
    `/init --app-sandbox terminal /bin/busybox sh -c <cmd>` as `rusty` when
    `/init` exists (host previews fall back to plain `sh`); `su -s /bin/sh
    rusty -c ...` remains only as a privileged fallback. Prompt is
    `rusty@rustyos:<cwd> $`; `/etc/passwd` defines `rusty` uid/gid 1000 with
    an empty password in `/etc/shadow`, `root` is locked. Logs record
    `RUSTYOS_TERMINAL_EXEC user=rusty mode=direct` (or `mode=su` for the
    privileged fallback), `RUSTYOS_APP_SANDBOX app=terminal ...`, and
    `RUSTYOS_TERMINAL_EXIT code=...`. Ctrl+C cancels the input line, Ctrl+L
    clears; Up/Down recall command history and restore the unsent draft.
    Terminal inherits the session Landlock + seccomp policy and adds its
    stricter per-app Landlock layer.
  - **Notes**: editable text buffer, Save button and Ctrl+S; Ctrl+A selects
    all; Ctrl+C/Ctrl+X/Ctrl+V copy, cut, and paste through the in-session
    clipboard. New notes save to `/home/rusty/Documents/Untitled.txt`; opened
    files save back to their path.
  - **Calculator**: keyboard and button input with a safe expression parser and
    formatted results. A history side panel keeps up to 30 results newest
    first and shows six rows at a time; the mouse wheel scrolls older and
    newer entries (a footer shows the visible range), clicking a row recalls
    that result, **Clear** empties the list, and AC keeps it. Recall and
    clear markers are logged once per action; = on a fresh result is a no-op.
    It logs `RUSTYOS_CALC_EVAL expr=... result=...`,
    `RUSTYOS_CALC_HISTORY_RECALL index=... value=... count=...`, and
    `RUSTYOS_CALC_HISTORY_CLEARED`.
  - **Clock**: UTC session time and date, a stopwatch (Start/Pause, Reset,
    shows MM:SS or H:MM:SS), and a 1–60 minute timer (default 5, −1/+1 minute,
    Start/Pause, Reset, `Time's up!` at zero). While a stopwatch or timer
    runs, `Desktop::next_tick_ms()` returns 250 ms and the session calls
    `Desktop::tick_live()`; the window layer is redrawn only when the
    displayed second or finished state changes. Markers:
    `RUSTYOS_CLOCK_STOPWATCH state=...`, `RUSTYOS_CLOCK_TIMER ...`, and
    `RUSTYOS_CLOCK_TIMER_DONE` at zero.
  - **Preview**: dark PNG viewer showing the file name, image size, and zoom
    controls (**−**, **Fit**, **+**; steps Fit, 50%, 100%, 200%; + from Fit
    goes to 100%, − stops at Fit). Files opens `.png` entries in Preview and
    reuses the single Preview window; broken or oversized PNGs leave the Files
    status line with an error. It logs `RUSTYOS_PREVIEW_OPEN path=... width=...
    height=... zoom=fit` and `RUSTYOS_PREVIEW_ZOOM zoom=fit|50|100|200`. The
    decoder rejects PNGs over 4096 px per side, over 8,000,000 pixels, or over
    4 MiB, and accepts 8-bit RGBA, RGB, grayscale, and grayscale-alpha PNGs.
  - **System Settings**: six tabbed pages: **Appearance** (Dark Glass, Light
    Glass, Classic; eight accents; four wallpapers; Reduce Transparency),
    **Desktop** (show desktop icons, show Dock, show hidden files in Files),
    **Display** (Low/Medium/High software brightness and Night Light), 
    **Accessibility** (Reduce Motion, Increase Contrast, Larger Pointer),
    **Date & Time** (24-hour clock, show date in the menu bar), and **System**
    (About, Reset All Settings). **Reset Appearance** resets only theme,
    accent, transparency, and wallpaper; **Reset All Settings** restores all
    defaults; both write settings immediately. Live apply; saves to
    `/home/rusty/.config/rustyos/settings.toml`. The session clock uses UTC
    and reformats immediately when Date & Time options change.
  - **Wallpaper Gallery**: Aurora, Dune, Tide, Orchid — original procedural
    wallpapers shared by the desktop background and thumbnails.
  - **Calendar**: month grid computed from the UTC session clock with
    previous/next arrows, Today, clickable days, and a selected-day panel.
  - **Activity Monitor**: reads `/proc/stat`, `/proc/meminfo`, `/proc/loadavg`,
    `/proc/uptime`, and `/proc/<pid>/stat` for CPU busy percentage, memory,
    load average, uptime, and process count/resident memory, with Refresh.
  - **Reminders**: input field, Add button, and checklist. Enter or Add saves
    a task, clicking a task toggles it done, and the x control deletes it.
    Tasks load and save through `/init --app-sandbox reminders` as `[ ]` and
    `[x]` lines in `/home/rusty/.config/rustyos/reminders.txt`; the header
    shows open/done counts and the footer shows save status. It logs
    `RUSTYOS_REMINDER_ADDED`, `RUSTYOS_REMINDER_TOGGLED`, and
    `RUSTYOS_REMINDER_DELETED` markers.
  - **App Installer**: tabs **Available**, **Installed**, and **Runtimes**.
    Available scans `~/Downloads`, `~/Desktop`, and home for package files,
    shows format/size/runtime/notes, and installs on **Install**. Installed
    lists apps and shows entry, runtime, and output; **Run** launches the
    selected app and captures stdout/stderr; **Remove** needs two clicks to
    confirm. Runtimes lists Linux built-in and Windows (Wine) as Ready and
    Darling and Android (Waydroid/ADB) as Missing with the expected plug-in
    path. The state machine lives in `apps.rs` and the hit rectangles in
    `layout.rs` (`installer_layout`).
- **Screenshot**: Control Center closes overlays, composes the clean desktop,
  encodes a PNG, and writes `Pictures/Screenshot-<unix>.png` through the files
  helper (`RUSTYOS_SCREENSHOT_SAVED path=...`). The capture has no overlays or
  pointer.
- **Themes and accessibility**: `design-tokens` supplies palette, glass
  materials, radius/shadow/motion/type tokens, light/dark appearance, Classic
  flat fallback, and Reduce Transparency fallback (opaque surfaces, no blur).
  Increase Contrast forces opaque surfaces with stronger text and separators;
  Reduce Motion disables pointer press scaling and snaps window, Dock, and
  popover motion to the settled state; Larger Pointer draws a larger cursor.
  Brightness and Night Light draw overlays over the composed frame, including
  the lock screen, without a GPU.
- **macOS-style motion and chrome**: Windows use rounded corners, centered
  titles, and traffic-light controls that are colored on the focused window
  and gray on inactive windows. New and restored windows pop in with a short
  spring scale and fade; zoom and tile scale a frozen window layer to the new
  rectangle; close and minimize leave a short shrinking ghost (minimize moves
  toward the Dock icon). Dock icons magnify smoothly on hover and bounce twice
  when an app opens. Menus, Control Center, the Launcher, About, and confirm
  dialogs scale and fade in from their anchor. The init loop wakes on a 16 ms
  timer only while `Desktop::is_animating()` is true and passes elapsed wall
  time to `Desktop::tick_animations()`; while the Clock stopwatch or timer
  runs it wakes every 250 ms and calls `Desktop::tick_live()`. Reduce Motion,
  the lock screen, and settings reloads settle active motion.
- **App styling**: Calculator uses a dark body, right-aligned display, and
  circular keys with orange operators; Files uses a segmented location group,
  a rounded path field, and full-accent selected rows; Notes shows a yellow
  note marker and faint ruled lines; Settings uses a segmented page control.
  Hit rectangles stay in `layout.rs`, so input, tests, and previews keep the
  same geometry.
- **App Installer and compatibility engine**: `crates/shell/src/compat.rs`
  (`mod formats`, `mod archive`) installs packages into
  `/home/rusty/Applications/<id>/` with `rustyos-app.conf` and a `files/`
  payload; the atomic install stages into `.tmp-*` and replaces an existing
  app directory only after success. Supported installable formats:
  - **Native Linux**: x86-64 static ELF, shell scripts with a present
    interpreter, `.deb` (ar + control + tar payload), `.rpm` (lead/header +
    cpio payload, big-endian header fields), Alpine `.apk` (concatenated gzip
    members: signature, control `.PKGINFO`, and data; dot-prefixed package
    metadata skipped), `.tar`, and `.tar.gz`. AppImage is detected and
    rejected (needs SquashFS/FUSE); unknown files are rejected. Compression
    support: `.deb` payloads gzip, xz, zstd (`.zst`/`.zstd`), and uncompressed;
    RPM payloads gzip, xz, zstd, and uncompressed; bzip2 and lzma payloads are
    rejected with a clear error. Native preflight rejects non-x86-64 ELF,
    dynamic ELF when the `PT_INTERP` linker is not present (the initramfs has
    no glibc loader, only the musl loader and libraries used by its e2fsprogs
    tools), and scripts whose interpreter is missing. Extraction finds a
    `.desktop` entry or runnable in `usr/bin`, `usr/local/bin`, `bin`,
    `usr/sbin`, `sbin` (or uses the archive/package name for a single ELF)
    and strips `.desktop` field codes. Maintainer scripts and package
    dependency resolution are not run. Package signatures and distro
    checksums are not verified; `.deb`, `.rpm`, and Alpine `.apk` probes and
    installed manifests include the note `Package signatures are not
    verified.` Gzip and zstd decode in Rust (`flate2`
    and `ruzstd`; zstd output is capped at 128 MiB); xz uses the bundled
    Alpine 3.25 `xz` 5.8.5 tool and `liblzma` in the initramfs (candidates
    `/usr/bin/xz`, `/bin/xz`, `/bin/busybox xz`, then `xz` on `PATH`, with a
    clear error if none is available; output is capped at 128 MiB with the
    `xz` child killed when the limit is reached; host previews without `xz`
    cannot install xz payloads). The QEMU smoke test installs, runs, and
    removes the seeded xz and zstd Debian packages, the Alpine `.apk`, and the
    zstd-payload RPM through the UI and the CLI; the gzip-payload RPM path is
    covered by host unit tests.
  - **Windows `.exe`/`.msi`**: PE header (machine/subsystem; x86-64 only,
    32-bit images are rejected at install and launch) or OLE/MSI signature
    checked, payload staged, backend `wine`. Nine Wine assets (Wine 11.21 plus
    eight shared-library APKs from Alpine v3.25) supply a bundled 64-bit
    runtime: `/usr/bin/wine`, `/usr/bin/wineserver`, `/usr/lib/wine/`
    `x86_64-unix` loader modules, `x86_64-windows` builtins, and
    `/usr/share/wine/` data files; `i386-windows` builtins and 12 optional
    Unix modules are skipped. Launch picks a Wine executable from
    `~/.local/share/rustyos/runtimes/wine/bin/{wine,wine64}` or system paths
    (`/usr/local/bin`, `/usr/bin`, `/bin`, `/opt/wine/bin`, including the
    bundled `/usr/bin/wine`), sets
    `WINEPREFIX=/tmp/rustyos-wine/<app-id>`, `WINEDEBUG=-all`,
    `WINEDLLOVERRIDES="mscoree,mshtml=;explorer.exe=d"`, `WINEARCH=win64`,
    an empty `DISPLAY`, and `PATH` including `/usr/bin`, then runs
    `wine <payload>` for `.exe` payloads; `.msi` launch is disabled. The prefix lives in
    `/tmp` tmpfs because the 64 MiB `/home` disk is too small (~238 MB for a
    prefix); it is recreated each boot and deleted with the app. FreeType,
    X11 display support, and 32-bit Windows components are not bundled, so
    Wine may print font-library warnings and GUI apps cannot open windows.
    QEMU smoke verifies console `.exe` launch, install/stage/remove of the
    MSI stub, the disabled MSI launch error (CLI exit 1), and the 120 s Wine
    timeout. MSI launch (`wine msiexec /i`) is disabled: the stub launch
    ended the desktop session during testing, and no real MSI payload is
    available (see Automated verification).
  - **macOS `.dmg`**: UDIF `koly` trailer validated (magic, version 1–4,
    512-byte header, data-fork/map offset ordering; the UDIF checksum is not
    verified), payload staged, backend `darling`. Launch requires
    `~/.local/share/rustyos/runtimes/darling/bin/darling` or a system path and
    invokes it with the staged payload path.
  - **Android `.apk`**: ZIP central directory and binary
    `AndroidManifest.xml` (string pool, resource map, elements, attributes)
    parsed for package, version, label, and permissions (plain label strings;
    `@string/...` references fall back to the file name); APK staged, backend
    `android`. Launch requires `waydroid` or `adb` at
    `~/.local/share/rustyos/runtimes/android/bin/` or a system path, runs
    `waydroid app install <apk>` + `app launch <package>`, or
    `adb install -r <apk>` + `adb shell monkey -p <package> -c
    android.intent.category.LAUNCHER 1`.
  - Linux and Windows (bundled Wine) report Ready; Darling and Android are not
    bundled, so macOS and Android apps stage and show a clear Missing-runtime
    error until a runtime is added. The manifest records `id`, `name`,
    `version`, `format`, `backend`, source name/SHA-256, timestamp, `exec`,
    `package`, args, notes, and `allow=` approved read-only home files;
    manifest reads re-validate paths and approvals. `rustyos-run approve`
    stores a regular home file outside `Applications` (canonicalized,
    relative to home) and `rustyos-run revoke` removes it; approvals reset on
    reinstall. Removal deletes the app directory, the `/tmp/rustyos-wine/<id>`
    prefix, and `/tmp/rustyos-apps/<id>` after the UI confirmation.
  - Launch sets `PATH` including the payload's bin dirs and `TERM=dumb`, runs
    in the payload `files/` directory, and on RustyOS goes through
    `/init --app-sandbox installed <app-id> <program> ...` (host previews
    spawn directly). Inside the guest the launcher sets `HOME` and `TMPDIR`
    inside `/tmp/rustyos-apps/<id>`, and the helper applies the installed-app
    Landlock and seccomp policy before exec. Output and exit status are
    captured with a 12-second timeout for native launches and 120 seconds for
    Wine launches, with a 64 KiB output cap; on timeout the direct child is
    killed, and waiting for its output pipes stops after a short grace period
    if a helper process keeps them open. Run and Install are synchronous UI
    calls, so the desktop pauses for the launch (up to 120 seconds for Wine).
    Explicit bounds:
    96 MiB package, 128 MiB extraction, 4,096 files, and 8,192 total archive
    entries; absolute paths, `..`, and relative symlinks escaping the payload
    are rejected, and absolute symlinks are skipped. The install stages in
    `.tmp-*`, moves an existing install to `.old-*` before the final rename,
    and restores it if the rename fails.
  - CLI: `/bin/rustyos-run` and `/bin/rustyos-init` are symlinks to `../init`;
    `main.rs` dispatches on the `rustyos-run` program name or `compat` as the
    first argument to `run_compat_cli` (`list`, `scan`, `info`, `install`,
    `run`, `remove`, `approve`, `revoke`, `runtimes`, `help`). The App
    Installer UI logs `RUSTYOS_INSTALLER action=install ... ok=...`,
    `RUSTYOS_INSTALLER_RUN ... exit=... ok=... output=...`, and
    `RUSTYOS_INSTALLER_REMOVE id=... ok=...`; after a UI run it logs the
    helper status as `RUSTYOS_APP_SANDBOX app=<id> profile=installed ...`.
- **Self-test**: `Desktop::run_self_test()` runs 15 checks inside the session:
  Terminal command, Notes save, Calculator `6*7` with history, Settings light
  theme, Reset Appearance defaults, Gallery wallpaper, Files listing, Files
  create/rename/Trash flow, Calendar month navigation, Activity Monitor
  refresh (live `/proc` sample on Linux), Reminders add/complete save,
  screenshot PNG save, Clock stopwatch/timer, Preview open/zoom, and
  non-empty frame composition.

### Rendering and caching

`glass-render` is a CPU RGBA canvas supporting SDF rounded rectangles,
gradients, soft two-layer shadows, specular borders, circles, lines, arcs,
alpha-preserving layers, layer blit, scaled/alpha layer blit with bilinear
sampling, PNG I/O, and a fast 64-bit word-at-a-time checksum. Rounded fills
and shadows use fast flat-interior paths, and `blit_layer` uses tight row
loops with an opaque fast path.
`Renderer` loads the bundled Inter Regular/Medium/SemiBold fonts once.

The desktop keeps cached canvases: an opaque wallpaper + desktop icons
background, a menu bar layer, a Dock layer for each settled hover state, one
transparent layer per window, and cached window chrome (base and overlay)
that is reused while app content changes or a window moves by integer pixels.
During Dock animation the Dock layer is redrawn per frame and not cached; a
zoom or tile animation keeps the old window layer as a frozen snapshot and
scales it to the interpolated rectangle, then rebuilds the window layer once
when the motion settles. It also caches the composed desktop without the cursor. `Desktop::frame_with_damage()`
rebuilds only dirty layers, recomposites the cached layers when content
changes, and on pointer-only frames restores only the old cursor rectangle
and draws the new cursor. `DisplayClient` sends only the changed rectangle on
`FRAME`; the broker blits that region to both DRM page-flip buffers so either
buffer can be scanned out after the next flip. `rustyos-init::present` times
frame composition (render), frame-file copy + broker round trip (present), and
logs `RUSTYOS_FRAME_PRESENTED` for frames 1, 2, and every 60th frame. In
VirtualBox 7.2.24 VMSVGA (BIOS, 64 MB VRAM, 3D off) the same display check
measured frame 1 at 8.10 ms render / 61.71 ms present and frame 2 at 8.16 ms
render / 6.99 ms present; the previous build measured 46.71 / 120.75 ms and
46.04 / 48.03 ms. On the Windows host, a probe of three open windows measured
0.02 ms to render a pointer-only frame with a 37x44 px damage rectangle, and
typing render + checksum fell from 53.6 ms to about 10 ms.

### Idle behaviour and shutdown

There is no continuous polling loop. On every loop iteration the session
recomputes the timeout: 16 ms while `Desktop::is_animating()` is true (window
open/restore, zoom/tile, close/minimize ghost, Dock hover or launch bounce, or
an overlay appear), 250 ms while `Desktop::next_tick_ms()` reports a running
Clock stopwatch or timer, and otherwise the duration until the next minute
boundary. Input wakes it immediately. Each iteration calls
`Desktop::tick_live()`, which advances the Clock and marks the window dirty
only when the displayed second or finished state changes; a timeout also
updates the clock text. Animation advances by the elapsed wall time, clamped
so emulated frames still show intermediate motion. Once motion settles and no
Clock is running, the loop returns to the minute timeout. In the
2026-12-27 VM smoke run, QEMU CPU time increased by 109 ms over a 4 s idle
sample on the lock screen (earlier runs measured +63 to +359 ms).

Restart and Shut Down do not act on the menu click: they open a modal
confirmation dialog. Only the dialog's confirm button returns
`DesktopAction::Reboot` or `DesktopAction::PowerOff`, which the session turns
into exit code 11 or 10. PID 1 logs `RUSTYOS_SESSION_EXIT`, calls
`rustyos-sys::sync_filesystems` (wrapping `sync(2)`), and invokes BusyBox
`reboot -f` / `poweroff -f`. The smoke test verifies that the VM powers down
with QEMU exit code 0 only after the desktop confirm button click.

## Kernel-facing FFI boundaries

- **`crates/sys`** (`rustyos-sys`): marked FFI boundary with `#![allow(unsafe_code)]`
  and `#![deny(unsafe_op_in_unsafe_fn)]`. Wraps `mount(2)`, `sethostname(2)`,
  `finit_module(2)`, `sync(2)`, the Landlock ruleset/rule/restrict syscalls,
  `prctl(PR_SET_NO_NEW_PRIVS)`, and seccomp-bpf installation/probing, with
  non-Linux stubs and unit tests. Every unsafe block has a `// SAFETY:`
  comment. Used by init to mount filesystems, load modules directly, and
  harden the non-root session. Landlock masks are built for ABI 1–5+ and the
  seccomp filter program is built in safe Rust and tested for shape.
- **Module loading**: init parses the filtered `modules.dep`, resolves the
  dependency closure for display, input, and persistence roots, and loads
  each module in topological order with `finit_module(2)` (treating `EEXIST`
  as already loaded). Display roots use a tolerant loader: a driver for absent
  virtual hardware that returns `ENODEV` (for example `hyperv_drm` outside
  Hyper-V) is skipped so another driver, ending with `simpledrm`, can bind.
  If the direct path fails it logs a warning and falls back to BusyBox
  `modprobe`.
- **Process credentials**: the session spawn uses the safe
  `std::os::unix::process::CommandExt::{uid, gid}` methods; no extra FFI is
  needed for the non-root session.

## ISO and initramfs layout

- **ISO 9660**: PVD at LBA 16, El Torito Boot Record Volume Descriptor at LBA
  17, terminator at LBA 18, root path tables at LBA 19–20, boot catalog at LBA
  21, root directory at LBA 22, then `README.TXT`, `limine.conf`,
  `vmlinuz.bin`, `initrd.bin`, `limine-bios.sys`, `RUSTYOS.IMG`, and
  `RUSTYOSB.IMG`.
- **El Torito boot images**: the boot catalog has a BIOS initial entry
  (platform `0x00`, 4 x 512-byte sectors) and an EFI section entry (platform
  `0xEF`). The BIOS image is Limine 12.12.0 `limine-bios-cd.bin` (28,672
  bytes) with an El Torito Boot Information Table pointing at its ISO LBA;
  the EFI image is Limine 12.12.0 `limine-uefi-cd.bin` (3,145,728 bytes).
  QEMU legacy BIOS (SeaBIOS) and QEMU UEFI (OVMF) both reached
  `RUSTYOS_DESKTOP_READY` from the hybrid ISO on 2026-12-19.
- **Config lookup**: Limine asks for `/limine.conf`; the full 11-character
  name is required. Payload names are lowercase relaxed ISO 9660 identifiers.
- **Initramfs**: deterministic gzip-compressed newc cpio built in Rust:
  - `/init` = static musl `rustyos-init`
  - `/bin/busybox` = BusyBox static 1.38.0-r13 plus `/bin/sh` and common
    applet symlinks (including `su` and `chown`), `/sbin/modprobe`,
    `/sbin/poweroff`, `/sbin/reboot`
  - `/bin/rustyos-restore` and `/bin/rustyos-install` = symlinks to `../init`
  - `mke2fs`, `e2fsck` under `/sbin`, the musl loader
    `/lib/ld-musl-x86_64.so.1`, e2fsprogs/util-linux/libeconf libraries under
    `/usr/lib`, and `/etc/mke2fs.conf` extracted from the seven pinned
    Alpine 3.25 `e2fsprogs` 1.47.4-r0 runtime APKs (ADR 0011)
  - `/usr/bin/xz` and `/usr/lib/liblzma.so.5` (`liblzma.so.5.8.5`) from the
    pinned Alpine 3.25 `xz` 5.8.5 APKs, used to unpack xz `.deb`/`.rpm`
    payloads
  - bundled 64-bit Wine 11.21 runtime: `/usr/bin/wine`,
    `/usr/bin/wineserver` and other Wine tools, `/usr/lib/wine/x86_64-unix`
    loader modules, `/usr/lib/wine/x86_64-windows` builtins, `/usr/share/wine`
    data files, and shared libraries (`libgcc_s.so.1`, libX11, libXext,
    libxcb, libXau, libXdmcp, libbsd, libmd) from nine pinned Alpine v3.25
    APKs; 32-bit `i386-windows` builtins and 12 optional Unix modules are
    skipped
  - `/lib/modules/7.3.9-0-virt/` = filtered `modules.dep`, the transitive
    base closure of `virtio-gpu`, the input roots (`virtio_input`, `usbhid`,
    `hid-generic`, xHCI/EHCI/OHCI/UHCI), and the persistence roots
    (`virtio_blk`, `vfat`, `nls_cp437`, `nls_iso8859-1`, `nls_utf8`) from
    Alpine `initramfs-virt`, merged with the `linux-virt` APK closure for
    `evdev`, `psmouse`, `ext4` (`mbcache`, `crc16`, `jbd2`), and the display
    fallback drivers (`bochs`, `cirrus-qemu`, `vboxvideo`, `vmwgfx`,
    `hyperv_drm`, `qxl`, `simpledrm` plus their dependencies); modules
    already in the base closure are shared, not duplicated
  - the additional `linux-virt-7.3.9-r0.apk` modules are extracted and
    gunzipped; dependency lines come from the APK's own `modules.dep`
    (normalized from `.ko.gz` to `.ko`)
  - minimal `/etc` (`passwd` with `root` and `rusty`, `group`, `shadow` with
    locked `root` and empty-password `rusty`, `hostname`, `rustyos-release`)
- **Data disk** (outside the ISO): `rustyos-data.img` in the repository root,
  a blank 64 MiB MBR-partitioned FAT16 disk built by
  `rustyos-image-builder data` (or by `image/build-iso.sh` only when
  missing). Copy it before booting to keep the repository copy clean.

### Pinned inputs

`crates/image-builder/src/assets.rs` pins each URL, SHA-256, and license;
`build/cache/` holds verified downloads. Twenty-three assets: Alpine kernel
`vmlinuz-virt` 7.3.9-0-virt, Alpine `initramfs-virt`, Alpine
`busybox-static-1.38.0-r13.apk`, Limine 12.12.0 archive, Alpine
`linux-virt-7.3.9-r0.apk`, seven Alpine 3.25 `e2fsprogs` 1.47.4-r0 APKs,
two Alpine 3.25 `xz` 5.8.5 APKs (`xz`, `xz-libs`), Wine 11.21
(`wine-11.21-r0.apk`), and eight shared-library APKs (`libgcc`, `libX11`,
`libXext`, `libxcb`, `libXau`, `libXdmcp`, `libbsd`, `libmd`). The builder
refuses digest mismatches. Asset URLs point at this repository's
`pinned-inputs-2026-12-23` release, which mirrors the unmodified upstream
files, because Alpine removes older package versions from its rolling
repositories; upstream sources and licenses are listed in `docs/licenses.md`.

## Automated verification

- **`tests/qemu-smoke.mjs`**: copies the data disk, boots `test.iso`, drives
  the full desktop with QMP input and screenshots, checks `backend=drm`, frame
  1 `RUSTYOS_BROKER_FRAME ... sync=page-flip`, `/dev/vda1` home,
  `RUSTYOS_SESSION_START user=rusty uid=1000`, the `RUSTYOS_SANDBOX` log and
  both blocked probes, the lock screen (wrong password denied, `rusty`
  unlocks), Terminal's `RUSTYOS_APP_SANDBOX` log and per-app denials
  (`/dev/zero`, `/dev/dri/card0`) with `/dev/null` allowed, non-root Terminal
  checks including `echo x > /proc/self/comm` exit 1, Notes/Settings saves and
  Files listing through helpers, raw data-disk bytes, Calendar and Activity
  Monitor opened from the Dock, the Control Center screenshot saved to
  `/home/rusty/Pictures`, confirmed shutdown, and a persistence reboot on the
  same disk that unlocks, opens App Installer, and runs the kept installed
  app (`RUSTYOS_INSTALLER_RUN id=hello-rustyos ... output="Hello from
  RustyOS!"`). It types `rustyos-run info/scan/install/run/list/remove` and
  `/init compat runtimes`; CLI install/run for xz, zstd, RPM, Alpine `.apk`,
  and `Hello-Windows.exe`; CLI remove for the native formats; an installed
  `Wine-Api-Probe.exe` run under the stricter Wine filter (`SetFileTime` and
  `SetFileAttributesW` fail with error 5, `TerminateProcess` stops a live
  child with exit 7, output lines checked by `grep -q` exit 0); an invalid
  AppImage install that exits 1; and install/stage/remove of the DMG, Android
  `.apk`, and MSI stub fixtures (DMG and Android launch exit 1 without a
  runtime; MSI launch exits 1 with the disabled error). It opens App
  Installer from the Dock, clicks Refresh, checks the invalid-AppImage UI
  error, installs and runs the seeded `Hello-RustyOS-1.0-linux.tar.gz`
  (`output="Hello from RustyOS!"`; kept installed for the reboot check), and
  installs/runs/removes the Alpine `.apk` package
  `Hello-RustyOS-Alpine-1.0-r0.apk` (`id=hello-rustyos-alpine backend=native
  exit=0 ... output="Hello from RustyOS Alpine!"`), the RPM package
  `Hello-RustyOS-RPM-1.0-1.x86_64.rpm` (`id=hello-rustyos-rpm backend=native
  exit=0 ... output="Hello from RustyOS RPM!"`), the xz Debian package
  `Hello-RustyOS-XZ-1.0-linux.deb` (`id=hello-rustyos-xz backend=native
  exit=0 ... output="Hello from RustyOS XZ!"`), the zstd Debian package
  `Hello-RustyOS-ZSTD-1.0-linux.deb` (`id=hello-rustyos-zstd backend=native
  exit=0 ... output="Hello from RustyOS ZSTD!"`), and `Hello-Windows.exe`
  (`id=hello-windows backend=wine exit=0 ... output="Hello from Windows on
  Wine!"`) with the two-click confirmation. `Sleep-Windows.exe` reports
  `RUSTYOS_INSTALLER_RUN id=sleep-windows backend=wine exit=none ok=false
  timed_out=true` after the 120 s timeout and is removed. The MSI stub stages,
  its disabled launch exits 1, and it is removed; `wine msiexec /i` on it
  ended the desktop session during testing, so MSI launch is disabled.
- **`tests/qemu-bios-boot.mjs`**: boots `test.iso` (or `ISO`) with QEMU's
  default SeaBIOS firmware (no pflash/OVMF drives), default standard VGA and
  PS/2 keyboard/mouse (no virtio-gpu), and a temporary copy of
  `rustyos-data.img`. It waits for `RUSTYOS_INIT_START`, the `gpu modules`
  load line, `splash framebuffer: 1280x800`, the `/dev/vda1` home mount,
  `RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip`,
  `RUSTYOS_INPUT_READY`, and `RUSTYOS_DESKTOP_READY`; it fails on any kernel
  panic and exits cleanly through the monitor. This is the regression check
  for the BIOS El Torito entry and the standard-VGA display fallback added
  on 2026-12-19.
- **`tests/virtualbox-display.mjs`**: creates temporary headless
  VirtualBox VMs (1024 MB RAM, 2 vCPUs, SATA CD-ROM, no data disk) for both
  VMSVGA and VBoxSVGA with legacy BIOS and UEFI firmware by default (64 MB
  VRAM, 3D off). It waits for the init, GPU module load, `backend=drm
  sync=page-flip`, two input devices, lock screen, and `RUSTYOS_DESKTOP_READY`
  markers, checks the expected controller resolution, unlocks with `rusty`,
  and decodes the lock-screen and desktop PNG screenshots to reject nearly
  black frames, fewer than 16 sampled colors, or an unchanged lock-screen
  frame after unlock. It saves
  `artifacts/vbox-*-lock.png`, `vbox-*-desktop.png`, `vbox-*-serial.log`, and
  trimmed `vbox-*-VBox-excerpt.log`, then removes the temporary VM. Env
  overrides cover `VBOXMANAGE_BIN`, `ISO`, timeout, firmware/controller
  subsets, VRAM, 3D, artifact prefix, and `ARTIFACTS_DIR`.
- **`tests/qemu-boot-modes.mjs`**: builds temporary ISOs with
  `rustyos-image-builder iso --cmdline ...` and verifies 21 cases: DRM/disk
  self-test with broker sandbox/frame-1 page-flip probes and seven-profile
  `RUSTYOS_APP_SANDBOX_SELFTEST`, fbdev/RAM fallback, reset-on-existing-disk
  with prune, restore-command self-test on that backup, ext4 install
  self-test, ext4 reboot fsck self-test, ext4 reset backup with a 0600 private
  fixture mirrored to an ext4 off-disk disk, ext4 local restore and ext4
  off-disk restore of that backup as uid 1000 (content/mode/owner checked),
  recovery shell (root uid, ext4 `/home` mount, auth file present),
  session crash recovery, session timeout recovery, broker disconnect and
  frame-present failure on every frame and after frame 1 with pointer input
  and clock ticks (all session exit code 12), splash hold timing,
  legacy `/dev/vda` superfloppy, off-disk backup install/mirror/prune,
  off-disk boot restore from a fresh home disk, and interactive `desktop=off`
  serial shell. All self-test modes assert the full session Landlock + seccomp
  log with both blocked probes; the reset mode also requires the backup and
  reset paths to match.   Logs are written to `artifacts/qemu-*.log`.
- **CI (`.github/workflows/ci.yml`)**: on pushes to `main` and on pull
  requests, `ubuntu-latest` runs two jobs: `cargo-deny` (licenses, bans, advisories,
  sources), and fmt, host and musl-target clippy with `-D warnings`, unit and
  golden-image tests, the headless compositor checksum, the 30-frame render
  benchmark, the one-command ISO build from the pinned-input mirror,
  `bsdtar -tf test.iso`, `tests/qemu-smoke.mjs`, and
  `tests/qemu-bios-boot.mjs`. `QEMU_ACCEL=kvm` is exported for the QEMU steps
  only when `/dev/kvm` is readable and writable; otherwise they run under
  TCG. The 21-mode boot-mode matrix and `tests/virtualbox-display.mjs` are not
  in CI. First green run: `main` at `8ad56f4`, run `51453743167`, 2026-12-23
  (`docs/blockers.md` B-005).
- **Unit tests** cover MBR/FAT16 generation, full-range geometry and check,
  boot-option parsing, session/device option helpers, test-completion exit
  mapping, Terminal effective-UID/mode parsing and history, Files prompt and
  Trash helpers, Notes clipboard edits, Calendar month grid, `/proc` parsing,
  screenshot PNG save, module closure, Landlock
  masks and seccomp filter shape, backup copy/empty/collision/failure-skip
  behavior, restore argument/name validation, list/latest, replace+cleanup,
  rejected targets, missing home, syscall stubs, shell state, compatibility
  engine tests (format detection, ELF/PE/RPM/Android AXML parsers, safe
  extraction and traversal/symlink rejection, `.deb`/RPM/Alpine install and
  remove, `.exe`/`.msi`/`.dmg` staging and runtime discovery, dynamic-linker
  preflight, demo package roundtrip), installer layout/state, and rendering
  goldens.

## Crates

| Crate | Owner | Role |
|---|---|---|
| `design-tokens` | desktop team | Palette, accents, glass materials, accessibility fallbacks, radii, shadows, type roles, spacing, motion, layout; HTML preview generator |
| `glass-render` | desktop team | CPU RGBA canvas, SDF shapes, shadows, alpha layers, Inter text, icons, reference scenes and splash; golden tests |
| `compositor` | compositor team | `HeadlessCompositor` reference-frame core and CLI with damage merging, `FrameStats`, JSON output |
| `framebuffer` | platform team | DRM/KMS double-buffered dumb-buffer backend with page flips, vblank completion events, `DIRTYFB` fallback, and fbdev `/dev/fb0` fallback; marked `unsafe` with `// SAFETY:` comments |
| `linux-input` | platform team | Linux evdev `/dev/input/event*` FFI reader and safe decoding; marked `unsafe` with `// SAFETY:` comments |
| `sys` | platform team | `mount(2)`, `sethostname(2)`, `finit_module(2)`, `sync(2)`, Landlock/seccomp session sandbox FFI wrappers; marked `unsafe` with `// SAFETY:` comments |
| `shell` | desktop team | Desktop state, window manager, menus, overlays, built-in apps, settings, Reset Appearance, layered rendering, compatibility engine and App Installer, preview CLI; `#![forbid(unsafe_code)]` |
| `init` | platform team | Root PID 1 supervisor, uid 1001 display/input broker, and sandboxed non-root session: mounts, home (partitioned data disk or tmpfs), ext4/off-disk backups, retention, boot restore, schema marker, modules, option parsing, device grants, splash/desktop handoff, per-app sandbox helpers, `rustyos-run` compatibility CLI, desktop loop, shutdown; `#![forbid(unsafe_code)]` |
| `image-builder` | platform team | Pinned assets, MBR/FAT16 data image generator and read-only check, initramfs/cpio, ISO 9660 + El Torito (BIOS + EFI), CLI, JSON summary; `#![forbid(unsafe_code)]` |
| `bench` | platform team | Headless software render benchmark for the reference scene |

Every crate uses `#![forbid(unsafe_code)]` except the three marked FFI
crates (`framebuffer`, `linux-input`, `sys`). Every binary target forbids
unsafe code.

## Reproducibility and safety

- Toolchain pinned in `rust-toolchain.toml` (Rust 1.100.1, rustfmt, clippy,
  musl target); Rust dependencies pinned in `Cargo.lock`; twenty-three build
  inputs pinned by SHA-256.
- ISO timestamps and directory ordering are fixed; building twice on one
  host produces identical bytes. The local Windows-host ISO (`26e5809`) and
  the Linux CI ISO (`8ad56f4`) have different hashes, so cross-host
  byte-for-byte reproducibility is not verified. The data image generator is
  deterministic and is never overwritten by the build script once present.
- PID 1 runs as root for a narrow boot task, then spawns the uid 1001 broker
  and the desktop session with uid/gid 1000. The broker and session each apply
  Landlock + seccomp; the session fails closed on error. PID 1 starts no
  network and launches fixed BusyBox commands plus Terminal commands run under
  the session policy and the Terminal Landlock layer; `desktop=off` and
  `recovery=1` remain root rescue shells. Built-in app profiles are additive
  helper operations in the session; installed apps run in their own helper
  process with a per-app Landlock and seccomp policy, but there are no mount
  namespaces.
- Terminal input is capped (240 chars), Notes/files are read as UTF-8 text
  from `/home/rusty` (FAT16 data disk or RAM), and the calculator uses a safe
  parser rather than evaluating code. The App Installer treats package files
  as untrusted data: bounded reads, archive entry count and byte limits,
  path-traversal and escaping-symlink rejection, manifest path validation,
  and no execution during install; installed apps and runtime adapters launch
  through `/init --app-sandbox installed <id>` (read/write only the app's
  own folder, private temp folder, and Wine prefix; read-only approved files;
  narrower seccomp filter) with a 12-second timeout (120 seconds for Wine),
  a 64 KiB output cap, and bundled xz and 64-bit Wine runtime inputs from
  pinned Alpine APKs.
- `cargo-deny` enforces a permissive license allow list, denies unknown
  registries/git sources and yanked advisories, and bans wildcard
  dependencies (workspace crates are `publish = false`).

## Deferred to later milestones

- `linux-rustyos` kernel fork, `rustyos_defconfig`, kernel Rust support,
  signed UKI, measured boot, simpledrm early graphics, Btrfs/zstd, zram,
  io_uring, KSPP hardening.
- Wayland compositor on smithay/Vulkan/GLES, frame pacing and vblank, damage
  tracking into page flips, zero-copy, XWayland, protocols, server-side
  decorations, watchdog.
- GPU Liquid Glass shaders (backdrop blur, refraction, chromatic aberration);
  keep the CPU renderer as the software fallback.
- Full system installer, disk encryption/key management, restore UI click
  flow/merge restore, real schema migrations, atomic updates, `.rapp`
  packages, mount namespaces, separate app users, shared-memory/damage
  display protocol, multi-user login manager, and service supervision (the App Installer installs Linux apps/packages, runs 64-bit
  console `.exe` apps with bundled Wine, and stages `.msi`/macOS/Android
  packages for pluggable runtime adapters, and runs installed apps in separate
  processes with per-app Landlock and seccomp policies; mount namespaces and
  separate app users remain deferred, and glibc/musl dynamic-linker
  userlands, dependency resolution, 32-bit/GUI Wine, FreeType fonts, bundled
  Darling/Android runtimes, and a display server for GUI apps do not exist
  yet; ext4
  install/recovery, off-disk backup mirror/retention, boot restore, schema
  marker, DRM page flips, display/input broker, six helper profiles,
  session-wide Landlock + seccomp, and lock screen now exist).
- Real hardware and accelerated QEMU boot-time verification.
