# RustyOS

RustyOS is a Linux-based desktop prototype with an original, Liquid
Glass-inspired UI written in Rust. This repository is **version 0.2.0 —
Interactive Desktop Preview**: one command builds `test.iso`, a BIOS- and
UEFI-bootable image that starts a working desktop with real keyboard and mouse input,
window management, built-in apps, live settings, a lock screen, optional
persistent home storage (FAT16 fixture or an ext4 install target), a root
supervisor with a Landlock+seccomp non-root desktop session, a recovery
shell, reset backups with a restore command, and a confirmed shut down.

The desktop is drawn by a Rust CPU software renderer and presented by a
uid 1001 display/input broker through **double-buffered DRM/KMS page flips**
(`/dev/dri/card0`, `DRM_IOCTL_MODE_PAGE_FLIP` with vblank completion events),
with a `SETCRTC`+`DIRTYFB` fallback and a `/dev/fb0` fbdev fallback. It is
**not Wayland**, there are no GPU shaders or backdrop refraction, and it is
not an Electron, web, GTK, Qt, or Wine application. The
Rust code is MIT licensed. No Apple assets, fonts, icons, or trademarks are
used; Inter (SIL OFL 1.1) is the bundled UI font. See
[`docs/licenses.md`](docs/licenses.md).

## Run `test.iso` in a virtual machine

`test.iso` is in the repository root. It boots on both **UEFI x86-64** and
legacy **BIOS x86-64** firmware, so a VM using its default firmware can boot
it from the virtual CD/DVD drive. It works with a standard VM display and
PS/2 keyboard/mouse; no virtio-gpu is needed. Initramfs modules cover QEMU
standard VGA (bochs), Cirrus, QXL, virtio-gpu, VirtualBox VMSVGA/VBoxSVGA,
VMware SVGA, Hyper-V, and the generic UEFI simple-framebuffer driver. QEMU
standard VGA (BIOS and UEFI), Cirrus (800x600), QXL (1024x768), and
virtio-gpu (1280x800) were tested on this host, and VirtualBox 7.2.24
reached the lock screen and unlocked desktop with VMSVGA (1280x800) and
VBoxSVGA (1024x768) under both legacy BIOS and UEFI. VMware and Hyper-V are
untested. The tested QEMU setup uses `virtio-gpu-pci`,
`virtio-keyboard-pci`, and `virtio-tablet-pci` (1280x800 display, 1024 MB
RAM, 2 vCPUs). Attach a copy of `rustyos-data.img` as a virtio-blk disk to
keep `/home/rusty` and settings
across reboots; omit that drive (or add `rustyos.persistence=off` to the
kernel command line) to use a RAM-only home. The image is a blank 64 MiB
MBR-partitioned FAT16 disk; init mounts `/dev/vda1` (legacy `/dev/vda`
superfloppy fallback) and can clear `/home/rusty` with `rustyos.reset=1`.
The `rustyos-restore` command in Terminal can put a reset backup back into
`/home/rusty`. The normal desktop starts on a lock screen; the fresh-image
password is `rusty` (Enter unlocks). To try the ext4 install path, build a
blank target with
`target/release/rustyos-image-builder data --layout ext4 --size-mib 64 --out /tmp/rustyos-target.img`
and boot a test ISO whose command line adds `rustyos.install=1`; the target is
formatted as ext4, checked with `e2fsck`, and mounted on `/home`. Add
`rustyos.recovery=1 rustyos.poweroff_on_shell_exit=1` to a kernel command
line to boot the root rescue shell with `/home` mounted.

Linux host (install `qemu-system-x86` and `ovmf`; OVMF paths vary):

```sh
cp rustyos-data.img /tmp/rustyos-data.img
cp /usr/share/OVMF/OVMF_VARS_4M.fd /tmp/rustyos-vars.fd
qemu-system-x86_64 -machine q35 -cpu qemu64,-tsc -m 1024 -smp 2 -nic none -vga none \
  -drive if=pflash,format=raw,readonly=on,unit=0,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,unit=1,file=/tmp/rustyos-vars.fd \
  -device virtio-gpu-pci -device virtio-keyboard-pci -device virtio-tablet-pci \
  -drive if=virtio,format=raw,file=/tmp/rustyos-data.img \
  -cdrom test.iso
```

Windows host (Git Bash or Command Prompt; QEMU 11.1.0 official installer):

```bat
copy rustyos-data.img %TEMP%\rustyos-data.img
qemu-system-x86_64.exe -machine q35 -cpu qemu64,-tsc -m 1024 -smp 2 -nic none -vga none ^
  -drive if=pflash,format=raw,readonly=on,unit=0,file=C:\Program Files\qemu\share\edk2-x86_64-code.fd ^
  -device virtio-gpu-pci -device virtio-keyboard-pci -device virtio-tablet-pci ^
  -drive if=virtio,format=raw,file=%TEMP%\rustyos-data.img ^
  -cdrom test.iso
```

For a QEMU VM in legacy BIOS mode, omit both `-drive if=pflash` lines; the
ISO's BIOS El Torito entry starts Limine through SeaBIOS. The same ISO has
entries for BIOS and UEFI, so a VM can use either firmware mode (only QEMU
UEFI and QEMU legacy BIOS were verified here).

QEMU's default standard VGA and PS/2 keyboard/mouse also work without the
virtio display/input options. A minimal legacy-BIOS boot is:

```sh
qemu-system-x86_64 -machine q35 -cpu qemu64,-tsc -m 1024 -smp 2 -nic none -cdrom test.iso
```

On Windows, run `qemu-system-x86_64.exe` with the same arguments. Omit
`-cpu qemu64,-tsc` under KVM. Attach the data disk with
`-drive if=virtio,format=raw,file=<copy of rustyos-data.img>` if you want
persistent `/home`.

The `-cpu qemu64,-tsc` option disables the guest TSC under QEMU TCG so
Linux's boot timer check cannot falsely time out when the host stalls
(B-002); the test scripts add it only for TCG and it can be omitted under
KVM. Leave out `-vga none` to use the standard VGA fallback, or add
`-serial stdio` if you want extra consoles; the desktop appears in the QEMU
window. Boot takes about 13-17 s to desktop-ready under pure TCG software
emulation on the verification host (see measured results below). Move the
pointer with the tablet device or PS/2 mouse and click the Dock or menu bar.

### Quick interactive VM test

The Node launcher finds QEMU and UEFI firmware, copies `rustyos-data.img` to a
temporary disk, and opens the desktop in a QEMU window:

```sh
node tests/run-vm.mjs
```

Useful options: `--no-disk` for a RAM-only home, `--data-out /tmp/rustyos-data.img`
to keep files across VM runs, `--serial` to show guest logs in the terminal,
`--check` to print the resolved QEMU/firmware/ISO/data paths, and `--print` to
show the QEMU command without starting it (`--print` keeps any temporary disk
or firmware-variable copy that its command needs and prints that path). On
this Windows host, set
`QEMU_BIN=C:/tmp/rustyos-qemu/qemu-system-x86_64.exe` and
`QEMU_L=C:/tmp/rustyos-qemu/share` if QEMU is not on `PATH`. Inside the VM,
use the RustyOS menu to Shut Down or Restart; close the QEMU window to stop it
at any time.

### Create an Oracle VirtualBox VM

`image/build-and-boot-vbox.sh` builds `test.iso` and creates a registered
VirtualBox VM with the verified RustyOS settings: 1024 MB RAM, 2 vCPUs,
64 MB VRAM, 3D acceleration off, VMSVGA (or VBoxSVGA), legacy BIOS (or UEFI),
PS/2 keyboard and mouse, no network, no audio, a serial port at 0x3F8
(needed by the guest console), and the ISO on a SATA CD-ROM as the first
boot device. No data disk is attached, so `/home` is RAM-only in this VM.
The default VM name is `RustyOS` and the VM goes in VirtualBox's configured
machine folder; the lock-screen password is `rusty`.

```sh
bash image/build-and-boot-vbox.sh              # build ISO, create VM, start it
bash image/build-and-boot-vbox.sh --no-build   # use the existing test.iso
bash image/build-and-boot-vbox.sh --replace    # delete and recreate the VM
bash image/build-and-boot-vbox.sh --no-start   # create the VM without starting
```

Options: `--iso <path>`, `--name <name>`, `--base-dir <dir>`, `--no-build`,
`--replace`, `--no-start`, `--vmsvga`/`--vboxsvga`, `--bios`/`--efi`, and
`--help`. The script refuses to overwrite an existing VM unless `--replace`
is given; `--replace` powers off and deletes the existing VM, including its
snapshots and attached disk files. Set `VBM=/path/to/VBoxManage` if
VirtualBox is not auto-detected.

| Item | State in 0.2.0 |
|---|---|
| One command builds a bootable ISO | Yes: `bash image/build-iso.sh` writes `test.iso` + `test.json` and creates `rustyos-data.img` if absent (never overwrites existing user data) |
| Desktop boots in QEMU with real input | Yes: QEMU 11.1.0 (UEFI and legacy BIOS, TCG), DRM/KMS `backend=drm`, 4 evdev devices on virtio-gpu or 2 PS/2 devices on default VGA; 1280x800 on standard VGA/virtio-gpu, 1024x768 on QXL, 800x600 on Cirrus |
| Presentation backend | DRM/KMS double-buffered dumb-buffer page flips (`/dev/dri/card0`, XRGB8888, `DRM_IOCTL_MODE_PAGE_FLIP` + vblank event, verified `sync=page-flip` on QEMU virtio-gpu, standard VGA (bochs), Cirrus, and QXL), `SETCRTC`+`DIRTYFB` fallback, `/dev/fb0` fbdev fallback |
| Software renderer | Yes: CPU renderer via `glass-render` into the KMS buffer, 32 bpp; 1280x800 default, also rendered at 1024x768 and 800x600 on QXL/Cirrus |
| Wayland / GPU compositor | **No** — direct DRM/KMS presentation only; no Wayland server, GPU shaders, or backdrop refraction |
| Window management | Open, focus, move, resize, zoom, tile left/right, minimize, close |
| Built-in apps | Files, Terminal (BusyBox `sh` as session user `rusty` with a stricter per-app Landlock layer), Notes, Calculator, Settings (six pages: Appearance, Desktop, Display, Accessibility, Date & Time, System; Reset Appearance, Reset All Settings, Restore Latest Backup), Wallpaper Gallery; Files/Notes/Settings/Trash file operations run through per-app Landlock helpers |
| Menus and search | System menu (About, Settings, Gallery, Lock Screen, Restart, Shut Down), app menu, Launcher search, Control Center, lock screen |
| Settings | Appearance (theme, accent, wallpaper, Reduce Transparency), Desktop (show desktop icons, show Dock, show hidden files), Display (brightness Low/Medium/High, Night Light), Accessibility (Reduce Motion, Increase Contrast, Larger Pointer), Date & Time (24-hour clock, show date), System (About, Reset All Settings), Reset Appearance, Restore Latest Backup (runs `rustyos-restore latest`, then `--offdisk latest`); live apply; saved to `/home/rusty/.config/rustyos/settings.toml` through the settings profile |
| Persistence | Optional 64 MiB MBR-partitioned FAT16 `rustyos-data.img` (partition type `0x0E` at LBA 2048) mounted from virtio-blk `/dev/vda1` as `/home`; generator sizes 8..=1024 MiB; `check` validates the image read-only; `rustyos.reset=1` backs up `/home/rusty` to `/home/.rustyos-backups/reset-<ms>` (skips reset if backup fails), then clears it; `rustyos.backup_keep=<n>` (1..=100, default 3) prunes oldest backups; optional ext4 off-disk backup disk `/dev/vdb1` at `/mnt/backup` (`rustyos.backup_install=1`, mirror + prune); `rustyos.restore=<latest\|reset-<ms>>` or `offdisk:...` boot restore; `rustyos-restore [--offdisk] [list\|latest\|reset-<ms>\|prune [n]\|delete reset-<ms>]` (prune/delete need root); home schema v2 marker with pre-upgrade backup; blank ext4 install target (`data --layout ext4`), `rustyos.install=1` format + `e2fsck`, native ext4 permissions, and `rustyos.recovery=1` rescue shell with `/home` mounted; persisted note/settings verified across reboot; both filesystems are unencrypted |
| Lock screen and app sandbox | Lock screen reads `/home/.rustyos-auth` (salted iterated SHA-256, fresh password `rusty`); an opaque dark cover hides the desktop, wrong passwords are denied, password is never logged; System menu → Lock Screen re-locks. `rustyos-init --app-sandbox <terminal\|files\|notes\|settings\|calculator\|gallery>` applies an additive Landlock layer over the session policy, blocks raw `/dev` nodes (probe `/dev/zero` blocked), allows `/dev/null`, and limits writes: Terminal `/home/rusty` + `/tmp` and read-only backup roots; Files `/home/rusty`; Notes `Documents`/`Projects`; Settings `.config/rustyos`; Calculator/Gallery read-only. Files, Notes, Settings, and Trash file operations use helper ops (`--list/--read/--mkdir/--write`); Calculator/Gallery have profiles exercised only by the self-test |
| Privilege model | Root PID 1 supervisor handles mounts, modules, splash, device grants, and starts a uid 1001 gid 1000 display/input broker (`/run/rustyos` Unix sockets + shared frame file) under its own Landlock + seccomp policy. The desktop session and Terminal run separately as `rusty` (uid/gid 1000) with session-wide Landlock + seccomp (`PR_SET_NO_NEW_PRIVS`, no broad `/dev` rule: only `/dev/null` and `/run/rustyos`, `/home/rusty`, `/tmp`, syscall denylist) and fail-closed exit code 14 if probes fail. No mount namespaces, separate app processes, multi-user login service, or service supervision; per-app profiles are additive file-access helpers in the session. `rustyos.desktop=off` is a root rescue shell and `rustyos.recovery=1` is the root rescue shell with `/home` mounted |
| Boot under 5 s | **Not met on verification host**: desktop-ready under TCG was 13.7 s on the latest default-cmdline smoke run (pre-init 6.6 s; 16.1 s on the previous build; no KVM/WHPX); blocker B-001 |
| Automated boot modes | 21/21 PASS on the final init with the clean default command line on temporary ISOs (TCG runs add `-cpu qemu64,-tsc`, see B-002): DRM/disk self-test 8/8 with broker + six-profile app-sandbox self-test and `sync=page-flip`, fbdev/RAM self-test 8/8, reset-on-disk 8/8, restore-command self-test under the session sandbox, ext4 install self-test 8/8, ext4 reboot fsck self-test 8/8, ext4 reset backup with a 0600 private fixture mirrored to an ext4 off-disk disk, ext4 local restore and ext4 off-disk restore of that backup as uid 1000 (`RUSTYOS_RESTORE_PRIVATE_SELFTEST ... mode=0600 uid=1000 content=ok`), recovery shell (root, ext4 `/home` mounted, auth file present), session crash recovery, session timeout recovery, broker disconnect after frame 1 -> session exit 12, broker present failure (every frame rejected), broker present failure after frame 1 with an input-triggered second present, and broker clock present failure after frame 1 (minute-rollover second present) -> session exit 12, splash hold timing (`splash_ms=2500`), legacy superfloppy `/dev/vda` 8/8, off-disk backup install + mirror + prune, off-disk boot restore from a fresh home disk with `rustyos.backup_install=1` requiring `status=existing`, `desktop=off` shell; sandbox probes blocked in all self-test modes. The B-002 `IO-APIC + timer doesn't work!` TCG panic was reproduced under induced host stalls and mitigated for TCG runs with `-cpu qemu64,-tsc`; the kernel command line stays clean |
| Wayland / GPU / real hardware | **Not done** (B-004 open): DRM page flips are verified on QEMU virtio-gpu, standard VGA, Cirrus, and QXL, and VirtualBox 7.2.24 VMSVGA/VBoxSVGA reached the lock screen and unlocked desktop under legacy BIOS and UEFI, including 16 MB VRAM with 3D on; driver modules for VMware, Hyper-V, and generic UEFI framebuffers are included but not tested on those hypervisors; no Wayland protocol stack, GPU shaders, XWayland, or real-hardware GPU test |
| Real hardware / remote CI | Not tested; QEMU and VirtualBox only, CI workflow not run on GitHub (B-005) |
| Custom kernel / Wine / packages / full installer | Not yet; pinned Alpine kernel + Limine + BusyBox; ext4 boot-option installer only, see [`docs/backlog.md`](docs/backlog.md) |

## Try the desktop

- **Dock**: Files, Terminal, Notes, Calculator, Settings, Gallery, Trash.
  Hover shows a label; click opens or focuses the app.
- **Desktop icons**: Home, Documents, Trash.
- **Lock screen**: appears before the desktop; type the password (`rusty` on
  a fresh image) and press Enter. A wrong password shows an error and keeps
  the desktop hidden. Use **RustyOS → Lock Screen** to lock again.
- **Menu bar**: `RustyOS` system menu (About, Settings, Gallery, Lock Screen,
  Restart, Shut Down), active app menu, search (Launcher), Control Center,
  clock.
- **Files**: browse `/home/rusty`, enter Documents, create folders, click a
  text file to open it in Notes; listing, reads, and folder creation run
  through the `files` helper profile.
- **Terminal**: real BusyBox `sh` as user `rusty` with prompt
  `rusty@rustyos:<cwd> $`; try `id`, `uname -r`, `ls /home/rusty`, or
  `echo hello`. In the default non-root session it executes directly as
  `rusty` through the Terminal app-sandbox helper (an extra Landlock layer)
  under the session Landlock + seccomp policy; it cannot write
  `/etc/passwd`, `/proc/self/comm` (Landlock-denied), or other paths outside
  `/home/rusty` and `/tmp`, and its app layer denies raw `/dev` nodes such as
  `/dev/zero` and `/dev/dri/card0` while allowing `/dev/null`. Run
  `rustyos-restore list` to see local reset backups, `rustyos-restore
  --offdisk list` for the backup disk when mounted, and `rustyos-restore
  latest` to replace `/home/rusty` contents with the newest local backup;
  both backup roots stay read-only to the session. Terminal commands cannot
  open raw `/dev` nodes; only the broker can.
- **Notes**: type, then Save or Ctrl+S. The welcome note is
  `/home/rusty/Documents/Welcome.txt`. Saves run through the `notes` helper
  profile (`Documents`/`Projects` only). With the data disk attached, saved
  notes and settings survive a reboot.
- **Calculator**: keyboard (`6*7`, Enter) or on-screen buttons.
- **Settings / Control Center**: six Settings pages: **Appearance** (Dark
  Glass, Light Glass, Classic; accent; wallpaper; Reduce Transparency),
  **Desktop** (desktop icons, Dock, hidden files in Files), **Display**
  (Low/Medium/High brightness and Night Light software filters),
  **Accessibility** (Reduce Motion, Increase Contrast, Larger Pointer),
  **Date & Time** (24-hour clock, show date in the menu bar), and **System**
  (About, Reset All Settings, Restore Latest Backup). **Reset Appearance**
  restores only theme, accent, transparency, and wallpaper; **Restore Latest
  Backup** runs the real restore command (local first, then off-disk).
  Changes apply live and save immediately through the `settings` helper
  profile.
- **Gallery**: four original procedural wallpapers: Aurora, Dune, Tide,
  Orchid.
- **Windows**: drag the title bar to move; drag the bottom-right grip to
  resize; traffic-light buttons close, minimize, and zoom. The app menu adds
  tile left/right.
- **Compatibility options**: `rustyos.desktop=off` starts a root BusyBox
  rescue shell without graphics or `/home` (so restore runs from Terminal in a
  normal desktop boot), `rustyos.recovery=1` loads persistence modules,
  checks/mounts `/home`, and starts that root rescue shell with `/home`
  mounted (use `rustyos-install [device]` there to format an ext4 target),
  `rustyos.install=1` formats a blank target or an existing RustyOS-layout
  `/dev/vda1` as ext4, requires `BLKRRPART` success after writing a new MBR,
  refuses foreign partition tables, and runs `e2fsck` before mounting; a
  failed ext4 `e2fsck` skips the read-write mount and uses RAM `/home`,
  `rustyos.lock=0` skips the lock screen for debug/automated boots,
  `rustyos.backup_install=1` formats (if blank) and mounts an ext4 backup
  disk at `/dev/vdb1` on `/mnt/backup`; `rustyos.backup_keep=<n>` sets backup
  retention (1..=100, default 3); `rustyos.restore=<latest|reset-<ms>>` (or
  `local:...`/`offdisk:...`) restores before the desktop, and a clean reset
  boot writes the home schema v2 marker,
  `rustyos.test=1` runs the scripted 8-check desktop self-test plus the
  six-profile app-sandbox self-test then powers off,
  `rustyos.test=restore` runs the restore-command self-test in the sandboxed
  session then powers off, `rustyos.test=restore-offdisk` runs the same
  self-test from `/mnt/backup/rustyos-backups` with `--offdisk`,
  `rustyos.test=crash` and `rustyos.test=timeout` run the session recovery
  tests then power off; `rustyos.test=broker-disconnect` and
  `rustyos.test=present-fail`, `rustyos.test=present-fail-after-first`, and
  `rustyos.test=present-fail-after-first-clock` make the broker exit after
  frame 1, reject every frame, or reject frames after frame 1, and verify the
  session exits with no-display code 12; the input mode moves the pointer and
  the clock mode sends no input, so the minute-rollover clock present fails,
  `rustyos.persistence=off` forces a RAM-only `/home`,
  `rustyos.display=fbdev` forces the `/dev/fb0` fallback, `rustyos.reset=1`
  copies `/home/rusty` to `/home/.rustyos-backups/reset-<ms>` and then removes
  its contents before seeding defaults (a failed backup skips the reset), and
  `rustyos.splash_ms=<ms>` changes the minimum splash hold. Guest commands
  `rustyos-restore [list | latest | reset-<ms> | prune [n] | delete reset-<ms>]`
  (also installed as `/bin/rustyos-restore`), `rustyos-restore --offdisk ...`
  for the off-disk root, and `rustyos-init restore ...` restore or manage
  backups; prune/delete need root because the session keeps backups
  read-only. `rustyos-install [block-device]` (also `/bin/rustyos-install`)
  formats a disk as ext4 as root. The default kernel
  command line has no timer workaround. On QEMU TCG, the test scripts pass
  `-cpu qemu64,-tsc` so the guest uses its stall-safe CPU-delay timer check
  and HPET clocksource instead of the host-rate TSC (B-002). Edit
  `boot/limine/limine.conf` and rebuild to change the kernel command line, or
  pass `--cmdline` to `rustyos-image-builder iso`.

## Reproduce and build

Requirements: Rust 1.100.1 with `rustfmt`, `clippy`, and the
`x86_64-unknown-linux-musl` target (pinned in `rust-toolchain.toml`), `curl`,
Bash (Git Bash on Windows), Node.js 18+ for the VM test scripts, QEMU (the
verification scripts use UEFI firmware, for example `qemu-system-x86` +
`ovmf` on Ubuntu; the ISO also boots in QEMU legacy BIOS mode), and
VirtualBox 7.2.24+ (`VBoxManage`) for `tests/virtualbox-display.mjs` and
`image/build-and-boot-vbox.sh`.

```sh
# Format, lint, tests (host and Linux musl targets)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --target x86_64-unknown-linux-musl -- -D warnings
cargo test --workspace --locked

# One-command build: static musl rustyos-init + pinned inputs -> test.iso
bash image/build-iso.sh

# Optional data-image tools
target/release/rustyos-image-builder check --image rustyos-data.img
target/release/rustyos-image-builder data --size-mib 128 --out /tmp/rustyos-128.img
target/release/rustyos-image-builder data --layout ext4 --size-mib 64 --out /tmp/rustyos-ext4.img

# Preview the desktop without booting a VM (21 PNGs: /tmp/rustyos-preview-<scenario>.png)
cargo run --release --locked -p rustyos-shell --bin rustyos-desktop-preview -- \
  --all --out /tmp/rustyos-preview.png --width 1280 --height 800

# QEMU boot-mode coverage (21 temporary-ISO boots) and desktop smoke test
OVMF_CODE=/usr/share/OVMF/OVMF_CODE_4M.fd \
OVMF_VARS=/usr/share/OVMF/OVMF_VARS_4M.fd \
node tests/qemu-boot-modes.mjs
OVMF_CODE=/usr/share/OVMF/OVMF_CODE_4M.fd \
OVMF_VARS=/usr/share/OVMF/OVMF_VARS_4M.fd \
node tests/qemu-smoke.mjs

# Legacy-BIOS QEMU boot check (no OVMF firmware needed)
node tests/qemu-bios-boot.mjs

# VirtualBox display check (VMSVGA + VBoxSVGA, BIOS + UEFI, non-black screenshots)
node tests/virtualbox-display.mjs

# Interactive VM window (temporary data disk by default)
node tests/run-vm.mjs
```

On the Windows verification host the final QEMU runs used QEMU 11.1.0
installed in a temporary directory from the official installer and its
`share/edk2-x86_64-code.fd` firmware:

```sh
QDIR="C:/tmp/rustyos-qemu"
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/qemu-boot-modes.mjs
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/qemu-smoke.mjs
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/qemu-bios-boot.mjs
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/run-vm.mjs
# VirtualBox 7.2.24 auto-detected at C:/Program Files/Oracle/VirtualBox
node tests/virtualbox-display.mjs
```

`tests/qemu-smoke.mjs` copies `rustyos-data.img` to a temporary directory,
boots `test.iso`, checks for the DRM backend, `/dev/vda1` home mount,
non-root session (uid 1000), and active Landlock + seccomp probes, verifies
the lock screen rejects a wrong password and unlocks with `rusty`, drives the
desktop with QMP input, checks the Terminal app-sandbox marker and raw device
denials, verifies a Landlock-denied write in Terminal, checks that
notes/settings reach the data disk, shuts down through the confirmation
dialog, then boots a second VM on the same data disk and verifies restored
settings. `tests/qemu-boot-modes.mjs` builds temporary ISOs with `--cmdline`
and verifies 21 modes: DRM/disk self-test (8/8, broker sandbox and frame-1
`sync=page-flip`, six-profile app-sandbox self-test, sandbox probes blocked),
fbdev/RAM fallback (8/8), reset-on-existing-disk (8/8, prune), restore-command
self-test on that backup, ext4 install self-test (8/8, ext4 fsck/mount), ext4
reboot fsck self-test (8/8), ext4 reset backup of a 0600 private fixture (local
plus ext4 off-disk mirror), ext4 local restore and ext4 off-disk restore of
that backup as uid 1000 (0600 content/mode/owner checked), recovery
shell (root uid 0, ext4 `/home` mounted, auth file present), session crash
recovery, session timeout recovery, broker disconnect after frame 1 (session
exit code 12), broker frame-present failure on every frame and after frame 1
(input-triggered and clock-triggered second present; all session exit code
12), splash
hold timing (`splash_ms=2500`), legacy FAT16 superfloppy on `/dev/vda` (8/8),
off-disk backup install/mirror/prune (`rustyos.backup_install=1` on a blank
80 MiB `/dev/vdb`), off-disk boot restore from a fresh home disk
(`rustyos.restore=offdisk:latest`), and an interactive `desktop=off` serial
shell with no tty warning and no session sandbox. `tests/qemu-bios-boot.mjs`
boots `test.iso` with QEMU's default legacy BIOS firmware (SeaBIOS, no
OVMF/pflash), waits for the init, `/dev/vda1` home mount, and
`RUSTYOS_DESKTOP_READY` markers, rejects any kernel panic, and exits cleanly
through the monitor. `tests/virtualbox-display.mjs` creates temporary
headless VirtualBox VMs (1024 MB RAM, 2 vCPUs, SATA CD-ROM, no data disk) for
both VMSVGA and VBoxSVGA under legacy BIOS and UEFI firmware. For each VM it
waits for the DRM page-flip desktop markers, takes a lock-screen PNG, unlocks
with `rusty`, takes an unlocked-desktop PNG, and fails if either screenshot
is nearly black, has fewer than 16 sampled colors, or leaves the desktop
identical to the lock screen. It saves screenshots,
serial logs, and trimmed VBox log excerpts as
`artifacts/vbox-*-{lock.png,desktop.png,serial.log,VBox-excerpt.log}` and
removes the temporary VM.

Smoke-test environment overrides: `QEMU_BIN`, `QEMU_L` (`-L <dir>`),
`QEMU_ACCEL` (`kvm`, `tcg,thread=multi`), `OVMF_CODE`, `OVMF_VARS`, `ISO`
(default `test.iso`), `TIMEOUT_MS` (default 240000). The boot-mode script also
accepts `IMAGE_BUILDER_BIN` and `INIT_BIN`. `tests/qemu-bios-boot.mjs` accepts
`QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `ISO` (default `test.iso`), and
`TIMEOUT_MS` (default 180000). When `QEMU_ACCEL` is unset or starts with
`tcg`, all four Node QEMU scripts add `-cpu qemu64,-tsc` (B-002).
`tests/virtualbox-display.mjs` accepts `VBOXMANAGE_BIN` (auto-detected when
omitted), `ISO` (default `test.iso`), `TIMEOUT_MS` (default 180000),
`VBOX_FIRMWARE` (`bios`, `uefi`, or `both`; default `both`),
`VBOX_CONTROLLERS` (default `vmsvga,vboxsvga`), `VBOX_VRAM_MB` (default 64),
`VBOX_ACCELERATE_3D` (`on` or `off`; default `off`),
`VBOX_ARTIFACT_PREFIX` (default `vbox`), and `ARTIFACTS_DIR` (default
`artifacts`). For example, the 16 MB VRAM / 3D-on BIOS profile is:
`VBOX_FIRMWARE=bios VBOX_VRAM_MB=16 VBOX_ACCELERATE_3D=on VBOX_ARTIFACT_PREFIX=vbox-default node tests/virtualbox-display.mjs`.

The build script compiles static `rustyos-init` for
`x86_64-unknown-linux-musl`, downloads **12** pinned inputs on first use into
`build/cache/` (Linux kernel, Alpine `initramfs-virt`, BusyBox static APK,
Limine archive, Alpine `linux-virt` APK for `evdev.ko`/`psmouse.ko`, the
ext4 closure, and the display fallback drivers with their module closure,
and seven Alpine 3.25 `e2fsprogs` 1.47.4-r0 APKs for
`mke2fs`/`e2fsck` plus their libraries and musl loader), checks every SHA-256
digest, and writes:

- `test.iso` — BIOS- and UEFI-bootable desktop preview image
- `test.json` — sizes, digests, pinned kernel release
- `rustyos-data.img` — blank 64 MiB MBR-partitioned FAT16 data disk (created
  only if absent)
- `build/image/` — initramfs, El Torito EFI and BIOS images, `limine-bios.sys`,
  `limine.conf`

## Measured results (2026-12-19, verification host)

Verified with QEMU 11.1.0 (official Windows installer, TCG, no KVM/WHPX). The
desktop smoke, BIOS boot, and 21-mode boot results below are from the
2026-12-19 build: UEFI `edk2-x86_64-code.fd`, `virtio-gpu-pci`,
`virtio-keyboard-pci`, and `virtio-tablet-pci` for the smoke test, and
legacy BIOS with QEMU's default standard VGA and PS/2 input for
`tests/qemu-bios-boot.mjs`; both attach a fresh copy of `rustyos-data.img`.
Display fallbacks were checked separately with QEMU standard VGA (legacy
BIOS and UEFI OVMF), Cirrus, and QXL. Earlier full desktop details and
screenshots are in
[`docs/reports/0.2-desktop-preview.md`](docs/reports/0.2-desktop-preview.md);
current logs and screenshots are in `artifacts/`: the virtio-gpu smoke PNGs
plus `vm-bios-boot.png` from the default-VGA BIOS test. Cirrus, QXL, and UEFI
standard-VGA were checked with manual probes whose screenshots were not kept.
The same ISO was also tested in VirtualBox 7.2.24 r175303 with both legacy
BIOS and UEFI firmware, with VMSVGA and VBoxSVGA (1024 MB RAM, 2 vCPUs,
64 MB VRAM, 3D acceleration off, SATA CD-ROM, no data disk), plus BIOS runs
with VirtualBox's common Linux profile (16 MB VRAM, 3D acceleration on). Its
lock-screen and desktop screenshots, serial logs, and VBox log excerpts are
kept in `artifacts/` under `vbox-*`. The checks are automated by
`tests/virtualbox-display.mjs`.

| Check | Result |
|---|---|
| QEMU desktop smoke test `tests/qemu-smoke.mjs` | **PASS** on the default `test.iso` with the clean kernel command line (TCG adds `-cpu qemu64,-tsc`): lock screen denied wrong password and unlocked with `rusty`, non-root sandboxed session, broker + page flip, Terminal app-sandbox denials, per-app helper saves, real clicks/typing, drag/resize, app saves, theme/wallpaper, Files opened saved note, Control Center, confirm dialog, clean QEMU exit code 0; 20,608 ms desktop-ready, 20,403 ms persistence reboot |
| Display performance (2026-12-19) | Pointer-only frames cache the desktop without the cursor and send only the cursor damage rectangle; window chrome and Dock hover states are cached; the broker blits regions to both DRM buffers without cloning the 4 MB frame. Host probe with three windows: pointer-only render 0.02 ms (37x44 px damage), typing render + checksum about 10 ms (was 53.6 ms). Same VirtualBox 7.2.24 VMSVGA display check (BIOS, 64 MB VRAM, 3D off), old ISO -> final ISO: frame 1 render 46.71 -> 9.74 ms, present 120.75 -> 12.53 ms; frame 2 render 46.04 -> 9.19 ms, present 48.03 -> 5.01 ms. QEMU smoke on the final ISO: first frame 247.92 ms render / 170.48 ms present; max render 259.65 ms, max present 170.48 ms; 3 logged frames |
| Actual RustyOS VM check (2026-12-19) | Existing `RustyOS` VM (8379 MB RAM, 5 vCPUs, VMSVGA, 128 MB VRAM, 3D off) booted the final `test.iso` headlessly: lock screen rendered, unlocked with `rusty`, desktop rendered at 1280x800; VM powered off after the check |
| BIOS, UEFI, and virtual displays (2026-12-19) | Hybrid ISO has BIOS and EFI El Torito entries. `tests/qemu-bios-boot.mjs` passed on the final `j_rustyos_tests/test.iso` with QEMU legacy BIOS (SeaBIOS, no OVMF), default standard VGA, PS/2 input, and data disk: desktop ready at 11,318 ms, 1280x800, `backend=drm sync=page-flip`, no kernel panic. The test takes a monitor screendump after desktop-ready, asserts a 1280x800 non-black scanout (100% of sampled pixels non-black, many distinct colors), and saves `artifacts/vm-bios-boot.png`; the image shows the lock screen. QEMU UEFI (OVMF) with standard VGA reached `RUSTYOS_DESKTOP_READY` in a separate probe. Cirrus (800x600) and QXL (1024x768) also reached desktop-ready with `backend=drm sync=page-flip`; unlocked screenshots were non-black. `gpu modules: loaded 24 modules via finit_module; not present: hyperv_drm.ko` (absent hardware drivers are skipped on ENODEV). Driver modules for VMware (`vmwgfx`), Hyper-V (`hyperv_drm`), and generic UEFI `simpledrm` are included, but those hypervisors were not available to test |
| VirtualBox displays (2026-12-19) | Prior performance-build `test.iso` (identical to `j_rustyos_tests/test.iso`) in VirtualBox 7.2.24 r175303 (1024 MB RAM, 2 vCPUs, SATA CD-ROM, no data disk), with legacy BIOS and UEFI and with both VMSVGA and VBoxSVGA: all four reached `RUSTYOS_DESKTOP_READY` with `backend=drm sync=page-flip` and `gpu modules: loaded 24 modules via finit_module; not present: hyperv_drm.ko`. With 64 MB VRAM and 3D off: VMSVGA 1280x800 (guest uptime 2,280 ms BIOS, 2,010 ms UEFI) and VBoxSVGA 1024x768 (1,910 ms BIOS, 2,040 ms UEFI). With VirtualBox's common Linux profile (16 MB VRAM, 3D on, BIOS): VMSVGA 1280x800 (1,930 ms) and VBoxSVGA 1024x768 (1,920 ms). All four firmware/controller pairs unlocked with `rusty` (`RUSTYOS_LOCK_UNLOCKED`) and found 2 PS/2 input devices (AT keyboard, ImExPS/2 mouse) |
| VirtualBox evidence | Viewed lock-screen and unlocked-desktop screenshots were non-black for all six runs: `artifacts/vbox-vmsvga-{lock,desktop}.png` and `vbox-vboxsvga-{lock,desktop}.png` (BIOS, 64 MB); `vbox-uefi-vmsvga-{lock,desktop}.png` and `vbox-uefi-vboxsvga-{lock,desktop}.png` (UEFI, 64 MB); and `vbox-default-vmsvga-{lock,desktop}.png` and `vbox-default-vboxsvga-{lock,desktop}.png` (BIOS, 16 MB, 3D on). Serial logs are `artifacts/vbox-*-serial.log`; trimmed VBox log excerpts for the four BIOS/UEFI 64 MB runs are `artifacts/vbox-*-VBox-excerpt.log` |
| Display backend in VM | `backend=drm sync=page-flip`, 1280x800, 32 bpp, stride 5120, XRGB8888 double dumb buffers; the uid 1001 broker presents via `DRM_IOCTL_MODE_PAGE_FLIP` + vblank completion event; `RUSTYOS_BROKER_FRAME frames=1 ... sync=page-flip` asserted |
| Desktop boot markers (wall clock from QEMU launch, latest smoke run) | `RUSTYOS_INIT_START` 10,102 ms; `RUSTYOS_SPLASH_READY` 14,632 ms; `RUSTYOS_MODULES_READY` 15,732 ms; `RUSTYOS_HOME` 15,815 ms; `RUSTYOS_INPUT_READY` 20,158 ms; `RUSTYOS_FRAME_PRESENTED` 20,608 ms; `RUSTYOS_DESKTOP_READY` 20,608 ms (wall clock; guest uptime 13,730 ms) |
| Input devices found in VM | Virtio-gpu run: 4 (AT keyboard, QEMU Virtio Keyboard, QEMU Virtio Tablet, PS/2 mouse). Default standard-VGA run: 2 (AT keyboard, ImExPS/2 Generic Explorer Mouse) |
| First desktop frame (guest timing, latest run) | render 247.92 ms, present 170.48 ms (max logged render 259.65 ms, max present 170.48 ms; only frames 1, 2, and multiples of 60 are logged) |
| Idle behaviour | Event loop blocks in `recv_timeout` until the next minute; QEMU CPU time +47 ms over a 4 s idle sample in the latest run (+78 ms in the prior run) |
| Persistent `/home` | `mounted vfat data disk /dev/vda1 on /home`; `RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat`; saved note (`hello vm notes`) and `light-glass` settings found on the raw data disk; ext4 install/fsck/reboot modes pass on a separate blank target |
| Broker and session privilege | `RUSTYOS_BROKER_SPAWN user=broker uid=1001 gid=1000`; `RUSTYOS_BROKER_SANDBOX applied=landlock+seccomp ... landlock_probe=blocked seccomp_probe=blocked home_probe=blocked`; `RUSTYOS_BROKER_ACCEPT kind=input uid=1000`, `kind=display uid=1000`; `RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip devices=4`; `RUSTYOS_BROKER_REAPED code=Some(0)`. `RUSTYOS_SESSION_SPAWN user=rusty uid=1000`; `RUSTYOS_SESSION_START user=rusty uid=1000`; `RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi=11 no_new_privs=1 seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked`; root PID 1 stays separate |
| Lock screen | `RUSTYOS_LOCK_SCREEN shown=true` before desktop ready; wrong password -> `RUSTYOS_LOCK_DENIED` (no unlock marker, desktop hidden); `rusty` + Enter -> `RUSTYOS_LOCK_UNLOCKED`; opaque lock cover and `vm-lock-screen.png` captured |
| Persistence reboot | Second boot on the same data disk: `RUSTYOS_BROKER_FRAME frames=1 ... sync=page-flip`; desktop ready at 20,403 ms (latest run; earlier runs varied with host load); restored `theme=light-glass accent=blue wallpaper=orchid reduce_transparency=true` |
| Non-root Terminal | `RUSTYOS_TERMINAL_EXEC user=rusty mode=direct`; `RUSTYOS_APP_SANDBOX app=terminal landlock_abi=11 probe=/dev/zero:blocked`; `echo vm-42` exit 0; `test -w /etc/passwd` exit 1; `test -w /home/rusty` exit 0; `echo x > /proc/self/comm` exit 1; `true </dev/zero` and `true </dev/dri/card0` nonzero; `true </dev/null` and `echo ok >/dev/null` exit 0; `rustyos-restore list` exit 0 through the app-sandbox helper |
| `rustyos.test=1` self-test in VM | 8/8 checks passed plus `RUSTYOS_APP_SANDBOX_SELFTEST ok=true profiles=6` and six per-profile `RUSTYOS_APP_SANDBOX_SELFTEST` lines; `RUSTYOS_SELFTEST_RESULT passed=8 total=8 ok=true`; clean power down |
| Fallback self-test in VM | `rustyos.test=1 rustyos.display=fbdev rustyos.persistence=off`: 8/8 passed with `backend=fbdev` and `RUSTYOS_HOME mode=ram device=tmpfs fs=tmpfs`, `RUSTYOS_APP_SANDBOX_SELFTEST ok=true`, clean power down |
| Reset / restore self-tests in VM | Reset-on-disk backs up `/home/rusty`, mirrors/prunes, then removes contents (8/8 pass); restore self-test lists and restores that backup as uid 1000 under Landlock + seccomp (`RUSTYOS_RESTORE_SELFTEST ok=true`, sentinel removed, README restored, no staging leftovers). On ext4,   `RUSTYOS_RESTORE_PRIVATE_SELFTEST` proves a 0600 private backup file restores
  as uid 1000 with mode 0600 and owner 1000, from the local ext4 root and from
  the ext4 off-disk mirror via `--offdisk` |
| Off-disk backup modes | Blank 80 MiB `/dev/vdb` with `rustyos.backup_install=1 rustyos.backup_keep=2 rustyos.reset=1`: ext4 install/fsck/mount at `/mnt/backup`, `RUSTYOS_OFFDISK_BACKUP path=/mnt/backup/rustyos-backups/reset-9370`, prune logs on both roots, 8/8 checks. Fresh home disk with `rustyos.backup_install=1 rustyos.restore=offdisk:latest` on the populated backup disk: `RUSTYOS_INSTALL ... status=existing`, `RUSTYOS_BACKUP_INSTALL ... status=existing`, `RUSTYOS_BOOT_RESTORE backup=/mnt/backup/rustyos-backups/reset-9370 path=/home/rusty files=6 bytes=1592 removed=0 status=ok`, 8/8 checks (no reformat of existing ext4) |
| Ext4 install self-test | Blank MBR `0x83` target with `rustyos.install=1 rustyos.test=1`: `RUSTYOS_INSTALL ... fs=ext4 status=ok`, `RUSTYOS_FSCK ... fs=ext4 status=ok`, `RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4`, 8/8 checks pass, clean power down |
| Ext4 reboot fsck self-test | Same ext4 target with `rustyos.test=1`: `RUSTYOS_FSCK ... status=ok`, ext4 `/home` mount, no reinstall, 8/8 checks pass, clean power down |
| Recovery shell test | `rustyos.recovery=1 rustyos.poweroff_on_shell_exit=1` on the ext4 target: `RUSTYOS_RECOVERY_READY mode=rescue`, ext4 `/home` mounted rw, `id -u` = 0, `/home/.rustyos-auth` present, no session/DRM/sandbox markers, clean power down |
| Crash / timeout / splash tests | `rustyos.test=crash` and `rustyos.test=timeout` fall back to the shell self-test; `rustyos.test=1 rustyos.splash_ms=2500` holds the splash at least 2500 ms; all pass |
| Legacy superfloppy / `desktop=off` | Legacy FAT16 superfloppy mounts `/dev/vda` with 8/8 checks; `desktop=off` serial shell runs `echo`/`uname`, exits, powers off with no tty warning and no session sandbox |
| Guest uptime at shutdown request (full smoke flow, latest run) | 95,080 ms (TCG; includes 18 screenshots and fixed settle waits; 96,150 ms in the prior run) |
| VM screenshots and logs | 18 smoke PNGs plus `vm-bios-boot.png` in `artifacts/vm-*.png` including `vm-lock-screen.png`; VirtualBox screenshots and logs in `artifacts/vbox-*-lock.png`, `vbox-*-desktop.png`, `vbox-*-serial.log`, and trimmed `vbox-*-VBox-excerpt.log`; logs `artifacts/qemu-desktop.log`, `qemu-persistence.log`, `qemu-selftest*.log` (including ext4-install/ext4-reboot/ext4-restore-offdisk/offdisk-install/offdisk-restore), `qemu-recovery.log`, `qemu-desktop-off.log`, and `qemu-bios-boot.log` |
| ISO | `test.iso` and `j_rustyos_tests/test.iso`, 23,017,472 bytes, SHA-256 `becec519e2a8bcb3cc44fd071bd646786a77f117d12f3d8a56ae0ce4e9044046` (two builds identical; BIOS + UEFI El Torito entries, expanded display drivers) |
| Summary | `test.json`, 840 bytes, SHA-256 `f95023e10c3ac4d662354a0a3e99feebccbc05580cd9325cc3a96210040318a1`; `j_rustyos_tests/test.json`, 856 bytes, SHA-256 `22d6ba1d990b14c0e373cffea5fcc78b103523f0fadbf55d009a5c06f9a622aa` |
| Initramfs | 5,911,897 bytes, SHA-256 `0c86adf7cb4924144c603134b4875f4bd1b3e8dfbf8666dff3d1d9f23dde96f6` |
| Data disk | `rustyos-data.img`, 67,108,864 bytes (64 MiB), SHA-256 `74dda2daa7bdcf84a1a983d3598fc0d5007a555fba013af17769dfa236be305d`; MBR partition `0x0E` LBA 2048..131072, 32,184 clusters, 126 FAT sectors, 4 sectors/cluster; fresh `data` output byte-identical |
| Host tests / lint / policy | `cargo fmt --check`, clippy workspace host + musl `-D warnings`, 163 workspace tests passed (32 image-builder; 2 Unix-only init tests compile under musl clippy but do not run on this Windows host), 12/12 asset digests verified, 21/21 boot modes PASS on earlier temp ISOs, desktop smoke PASS on the final `test.iso`, BIOS/default-VGA boot PASS on the prior final `j_rustyos_tests/test.iso`, and VirtualBox 7.2.24 display check PASS on the final `test.iso` with `tests/virtualbox-display.mjs` (BIOS, VMSVGA, 64 MB VRAM, 3D off; guest desktop-ready 1,590 ms); earlier four-combination BIOS/UEFI + VMSVGA/VBoxSVGA checks also passed |

The 5 s boot target is **still not met on this host**. In the latest
default-cmdline smoke run, Rust init started at 6.7 s and desktop-ready was
13.7 s under TCG (16.1 s, 15.2 s, and 15.9 s in earlier runs; host load
shifts runs by several hundred ms). Direct `mount(2)`/`finit_module(2)`
calls, splash/desktop overlap, DRM page flips, the non-root session handoff,
broker, and sandbox kept desktop-ready wall time in the ~13-19 s range on the
same TCG host. Phase breakdown is in
[`docs/blockers.md`](docs/blockers.md), B-001. No accelerated KVM/WHPX host
was available. Full redraw frames with several glass windows are slow under
pure TCG; these numbers are not GPU or real-hardware performance claims.

## Repository layout

```
Cargo.toml, rust-toolchain.toml, deny.toml
crates/
  design-tokens/     palette, materials, radii, motion, typography; preview generator
  glass-render/      software renderer, reference scenes, icons, goldens
  compositor/        headless compositor core and CLI (reference frame)
  framebuffer/       DRM/KMS double-buffered dumb-buffer page flips + dirtyfb/fbdev fallback FFI (marked unsafe, SAFETY comments)
  linux-input/       Linux evdev input FFI (marked unsafe, SAFETY comments)
  sys/               minimal mount/sethostname/finit_module/sync/Landlock/seccomp FFI wrappers (marked unsafe)
  shell/             desktop state, window manager, menus, overlays, lock screen/auth, built-in apps, preview CLI
  init/              rustyos-init: root PID 1 supervisor, uid 1001 display/input broker, sandboxed non-root session (per-app helpers, ext4 install/fsck/recovery, off-disk backup mirror/prune, boot restore, schema marker)
  image-builder/     pinned assets, MBR/FAT16 + blank ext4 target generator/check, initramfs/cpio (including e2fsprogs), ISO9660/El Torito (BIOS + UEFI), CLI
  bench/             software render benchmark harness
boot/limine/         Limine configuration
image/build-iso.sh   one-command ISO build
image/build-and-boot-vbox.sh  create and start a configured VirtualBox VM
tests/qemu-smoke.mjs      QEMU desktop smoke test (QMP input, screenshots, serial, persistence reboot, poweroff)
tests/qemu-bios-boot.mjs  QEMU legacy-BIOS boot check (default SeaBIOS, no OVMF, waits for desktop)
tests/virtualbox-display.mjs VirtualBox display check (VMSVGA + VBoxSVGA, BIOS/UEFI, non-black screenshots)
tests/qemu-boot-modes.mjs QEMU boot-mode coverage (21 modes: DRM/disk + broker/page-flip, fbdev/RAM, reset, restore, ext4 install/reboot/0600-backup restore local and off-disk, recovery shell, crash, timeout, broker disconnect, present failure every frame, input-triggered and clock-triggered present failure after frame 1 exit 12, splash, legacy, off-disk install/mirror/prune, off-disk boot restore, desktop=off)
tests/run-vm.mjs         interactive QEMU VM launcher (auto-detects QEMU/firmware, temporary data disk)
test.iso, test.json  built image and summary
rustyos-data.img     blank MBR-partitioned FAT16 persistent-home seed (never overwritten by the build)
docs/                architecture, plan, ADRs, licenses, blockers, backlog, reports
assets/fonts/Inter/  bundled OFL fonts
```

## Documentation

- [`docs/reports/0.2-desktop-preview.md`](docs/reports/0.2-desktop-preview.md) — earlier verified report and limits (2026-12-18, before display fallbacks)
- [`docs/architecture.md`](docs/architecture.md) — current boot, session, display, persistence, input, desktop, and rendering architecture
- [`docs/adr/0006-software-desktop-preview.md`](docs/adr/0006-software-desktop-preview.md) — original software desktop and evdev decision
- [`docs/adr/0007-drm-kms-persistence-nonroot.md`](docs/adr/0007-drm-kms-persistence-nonroot.md) — DRM/KMS, persistent home, non-root Terminal, direct init syscalls
- [`docs/adr/0008-nonroot-session-partitioned-home-boot-modes.md`](docs/adr/0008-nonroot-session-partitioned-home-boot-modes.md) — non-root session split, MBR/resettable home, automated boot modes
- [`docs/adr/0009-session-sandbox-reset-backup-timer.md`](docs/adr/0009-session-sandbox-reset-backup-timer.md) — session Landlock/seccomp sandbox, reset backup, timer workaround removal
- [`docs/adr/0010-reset-backup-restore-command.md`](docs/adr/0010-reset-backup-restore-command.md) — restore command for reset backups
- [`docs/adr/0011-ext4-install-recovery-lock-app-sandbox.md`](docs/adr/0011-ext4-install-recovery-lock-app-sandbox.md) — ext4 install target, recovery shell, lock screen, Terminal app sandbox
- [`docs/adr/0012-page-flip-broker-app-profiles-offdisk-backup.md`](docs/adr/0012-page-flip-broker-app-profiles-offdisk-backup.md) — DRM page flips, display/input broker, six per-app profiles, off-disk backup/retention/boot restore/schema
- [`docs/blockers.md`](docs/blockers.md) — open blockers and attempts
- [`docs/backlog.md`](docs/backlog.md) — deferred work
- [`docs/plans/M0.md`](docs/plans/M0.md), [`docs/reports/M0.md`](docs/reports/M0.md) — historical M0 foundations
- [`docs/licenses.md`](docs/licenses.md) — licenses for original and third-party components
- [`docs/design-preview.html`](docs/design-preview.html) — generated token preview
- [`SECURITY.md`](SECURITY.md) — security model and limitations

## License

MIT for original RustyOS code; see [`LICENSE`](LICENSE). Third-party
components keep their own licenses; see [`docs/licenses.md`](docs/licenses.md).
