# Backlog

Deferred work for later milestones. The 0.2 desktop preview implements the
basic interactive desktop and is testable in QEMU now (see the README
"Quick interactive VM test" section and `tests/run-vm.mjs`); the items below
are later roadmap work, not requirements to boot or test the current VM.

## Done in 0.2 (desktop preview and follow-up)

- **Desktop polish wave 1 (2026-12-27, local only, not committed or run in QEMU):**
  **Preview** now decodes PNG, JPEG, GIF (first frame), and WebP (first
  animation frame) through new pure-Rust crates (`jpeg-decoder`, `gif`,
  `image-webp`; see `docs/licenses.md`), adds 90° clockwise **Rotate**, and a
  **Slideshow** through sibling images in the same folder (3 s per slide,
  wraps, stops on a read error); markers `RUSTYOS_PREVIEW_ROTATE`,
  `RUSTYOS_PREVIEW_SLIDESHOW`, `RUSTYOS_PREVIEW_SLIDE`. **Files** adds
  **Copy**, **Cut**, and **Paste** footer buttons and Ctrl+C/X/V, backed by
  new `files` helper operations `--copy <src> <dst>` and `--remove <path>`
  (home-only, no overwrite, no symlinks or `..`; copy capped at 32 MiB and
  512 entries, remove at 4,096 entries; host fallback for unit tests).
  **Notifications:** clicking the menu bar clock opens a notification center
  with Do Not Disturb, Clear, and a list (newest first) that records timer
  completion and saved screenshots; markers `RUSTYOS_NOTIFICATIONS_OPEN`,
  `RUSTYOS_NOTIFICATIONS_DND`, `RUSTYOS_NOTIFICATIONS_CLEARED`, and
  `RUSTYOS_NOTIFICATION`. **Clipboard and window polish:** the shared desktop
  clipboard now works in Notes (Ctrl+C/X/V), Calculator (Ctrl+C copies the
  display), Reminders (Ctrl+V paste), Terminal (Ctrl+V paste), and Files
  (Copy/Cut also places the path on the clipboard); the app menu adds **Full
  Screen** (fills the workspace, toggles back to the old rect); Alt+Tab and
  Shift+Alt+Tab show a switcher overlay for 1.5 s or until the next non-Tab
  key or click. **Launcher** now mixes apps, Settings pages, unfinished open
  Reminders, and home file/folder names (depth 2, skips hidden entries,
  `Applications`, `Trash`, and `node_modules`; at most 12 files and 24 total
  results); click or Enter opens the choice, marker `RUSTYOS_SEARCH_OPEN`.
  Host checks passed: `cargo fmt --all --check`, host and musl clippy with
  `-D warnings`, and 246 workspace tests (including five new desktop-polish
  UI tests for Preview rotation/slideshow, Files copy/cut/paste buttons,
  notification center DND/clear, Launcher mixed search, and clipboard +
  Full Screen + Alt+Tab overlay).   Built `test.iso` (111,671,296 bytes, SHA-256
  `db746882…`, initramfs 94,566,380 bytes); the self-test was extended to
  20 checks and passed 20/20 in QEMU on DRM + FAT16 disk (`uptime_ms=27270`),
  and `tests/qemu-smoke.mjs` passed on the ISO (desktop ready 23,825 ms
  wall, persistence reboot 26,288 ms; 44 screenshots, 20 frames, guest uptime
  690,680 ms). The smoke test checks notifications DND/Clear, Preview
  rotate/slideshow, Files copy/cut/paste, Full Screen, Launcher Settings/file
  search, Alt+Tab overlay capture, and Calculator Ctrl+C. The first CI run
  after the feature commit (`52156961803` at docs commit `c9f6a03`) failed in
  the smoke Wine API probe step: a timed-out Wine app could leave child
  processes and wineserver alive, keeping deleted prefix files on `/tmp`.
  Commit `81f70c7` reaps the Wine process group on timeout and exit (plus a
  Unix unit test) and makes the smoke probe fail fast with its real exit code;
  local QEMU self-test (20/20) and smoke passed again. GitHub Actions run
  `52161538518` at `81f70c7` passed both jobs (`Licenses, bans, advisories,
  sources` and `Format, lint, test, ISO, QEMU smoke`; report in B-005). Still deferred from the brainstorm: Photos grid app and
  set-as-wallpaper, Files multi-select/search/ZIP/Open With UI, reminder due
  times while Clock is closed, and Notes content search.
- **Clock, Preview, Calculator history, and Alt+Tab (2026-12-27):** the
  desktop now has twelve built-in apps. **Clock** (dock index 10) shows UTC
  session time and date with a stopwatch (Start/Pause, Reset, shows MM:SS or H:MM:SS) and a 1–60
  minute countdown timer (default 5, −1/+1 minute, Start/Pause, Reset,
  `Time's up!` at zero); the session loop wakes every 250 ms only while a
  stopwatch or timer runs and redraws only when the displayed second or
  finished state changes. **Calculator** adds a history side panel that keeps
  up to 30 results, newest first: six rows are visible at a time, the mouse
  wheel scrolls through the rest (with a visible-range footer), clicking a row
  recalls its result, **Clear** empties the list (AC keeps history), and =
  on a fresh result adds no entry. **Preview** (dock index 11) opens `.png` files
  clicked in Files, with Fit, 50%, 100%, and 200% zoom; it reads through the
  existing `files` helper profile (4 MiB cap) and decodes 8-bit RGBA, RGB,
  grayscale, and grayscale-alpha PNGs up to 4096 px per side and 8,000,000
  pixels (the seven sandbox profiles are unchanged). **Alt+Tab** and
  **Shift+Alt+Tab** cycle focus through non-minimized windows; init delivers
  `Key::Tab` while Alt is held. New markers:   `RUSTYOS_CALC_EVAL`,
  `RUSTYOS_CALC_HISTORY_RECALL`, `RUSTYOS_CALC_HISTORY_CLEARED`,
  `RUSTYOS_CLOCK_STOPWATCH`, `RUSTYOS_CLOCK_TIMER`,
  `RUSTYOS_CLOCK_TIMER_DONE`, `RUSTYOS_PREVIEW_OPEN`,
  `RUSTYOS_PREVIEW_ZOOM`, and `RUSTYOS_WINDOW_SWITCH`. The self-test now runs
  15 checks (added Clock and Preview; the Calculator check also verifies
  history); direct QEMU runs passed 15/15 on DRM + disk and fbdev + RAM, and
  the QEMU smoke test drives Calculator history recall, stopwatch/timer,
  Alt+Tab to the previously focused window, and Preview (Dock empty state,
  then the saved screenshot opened from Files at Fit and 100% zoom).
- **Display fallbacks:** initramfs includes DRM drivers for common virtual
  GPUs (QEMU standard VGA, Cirrus, QXL, VirtualBox, VMware, Hyper-V, and
  generic UEFI simple-framebuffer) and init loads them after virtio-gpu;
  QEMU standard VGA, Cirrus, and QXL verified on 2026-12-19; VirtualBox
  7.2.24 VMSVGA (1280x800) and VBoxSVGA (1024x768) verified on 2026-12-19
  with legacy BIOS and UEFI (64 MB VRAM, 3D off) and with legacy BIOS
  (16 MB VRAM, 3D on).
- **Page flips, broker, app profiles, off-disk backup (ADR 0012):** DRM
  double-buffered page flips with vblank completion events (`sync=page-flip`
  verified on QEMU virtio-gpu, standard VGA, Cirrus, and QXL; `dirtyfb`/fbdev fallbacks), a uid 1001
  display/input broker over `/run/rustyos` Unix sockets + checksummed frame
  file, session Landlock without a broad `/dev` rule, additive per-app
  Landlock helpers for Terminal/Files/Notes/Settings/Calculator/Gallery, and
  off-disk ext4 backup mirror/retention/free-space-safe prune, boot-time
  boot restore, schema v2 marker, and a Settings Restore Latest Backup button.
- **Ext4 install target and recovery (ADR 0011):** `rustyos-image-builder data
  --layout ext4 --size-mib <n>` builds a blank MBR disk with a Linux `0x83`
  partition. `rustyos.install=1` writes the MBR when needed, formats
  `/dev/vda1` with pinned Alpine `mke2fs`, logs `RUSTYOS_INSTALL`, runs
  `e2fsck`, and mounts ext4 with Unix permissions; later ext4 boots run
  `e2fsck` before mount (`RUSTYOS_FSCK`). The initramfs contains pinned
  `e2fsprogs` 1.47.4-r0 tools/libraries/musl loader plus `ext4`/`jbd2`
  modules, and `/bin/rustyos-install` / `rustyos-install [device]` for root
  use. `rustyos.recovery=1` loads persistence, checks/mounts `/home`, logs
  `RUSTYOS_RECOVERY_READY mode=rescue`, and starts the root BusyBox shell.
  QEMU modes cover ext4 install, ext4 reboot fsck, and recovery shell.
- **Lock screen and Terminal app sandbox (ADR 0011):** normal desktop boots
  start on a lock screen using salted iterated SHA-256 in
  `/home/.rustyos-auth` (fresh password `rusty`; `rustyos.lock=0` skips it);
  wrong passwords log `RUSTYOS_LOCK_DENIED`, the right one logs
  `RUSTYOS_LOCK_UNLOCKED`, System menu → Lock Screen re-locks. Terminal runs
  through `/init --app-sandbox terminal` with a second stricter Landlock layer
  that denies `/dev/zero`, `/dev/dri/card0`, and other raw devices while
  allowing `/dev/null`, home/tmp writes, and read-only backups; boot
  self-tests include `RUSTYOS_APP_SANDBOX_SELFTEST` and smoke checks the
  lock/app-sandbox markers and outcomes.
- **Reminders app (2026-12-23):** tenth built-in app with an input field, Add
  button, clickable done toggles, delete controls, and open/done counts.
  Tasks save as `[ ]`/`[x]` lines in
  `/home/rusty/.config/rustyos/reminders.txt` through a new `reminders`
  Landlock helper profile (the seventh profile, config directory writable like
  Settings); the boot app-sandbox self-test now covers seven profiles. QEMU
  smoke adds and completes a reminder through the UI, checks the saved line
  on the raw data disk, and after reboot reopens Reminders and toggles the
  restored task back to open.
- **App Installer and compatibility engine (2026-12-22):** ninth built-in app
  (Available / Installed / Runtimes), `/bin/rustyos-run` CLI (`list`, `scan`,
  `info`, `install`, `run`, `remove`, `runtimes`), `/init --app-sandbox
  compat`, and six seeded samples under `Downloads/`:
  `Hello-RustyOS-1.0-linux.tar.gz`, `Hello-RustyOS-XZ-1.0-linux.deb`,
  `Hello-RustyOS-ZSTD-1.0-linux.deb`, `Hello-RustyOS-RPM-1.0-1.x86_64.rpm`,
  `Hello-RustyOS-Alpine-1.0-r0.apk`, and `Hello-Windows.exe`. Installs static
  x86-64 Linux ELF and shell apps,
  `.deb` (gzip/xz/zstd/uncompressed), `.rpm` (gzip/xz/zstd/uncompressed),
  Alpine `.apk`, `.tar`, and `.tar.gz` into
  `/home/rusty/Applications/<id>/` with a `rustyos-app.conf` manifest; dynamic
  ELF without a present linker and AppImage are rejected cleanly. Validates
  and stages Windows `.exe`/`.msi` (PE/OLE; Wine), macOS `.dmg` (UDIF `koly`;
  Darling adapter), and Android `.apk` (ZIP + binary manifest;
  Waydroid/ADB); a bundled 64-bit Wine 11.21 runtime runs x86-64 console
  `.exe` apps (prefix in `/tmp/rustyos-wine/<id>`, 120-second timeout), while
  MSI and the macOS/Android adapters need a runtime. Safety bounds: 96 MiB
  package, 128 MiB extraction and zstd/xz decompression, 4,096 files,
  path-traversal/symlink-escape rejection, no maintainer scripts. Package
  signatures and distro checksums are not verified; `.deb`, `.rpm`, and
  Alpine `.apk` probes and manifests show `Package signatures are not
  verified.` Test-only fixtures in `Documents/.rustyos-test/` cover an invalid
  AppImage, a 10-minute Windows sleeper, a DMG, an Android APK, and an MSI
  header stub. QEMU smoke installs and runs the Linux tar.gz (`Hello from
  RustyOS!`) and keeps it installed for a post-reboot run check, installs,
  runs, and removes the Alpine `.apk` (`Hello from RustyOS Alpine!`), the
  zstd-payload RPM (`Hello from RustyOS RPM!`), the xz `.deb` (`Hello from
  RustyOS XZ!`), the zstd `.deb` (`Hello from RustyOS ZSTD!`), and
  `Hello-Windows.exe` via Wine (`Hello from Windows on Wine!`) through the
  UI, checks refresh and the invalid AppImage error, runs `Sleep-Windows.exe` until the
  120 s Wine timeout (`timed_out=true`), checks CLI install/run for every
  seeded format plus negative/staging paths, checks that staged DMG/Android
  launches fail with the missing-runtime error, stages the MSI stub, checks
  its disabled-launch error exits 1, and removes it (`wine msiexec /i` on the
  stub ended the desktop session during testing, so MSI launch is disabled),
  and verifies an installed app still runs after a reboot on the same data
  disk.
- Interactive software-rendered shell: menu bar, Dock with hover labels,
  desktop icons, Launcher search, Control Center, About dialog, confirm
  dialogs.
- Window manager: open, focus, move, resize, zoom, minimize, close, tile
  left/right.
- Built-in apps: Files, Terminal (real BusyBox `sh`), Notes, Calculator
  (with clickable history), Clock (stopwatch and timer), Preview (PNG viewer
  with zoom), six-page System Settings (Appearance, Desktop, Display,
  Accessibility, Date & Time, System), Wallpaper Gallery (four original
  procedural wallpapers), Calendar, Activity Monitor, App Installer, and
  Reminders. Files adds New File, Rename, row selection, Move to Trash, and
  PNG opening in Preview; Notes adds Ctrl+A/C/X/V clipboard edits; Terminal
  adds Up/Down history; Reminders adds a saved checklist; Control Center adds
  **Take Screenshot** (clean desktop PNG in `Pictures/`); Alt+Tab switches
  windows.
- Real evdev input: virtio keyboard, virtio tablet, PS/2 mouse, USB HID
  modules; US keymap and modifier handling; event-driven idle loop.
- Live theme, desktop, display, accessibility, and clock settings with
  settings saved to `/home/rusty/.config/rustyos/settings.toml`; Reset
  Appearance resets appearance options, Reset All Settings restores all
  defaults, and Restore Latest Backup reloads settings and the clock.
- `rustyos.test=1` desktop self-test verified in QEMU (15/15 checks,
  including Reset Appearance, Files create/rename/Trash, Calendar month
  navigation, Activity Monitor refresh, Reminders add/complete save,
  Calculator history, Clock stopwatch/timer, Preview open/zoom, and
  screenshot PNG save), automated in `tests/qemu-boot-modes.mjs`.
- Direct DRM/KMS dumb-buffer presentation on `/dev/dri/card0`
  (`SETCRTC`, XRGB8888, `DIRTYFB`) with `/dev/fb0` fallback (ADR 0007; ADR
  0012 replaced this with double-buffered page flips and a broker).
- Optional persistent MBR-partitioned FAT16 home disk (`rustyos-data.img`,
  partition `0x0E` at LBA 2048, mounted `/dev/vda1` with legacy `/dev/vda`
  fallback), sizes 8..=1024 MiB, deterministic generator, read-only `check`
  command, RAM fallback when absent or `rustyos.persistence=off`, and
  notes/settings verified across a reboot.
- `rustyos.reset=1` boot option backs up `/home/rusty` to
  `/home/.rustyos-backups/reset-<ms>`, syncs, then removes contents before
  seeding defaults; verified on a shared disk (`removed=6`, then 12/12
  self-test).
- Session Landlock + seccomp-bpf sandbox (ADR 0009): `PR_SET_NO_NEW_PRIVS`,
  read-only root, `/home/rusty`, `/tmp`, seccomp denylist with `clone3` fallback
  and `clone` namespace-flag denial, fail-closed exit code 14, and
  boot-log/probe verification. ADR 0012 removed the broad `/dev` grant
  (session keeps `/dev/null` and `/run/rustyos`); Terminal's write to
  `/proc/self/comm` is denied in the smoke test.
- `rustyos.reset=1` backs up `/home/rusty` to `/home/.rustyos-backups/reset-<ms>`
  before removing contents; a failed backup skips the reset. Verified on-disk
  in the boot-mode reset case (`files=5 bytes=1582 removed=6`).
- `rustyos-restore` command (also `/bin/rustyos-restore`, `rustyos-init
  restore`): `list` shows reset backups; `latest` or an explicit
  `reset-<ms>` restores one into `/home/rusty` with `/tmp` staging and
  rollback, name validation, `RUSTYOS_HOME_RESTORE` logs, unit tests, and a
  sandboxed QEMU restore self-test (`rustyos.test=restore`, ADR 0010).
- Removed the `no_timer_check` TCG workaround from the default command line
  after clean boots in all 9 boot modes and both smoke boots; diagnostic
  `apic=debug`/`loglevel=7` runs also booted without the option. B-002 later
  reopened intermittent when the shared host slowed; it was then reproduced as
  a TCG host-stall race in Linux's TSC timer check and mitigated in the TCG
  test scripts and VM launcher with `-cpu qemu64,-tsc`; see `docs/blockers.md`.
- Root PID 1 supervisor plus separate non-root desktop session (uid/gid 1000)
  with `/tmp` ready/go handoff, framebuffer release, device group grants, and
  exit codes for confirmed PowerOff/Reboot/no-display/failed-self-test.
  Terminal executes directly as the non-root session user and logs
  `RUSTYOS_TERMINAL_EXEC user=rusty mode=direct` (BusyBox `su` only as
  privileged fallback). Failed self-tests exit with code 13 and log
  `RUSTYOS_TEST_DONE ... ok=false`; crashes/timeouts fall back to the
  compatibility shell instead of silent poweroff. `rustyos.desktop=off`
  rescue shell fixed with `setsid cttyhack` and no tty warning; full
  session/sandbox work remains below.
- Direct `mount(2)`, `sethostname(2)`, `finit_module(2)`, and `sync(2)` calls
  through the marked `rustyos-sys` FFI crate, ordered module loading with a
  BusyBox fallback, and splash/desktop startup overlap.
- Automated `tests/qemu-boot-modes.mjs` coverage (script expectations):
  DRM/disk self-test 15/15, fbdev/RAM fallback 15/15, reset-on-disk 15/15,
  restore-command self-test under the session sandbox, legacy FAT16 superfloppy
  on `/dev/vda` 15/15, interactive `desktop=off` shell; seven-profile
  app-sandbox self-test; Launcher open state marked with
  `RUSTYOS_LAUNCHER_OPEN` to avoid flaky pixel-only retries. On the 2026-12-27
  Clock/Preview build, the DRM/disk and fbdev/RAM self-test modes passed
  directly in QEMU (15/15, `profiles=7`); the full 21-mode rerun is blocked by
  Windows Defender on temporary ISOs. Full-range FAT16 geometry tests cover
  8..=1024 MiB.
- Interactive VM launcher `tests/run-vm.mjs`: auto-detects QEMU and UEFI
  firmware, uses a temporary copy of `rustyos-data.img` by default, and
  supports `--no-disk`, `--data-out <path>`, `--serial`, `--display`,
  `--check`, and `--print`. Verified end-to-end by booting to
  `RUSTYOS_DESKTOP_READY` with `--display none --serial --no-disk`.
- Failure-path QEMU coverage: `rustyos.test=crash` verifies PID 1 falls back
  to the shell self-test when the session exits without a power action;
  `rustyos.test=timeout` verifies the 30 s handoff timeout, kill, and shell
  fallback. `rustyos.test=1 rustyos.splash_ms=2500` verifies the splash hold
  is at least 2500 ms.
- Stress coverage: window lifecycle loop test (open all eight apps, minimize,
  restore, close all, repeat 8 rounds) and a 150-file Files listing test.
- Menu-bar clock width is fixed to the widest date/time text so the search
  and Control Center icons do not move when the clock changes; the shell logs
  `RUSTYOS_MENU_BAR search_x=... control_x=...` and the smoke test clicks
  those reported centers.

## Kernel and boot

- Create the pinned `linux-rustyos` fork as a thin patch set over Linux LTS
  and add `rustyos_defconfig` (PREEMPT_DYNAMIC with full default, sched_ext,
  Btrfs + zstd, zram swap, io_uring, hardened usercopy, KSPP hardening,
  `CONFIG_RUST=y`, upstream Rust-for-Linux; the pinned kernel already enables
  Landlock and seccomp, which the session uses).
- Signed UKI-ready boot layout, measured boot hooks, Rust UEFI loader
  evaluation/replacement, and early graphics (simpledrm) so the splash shows
  before DRM module load.
- Bring-up on real hardware and accelerated QEMU/KVM; meet the under-5 s
  boot target on a reference host (B-001).
- ISO 9660 builder extensions if needed: nested directories, Rock Ridge or
  Joliet, larger root directory, configurable volume timestamps, isohybrid
  disk booting (the current ISO boots as a CD-ROM through El Torito BIOS and
  UEFI entries).
- Test display fallbacks on VMware and Hyper-V hosts (VirtualBox VMSVGA
  and VBoxSVGA tested on 2026-12-19).

## Display and shell

- Wayland display server/compositor layer on smithay or a lower-level
  Vulkan/GLES stack, on top of the existing DRM/KMS backend: frame callbacks,
  zero-copy buffers, direct scanout, XWayland, required Wayland protocols,
  server-side window decorations, watchdog/recovery shell. DRM
  double-buffered page flips with vblank completion events and a dirtyfb
  fallback exist; no Wayland or GPU work yet (B-004 open).
- GPU Liquid Glass shaders: backdrop blur (12/24/48 px tiers), refraction,
  chromatic aberration at edges, precompiled shaders, SDF mask caches. Keep
  the CPU renderer as the software/llvmpipe fallback.
- Faster full redraws: optimize software compositing for theme/wallpaper
  changes or limit damage to changed layers; measure real-hardware frame
  times and input-to-photon latency.
- Advanced shell features: Dock magnification, pinned apps, stacks, widgets,
  Mission Control, Launchpad, Stage Manager, Quick Look, notifications,
  hot corners, Dynamic Island, multi-user login, window fullscreen, keyboard
  navigation/focus ring, desktop/context menus, drag-and-drop files, a visual
  Alt+Tab switcher overlay. (A single-user lock screen, Control Center
  screenshots, Terminal history, Notes clipboard shortcuts, and bare
  Alt+Tab/Shift+Alt+Tab window cycling exist.)
- More built-in apps and settings: Text Editor, Weather, Music, Photos,
  Archive Utility, Disk Utility, Installer, Software Update, Help, web
  browser, mail client, terminal tabs; localization catalog; sound; screen
  reader and contrast settings. (Calendar, Activity Monitor, App Installer,
  Reminders, Clock, and Preview now exist.)
- Networking and connectivity: TCP/IP stack setup, Wi-Fi/Ethernet manager,
  DHCP, DNS, firewall, remote access, and browser engine. The preview boots
  with no network configuration.
- Printing, audio playback/recording, power management, user accounts and
  permissions UI, file associations, and desktop search.

## Persistence and system

- Extend the ext4 install path with disk encryption/key management and a
  fuller installer (bootloader, partition layout beyond one Linux partition).
  Off-disk ext4 backup mirror, retention prune/delete (root-only), boot-time
  restore, a home schema v2 marker/pre-upgrade backup, and a Settings restore
  button now exist; still open: a restore UI click flow with confirmation and
  progress, merge/selective restore, real schema migrations, and non-root
  backup management. Keep the MBR/FAT16 generator, `check`/reset flows, and
  local reset backup/restore command as a simple fixture (B-007 remaining
  gaps; ADR 0012).
- Full Linux base userland beyond BusyBox + static Rust init; FHS layout with
  `/System` and `/Applications`; typed `rustyos.toml` config service; service
  supervision and session manager.
- `.rapp`   package format, signing and signature verification, sandbox/permission
  manifest, installer, atomic A/B updates with rollback, recovery
  environment.
- Build on the non-root desktop session split, session-wide Landlock +
  seccomp policy, single-user lock screen, uid 1001 display/input broker, and
  seven per-app file profiles: installed apps now run in their own helper
  process with per-app Landlock and seccomp policies (own folder, private
  temp folder, read-only approved files); still open are mount namespaces,
  separate app users, a shared-memory/damage frame protocol, multi-user
  authentication, and service supervision (B-008 remaining gaps; ADR 0012).
- Linux app compatibility corpus expansion: glibc/musl dynamic-linker
  userland or runtime bundles, dependency resolution for `.deb`/`.rpm`/Alpine
  packages, AppImage/SquashFS support, and desktop-entry launch integration
  (the initial `rustyos-run` engine, App Installer, native static/shell app
  launch, and per-app process isolation for installed apps now exist). Still
  open: a real-world Debian fixture (the real pinned BusyBox Alpine `.apk` is
  the only real distro package in the host tests), signed-package
  verification, and mount namespaces or separate users for stronger
  installed-app isolation.
- Fuller bundled runtimes for the App Installer adapters: a basic 64-bit Wine
  runtime is now bundled in the initramfs (Wine 11.21 from pinned Alpine
  v3.25 APKs, never vendored; x86-64 console `.exe` apps with a `/tmp` prefix
  and 120-second timeout, verified with `Hello-Windows.exe` and a 120 s
  timeout test in QEMU). Still open: FreeType fonts and an X11/desktop
  display path, 32-bit Windows support, real MSI install verification behind
  an isolated msiexec path (MSI launch is disabled; QEMU checks the stub's
  staging and disabled-launch error), RWR wrapper
  service and prefix management, DXVK/VKD3D-Proton optional components, paint
  and decoration identity, a Windows compatibility corpus and matrix, a
  Darling adapter, and Waydroid/ADB support. macOS and Android only have
  plug-in discovery and launch adapters today.

## Verification and performance

- Extend CI beyond the smoke and BIOS boot checks (for example the 21-mode
  boot-mode matrix) and measure boot time on a KVM runner (B-001).
- Test the ISO on real hardware and multiple UEFI firmwares.
- Expand benchmarks: idle CPU regression budget, input-to-photon latency,
  memory at rest, full-theme redraw timing, GPU vs software comparison;
  performance budget enforcement.
- Stress test: memory baseline checks, logging, crash reports, long idle and
  many-file Notes cases (window lifecycle loops and a 150-file Files listing
  test are now covered).
