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

**RustyOS 0.2.0 — Interactive Desktop Preview** is a Linux-based desktop prototype with an original, Liquid Glass-inspired interface written in Rust. The desktop is drawn by a Rust CPU software renderer and presented through double-buffered DRM/KMS page flips. It is **not** Wayland, and it has no GPU shaders, backdrop refraction, X11, Electron, web, GTK, Qt, or bundled Darling or Android runtimes. Windows 64-bit console `.exe` apps run with a bundled Wine runtime; there is no display server or font library for Wine.

The [architecture guide](docs/architecture.md) explains the boot, session, display, and rendering design. The [security model](SECURITY.md) lists the sandbox and its limits.

| | |
|:--|:--|
| **Release** | 0.2.0 — Interactive Desktop Preview |
| **Boot** | x86-64 hybrid ISO with legacy BIOS and UEFI boot entries |
| **Display** | Rust CPU software renderer; DRM/KMS double-buffered page flips, `SETCRTC`+`DIRTYFB` fallback, `/dev/fb0` fbdev fallback |
| **Input** | evdev keyboard and mouse/touchpad devices |
| **Session model** | Root PID 1 supervisor, uid 1001 display/input broker, uid 1000 desktop and Terminal under Landlock + seccomp |
| **Storage** | 64 MiB FAT16 `/home` disk, or ext4 install target; reset backups, restore command, optional off-disk backup; Wine prefixes live in `/tmp` tmpfs |
| **Built-in apps** | Files, Terminal, Notes, Calculator, Clock, Preview, Settings, Wallpaper Gallery, Calendar, Activity Monitor, App Installer, Reminders, Trash |
| **Tested on** | QEMU 11.1.0 (TCG; UEFI and BIOS; virtio-gpu, standard VGA, Cirrus, QXL) and VirtualBox 7.2.24 (VMSVGA, VBoxSVGA; BIOS and UEFI) |
| **Not included** | GPU shaders, backdrop refraction, Wayland, X11, networking and a browser, audio, bundled Darling/Android runtimes, 32-bit Windows apps, Wine GUI display and fonts, mount namespaces, separate app users, multi-user login, real-hardware GPU support |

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
      <sub><b>Launcher</b> — search apps, Settings pages, open Reminders, and home files from the menu bar.</sub>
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
  <tr>
    <td colspan="2">
      <img src="docs/screenshots/installer.png" alt="App Installer window running the installed Hello RustyOS Linux app in the light theme" width="100%">
      <br>
      <sub><b>App Installer</b> — installs Linux apps and packages under <code>~/Applications</code>, runs them in a per-app <code>installed</code> sandbox helper, and shows runtime adapters for Windows, macOS, and Android packages.</sub>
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
| 🪟 **Window manager** | Open, focus, move, resize, zoom, tile left or right, Full Screen, minimize, and close windows; Alt+Tab and Shift+Alt+Tab cycle through open windows and show a switcher overlay for 1.5 s. macOS-style chrome: rounded glass windows, centered titles, and traffic lights that turn gray on inactive windows. Spring open and zoom/tile motion, fading close and minimize ghosts, Dock hover magnification and launch bounce, and popover scale/fade in; Reduce Motion turns animation off. |
| 🎨 **Live appearance** | Dark Glass, Light Glass, and Classic themes; selectable accent colors; four procedural wallpapers; Reduce Transparency; Low/Medium/High brightness and Night Light. |
| 🗓️ **Everyday tools** | Calendar month view, Reminders task list, Calculator history you can click to recall a result, a Clock with stopwatch and countdown timer, an image viewer (PNG, JPEG, GIF, WebP) with Fit/50/100/200% zoom, 90° rotation, and a slideshow, Activity Monitor with live CPU, memory, uptime, load, and process data from `/proc`, real PNG screenshots saved to `Pictures`, a clock-opened notification center with Do Not Disturb, and a shared desktop clipboard. |
| 📦 **App Installer** | Installs and runs static Linux apps, `.deb`, `.rpm`, Alpine `.apk`, and `.tar`/`.tar.gz` packages under `~/Applications`; runs 64-bit Windows `.exe` apps with a bundled Wine runtime and stages `.msi`, macOS `.dmg`, and Android `.apk` for pluggable adapters. Each installed app runs in its own sandbox helper process with its own folder and private temp folder; other home files need explicit read-only approval (`rustyos-run approve`). CLI: `rustyos-run`. Package signatures are not verified; probes and manifests say so. |
| ♿ **Accessibility** | Reduce Motion (disables window, Dock, and popover animations and pointer press scaling), Increase Contrast, Larger Pointer, 24-hour clock, and show-date toggle. |
| 🔒 **Lock screen** | Salted iterated SHA-256 login. The cover hides the desktop, wrong passwords are denied, and the password is never logged. |
| 💾 **Persistence** | A data disk mounts at `/home`. Notes, settings, and reminders survive reboot. Reset backs up first; restore can use local or off-disk backups. |
| 🛡️ **Sandbox** | Root PID 1 supervisor, uid 1001 display/input broker, and uid 1000 desktop session. Landlock + seccomp stay active, with extra per-app helper profiles and an installed-app sandbox (dedicated process, private temp folder, narrower syscall filter). |
| 📦 **One-command build** | Pinned kernel, initramfs, BusyBox, Limine, display drivers, e2fsprogs, xz, and Wine inputs with SHA-256 checks build `test.iso` and a blank data disk. |

### Desktop tour

- **Desktop icons**: Home, Documents, and Trash open in Files.
- **Dock**: Files, Terminal, Notes, Calculator, Clock, Preview, Settings, Wallpaper Gallery, Calendar, Activity Monitor, App Installer, Reminders, and Trash. Icons magnify smoothly on hover with a label, bounce when an app opens, and show a running dot.
- **Switch windows**: press **Alt+Tab** to focus the next open window and **Shift+Alt+Tab** to go back. A switcher overlay lists open windows and closes after 1.5 s or on the next key or click.
- **Menu bar**: RustyOS menu (About This System, System Settings, Wallpaper Gallery, Lock Screen, Restart, Shut Down), active app menu with tile left/right and Full Screen, Launcher search (apps, Settings pages, open Reminders, and home files), Control Center (including **Take Screenshot** to `Pictures/Screenshot-<unix>.png`), and clock (click to open the notification center).
- **Windows**: drag the title bar to move; drag the bottom-right grip to resize; traffic-light buttons close, minimize, and zoom.
- **Lock again**: **RustyOS → Lock Screen** re-locks the desktop.

### Built-in apps

| App | What you can do |
|:--|:--|
| 🗂️ **Files** | Finder-style toolbar with a segmented location group, rounded path field, and accent-highlighted selected rows. Browse `/home/rusty`, enter folders, create folders and files, rename the selected entry, move it to Trash, open text files in Notes, and open images in Preview. **Copy**, **Cut**, and **Paste** buttons (or Ctrl+C/X/V) copy or move files and folders; Copy and Cut also put the path on the desktop clipboard. Listing, reads, writes, renames, folder creation, copy, and remove use the `files` helper profile. |
| 💻 **Terminal** | Run real BusyBox `sh` as `rusty` with prompt `rusty@rustyos:<cwd> $`. Try `id`, `uname -r`, `ls /home/rusty`, or `echo hello`. Up/Down recalls command history. It cannot write `/etc/passwd`, `/proc/self/comm`, or paths outside `/home/rusty` and `/tmp`; raw `/dev` nodes such as `/dev/zero` and `/dev/dri/card0` are denied while `/dev/null` is allowed. |
| 📝 **Notes** | Lined-paper editor with a yellow note marker. Type, then click Save or press Ctrl+S. Ctrl+A selects all; Ctrl+C, Ctrl+X, and Ctrl+V copy, cut, and paste through the desktop clipboard. Saves run through the `notes` helper profile (`Documents` and `Projects` only). The welcome note is `/home/rusty/Documents/Welcome.txt`. |
| 🧮 **Calculator** | macOS-style dark calculator with a right-aligned display, circular keys, including orange operators, and a history side panel. Use the keyboard (`6*7`, Enter) or on-screen buttons. The panel shows six rows at a time and scrolls with the mouse wheel through up to 30 past results, newest first (a footer shows the visible range); click a row to recall its result in the display, or click **Clear** to empty the history. AC keeps the history, and pressing = twice on the same result does not add another entry. |
| ⏱️ **Clock** | UTC session time and date, with a stopwatch (Start/Pause, Reset, shows MM:SS or H:MM:SS) and a 1–60 minute countdown timer (default 5 minutes, −1/+1 minute buttons, Start/Pause, Reset). The window redraws only when the displayed second or finished state changes, and it shows **Time's up!** when the timer reaches zero. |
| ⚙️ **Settings** | Six pages behind a segmented page control: Appearance, Desktop, Display, Accessibility, Date & Time, and System. Changes apply live and save through the `settings` helper profile. **Reset Appearance** restores only theme, accent, transparency, and wallpaper. **Restore Latest Backup** runs the real restore command (local first, then off-disk). |
| 🖼️ **Wallpaper Gallery** | Four original procedural wallpapers: Aurora, Dune, Tide, and Orchid. |
| 🗓️ **Calendar** | Month grid with previous/next month arrows, Today, and clickable days; opens on the session date. |
| 📊 **Activity Monitor** | Reads live CPU busy percentage, memory use, load average, uptime, and process count and resident memory from `/proc`, with a Refresh button. |
| ✅ **Reminders** | Checklist with an input field and Add button. Press Enter or click Add to save a task, click a task to mark it done, and click the x to delete it. Tasks save as `[ ]`/`[x]` lines in `/home/rusty/.config/rustyos/reminders.txt` through the `reminders` helper profile. |
| 📦 **App Installer** | **Available** scans `~/Downloads`, `~/Desktop`, and home for packages and shows format, size, required runtime, and notes; **Install** installs or updates under `/home/rusty/Applications/<id>/` with a `rustyos-app.conf` manifest; **Installed** shows the entry, runtime, and output; **Run** launches the selected app and captures stdout/stderr; **Remove** needs a second click to confirm; **Runtimes** shows Linux (built-in) and Windows (Wine) as Ready and Darling and Android (Waydroid/ADB) as Missing. |
| 🖼️ **Preview** | Image viewer opened by clicking a PNG, JPEG, GIF, or WebP file in Files. Shows the file name, image size, and rotation, with **−**, **Fit**, and **+** zoom buttons (Fit, 50%, 100%, 200%), plus **Rotate** (90° clockwise) and **Slideshow** (cycles sibling images every 3 s). Reads the file through the existing `files` helper profile (4 MiB cap) and decodes PNG (8-bit RGBA/RGB/grayscale/grayscale-alpha), JPEG, GIF (first frame), and WebP (lossy, lossless, first animation frame) up to 4096 px per side and 8,000,000 pixels. |
| 🗑️ **Trash** | Opens the Trash folder in Files from the Dock; Files moves deleted entries to `/home/rusty/.local/share/Trash/files`. |

### App Installer and compatibility

The App Installer installs packages into `/home/rusty/Applications/<id>/` and remembers each app in `rustyos-app.conf` (`id`, `name`, `version`, `format`, `backend`, source hash, `exec`, arguments, notes, and approved read-only files). A fresh home ships `Hello-RustyOS-1.0-linux.tar.gz`, the xz and zstd Debian packages `Hello-RustyOS-XZ-1.0-linux.deb` and `Hello-RustyOS-ZSTD-1.0-linux.deb`, the RPM package `Hello-RustyOS-RPM-1.0-1.x86_64.rpm`, the Alpine `.apk` package `Hello-RustyOS-Alpine-1.0-r0.apk`, and `Hello-Windows.exe` in `/home/rusty/Downloads/`. Test-only fixtures live in `/home/rusty/Documents/.rustyos-test/`: an invalid AppImage, `Sleep-Windows.exe` (a 10-minute sleeper for the Wine timeout), `Wine-Api-Probe.exe` (a Windows file-time, attribute, and process-termination probe), `Test-Darwin.dmg` and `HelloDroid.apk` (staging and missing-runtime checks), `Test-MSI.msi` (a compound-file header stub for staging and removal checks), and the generated `SandboxProbe-1.0-linux.tar.gz` isolation probe.

- **Linux apps and packages:** static x86-64 ELF files, shell apps, `.deb`, `.rpm`, Alpine `.apk` (concatenated gzip members), `.tar`, and `.tar.gz`. Native preflight rejects non-x86-64 ELF, dynamic ELF whose `PT_INTERP` linker is missing (the initramfs has no glibc loader; only the musl loader used by its own tools is present), and scripts with a missing interpreter. `.deb`, `.rpm`, and Alpine packages extract files only: maintainer scripts and dependency resolution are not run. Compression support: `.deb` payloads gzip, xz, zstd (`.zst`/`.zstd`), and uncompressed; RPM payloads gzip, xz, zstd, and uncompressed; Alpine `.apk` uses multi-member gzip. AppImage is detected and rejected because SquashFS/FUSE is not available. Gzip and zstd decode in Rust (`flate2`, `ruzstd`; zstd output is capped at 128 MiB); xz uses the bundled Alpine `xz` 5.8.5 tool and `liblzma` in the initramfs. Package signatures and distro checksums are not verified: `.deb`, `.rpm`, and Alpine `.apk` probes and install manifests show the note `Package signatures are not verified.` The QEMU smoke test installs, runs, and removes the seeded xz and zstd Debian packages, the Alpine `.apk`, and the zstd-payload RPM through the UI and the CLI; the gzip-payload RPM path is covered by host unit tests.
- **Windows `.exe` and `.msi`:** the PE header (x86-64 only; 32-bit images are rejected at install and launch) or OLE/MSI signature is checked and the payload is staged. A bundled 64-bit Wine 11.21 runtime (Alpine v3.25 packages in the initramfs) runs x86-64 console `.exe` apps with a 120-second timeout. Launch uses a per-app `WINEPREFIX` in `/tmp/rustyos-wine/<id>` (the 64 MiB `/home` disk is too small for a prefix; it is recreated each boot and removed with the app), `WINEDEBUG=-all`, `WINEDLLOVERRIDES="mscoree,mshtml=;explorer.exe=d"`, `WINEARCH=win64`, and an empty `DISPLAY`. The runtime is found in `~/.local/share/rustyos/runtimes/wine/bin/` or standard system paths first, and falls back to the bundled `/usr/bin/wine`; `.msi` files are staged only; launch is disabled. FreeType, a display server, and 32-bit Windows components are not bundled: Wine may print font-library warnings and GUI apps do not open windows. The QEMU smoke test installs and runs the seeded `Hello-Windows.exe` (`Hello from Windows on Wine!`, exit 0) through the UI and CLI, runs the 10-minute sleeper `Sleep-Windows.exe` until the App Installer reports `timed_out=true` after 120 s and removes it, and checks that the stub `Test-MSI.msi` stages, fails Run cleanly (`rustyos-run run` exits 1), and removes. It also runs `Wine-Api-Probe.exe` under the stricter Wine filter: `SetFileTime` returns `filetime=fail:err=5` and `SetFileAttributesW` returns `attr=fail:err=5` (`ERROR_ACCESS_DENIED`), while `CreateProcessW` and `TerminateProcess` stop a live `--sleep` child (`signal=terminate-ok:pre=258:wait=0:exit=7`) and the app exits 0; no syscall was relaxed. MSI launch (`wine msiexec /i`) is disabled: Wine msiexec on the stub ended the desktop session during testing, and real MSI installs are not supported.
- **macOS `.dmg`:** the UDIF `koly` trailer is validated (UDIF version 1–4, 512-byte trailer, data-fork/map offsets; the UDIF checksum is not verified) and the image is staged. Launch needs a Darling adapter at `~/.local/share/rustyos/runtimes/darling/bin/darling` (or a system path); it is invoked with the staged payload path.
- **Android `.apk`:** ZIP and binary `AndroidManifest.xml` parsing reads the package name, version, label (plain strings; `@string/...` resource references fall back to the file name), and permissions; the APK is staged with its app entry. Launch needs Waydroid or ADB under `~/.local/share/rustyos/runtimes/android/bin/` (or system paths): Waydroid runs `app install <apk>` then `app launch <package>`; ADB runs `install -r <apk>` then `shell monkey -p <package> -c android.intent.category.LAUNCHER 1`.
- **Runtimes and limits:** the Runtimes tab and `rustyos-run runtimes` show Linux and Windows (Wine) as Ready; Darling and Android are Missing with the expected path, so macOS and Android apps are validated and staged only. Packages are capped at 96 MiB; extraction allows up to 128 MiB, 4,096 files, and 8,192 archive entries, and decompressed zstd and xz payloads are capped at 128 MiB (the `xz` child is killed at the limit). Absolute paths, `..`, and relative symlinks escaping the payload are rejected; absolute symlinks are skipped. Native launches stop after 12 seconds, Wine launches after 120 seconds (first Wine start in QEMU takes about 35 seconds), and output is capped at 64 KiB; Run/Install run synchronously and pause the UI while they work. There is no display server or network support, so GUI apps and dependency-heavy packages will not run.
- **Installed-app isolation:** each installed app runs in its own helper process (`/init --app-sandbox installed <id> <program> ...`). The helper reads the app manifest before it restricts itself, then applies a per-app Landlock view: the app root and manifest stay read-only, only `Applications/<id>/files` and the private `/tmp/rustyos-apps/<id>` temp folder are writable (plus `/tmp/rustyos-wine/<id>` and the app's own `/tmp/.wine-1000/server-<dev>-<ino>` Wine server directory for Wine; Wine also gets `/tmp` directory creation only), and other home paths such as `Documents`, `Projects`, and other apps are blocked. `HOME` and `TMPDIR` point at the private temp folder; `/dev/null` is the only device. User-approved home files from the manifest get a read-only rule each. Every installed app gets a further seccomp filter that denies signal syscalls (`kill`, `tkill`, `tgkill`, and related calls; these also deny same-process signals) and metadata changes (`chmod`, `chown`, `utime`, xattrs). Native apps also deny all sockets; Wine and other adapters allow only AF_UNIX sockets. The helper probes `/dev/zero`, a home-root write, `kill`/`tgkill`, and `fchmodat`/`fchmodat2`/`utimensat` under the live filter and logs `signals=blocked metadata=blocked`. Landlock rules and syscall filters stack over the session policy; on Landlock ABI 9+ the installed-app layer also handles pathname Unix socket lookup (`RESOLVE_UNIX`), so a Wine app can reach its own wineserver socket but not `/run/rustyos` broker sockets or another Wine app's server directory. The model still uses uid 1000 and has no mount namespaces. The helper status is logged as `RUSTYOS_APP_SANDBOX app=<id> profile=installed ...`. The QEMU `Wine-Api-Probe.exe` check confirms the trade-off: these metadata calls return error 5, while `CreateProcessW` and `TerminateProcess` stop a live child (exit 7).
- **Launch and CLI:** the same commands work as `rustyos-run <list|scan|info|install|run|remove|approve|revoke|runtimes>`, `/init compat ...`, or `rustyos-init compat ...`. `rustyos-run approve <app> <file>` stores a read-only approval for a regular file inside the home folder (not inside `Applications`); `revoke` removes it. Approvals reset when an app is reinstalled. The QEMU smoke test runs CLI install/run for every seeded format (CLI remove for the native formats and UI remove for `Hello-Windows.exe`), checks CLI failure on the invalid AppImage, stages the DMG/Android/MSI fixtures and checks launch failures (missing runtime for DMG/Android, disabled-msiexec error for MSI), runs `SandboxProbe-1.0-linux.tar.gz` to check that an installed app cannot read, write, or chmod other home files and can read an approved file only after approval and before revoke, runs `Wine-Api-Probe.exe` under the stricter Wine filter (file-time and attribute calls fail with error 5; `TerminateProcess` stops a live child with exit 7) and cleans up, and covers refresh, an invalid-package UI error, the Wine timeout, and an installed app that survives a reboot in the App Installer UI.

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
- **Per-app helpers**: Terminal, Files, Notes, Settings, Reminders, Calculator, and Gallery profiles add a second Landlock layer. Terminal can write only `/home/rusty` and `/tmp`; Reminders can write only `.config/rustyos` and saves tasks in `reminders.txt`; raw `/dev` nodes are denied except `/dev/null`.
- **Installed apps**: each app runs in its own helper process under the `installed` Landlock profile (read/write only its own `Applications/<id>/files` folder and private `/tmp/rustyos-apps/<id>` temp folder, read-only manifest and app root, read-only approved files, Wine prefix and own Wine server directory writable only for Wine, with `/tmp` directory creation only for Wine). Every installed app denies signal syscalls (including same-process signals) and metadata syscalls with seccomp; native apps also deny all sockets, while Wine and other adapters allow AF_UNIX sockets only. On Landlock ABI 9+ the installed-app layer handles pathname Unix socket lookup (`RESOLVE_UNIX`) so Wine can reach its own wineserver socket but not broker sockets or another Wine app's server directory. The `compat` helper profile remains for manual use, but App Installer uses `installed`.
- **Lock screen**: reads `/home/.rustyos-auth` (salted iterated SHA-256). An opaque dark cover hides the desktop; wrong passwords are denied and the password is never logged.

The model is process separation plus Landlock and seccomp. Installed apps run in separate processes with per-app Landlock and seccomp policies; there are no mount namespaces, separate app users, multi-user login service, or service supervision. See [SECURITY.md](SECURITY.md) and [docs/architecture.md](docs/architecture.md).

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

On first use, the script downloads 23 pinned inputs into `build/cache/` from the repository's `pinned-inputs-2026-12-23` release (a mirror of the unmodified upstream files, so builds keep working when Alpine removes an old package version), checks every SHA-256 digest, and writes:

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

Measured on the verification host on 2026-12-19 (VirtualBox columns); QEMU smoke numbers are from the 2026-12-27 Clock/Preview build. The VirtualBox columns compare the earlier ISO with the final audit-fixed ISO (BIOS, VMSVGA, 64 MB VRAM, 3D off). Host probe numbers use three open windows. QEMU desktop smoke on the 2026-12-27 desktop-polish ISO (TCG, commit `81f70c7`): desktop ready at 23,825 ms wall; first frame 156.82 ms render and 93.42 ms present; max render 849.61 ms, max present 93.42 ms; 20 frames presented; idle +109 ms over 4 s. These are software-rendered results, not GPU or real-hardware claims.

> [!NOTE]
> The 5-second boot target is not met on the verification host. With pure TCG software emulation (no KVM or WHPX), desktop-ready took 13–25 s. The latest local smoke run took 23,825 ms by wall clock; its 94.3 MB initramfs is larger because it carries the bundled Wine runtime. See [docs/blockers.md](docs/blockers.md), B-001.

## Verification

| Check | Result |
|:--|:--|
| QEMU desktop smoke test (`tests/qemu-smoke.mjs`) | ✅ **PASS** on the 2026-12-27 desktop-polish `test.iso` (SHA-256 `db746882…`) with the clean kernel command line: lock screen, sandbox, broker + page flip, Terminal app sandbox, `rustyos-run` CLI for every seeded format plus negative, staging, and disabled-MSI launch checks, the installed-app sandbox probe (secret read/write/chmod blocked, run exit 0 before approval, exit 1 with an unapproved approved-file candidate, exit 0 after `approve` with `approved=1`, exit 1 after `revoke`) and `/init compat runtimes`, a `Wine-Api-Probe.exe` run under the stricter Wine filter (file-time and attribute calls fail with error 5; `TerminateProcess` stops a live child with exit 7; helper status `seccomp=socket-unix signals=blocked metadata=blocked`), saves, real input, drag/resize, apps, theme/wallpaper, Files, Calendar, Activity Monitor, App Installer refresh, invalid-AppImage error, install/run of the seeded Linux tar.gz (kept installed for the reboot check; helper status `RUSTYOS_APP_SANDBOX app=hello-rustyos profile=installed ...`), install/run/remove of the seeded Alpine `.apk`, RPM, xz and zstd Debian packages, and Windows `.exe` (bundled Wine, helper status `seccomp=socket-unix signals=blocked metadata=blocked`), the 120 s Wine timeout on `Sleep-Windows.exe`, Reminders add/complete save through its profile (`Review RustyOS`, `[x]` on the data disk), Calculator history recall (`9+3` then clicking the `12` row; `RUSTYOS_CALC_HISTORY_RECALL index=0 value=12 count=2`), Clock stopwatch/timer, Alt+Tab window switch to the previously focused window (`RUSTYOS_WINDOW_SWITCH app=reminders`), Preview opening the saved screenshot from Files and zooming to 100% (`RUSTYOS_PREVIEW_ZOOM zoom=100`), Preview rotate and slideshow to a second image (`RUSTYOS_PREVIEW_ROTATE degrees=90`, `RUSTYOS_PREVIEW_SLIDE index=1 path=/home/rusty/Pictures/Slide2.png`, `RUSTYOS_PREVIEW_SLIDESHOW state=stopped`), the screenshot notification with notification center DND and Clear, Files copy/cut/paste buttons (`RUSTYOS_FILE_COPIED name=New Folder`, `RUSTYOS_FILE_CUT name=move-me.txt`, `RUSTYOS_FILE_PASTED`), Full Screen and restore on Files (`RUSTYOS_WINDOW_FULLSCREEN app=files state=fullscreen|restored`), Launcher global search opening the Settings Display page (`kind=setting title="Display"`) and `Documents/ideas.txt` (`kind=file title="ideas.txt"`), Calculator Ctrl+C to the clipboard (`RUSTYOS_CLIPBOARD_COPY app=calculator text=12`), Control Center screenshot to `Pictures`, confirmation dialog, clean exit, and persistence reboot where the installed app ran again and the restored reminder was toggled back to open (23,825 ms desktop-ready; 26,288 ms reboot; 44 screenshots; 63 Terminal commands). |
| App Installer and compatibility engine | ✅ Host: 28 compatibility engine unit tests pass (format detection, ELF/PE/RPM/Android binary-manifest parsers, path and symlink safeguards, safe extraction, zstd `.deb`/`.rpm` fixtures, seeded xz and zstd `.deb`, RPM, Alpine `.apk`, and 64-bit `.exe` validation, the new guest test fixtures, unsigned-package notes, output truncation, `.deb`/RPM/multi-member Alpine installs including the real pinned BusyBox `.apk`, `.exe`/`.msi`/`.dmg` staging, runtime discovery, linker preflight, manifest-id/directory match, approved-file validation/revoke and launch-policy helper args, generated sandbox probe package, demo package). QEMU: the App Installer refreshed the list, rejected the invalid `bad-appimage.appimage` with an error, installed, ran, and removed `Hello-RustyOS-1.0-linux.tar.gz` (`Hello from RustyOS!`, exit 0; kept installed for the reboot check), `Hello-RustyOS-Alpine-1.0-r0.apk` (`Hello from RustyOS Alpine!`, exit 0), `Hello-RustyOS-RPM-1.0-1.x86_64.rpm` (`Hello from RustyOS RPM!`, exit 0), `Hello-RustyOS-XZ-1.0-linux.deb` (`Hello from RustyOS XZ!`, exit 0), `Hello-RustyOS-ZSTD-1.0-linux.deb` (`Hello from RustyOS ZSTD!`, exit 0), and `Hello-Windows.exe` via bundled Wine (`Hello from Windows on Wine!`, exit 0); `Sleep-Windows.exe` reported `timed_out=true` after 120 s and was removed. The CLI installed and ran every seeded format, rejected the invalid AppImage, staged DMG/Android/MSI fixtures, failed launch cleanly for DMG/Android without a runtime, and checked that Run on the MSI stub fails cleanly (exit 1) without ending the session. Gzip RPM payloads are covered by host tests only. MSI launch is disabled after `wine msiexec /i` on the stub ended the desktop session during testing; real MSI installs, Darling, and Waydroid/ADB remain **unverified**, and no Darling/Android runtime is bundled; 32-bit `.exe` files are rejected. |
| Built-in self-tests in QEMU | ✅ On the 2026-12-27 desktop-polish build, direct QEMU `rustyos.test=1` on DRM + FAT16 disk passed **20/20** checks with `RUSTYOS_SELFTEST_RESULT passed=20 total=20 ok=true` (`uptime_ms=27270`, seven-profile app-sandbox self-test ok; added Preview rotation/slideshow, Files copy/cut/paste buttons, notification center DND/Clear, Launcher Settings/file search, and clipboard + Full Screen + Alt+Tab overlay). The fbdev + RAM fallback passed 15/15 (`uptime_ms=17930`) on the earlier Clock/Preview build and was not rerun for this wave. |
| QEMU legacy BIOS boot (`tests/qemu-bios-boot.mjs`) | ✅ **PASS** on Linux CI at `846845b` (run `52040620544`, 2026-12-27: SeaBIOS, default VGA, PS/2 input, data disk; desktop ready at 10,185 ms; 100% non-black 1280×800 screenshot) and at `8ad56f4` (17,518 ms); also an earlier build on the Windows host (11,318 ms). Not rerun on the Windows host for the Clock/Preview build. |
| VirtualBox 7.2.24 display check | ✅ **PASS** on an earlier `test.iso` build (VMSVGA, BIOS, 64 MB VRAM, 3D off) and on earlier BIOS/UEFI × VMSVGA/VBoxSVGA runs; all unlocked with `rusty`. Not rerun for the installer build. |
| Actual `RustyOS` VM check | ✅ **PASS** on an earlier build (8,379 MB RAM, 5 vCPUs, VMSVGA, 128 MB VRAM, 3D off): headless boot, lock screen, unlock with `rusty`, desktop at 1280×800. Not rerun for the installer build. |
| Display fallbacks | ✅ QEMU UEFI standard VGA, Cirrus (800×600), and QXL (1024×768) reached desktop-ready with the DRM page-flip path on earlier builds. |
| Format, lint, and unit tests | ✅ `cargo fmt --all --check`, host and musl clippy with `-D warnings`, and 246 workspace tests passed on the Windows host (including 111 shell tests: 28 compatibility engine tests, Clock state/UI, Calculator history state/UI and scrolling, Preview image decode/open/zoom and the new rotation/slideshow test, Files-to-Preview UI, Files copy/cut/paste buttons, notification center DND/clear, Launcher mixed search, clipboard + Full Screen + Alt+Tab overlay, Reminders state/UI and sandbox profile tests, `files` helper copy/remove tests, the Terminal desktop-home/prompt/cd test, installed-app Landlock rule/seccomp tests, and installer layout/state tests; 34 image-builder, 32 init, 17 design-tokens, 24+2 glass-render including PNG/JPEG/GIF/WebP decoding tests, 6 framebuffer, 6 compositor, 11 sys, 3 linux-input); Linux CI has 251 tests (adds the five Unix-only init tests and the new Unix-only shell Wine process-group timeout test, omits the Windows-only `framebuffer` and `sys` stub tests). These six Unix-only tests compile under musl clippy but do not run on the Windows host. The 2026-12-27 desktop-polish ISO built from `81f70c7` (111,671,296 bytes, SHA-256 `db746882…`, initramfs 94,566,380 bytes); direct QEMU selftest passed 20/20 (`uptime_ms=27270`) and the extended smoke test passed on the new ISO (desktop ready 23,825 ms wall, 20 frames, 44 screenshots, idle +109 ms over 4 s, max render 849.61 ms / max present 93.42 ms, persistence reboot 26,288 ms, guest uptime 690,680 ms). |
| Boot-mode matrix (`tests/qemu-boot-modes.mjs`) | ⚠️ 21/21 modes passed earlier with the 8-check self-test. The matrix expectations now require 20/20 checks. A full rerun is blocked by Windows Defender on temporary ISOs; the 20-check self-test was verified directly in QEMU on DRM + disk on the 2026-12-27 desktop-polish build (the fbdev + RAM fallback last passed 15/15 on the earlier Clock/Preview build). This is a host antivirus block, not a test failure. |
| 5-second boot target | ❌ **Not met** under pure TCG on the verification host (blocker B-001); no KVM/WHPX host was available locally. The 2026-12-27 CI run (run `52040620544`) booted to the desktop in 11,652 ms (smoke) and 10,185 ms (BIOS), but its log does not print the accelerator and the 5 s target was not met. |
| Real hardware | ⚠️ **Not tested**. QEMU and VirtualBox only. |
| CI (GitHub Actions) | ✅ **PASS** on `main` at `81f70c7` (run `52161538518`, 2026-12-27) on `ubuntu-latest`: the `cargo-deny` job and the job with fmt, host + musl clippy, 251 workspace tests (246 on Windows), compositor frame `d78133824bed0246`, 30-frame benchmark (mean 39.01 ms/frame), one-command ISO build (111,673,344 bytes; Linux sha `2007922867…`), extended QEMU desktop smoke + persistence reboot (desktop ready 19,728 ms; reboot 19,818 ms; 44 screenshots; 19 frames presented; idle +150 ms; guest uptime 644,760 ms), and legacy BIOS boot (16,859 ms). Run `52156961803` at docs commit `c9f6a03` failed in the smoke Wine API probe step; `81f70c7` fixes it by reaping the Wine process group on timeout and exit. The previous green run was `f4a03c8` (run `52154905516`). The log does not print the accelerator value, so KVM use is not confirmed. Details in [docs/blockers.md](docs/blockers.md) B-005. |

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
  shell/             desktop state, window manager, menus, overlays, lock screen/auth, apps, compatibility engine (compat/), preview CLI
  init/              rustyos-init: root PID 1 supervisor, uid 1001 display/input broker, sandboxed session, rustyos-run CLI
  image-builder/     pinned assets, MBR/FAT16 + ext4 target generator/check, initramfs/cpio, ISO9660/El Torito
  bench/             software render benchmark harness
kernel/              experimental custom Rust kernel (phase 7 user mode, per-process page tables, system calls, ELF loader; separate workspace)
boot/limine/         Limine configuration
image/build-iso.sh   one-command ISO build
image/build-and-boot-vbox.sh  create and start a configured VirtualBox VM
tests/               QEMU smoke, 21-mode boot matrix, BIOS boot, custom kernel boot and screenshot check, VirtualBox display, interactive VM launcher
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

- [kernel/README.md](kernel/README.md) — experimental custom kernel phase 7 (ring-3 user mode, per-process page tables, system calls, static ELF loader, user faults; the Linux desktop image is unchanged)
- [docs/architecture.md](docs/architecture.md) — current boot, session, display, persistence, input, desktop, and rendering architecture
- [docs/testing.md](docs/testing.md) — verified results, manual QEMU/VirtualBox commands, boot options, test scripts, and developer commands
- [docs/reports/0.2-desktop-preview.md](docs/reports/0.2-desktop-preview.md) — earlier verified report and limits (2026-12-18, before display fallbacks)
- [docs/blockers.md](docs/blockers.md) — blockers, attempts, and CI results (B-001 boot time, B-002 TCG timer, B-004 Wayland/GPU/real hardware, B-005 CI on GitHub)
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
- [docs/adr/0012-page-flip-broker-app-profiles-offdisk-backup.md](docs/adr/0012-page-flip-broker-app-profiles-offdisk-backup.md) — DRM page flips, display/input broker, per-app profiles, off-disk backup/retention/boot restore/schema
- All decision records: [docs/adr/](docs/adr/)
- [docs/plans/M0.md](docs/plans/M0.md) and [docs/reports/M0.md](docs/reports/M0.md) — historical M0 foundations
- [docs/design-preview.html](docs/design-preview.html) — generated token preview

## License

MIT for original RustyOS code; see [LICENSE](LICENSE). Third-party components keep their own licenses; see [docs/licenses.md](docs/licenses.md). No Apple assets, fonts, icons, or trademarks are used. Inter (SIL OFL 1.1) is the bundled UI font.
