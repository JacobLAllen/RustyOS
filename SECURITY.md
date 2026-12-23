# Security Policy — 0.2 Desktop Preview

RustyOS 0.2 is a development preview and has not been deployed. This file
records the current security model and limitations; it is not a production
security claim.

## 0.2 scope

- The image is a live BIOS- and UEFI-bootable x86-64 ISO tested only in QEMU. It has no network
  configuration and no repository/network package manager. An App Installer
  handles local package files (Linux apps/packages; Windows, macOS, and
  Android packages staged for optional external runtimes) without dependency
  resolution. An optional 64 MiB
  MBR-partitioned FAT16 data image (`rustyos-data.img`, partition type
  `0x0E` at LBA 2048, larger sizes configurable 8..=1024 MiB) attached as
  virtio-blk `/dev/vda` is mounted from `/dev/vda1` read/write as `/home`
  for persistence. Init falls back to `/dev/vda` for legacy superfloppy
  images. A blank ext4 install target can be made with
  `rustyos-image-builder data --layout ext4 --size-mib <n>`; boot option
  `rustyos.install=1` validates that the target is a block device, writes an
  MBR only for a blank target (all-zero first sector) and requires
  `BLKRRPART` to succeed, reuses an existing RustyOS layout (`0x83` at LBA
  2048), refuses foreign partition tables, formats `/dev/vda1` with `mke2fs`,
  runs `e2fsck`, and mounts ext4 with Unix permissions. Normal ext4 boots also
  run `e2fsck -p` (with `-y` fallback) before mounting; a failed fsck skips
  the read-write mount, logs `RUSTYOS_HOME_EXT4_SKIPPED`, and falls back to a
  RAM `/home` so data is not mounted read-write after an uncorrected error.
  Without a disk, or with `rustyos.persistence=off`, `/home` is a RAM tmpfs.
  `/home/.rustyos-auth` is seeded as mode `0644` for the lock screen: it is
  root-owned on ext4/tmpfs, while the vfat mount option `uid=1000` presents
  it as uid 1000 on the FAT16 data disk.
- `rustyos-init` runs as root PID 1 in an initramfs and acts as a small boot
  supervisor. It mounts `proc`, `sysfs`, `devtmpfs`, `devpts`, and tmpfs
  `/tmp` (mode `1777`) with direct `mount(2)` calls (through the marked
  `rustyos-sys` FFI crate), sets the hostname with `sethostname(2)`, mounts
  the data disk partition or tmpfs for `/home`, and loads the bundled
  `virtio-gpu`, the display fallback drivers (`bochs`, `cirrus-qemu`,
  `vboxvideo`, `vmwgfx`, `hyperv_drm`, `qxl`, `simpledrm`), `virtio_input`,
  `evdev`, `psmouse`, xHCI/EHCI/OHCI/UHCI, `usbhid`, `hid-generic`,
  `virtio_blk`, `vfat`, and `nls_*` modules with `finit_module(2)` in
  `modules.dep` order (BusyBox `modprobe` fallback; display drivers for
  absent hardware are skipped on `ENODEV`).
- For the default desktop, PID 1 grants device access (`root:rusty`, mode
  `0660`) to `/dev/dri/card0`, `/dev/dri/renderD128`, `/dev/fb0`, and
  `/dev/input/event*`, creates `/run/rustyos` (`0770`, `root:rusty`), and
  starts a display/input broker as uid 1001 gid 1000 before the session. The
  broker applies its own Landlock + seccomp policy limited to `/dev` and
  `/run/rustyos`, probes `/proc/self/comm`, `unshare(0)`, and a write outside
  its policy (all blocked), and opens the framebuffer and input devices. PID 1
  then spawns a separate session process using
  `CommandExt::uid(1000)`/`gid(1000)`; the session connects to the broker over
  `/run/rustyos/display.sock` and `input.sock` (checked with `SO_PEERCRED` for
  uid 1000), writes RGBA frames to `/run/rustyos/frame.bin`, and sends
  checksummed `FRAME` requests. The broker verifies the geometry and checksum,
  copies the frame into the framebuffer, and presents it. PID 1 waits for the
  session's exit code (`10` PowerOff, `11` Reboot, `12` no display, `13`
  failed self-test, `14` sandbox failure) and syncs plus powers off/reboots.
  The desktop shell, window manager, and settings run as non-root `rusty`
  (uid/gid 1000) in that session; input arrives through the broker.
- The session applies a kernel-enforced sandbox before building the desktop
  or opening the broker channel: it sets `PR_SET_NO_NEW_PRIVS`, enforces a
  Landlock filesystem policy (read/execute on `/`; read/write on
  `/run/rustyos` and `/dev/null`; read/write/execute plus create, remove,
  rename, and truncate on `/home/rusty` and `/tmp`; there is no broad `/dev`
  rule, and creating device nodes and writing elsewhere are denied), and
  installs a seccomp-bpf denylist. The filter kills non-x86-64
  syscall ABI attempts, returns `EPERM` for privileged or dangerous syscalls
  (mount family, module load/unload, reboot/kexec, ptrace/process-vm,
  keyring, bpf, perf, userfaultfd, io_uring, new mount API, namespace
  syscalls, hostname/time changes, and similar), returns `ENOSYS` for
  `clone3`, and returns `EPERM` for namespace flags passed to `clone`. The
  session logs `RUSTYOS_SANDBOX applied=landlock+seccomp ...`, probes a write
  open of `/proc/self/comm` (DAC-allowed, Landlock-denied) and `unshare(0)`
  (seccomp-denied), and fails closed with exit code `14` if hardening or the
  probes fail. The normal desktop starts on a lock screen; the fresh-image
  password is `rusty`, stored only as a salted iterated SHA-256 hash in
  `/home/.rustyos-auth` (4096 rounds). The lock hides the desktop and consumes
  input; it is a UI gate, not a secure login service. The hash file is
  readable by uid 1000 and the guest console is trusted; passwords are not
  logged. `rustyos.lock=0` skips the lock screen for debug/automated boots.
  Terminal commands inherit the session policy and run through
  `rustyos-init --app-sandbox terminal`, which adds a stricter Landlock layer
  for uid 1000: execute under `/`, read/execute on `/init` (for the
  `rustyos-restore` and `rustyos-install` aliases), `/bin`, `/sbin`, `/usr`,
  `/lib`, read-only on `/etc`, `/proc`, `/sys` and `/home/.rustyos-backups`,
  read/write on `/home/rusty`, `/tmp`, and `/dev/null` only; both
  `/home/.rustyos-backups` and `/mnt/backup/rustyos-backups` are readable.
  Raw device nodes (`/dev/zero`, `/dev/dri/card0`, `/dev/input/event*`) are
  denied to Terminal commands and to the session, which has no `/dev` rule;
  only the broker opens them. `/dev/zero` is probed blocked (a non-permission
  error fails the probe) and the helper status is logged as
  `RUSTYOS_APP_SANDBOX`. The same helper supports additive `files`, `notes`,
  `settings`, `reminders`, `calculator`, `gallery`, and `compat` profiles;
  `compat` is a legacy alias for the Terminal Landlock rules kept for manual
  use (it is not in the seven-profile boot self-test list). App Installer
  and `rustyos-run` use the stricter `installed` profile described below.
  Files may write only `/home/rusty`, Notes only `Documents`/`Projects`,
  Settings and Reminders only `.config/rustyos`, and Calculator/Gallery are
  read-only; all keep `/dev/null` and deny raw `/dev`. Files listing,
  reading, folder/file creation, renames, Trash moves, and screenshot PNG
  writes (16 MiB cap) run through helper ops
  (`--list/--read/--mkdir/--write/--rename/--write-bytes`); Notes save,
  Settings save, and Reminders save use their own profiles; Calculator/Gallery
  profiles are exercised by the self-test only. Smoke tests verify `/dev/zero` and `/dev/dri/card0`
  denial, `/dev/null` access, Notes/Settings/Reminders saves, Files listing, and
  `rustyos-restore list` exit 0 through helpers; `echo x > /proc/self/comm`
  exits 1.
- **App Installer and compatibility engine:** package files are treated as
  untrusted data. Installs read at most 96 MiB, extract at most 128 MiB,
  4,096 files, and 8,192 archive entries; they reject absolute paths, `..`,
  and relative symlinks escaping the payload, skip absolute symlinks, and do
  not execute maintainer scripts or binaries during install.
  The atomic staging directory is renamed into `/home/rusty/Applications/<id>`
  and manifest paths are re-validated on read. Package signatures and distro
  checksums are not verified; `.deb`, `.rpm`, and Alpine `.apk` probes and
  installed manifests include the note `Package signatures are not verified.`
  Installed apps and runtime
  adapters launch through `/init --app-sandbox installed <id> <program> ...`
  in a dedicated helper process per app. The helper reads the app manifest,
  then stacks an additive Landlock layer over the session policy: the app
  root and manifest are read-only, only `Applications/<id>/files` and the
  private `/tmp/rustyos-apps/<id>` temp folder are writable (plus
  `/tmp/rustyos-wine/<id>` and the app's own Wine server directory
  `/tmp/.wine-1000/server-<dev>-<ino>` for Wine), the app's `HOME` and
  `TMPDIR` point inside that private temp folder, `/dev/null` is the only
  device, and other
  home files are blocked except files the user approved with
  `rustyos-run approve <app> <file>` (stored in the manifest as `allow=`
  entries, limited to regular files inside the home folder outside
  `Applications`, read-only, and revoked with `rustyos-run revoke` or a
  reinstall). Every installed app also installs a seccomp filter that denies
  signal syscalls (`kill`, `tkill`, `tgkill`, and related calls, including
  same-process signals) and metadata syscalls not mediated by Landlock
  (`chmod`, `chown`, `utime`, xattrs); native apps also deny all sockets,
  while Wine and other adapters allow only AF_UNIX sockets. The helper probes
  `/dev/zero`, a home-root write, `kill`/`tgkill`, and
  `fchmodat`/`fchmodat2`/`utimensat` under the live filter and fails closed
  if a probe is not blocked. On
  kernels with Landlock ABI 9+, the installed-app
  ruleset also handles pathname Unix socket lookup (`RESOLVE_UNIX`); only the
  app's writable directories grant it, so Wine can reach its own wineserver
  socket but not `/run/rustyos` broker sockets or another app's Wine server
  directory. QEMU
  smoke runs `SandboxProbe-1.0-linux.tar.gz` and checks that a sandboxed app
  cannot read, write, or chmod other home files, cannot write its manifest or
  another `/tmp` path, can write its own folder and private temp folder, can
  read an approved file read-only, and loses that access after revoke. Apps
  still share uid 1000 with the session, there are no mount or user
  namespaces, system paths (`/etc`, `/proc`, `/sys`, tools) stay readable,
  and Wine's seccomp filter differs from native only by allowing AF_UNIX
  sockets for wineserver. QEMU smoke checks `signals=blocked metadata=blocked`
  for Wine `hello-windows` in CLI and UI runs and for `Wine-Api-Probe.exe`,
  while `Hello-Windows.exe`, the `Sleep-Windows.exe` timeout, and the probe
  confirm Wine still works; only Wine was runtime-tested, because no Darling
  or Waydroid/ADB runtime is bundled. Under the stricter Wine filter the
  probe shows that `SetFileTime` (last-write time on a temporary file) and
  `SetFileAttributesW` (hidden attribute) fail with `ERROR_ACCESS_DENIED`
  (error 5), while `CreateProcessW` and `TerminateProcess` still stop a live
  child process (pre-termination wait 258, post-termination wait 0, exit
  code 7). The filter was not relaxed for these metadata APIs. These two
  metadata calls are the tested ones; other file metadata APIs, thread
  signaling, and signaling unrelated processes were not tested. Wine needs its hard-coded
  `/tmp/.wine-<uid>` base, so
  Wine apps get directory creation on `/tmp` (no file read/write), can list
  names under `/tmp/.wine-1000`, and can read/write only their own
  `server-<dev>-<ino>` directory there; native apps have no `/tmp` rule
  beyond their private folder. A legacy `compat` helper profile (Terminal Landlock
  rules) remains available for manual use but App Installer does not use it.
  Native launches stop after 12 seconds, Wine launches after 120 seconds,
  and launches capture at most 64 KiB of output. The initramfs bundles
  x86-64 Wine 11.21 (Alpine v3.25) for 64-bit console `.exe` apps; 32-bit
  `.exe` files are rejected. `.msi` packages are staged only; launch is
  disabled and returns a clear error because `wine msiexec /i` on a stub
  compound file ended the desktop session during testing. QEMU smoke checks
  the disabled-launch error (CLI exit 1) and removal; real MSI installs are
  not supported. A timed-out Wine launch kills the direct launcher and stops
  waiting for its pipes after a short grace period; QEMU smoke runs a
  10-minute sleeper to verify the 120 s timeout marker, and helper processes
  such as `wineserver` can stay alive until app removal or reboot. macOS
  `.dmg` and Android `.apk` packages are only validated and staged; no
  Darling or Waydroid/ADB runtime is bundled, and QEMU smoke checks that
  launch fails cleanly without them. Wine prefixes are created under
  `/tmp/rustyos-wine/<id>` in writable tmpfs and removed with the app; its
  server socket and lock live in `/tmp/.wine-1000/server-<dev>-<ino>`
  (removed only when `/tmp` is cleared). Wine
  is a large third-party LGPL runtime with its own security history; only
  x86-64 console apps were verified, with no display server, fonts, or
  network.
- The built-in **Terminal** app checks its effective UID from
  `/proc/self/status`. In the default non-root session it runs
  `/bin/busybox sh -c <cmd>` directly as `rusty`; BusyBox
  `su -s /bin/sh rusty -c <cmd>` remains only as a fallback when launched
  privileged. `/etc/passwd` and `/etc/group` define `rusty` (uid/gid 1000)
  with an empty password in `/etc/shadow`; `root` is locked. Terminal still
  has no command allow-list or mount namespace, and each per-app Landlock
  profile is additive to the session layer, not a separate VFS namespace or
  separate process. The session-wide Landlock + seccomp policy is a kernel
  boundary around the desktop session; the per-app profiles narrow file
  access for helper operations, but the shell process, app UI, uid 1000,
  `/home/rusty`, and `/tmp` remain shared. The broker is a single client loop
  that shares gid 1000 and device DAC group access (`root:rusty` `0660`) with
  the session user; the session blocks raw device opens through Landlock, not
  device ownership. There is no mount namespace, login manager with multiple
  users, or service supervision, and the frame channel is a full-frame file
  copy, not shared-memory zero-copy. The seccomp list is a denylist, not a
  minimal allowlist. Do not expose the VM console or input devices to
  untrusted users.
- `rustyos.desktop=off` starts a BusyBox rescue shell as root with
  `busybox setsid busybox cttyhack busybox sh -i` and a direct `sh -i` spawn
  fallback, skipping persistence modules and `/home`. `rustyos.recovery=1`
  loads persistence modules, runs `e2fsck` when the disk is ext4, mounts
  `/home`, logs `RUSTYOS_RECOVERY_READY mode=rescue`, and starts the same
  root shell. Both are explicit root debug/rescue escape hatches; use them
  only on a trusted console. Root install commands (`rustyos-install`) are
  intended for the recovery shell or `rustyos.install=1`.
- Input is read and display output is driven only by the uid 1001 broker: it
  reads `/dev/input/event*` through `rustyos-linux-input` and presents
  through `framebuffer` (DRM/KMS `/dev/dri/card0` with double-buffered page
  flips, `DIRTYFB` fallback, and `/dev/fb0` fallback). These three crates (`rustyos-sys`, `framebuffer`,
  `rustyos-linux-input`) are marked FFI boundaries and allow `unsafe`; every
  unsafe block has a `// SAFETY:` comment. All other crates and binary targets
  use `#![forbid(unsafe_code)]`.
- Notes and Files read/write UTF-8 text under `/home/rusty`; the Notes
  clipboard and Terminal history are in-memory, in-session state. Control
  Center screenshots are PNG captures of the clean desktop (no overlays or
  pointer) written to `/home/rusty/Pictures/Screenshot-<unix>.png` through the
  files helper. On the data disk
  the filesystem is plain MBR-partitioned FAT16 mounted with
  `uid=1000,gid=1000,umask=022,shortname=mixed,iocharset=utf8`; FAT16 still
  has no Unix permissions, journaling, encryption, or fsck repair. The ext4
  install path adds journaling and native Unix permissions, with `e2fsck`
  before mount, but neither filesystem is encrypted. The calculator uses a
  safe expression parser, not code evaluation. Terminal
  line input is capped at 240 characters; the Launcher query at 40.
- `rustyos.reset=1` on the kernel command line first copies `/home/rusty`
  to `/home/.rustyos-backups/reset-<uptime_ms>` (a sibling directory on the
  same `/home` mount), syncs the filesystem, and logs `RUSTYOS_HOME_BACKUP`
  with the file and byte counts; it then removes `/home/rusty` contents
  before seeding defaults and logs `RUSTYOS_HOME_RESET removed=<n>
  backup=<path|none>`. If the backup fails (including a read error), the
  reset is skipped, files stay in place, and it logs `backup=skipped`. The
  backup is on the same unencrypted FAT16 disk, is readable by the session
  but not writable under the Landlock policy, and reset requires control of
  the boot command line/console. The guest command `rustyos-restore` (installed
  as `/bin/rustyos-restore`, also `rustyos-init restore`) lists backups with
  `list` and restores the newest (`latest` or no argument) or a named
  `reset-<ms>` backup into `/home/rusty` (ADR 0010). It accepts only real
  backup directories under `/home/.rustyos-backups` (rejecting traversal,
  symlinks, and non-reset names), stages the backup and a rollback copy of
  the current home in private `0700` directories under `/tmp`, replaces home
  contents, restores the rollback copy if a remove/copy fails, removes the
  temporary directories, and logs `RUSTYOS_HOME_RESTORE` or
  `RUSTYOS_HOME_RESTORE_FAILED`. It needs no root privilege, does not write
  the backup directory (and works from Terminal's app profile because that
  layer allows reading existing backups), and refuses to run when
  `/etc/rustyos-release` is absent (host builds). Restore replaces all current
  home contents, not a merge, and requires `/tmp` space for both copies.
  A second virtio-blk disk (`/dev/vdb`) can hold a plain ext4 backup disk
  mounted at `/mnt/backup` (`rustyos.backup_install=1` formats a blank target,
  reuses a RustyOS layout, never reformats a partition that already holds
  ext4 (`status=existing`), and refuses foreign tables; `e2fsck` runs before
  mount; `rustyos.install=1` also keeps an existing ext4 `/dev/vda1`). Backup
  trees are chowned to uid/gid 1000 on Unix so a uid 1000 restore can read
  private ext4 files; Landlock keeps both backup roots read-only. Reset and
  pre-upgrade backups are mirrored to
  `/mnt/backup/rustyos-backups`; `rustyos.backup_keep=<n>` (1..=100, default
  3) prunes the oldest valid backups on both roots, and
  `rustyos-restore [--offdisk] prune [n]` and `delete reset-<ms>` exist but
  are root-only because the session and app profiles keep both backup roots
  read-only. `rustyos.restore=<latest|reset-<ms>>` (with `local:`/`offdisk:`
  prefixes) restores before the desktop, logs `RUSTYOS_BOOT_RESTORE`, and
  writes the home schema v2 marker `/home/rusty/.rustyos-schema`; a missing
  marker on a non-reset, non-restore boot backs up existing home content
  before logging `RUSTYOS_HOME_UPGRADE`. This is a marker and safety copy, not
  a migration engine. Settings adds **Restore Latest Backup**, which runs
  `rustyos-restore latest` and then `rustyos-restore --offdisk latest` if the
  local restore fails, logging `RUSTYOS_RESTORE_UI`; it is built and rendered
  but was not clicked in QEMU. **Reset Appearance** only restores default
  appearance values and writes `settings.toml`. Both filesystems, the backup
  disk, and the auth file remain unencrypted, and there is no encryption key
  management.
- The build fetches third-party inputs over HTTPS from pinned URLs and
  refuses files whose SHA-256 differs from the pinned digest. Inputs are not
  vendored in the source tree. Twenty-three assets are pinned: kernel,
  `initramfs-virt`, BusyBox APK, Limine archive, `linux-virt` APK
  (`evdev`/`psmouse` and DRM/persistence modules), seven Alpine 3.25
  `e2fsprogs` 1.47.4-r0 APKs (`mke2fs`, `e2fsck`, libraries, musl loader),
  two Alpine 3.25 `xz` 5.8.5 APKs (`xz`, `liblzma`), Wine 11.21
  (`wine-11.21-r0.apk`), and eight shared-library APKs (`libgcc`, `libX11`,
  `libXext`, `libxcb`, `libXau`, `libXdmcp`, `libbsd`, `libmd`); `e2fsprogs`,
  `xz`, and Wine files are extracted into the initramfs. Downloads come from
  this repository's `pinned-inputs-2026-12-23` release mirror of the
  unmodified upstream files (Alpine removes older package versions from its
  rolling branches); the pinned SHA-256 digests are unchanged and still
  enforced. `rustyos-data.img` is generated locally by
  RustyOS code as a blank MBR/FAT16 image; `data --layout ext4` generates a
  blank MBR/ext4 install target instead. `image/build-iso.sh` never overwrites
  an existing data image. `rustyos-image-builder check` validates a FAT16
  data image read-only.
- The QEMU scripts open local TCP ports on `127.0.0.1` for serial, QMP, and
  monitor use, send input only to their own VM, copy the data disk to a
  temporary directory, and delete temporary directories after each run.
  `tests/qemu-boot-modes.mjs` builds temporary ISOs, asserts the sandbox
  logs/probes, reset backup log, and restore-command self-test (`RUSTYOS_HOME_RESTORE`,
  no staging leftovers, backup intact), and logs results under `artifacts/`.
  `tests/qemu-smoke.mjs` additionally types a Landlock-denied write in
  Terminal and requires exit code 1.

## Known gaps

- No signed boot chain, measured boot, update signing, or encrypted storage.
- The lock screen is a single-user UI gate, not a login manager: there are no
  user accounts, authentication service, or per-user sessions. The password
  hash file is readable by uid 1000, the console is trusted, and there is no
  rate limiting or lockout. `rustyos.lock=0` disables it.
- No bundled Darling or Android runtime, general glibc/musl userland,
  dependency resolver, or display server for installed apps. The initramfs
  includes the musl loader and libraries used by its own e2fsprogs tools, the
  bundled xz tool and liblzma, and a 64-bit Wine runtime (no FreeType fonts,
  no X11 display, no 32-bit Windows support); a dynamic ELF is accepted only
  when its `PT_INTERP` exists (for example, the glibc loader is absent) and
  may still fail if other libraries are missing. The App Installer runs
  static x86-64 Linux ELF and shell apps natively, runs 64-bit Windows console
  `.exe` apps through bundled Wine, extracts `.deb`
  (gzip/xz/zstd/uncompressed), `.rpm` (gzip/xz/zstd/uncompressed),
  multi-member gzip Alpine `.apk`, and tar files without running maintainer
  scripts or resolving dependencies; bzip2 and lzma payloads are rejected, as
  is AppImage (no SquashFS/FUSE); zstd and xz decompression is capped at
  128 MiB decompressed, and an over-limit xz child process is killed. macOS and Android packages show a Missing-runtime error until
  a compatible executable is placed under
  `~/.local/share/rustyos/runtimes/<engine>/bin/` or a system path; such a
  runtime is user-supplied and executes through the same `installed` helper
  profile and uid 1000 as other installed apps (adapters use the AF_UNIX-only
  socket filter). Most GUI and dependency-heavy apps will not run without a
  display server or network.
- No mount namespace, separate app users, multi-user login service, or service
  supervision. Installed apps run in their own helper process
  (`--app-sandbox installed`) with per-app Landlock + seccomp policies, but
  they share uid 1000 with the desktop session and Terminal; there are no
  user namespaces. The desktop session and Terminal run as non-root `rusty`
  under session-wide Landlock + seccomp and share uid, `/home/rusty`, and
  `/tmp`; the seven static built-in app profiles are additive helper operations
  in the session, and Calculator/Gallery have no file work routed through
  them. The uid 1001 broker owns display/input devices,
  shares gid 1000 and `root:rusty` `0660` device DAC access, and exposes
  checksummed full-frame file transfers plus input over Unix sockets. The
  session has no broad `/dev` rule (only `/dev/null` and `/run/rustyos`). The
  seccomp filter is a denylist; `rustyos.desktop=off` remains a root rescue
  shell and `rustyos.recovery=1` is a root rescue shell with `/home` mounted.
- Neither FAT16 nor ext4 storage, nor the plain ext4 backup disk, is
  encrypted, and there is no key management. The ext4 install path supplies
  journaling, fsck before mount, and Unix permissions on `/home`;
  `rustyos.install=1` and `rustyos.backup_install=1` format their targets and
  root recovery commands can format a disk; they never overwrite a foreign
  partition table, and a failed ext4 fsck leaves `/home` unmounted
  read-write (RAM fallback, recover with `rustyos.recovery=1` and manual
  `e2fsck`). A corrupted ext4 filesystem may still lose data or fail to
  repair; `e2fsck -y` can make destructive repairs. `rustyos.reset=1` copies
  `/home/rusty` to `/home/.rustyos-backups` before deleting it, mirrors the
  backup to `/mnt/backup/rustyos-backups` only when the backup disk is
  mounted, and `rustyos-restore`/`rustyos.restore=` can put a backup back; a
  failed backup skips reset. Prune/delete are root-only, restore replaces all
  current home contents, and the schema marker is not a migration engine. A
  blank ext4 target has no default partition layout beyond one Linux
  partition, no bootloader install, no swap, no full system installer, and
  the backup disk is fixed to `/dev/vdb`. `rustyos.desktop=off` skips
  persistence modules and does not mount `/home`; use `rustyos.recovery=1`
  to mount `/home` in a root rescue shell.
- B-004 remains open: double-buffered DRM page flips with vblank completion
  events and a `DIRTYFB` fallback exist and are verified on QEMU virtio-gpu,
  standard VGA, Cirrus, and QXL under TCG; VirtualBox 7.2.24 VMSVGA and
  VBoxSVGA reached the lock screen and unlocked desktop under legacy BIOS and
  UEFI (64 MB VRAM, 3D off) and with legacy BIOS (16 MB VRAM, 3D on).
  Display driver modules for VMware, Hyper-V, and generic UEFI framebuffers
  are present but those hypervisors were not tested here. There is no
  Wayland protocol stack, GPU shader pipeline, XWayland, damage tracking, or
  real-hardware/KVM GPU verification. B-005 is resolved: the GitHub Actions
  workflow passed on `main` at `8ad56f4` (run `51453743167`, 2026-12-23),
  including `cargo-deny`, fmt, host and musl clippy, 226 Linux tests, the ISO
  build from the pinned-input mirror, the QEMU desktop smoke test, and the
  legacy BIOS boot test under TCG; no accelerated KVM run or real-hardware
  run is verified yet.
- No fuzzing or audit of the ISO 9660/initramfs parsers, MBR/FAT16 generator
  and checker, DRM ioctl wrapper, evdev decoder, or the hand-written package
  format parsers (ELF, PE, UDIF DMG, ar/deb, RPM, ZIP, Android binary XML,
  tar/cpio). Bounds and traversal checks are covered by unit tests, but the
  parsers have not had adversarial fuzzing; App Installer should only be used
  with packages from trusted sources. Image-building code consumes pinned,
  trusted inputs rather than untrusted images. Input event
  parsing handles device data with bounds checks and fixed-size records but
  has not had adversarial hardware testing. The DRM/KMS ABI structures are
  checked against the Linux 6.12 UAPI layout and exercised in QEMU only.
- Kernel and BusyBox are pinned upstream binaries; their advisories are
  tracked through the pinned Alpine release, not yet through a RustyOS kernel
  fork.
- Console access is trusted: anyone with input access can use the
  single-user lock screen (default password `rusty` on a fresh image) or
  request the root rescue shell through the boot command line. The lock
  screen does not protect against offline disk access or a hostile uid 1000
  process.

## Reporting

Report vulnerabilities privately through the repository's security advisory
channel rather than a public issue.
