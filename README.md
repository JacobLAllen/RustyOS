<p align="center">
  <img src="docs/screenshots/desktop.png" alt="RustyOS desktop with menu bar, desktop icons, and Dock" width="100%">
</p>

<h1 align="center">RustyOS</h1>

<p align="center">
  <strong>A small Linux desktop built in Rust.</strong><br>
  Software-rendered. Sandboxed. Boots from one ISO.
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue?style=for-the-badge"></a>
  <img alt="Version 0.2.0" src="https://img.shields.io/badge/version-0.2.0-f97316?style=for-the-badge">
  <img alt="Rust 1.100.1" src="https://img.shields.io/badge/Rust-1.100.1-dea584?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="Boot: BIOS and UEFI" src="https://img.shields.io/badge/boot-BIOS%20%2B%20UEFI-3b82f6?style=for-the-badge">
  <img alt="Display: DRM/KMS page flips" src="https://img.shields.io/badge/display-DRM%2FKMS-22c55e?style=for-the-badge">
</p>

**RustyOS 0.2.0 — Interactive Desktop Preview** is a Linux-based desktop prototype with an original, Liquid Glass-inspired interface written in Rust. The desktop is drawn by a Rust CPU software renderer and presented through double-buffered DRM/KMS page flips. It is **not** Wayland, and it has no GPU shaders, backdrop refraction, X11, Electron, web, GTK, Qt, or Wine layers.

The [architecture guide](docs/architecture.md) explains the boot, session, display, and rendering design. The [security model](SECURITY.md) lists the sandbox and its limits.

| | |
|:--|:--|
| **Release** | 0.2.0 — Interactive Desktop Preview |
| **Boot** | x86-64 hybrid ISO with legacy BIOS and UEFI boot entries |
| **Display** | Rust CPU software renderer; DRM/KMS double-buffered page flips, `SETCRTC`+`DIRTYFB` fallback, `/dev/fb0` fbdev fallback |
| **Input** | evdev keyboard and mouse/touchpad devices |
| **Session model** | Root PID 1 supervisor, uid 1001 display/input broker, uid 1000 desktop and Terminal under Landlock + seccomp |
| **Storage** | 64 MiB FAT16 `/home` disk, or ext4 install target; reset backups, restore command, optional off-disk backup |
| **Built-in apps** | Files, Terminal, Notes, Calculator, Settings, Wallpaper Gallery, Calendar, Activity Monitor, Trash |
| **Tested on** | QEMU 11.1.0 (TCG; UEFI and BIOS; virtio-gpu, standard VGA, Cirrus, QXL) and VirtualBox 7.2.24 (VMSVGA, VBoxSVGA; BIOS and UEFI) |
| **Not included** | GPU shaders, backdrop refraction, Wayland, X11, networking and a browser, audio, a package manager, separate app processes, mount namespaces, multi-user login, real-hardware GPU support |

## Screenshots

Real 1280×800 captures from RustyOS running in QEMU with UEFI firmware and virtio-gpu. On a fresh image, the lock-screen password is `rusty`.

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/gallery.png" alt="Wallpaper Gallery window in RustyOS showing four original wallpapers" width="100%">
      <br>
      <sub><b>Wallpaper Gallery</b> — four original procedural wallpapers; Orchid selected.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/settings.png" alt="Settings window with live appearance and system options" width="100%">
      <br>
      <sub><b>Settings</b> — six pages for appearance, desktop, display, accessibility, date and time, and system.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/files.png" alt="Files app showing the Documents folder" width="100%">
      <br>
      <sub><b>Files</b> — browse <code>/home/rusty</code>, make folders and files, rename, move to Trash, and open text files in Notes.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/notes.png" alt="Notes app with a saved text file in dark theme" width="100%">
      <br>
      <sub><b>Notes</b> — edit and save text files with clipboard shortcuts; the toolbar shows <code>Saved</code>.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/calendar.png" alt="Calendar app showing December 2026 with day 19 selected" width="100%">
      <br>
      <sub><b>Calendar</b> — month grid with Today, month arrows, and a selected-day panel.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/activity.png" alt="Activity Monitor showing CPU, memory, uptime, load average, and process list from /proc" width="100%">
      <br>
      <sub><b>Activity Monitor</b> — live CPU, memory, uptime, load average, and processes from <code>/proc</code>.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/terminal.png" alt="Terminal app running BusyBox sh as user rusty with sandbox checks" width="100%">
      <br>
      <sub><b>Terminal</b> — real BusyBox <code>sh</code> as user <code>rusty</code>; sandbox denials and restore command shown.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/calculator.png" alt="Calculator app showing 6 times 7 equals 42" width="100%">
      <br>
      <sub><b>Calculator</b> — keyboard and on-screen input; <code>6 × 7 = 42</code>.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/launcher.png" alt="Launcher search open over the Wallpaper Gallery" width="100%">
      <br>
      <sub><b>Launcher</b> — search installed apps from the menu bar.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/control-center.png" alt="Control Center with theme, accent, and transparency controls" width="100%">
      <br>
      <sub><b>Control Center</b> — switch theme, accent, and Reduce Transparency live, or take a PNG screenshot.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/system-menu.png" alt="RustyOS system menu open over the Notes window" width="100%">
      <br>
      <sub><b>System menu</b> — About This System, System Settings, Wallpaper Gallery, Lock Screen, Restart, and Shut Down.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/shutdown-confirm.png" alt="Shut Down RustyOS confirmation dialog" width="100%">
      <br>
      <sub><b>Shut down confirmation</b> — warns about unsaved notes or no data disk, then powers off the VM cleanly.</sub>
    </td>
  </tr>
</table>

### Boot and lock screen

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/splash.png" alt="RustyOS boot splash with logo and progress bar" width="100%">
      <br>
      <sub><b>Boot splash</b> — RustyOS logo, progress bar, and the line “Linux underneath · Built in Rust”.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/lock-screen.png" alt="RustyOS lock screen with password field" width="100%">
      <br>
      <sub><b>Lock screen</b> — an opaque cover hides the desktop; wrong passwords are denied, and <code>rusty</code> + Enter unlocks a fresh image.</sub>
    </td>
  </tr>
</table>

### Also tested in VirtualBox

<table>
  <tr>
    <td width="50%">
      <img src="docs/screenshots/virtualbox-lock.png" alt="RustyOS lock screen running in VirtualBox" width="100%">
      <br>
      <sub><b>VirtualBox 7.2.24 lock screen</b> — VMSVGA, BIOS, 64 MB VRAM, 3D off.</sub>
    </td>
    <td width="50%">
      <img src="docs/screenshots/virtualbox-desktop.png" alt="RustyOS desktop running in VirtualBox" width="100%">
      <br>
      <sub><b>VirtualBox 7.2.24 desktop</b> — 1280×800, unlocked with <code>rusty</code>.</sub>
    </td>
  </tr>
</table>

The test scripts save fresh screenshots, serial logs, and VirtualBox captures under `artifacts/`.

## Highlights

| Feature | What it does |
|:--|:--|
| 🪟 **Window manager** | Open, focus, move, resize, zoom, tile left or right, minimize, and close windows. Rounded glass-style windows with shadows and sheen. |
| 🎨 **Live appearance** | Dark Glass, Light Glass, and Classic themes; selectable accent colors; four procedural wallpapers; Reduce Transparency; Low/Medium/High brightness and Night Light. |
| 🗓️ **Everyday tools** | Calendar month view, Activity Monitor with live CPU, memory, uptime, load, and process data from `/proc`, real PNG screenshots saved to `Pictures`, and Notes clipboard shortcuts. |
| ♿ **Accessibility** | Reduce Motion, Increase Contrast, Larger Pointer, 24-hour clock, and show-date toggle. |
| 🔒 **Lock screen** | Salted iterated SHA-256 login. The cover hides the desktop, wrong passwords are denied, and the password is never logged. |
| 💾 **Persistence** | A data disk mounts at `/home`. Notes and settings survive reboot. Reset backs up first; restore can use local or off-disk backups. |
| 🛡️ **Sandbox** | Root PID 1 supervisor, uid 1001 display/input broker, and uid 1000 desktop session. Landlock + seccomp stay active, with extra per-app helper profiles. |
| 📦 **One-command build** | Pinned kernel, initramfs, BusyBox, Limine, display drivers, and e2fsprogs inputs with SHA-256 checks build `test.iso` and a blank data disk. |

### Desktop tour

- **Desktop icons**: Home, Documents, and Trash open in Files.
- **Dock**: Files, Terminal, Notes, Calculator, Settings, Wallpaper Gallery, Calendar, Activity Monitor, and Trash. Hover shows a label; click opens or focuses the app.
- **Menu bar**: RustyOS menu (About This System, System Settings, Wallpaper Gallery, Lock Screen, Restart, Shut Down), active app menu with tile left/right, Launcher search, Control Center (including **Take Screenshot** to `Pictures/Screenshot-<unix>.png`), and clock.
- **Windows**: drag the title bar to move; drag the bottom-right grip to resize; traffic-light buttons close, minimize, and zoom.
- **Lock again**: **RustyOS → Lock Screen** re-locks the desktop.

### Built-in apps

| App | What you can do |
|:--|:--|
| 🗂️ **Files** | Browse `/home/rusty`, enter folders, create folders and files, rename the selected entry, move it to Trash, and open text files in Notes. Listing, reads, writes, renames, and folder creation use the `files` helper profile. |
| 💻 **Terminal** | Run real BusyBox `sh` as `rusty` with prompt `rusty@rustyos:<cwd> $`. Try `id`, `uname -r`, `ls /home/rusty`, or `echo hello`. Up/Down recalls command history. It cannot write `/etc/passwd`, `/proc/self/comm`, or paths outside `/home/rusty` and `/tmp`; raw `/dev` nodes such as `/dev/zero` and `/dev/dri/card0` are denied while `/dev/null` is allowed. |
| 📝 **Notes** | Type, then click Save or press Ctrl+S. Ctrl+A selects all; Ctrl+C, Ctrl+X, and Ctrl+V copy, cut, and paste through the desktop clipboard. Saves run through the `notes` helper profile (`Documents` and `Projects` only). The welcome note is `/home/rusty/Documents/Welcome.txt`. |
| 🧮 **Calculator** | Use the keyboard (`6*7`, Enter) or on-screen buttons. |
| ⚙️ **Settings** | Six pages: Appearance, Desktop, Display, Accessibility, Date & Time, and System. Changes apply live and save through the `settings` helper profile. **Reset Appearance** restores only theme, accent, transparency, and wallpaper. **Restore Latest Backup** runs the real restore command (local first, then off-disk). |
| 🖼️ **Wallpaper Gallery** | Four original procedural wallpapers: Aurora, Dune, Tide, and Orchid. |
| 🗓️ **Calendar** | Month grid with previous/next month arrows, Today, and clickable days; opens on the session date. |
| 📊 **Activity Monitor** | Reads live CPU busy percentage, memory use, load average, uptime, and process count and resident memory from `/proc`, with a Refresh button. |
| 🗑️ **Trash** | Opens the Trash folder in Files from the Dock; Files moves deleted entries to `/home/rusty/.local/share/Trash/files`. |

## Architecture at a glance

RustyOS splits privilege across three processes: a root supervisor, a display/input broker, and a non-root desktop session. The session draws frames as RGBA8 pixels and sends them to the broker through `/run/rustyos` Unix sockets and a shared frame file. The broker owns DRM/KMS and evdev input.

```mermaid
flowchart LR
    subgraph boot["Boot"]
        firmware["BIOS / UEFI firmware"] --> limine["Limine bootloader"]
        limine --> kernel["Linux kernel + initramfs"]
    end

    subgraph root["Root supervisor - PID 1"]
        init["rustyos-init"]
    end

    subgraph broker["Display + input broker - uid 1001"]
        drm["DRM/KMS page flips + evdev input"]
    end

    subgraph session["Desktop session - uid 1000"]
        shell["rustyos-shell + apps"]
    end

    home["/home/rusty - FAT16, ext4, or tmpfs"]
    screen["Screen"]

    kernel --> init
    init --> drm
    init --> shell
    init --> home
    shell -- "RGBA8 frame + damage regions" --> drm
    drm -- "double-buffered page flip" --> screen
    drm -- "input events" --> shell
```

### Security model

- **Root PID 1 supervisor (`rustyos-init`)**: handles mounts, modules, splash, device grants, and starts the broker and session.
- **Display and input broker (uid 1001, gid 1000)**: the only process with raw `/dev/dri/card0` access. It runs under its own Landlock + seccomp policy with a shared frame file and Unix sockets in `/run/rustyos`.
- **Desktop session (uid 1000, `rusty`)**: `rustyos-shell` and Terminal run with session-wide Landlock + seccomp (`PR_SET_NO_NEW_PRIVS`; `/dev/null` and `/run/rustyos` allowed, raw `/dev` blocked). It exits with code 14 if sandbox probes fail.
- **Per-app helpers**: Terminal, Files, Notes, Settings, Calculator, and Gallery profiles add a second Landlock layer. Terminal can write only `/home/rusty` and `/tmp`; raw `/dev` nodes are denied except `/dev/null`.
- **Lock screen**: reads `/home/.rustyos-auth` (salted iterated SHA-256). An opaque dark cover hides the desktop; wrong passwords are denied and the password is never logged.

The model is process separation plus Landlock and seccomp. It has no mount namespaces, separate app processes, multi-user login service, or service supervision. See [SECURITY.md](SECURITY.md) and [docs/architecture.md](docs/architecture.md).

### Display support

| Backend | Status |
|:--|:--|
| DRM/KMS page flips (`/dev/dri/card0`, double dumb buffers) | Verified on QEMU virtio-gpu, standard VGA (bochs), Cirrus, and QXL, and VirtualBox VMSVGA/VBoxSVGA |
| `SETCRTC`+`DIRTYFB` fallback, `/dev/fb0` fbdev fallback | Implemented; fbdev verified by the self-test (`rustyos.display=fbdev`) |
| Included modules for other hypervisors | VMware SVGA (`vmwgfx`), Hyper-V (`hyperv_drm`), and generic UEFI `simpledrm` are included but not tested on those hypervisors |
| Wayland, GPU compositor, real hardware | Not done (B-004) |

## Quick start

Generated images are not tracked in Git. Build them from source with one command.

### 1. Build the ISO

Requirements: Rust 1.100.1 with `rustfmt`, `clippy`, and the `x86_64-unknown-linux-musl` target (pinned in `rust-toolchain.toml`), `curl`, Bash (Git Bash on Windows), Node.js 18+, and QEMU. VirtualBox 7.2.24+ is optional for the VirtualBox checks.

```sh
git clone https://github.com/JacobLAllen/RustyOS.git
cd RustyOS
bash image/build-iso.sh
```

On first use, the script downloads 12 pinned inputs into `build/cache/`, checks every SHA-256 digest, and writes:

- `test.iso` — BIOS- and UEFI-bootable desktop preview image
- `test.json` — sizes, digests, and pinned kernel release
- `rustyos-data.img` — blank 64 MiB MBR-partitioned FAT16 data disk (never overwrites an existing disk)
- `build/image/` — initramfs, El Torito EFI and BIOS images, `limine-bios.sys`, and `limine.conf`

### 2. Start the desktop

```sh
node tests/run-vm.mjs
```

The launcher finds QEMU and UEFI firmware, copies `rustyos-data.img` to a temporary disk, and opens the desktop in a QEMU window. Use `--no-disk` for a RAM-only home, `--data-out /tmp/rustyos-data.img` to keep files across runs, `--serial` to show guest logs, `--check` to print resolved paths, or `--print` to show the QEMU command without starting it (it keeps any temporary disk or firmware-variable copy that the command needs and prints that path). On Windows, set `QEMU_BIN=C:/tmp/rustyos-qemu/qemu-system-x86_64.exe` and `QEMU_L=C:/tmp/rustyos-qemu/share` if QEMU is not on `PATH`.

The normal desktop starts on the lock screen. Type `rusty` and press Enter to unlock a fresh image. Use the RustyOS menu to Shut Down or Restart, or close the QEMU window to stop it at any time.

Manual QEMU commands, VirtualBox script options, boot flags, and developer commands are in [docs/testing.md](docs/testing.md).

### 3. Or run in VirtualBox

```sh
bash image/build-and-boot-vbox.sh
```

This builds `test.iso` and creates a registered VirtualBox VM with the verified settings: 1024 MB RAM, 2 vCPUs, 64 MB VRAM, 3D acceleration off, VMSVGA (or VBoxSVGA), legacy BIOS (or UEFI), PS/2 keyboard and mouse, no network, no audio, a serial port at 0x3F8, and the ISO on a SATA CD-ROM as the first boot device. No data disk is attached, so `/home` is RAM-only. The default VM name is `RustyOS`; the lock-screen password is `rusty`.

The script refuses to overwrite an existing VM unless `--replace` is given. `--replace` deletes the VM, its snapshots, and attached disk files. Options and examples are in [docs/testing.md](docs/testing.md).

## Performance and display pipeline

The render path avoids full-frame work for small changes. The first frame is always full; later frames send packed RGBA8 damage rectangles. The broker reads only those pixels, verifies the checksum, and blits every rectangle into both DRM buffers so page flips stay correct. Pointer-only movement redraws the cached desktop base without the cursor and sends only the cursor rectangle. Window chrome, Dock hover states, and the desktop base are cached. Rounded fills, shadows, blits, and the word-at-a-time 4-lane checksum use fast row loops.

```mermaid
flowchart LR
    input["Input event"] --> damage["Damage rectangle"]
    damage --> render["Shell render - cached base, chrome, Dock"]
    render --> frame["RGBA8 region + checksum"]
    frame --> blit["Broker blit - both DRM buffers"]
    blit --> flip["DRM/KMS page flip"]
```

| Measurement | Before | After |
|:--|--:|--:|
| Typing with 3 windows open, host probe (render + checksum) | ~54 ms | ~10 ms |
| Pointer-only frame, host probe | full redraw | 0.02 ms render; 37×44 px region |
| VirtualBox 7.2.24, first frame render | 46.71 ms | 9.74 ms |
| VirtualBox 7.2.24, first frame present | 120.75 ms | 12.53 ms |
| VirtualBox 7.2.24, frame 2 render | 46.04 ms | 9.19 ms |
| VirtualBox 7.2.24, frame 2 present | 48.03 ms | 5.01 ms |

Measured on the verification host on 2026-12-19. The VirtualBox columns compare the earlier ISO with the final audit-fixed ISO (BIOS, VMSVGA, 64 MB VRAM, 3D off). Host probe numbers use three open windows. Final QEMU smoke (TCG): first frame 247.92 ms render and 170.48 ms present; max render 259.65 ms, max present 170.48 ms. These are software-rendered results, not GPU or real-hardware claims.

> [!NOTE]
> The 5-second boot target is not met on the verification host. With pure TCG software emulation (no KVM or WHPX), desktop-ready took 13–21 s. The latest smoke run took 15,675 ms. See [docs/blockers.md](docs/blockers.md), B-001.

## Verification

| Check | Result |
|:--|:--|
| QEMU desktop smoke test (`tests/qemu-smoke.mjs`) | ✅ **PASS** on the final `test.iso` with the clean kernel command line: lock screen, sandbox, broker + page flip, Terminal app sandbox, saves, real input, drag/resize, apps, theme/wallpaper, Files, Calendar, Activity Monitor, Control Center screenshot to `Pictures`, confirmation dialog, clean exit, and persistence reboot. |
| Built-in self-tests in QEMU | ✅ `rustyos.test=1` passed **12/12** checks with `RUSTYOS_SELFTEST_RESULT passed=12 total=12 ok=true` on DRM + FAT16 disk and on fbdev + RAM; checks include Files create/rename/Trash, Calendar month navigation, Activity Monitor refresh, and screenshot PNG save. |
| QEMU legacy BIOS boot (`tests/qemu-bios-boot.mjs`) | ✅ **PASS** with SeaBIOS, default VGA, PS/2 input, and a data disk; no kernel panic; non-black lock-screen screenshot. |
| VirtualBox 7.2.24 display check | ✅ **PASS** on the final `test.iso` (VMSVGA, BIOS, 64 MB VRAM, 3D off) and on earlier BIOS/UEFI × VMSVGA/VBoxSVGA runs; all unlocked with `rusty`. |
| Actual `RustyOS` VM check | ✅ **PASS** (8,379 MB RAM, 5 vCPUs, VMSVGA, 128 MB VRAM, 3D off): headless boot of the final `test.iso`, lock screen, unlock with `rusty`, desktop at 1280×800; powered off after the check. |
| Display fallbacks | ✅ QEMU UEFI standard VGA, Cirrus (800×600), and QXL (1024×768) reached desktop-ready with the DRM page-flip path. |
| Format, lint, and unit tests | ✅ `cargo fmt --all --check`, host and musl clippy with `-D warnings`, and 177 workspace tests passed. 12/12 asset digests verified. Two Unix-only init tests compile under musl clippy but do not run on the Windows host. |
| Boot-mode matrix (`tests/qemu-boot-modes.mjs`) | ⚠️ 21/21 modes passed earlier with the 8-check self-test. The matrix expectations now require 12/12 checks. A full rerun was blocked by Windows Defender on temporary ISOs; the 12-check self-test was verified directly in QEMU on DRM + disk and fbdev + RAM. This is a host antivirus block, not a test failure. |
| 5-second boot target | ❌ **Not met** under pure TCG (blocker B-001); no KVM/WHPX host was available. |
| Real hardware / remote CI | ⚠️ **Not tested** here. QEMU and VirtualBox only. The CI workflow is defined in `.github/workflows/ci.yml`. |

Full timings, logs, boot-mode details, and measured hashes are in [docs/testing.md](docs/testing.md). Open blockers are in [docs/blockers.md](docs/blockers.md).

## Repository layout

```text
Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml
crates/
  design-tokens/     palette, materials, radii, motion, typography; preview generator
  glass-render/      software renderer, reference scenes, icons, goldens
  compositor/        headless compositor core and CLI (reference frame)
  framebuffer/       DRM/KMS double-buffered dumb-buffer page flips + dirtyfb/fbdev fallback FFI
  linux-input/       Linux evdev input FFI
  sys/               minimal mount/sethostname/finit_module/sync/Landlock/seccomp wrappers
  shell/             desktop state, window manager, menus, overlays, lock screen/auth, apps, preview CLI
  init/              rustyos-init: root PID 1 supervisor, uid 1001 display/input broker, sandboxed session
  image-builder/     pinned assets, MBR/FAT16 + ext4 target generator/check, initramfs/cpio, ISO9660/El Torito
  bench/             software render benchmark harness
boot/limine/         Limine configuration
image/build-iso.sh   one-command ISO build
image/build-and-boot-vbox.sh  create and start a configured VirtualBox VM
tests/               QEMU smoke, 21-mode boot matrix, BIOS boot, VirtualBox display, interactive VM launcher
docs/
  screenshots/       real VM screenshots used in this README
  testing.md         full verification details, boot options, manual VM and test commands
  architecture.md, backlog.md, blockers.md, licenses.md, design-preview.html
  adr/               architecture decision records 0001-0012
  plans/, reports/   historical M0 plans and reports, 0.2.0 desktop preview report
assets/fonts/        bundled Inter fonts (SIL OFL 1.1)
test.iso             built image (build output; not tracked)
test.json            ISO build summary
rustyos-data.img     persistent-home seed (created by the build if absent; not tracked)
```

## Documentation

- [docs/architecture.md](docs/architecture.md) — current boot, session, display, persistence, input, desktop, and rendering architecture
- [docs/testing.md](docs/testing.md) — verified results, manual QEMU/VirtualBox commands, boot options, test scripts, and developer commands
- [docs/reports/0.2-desktop-preview.md](docs/reports/0.2-desktop-preview.md) — earlier verified report and limits (2026-12-18, before display fallbacks)
- [docs/blockers.md](docs/blockers.md) — open blockers and attempts (B-001 boot time, B-002 TCG timer, B-004 Wayland/GPU/real hardware, B-005 remote CI)
- [docs/backlog.md](docs/backlog.md) — deferred work
- [SECURITY.md](SECURITY.md) — security model and limitations
- [docs/licenses.md](docs/licenses.md) — licenses for original and third-party components
- [docs/adr/0003-software-renderer.md](docs/adr/0003-software-renderer.md) — deterministic CPU software renderer
- [docs/adr/0006-software-desktop-preview.md](docs/adr/0006-software-desktop-preview.md) — original software desktop and evdev decision
- [docs/adr/0007-drm-kms-persistence-nonroot.md](docs/adr/0007-drm-kms-persistence-nonroot.md) — DRM/KMS, persistent home, non-root Terminal, direct init syscalls
- [docs/adr/0008-nonroot-session-partitioned-home-boot-modes.md](docs/adr/0008-nonroot-session-partitioned-home-boot-modes.md) — non-root session split, MBR/resettable home, automated boot modes
- [docs/adr/0009-session-sandbox-reset-backup-timer.md](docs/adr/0009-session-sandbox-reset-backup-timer.md) — session Landlock/seccomp sandbox, reset backup, timer workaround removal
- [docs/adr/0010-reset-backup-restore-command.md](docs/adr/0010-reset-backup-restore-command.md) — restore command for reset backups
- [docs/adr/0011-ext4-install-recovery-lock-app-sandbox.md](docs/adr/0011-ext4-install-recovery-lock-app-sandbox.md) — ext4 install target, recovery shell, lock screen, Terminal app sandbox
- [docs/adr/0012-page-flip-broker-app-profiles-offdisk-backup.md](docs/adr/0012-page-flip-broker-app-profiles-offdisk-backup.md) — DRM page flips, display/input broker, six per-app profiles, off-disk backup/retention/boot restore/schema
- All decision records: [docs/adr/](docs/adr/)
- [docs/plans/M0.md](docs/plans/M0.md) and [docs/reports/M0.md](docs/reports/M0.md) — historical M0 foundations
- [docs/design-preview.html](docs/design-preview.html) — generated token preview

## License

MIT for original RustyOS code; see [LICENSE](LICENSE). Third-party components keep their own licenses; see [docs/licenses.md](docs/licenses.md). No Apple assets, fonts, icons, or trademarks are used. Inter (SIL OFL 1.1) is the bundled UI font.
