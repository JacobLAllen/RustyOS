# Testing, build, and boot reference

This page holds the full verification details, manual VM commands, boot options, test-script reference, and developer commands for RustyOS 0.2.0. See the [README](../README.md) for the project overview and screenshots.

## Verified results (2026-12-19, verification host; App Installer updates 2026-12-22)

| Check | Result |
|---|---|
| QEMU desktop smoke test `tests/qemu-smoke.mjs` (2026-12-22 follow-up build) | **PASS** on the final `test.iso` (SHA-256 `c949492e…`) with the clean kernel command line (TCG adds `-cpu qemu64,-tsc`): lock screen denied wrong password and unlocked with `rusty`, non-root sandboxed session, broker + page flip, Terminal app-sandbox denials, `rustyos-restore` and `rustyos-run` CLI in Terminal (info/scan/install/run/list/remove for the tar.gz; install/run for xz, zstd, RPM, Alpine `.apk`, and `Hello-Windows.exe`; CLI remove for the native formats; invalid AppImage install exit 1; staging of DMG/Android/MSI and launch failures (missing runtime for DMG/Android; disabled-msiexec error for MSI)) plus `/init compat runtimes`, per-app helper saves, real clicks/typing, drag/resize, app saves, theme/wallpaper, Files opened saved note, Calendar and Activity Monitor opened from the Dock, App Installer opened from the Dock (ninth icon), clicked Refresh, rejected invalid `bad-appimage.appimage`, installed/ran the seeded `Hello-RustyOS-1.0-linux.tar.gz` (`RUSTYOS_INSTALLER_RUN id=hello-rustyos backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS!"`; kept for the reboot check), and installed/ran/removed the Alpine `.apk` package `Hello-RustyOS-Alpine-1.0-r0.apk` (`RUSTYOS_INSTALLER_RUN id=hello-rustyos-alpine backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS Alpine!"`), the RPM package `Hello-RustyOS-RPM-1.0-1.x86_64.rpm` (`RUSTYOS_INSTALLER_RUN id=hello-rustyos-rpm backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS RPM!"`), the xz Debian package `Hello-RustyOS-XZ-1.0-linux.deb` (`RUSTYOS_INSTALLER_RUN id=hello-rustyos-xz backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS XZ!"`), the zstd Debian package `Hello-RustyOS-ZSTD-1.0-linux.deb` (`RUSTYOS_INSTALLER_RUN id=hello-rustyos-zstd backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS ZSTD!"`), and `Hello-Windows.exe` through bundled Wine (`RUSTYOS_INSTALLER_RUN id=hello-windows backend=wine exit=0 ok=true timed_out=false output="Hello from Windows on Wine!"`) with the two-click confirmation, accepted `Sleep-Windows.exe` until `timed_out=true` after 120 s and removed it, Control Center screenshot saved to `Pictures`, confirm dialog, clean QEMU exit code 0; 31 screenshots; desktop-ready 20,383 ms (wall clock), persistence reboot 23,970 ms; guest uptime 485,300 ms. `vm-installer-available.png`, `vm-installer-invalid.png`, `vm-installer-run.png`, and `vm-installer-wine-timeout.png` were viewed in this pass; `vm-installer-apk-run.png`, `vm-installer-rpm-run.png`, and other installer screenshots were viewed in earlier passes. |
| App Installer and compatibility engine (2026-12-22) | Host: 26 compatibility engine unit tests pass (format detection, ELF/PE/RPM/Android binary-manifest parsers, path and symlink safeguards, zstd `.deb`/`.rpm` fixtures, seeded xz and zstd `.deb`, RPM, Alpine `.apk`, and 64-bit `.exe` validation, guest test fixtures (invalid AppImage, sleeping Windows `.exe`, DMG, Android APK, MSI stub), unsigned-package notes, output truncation, multi-member `.deb`/RPM/Alpine install and remove including the real pinned `busybox-static-1.38.0-r13.apk`, `.exe`/`.msi`/`.dmg` staging and plug-in runtime discovery, dynamic-linker preflight, manifest-id/directory match, demo package install/run/list/remove). QEMU smoke: App Installer UI refreshed, rejected invalid `bad-appimage.appimage`, installed and ran the seeded Linux tar.gz (`output="Hello from RustyOS!"`; kept for the reboot check), installed, ran, and removed the Alpine `.apk` (`output="Hello from RustyOS Alpine!"`, which reports the gzip-compressed Alpine package members), the RPM (`output="Hello from RustyOS RPM!"`, which reports the zstd-compressed cpio payload), the xz `.deb` (`output="Hello from RustyOS XZ!"`, which reports the xz-compressed control and data archives), the zstd `.deb` (`output="Hello from RustyOS ZSTD!"`, which reports the zstd-compressed control and data archives), and `Hello-Windows.exe` through bundled Wine (`output="Hello from Windows on Wine!"`, exit 0; Wine may print FreeType font-library warnings); accepted `Sleep-Windows.exe` with `timed_out=true` after 120 s and removed it; CLI install/run passed for every runnable seeded format, invalid AppImage install exited 1, DMG/Android/MSI staged; DMG/Android launch exited 1 without a runtime and MSI launch exited 1 with the disabled error. `vm-installer-available.png`, `vm-installer-invalid.png`, `vm-installer-run.png`, and `vm-installer-wine-timeout.png` were viewed in this pass; `vm-installer-apk-run.png`, `vm-installer-rpm-run.png`, and other installer screenshots were viewed in earlier passes. Earlier QEMU runs showed BusyBox has no `xz` applet; the bundled Alpine `xz` 5.8.5 tool now handles xz payloads. The seeded xz `.deb` also installs on the host when `xz` is on `PATH` (conditional test; the guest uses the bundled `/usr/bin/xz`), and an oversized xz stream is rejected at the 128 MiB limit without hanging. The seeded zstd `.deb`, RPM, and Alpine `.apk` samples install and remove in host unit tests on every host because zstd and gzip decode are in Rust. Host tests also check that removing a Wine app deletes its `/tmp/rustyos-wine/<id>` prefix. Real Darling and Waydroid/ADB launches were not tested because no runtime is bundled or available here; MSI launch is disabled after `wine msiexec /i` on the stub ended the desktop session during testing, and real MSI installs are not supported; 32-bit `.exe` files are rejected. |
| Display performance (2026-12-19) | Pointer-only frames cache the desktop without the cursor and send only the cursor damage rectangle; window chrome and Dock hover states are cached; the broker blits regions to both DRM buffers without cloning the 4 MB frame. Host probe with three windows: pointer-only render 0.02 ms (37×44 px damage), typing render + checksum about 10 ms (was 53.6 ms). Same VirtualBox 7.2.24 VMSVGA display check (BIOS, 64 MB VRAM, 3D off), old ISO → final ISO: frame 1 render 46.71 → 9.74 ms, present 120.75 → 12.53 ms; frame 2 render 46.04 → 9.19 ms, present 48.03 → 5.01 ms. Latest QEMU smoke run (2026-12-22, TCG): first frame 163.27 ms render / 87.74 ms present; max logged render 229.04 ms, max present 87.74 ms; 13 frames presented |
| Actual RustyOS VM check (2026-12-19) | Existing `RustyOS` VM (8,379 MB RAM, 5 vCPUs, VMSVGA, 128 MB VRAM, 3D off) booted the final `test.iso` headlessly: lock screen rendered, unlocked with `rusty`, desktop rendered at 1280×800; VM powered off after the check |
| BIOS, UEFI, and virtual displays (2026-12-19) | Hybrid ISO has BIOS and EFI El Torito entries. `tests/qemu-bios-boot.mjs` passed with QEMU legacy BIOS (SeaBIOS, no OVMF), default standard VGA, PS/2 input, and data disk: desktop ready at 11,318 ms, 1280×800, `backend=drm sync=page-flip`, no kernel panic. The test takes a monitor screendump after desktop-ready, asserts a 1280×800 non-black scanout (100% of sampled pixels non-black, many distinct colors), and saves `artifacts/vm-bios-boot.png`; the image shows the lock screen. QEMU UEFI (OVMF) with standard VGA reached `RUSTYOS_DESKTOP_READY` in a separate probe. Cirrus (800×600) and QXL (1024×768) also reached desktop-ready with `backend=drm sync=page-flip`; unlocked screenshots were non-black. `gpu modules: loaded 24 modules via finit_module; not present: hyperv_drm.ko` (absent hardware drivers are skipped on ENODEV). Driver modules for VMware (`vmwgfx`), Hyper-V (`hyperv_drm`), and generic UEFI `simpledrm` are included, but those hypervisors were not available to test |
| VirtualBox displays (2026-12-19) | Performance-build `test.iso` in VirtualBox 7.2.24 r175303 (1024 MB RAM, 2 vCPUs, SATA CD-ROM, no data disk), with legacy BIOS and UEFI and with both VMSVGA and VBoxSVGA: all four reached `RUSTYOS_DESKTOP_READY` with `backend=drm sync=page-flip` and `gpu modules: loaded 24 modules via finit_module; not present: hyperv_drm.ko`. With 64 MB VRAM and 3D off: VMSVGA 1280×800 (guest uptime 2,280 ms BIOS, 2,010 ms UEFI) and VBoxSVGA 1024×768 (1,910 ms BIOS, 2,040 ms UEFI). With VirtualBox's common Linux profile (16 MB VRAM, 3D on, BIOS): VMSVGA 1280×800 (1,930 ms) and VBoxSVGA 1024×768 (1,920 ms). All four firmware/controller pairs unlocked with `rusty` (`RUSTYOS_LOCK_UNLOCKED`) and found 2 PS/2 input devices (AT keyboard, ImExPS/2 mouse). The final-ISO VMSVGA/BIOS/64 MB/3D-off run passed with desktop-ready 1,590 ms and wall 9,386 ms |
| VirtualBox evidence | Viewed lock-screen and unlocked-desktop screenshots were non-black for all six runs: `artifacts/vbox-vmsvga-{lock,desktop}.png` and `vbox-vboxsvga-{lock,desktop}.png` (BIOS, 64 MB); `vbox-uefi-vmsvga-{lock,desktop}.png` and `vbox-uefi-vboxsvga-{lock,desktop}.png` (UEFI, 64 MB); and `vbox-default-vmsvga-{lock,desktop}.png` and `vbox-default-vboxsvga-{lock,desktop}.png` (BIOS, 16 MB, 3D on). Serial logs are `artifacts/vbox-*-serial.log`; trimmed VBox log excerpts for the four BIOS/UEFI 64 MB runs are `artifacts/vbox-*-VBox-excerpt.log` |
| Display backend in VM | `backend=drm sync=page-flip`, 1280×800, 32 bpp, stride 5120, XRGB8888 double dumb buffers; the uid 1001 broker presents via `DRM_IOCTL_MODE_PAGE_FLIP` + vblank completion event; `RUSTYOS_BROKER_FRAME frames=1 ... sync=page-flip` asserted |
| Desktop boot markers (wall clock from QEMU launch, 2026-12-22 smoke run) | `RUSTYOS_INIT_START` 14,090 ms; `RUSTYOS_SPLASH_READY` 16,779 ms; `RUSTYOS_MODULES_READY` 17,462 ms; `RUSTYOS_HOME` 17,519 ms; `RUSTYOS_INPUT_READY` 20,095 ms; `RUSTYOS_FRAME_PRESENTED` 20,383 ms; `RUSTYOS_DESKTOP_READY` 20,383 ms |
| Input devices found in VM | Virtio-gpu run: 4 (AT keyboard, QEMU Virtio Keyboard, QEMU Virtio Tablet, PS/2 mouse). Default standard-VGA run: 2 (AT keyboard, ImExPS/2 Generic Explorer Mouse) |
| First desktop frame (guest timing, 2026-12-22 run) | render 163.27 ms, present 87.74 ms (max logged render 229.04 ms, max present 87.74 ms; only frames 1, 2, and multiples of 60 are logged) |
| Idle behaviour | Event loop blocks in `recv_timeout` until the next minute when no animation runs; while window, Dock, or popover motion is active it wakes on a 16 ms frame timer and settles again. QEMU CPU time +156 ms over a 4 s idle sample on the lock screen in the 2026-12-22 run (under the 1,000 ms smoke threshold; earlier runs +63 to +328 ms) |
| Persistent `/home` | `mounted vfat data disk /dev/vda1 on /home`; `RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat`; saved note (`hello vm notes`) and `light-glass` settings found on the raw data disk; ext4 install/fsck/reboot modes pass on a separate blank target |
| Broker and session privilege | `RUSTYOS_BROKER_SPAWN user=broker uid=1001 gid=1000`; `RUSTYOS_BROKER_SANDBOX applied=landlock+seccomp ... landlock_probe=blocked seccomp_probe=blocked home_probe=blocked`; `RUSTYOS_BROKER_ACCEPT kind=input uid=1000`, `kind=display uid=1000`; `RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip devices=4`; `RUSTYOS_BROKER_REAPED code=Some(0)`. `RUSTYOS_SESSION_SPAWN user=rusty uid=1000`; `RUSTYOS_SESSION_START user=rusty uid=1000`; `RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi=11 no_new_privs=1 seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked`; root PID 1 stays separate |
| Lock screen | `RUSTYOS_LOCK_SCREEN shown=true` before desktop ready; wrong password -> `RUSTYOS_LOCK_DENIED` (no unlock marker, desktop hidden); `rusty` + Enter -> `RUSTYOS_LOCK_UNLOCKED`; opaque lock cover and screenshot captured |
| Persistence reboot | Second boot on the same data disk: `RUSTYOS_BROKER_FRAME frames=1 ... sync=page-flip`; desktop ready at 23,970 ms (2026-12-22 run; earlier runs varied with host load); restored `theme=light-glass accent=blue wallpaper=orchid reduce_transparency=true`; App Installer opened and ran the kept `hello-rustyos` app (`RUSTYOS_INSTALLER_RUN id=hello-rustyos backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS!"`) |
| Non-root Terminal | `RUSTYOS_TERMINAL_EXEC user=rusty mode=direct`; `RUSTYOS_APP_SANDBOX app=terminal landlock_abi=11 probe=/dev/zero:blocked`; `echo vm-42` exit 0; `test -w /etc/passwd` exit 1; `test -w /home/rusty` exit 0; `echo x > /proc/self/comm` exit 1; `true </dev/zero` and `true </dev/dri/card0` nonzero; `true </dev/null` and `echo ok >/dev/null` exit 0; `rustyos-restore list` exit 0 through the app-sandbox helper; `rustyos-run info /home/rusty/*/*.tar.gz`, `rustyos-run scan`, `rustyos-run install /home/rusty/*/*.tar.gz`, `rustyos-run run hello-rustyos`, `rustyos-run list`, `rustyos-run remove hello-rustyos`, and `/init compat runtimes` all exit 0 (the wildcard is expanded by the guest shell; `run` launches the app through the compat profile and returns exit 0) |
| `rustyos.test=1` self-test in VM | Direct QEMU boot with `rustyos.test=1` on DRM and the FAT16 data disk on an earlier installer ISO (not rerun for the 2026-12-22 App Installer follow-up build): `RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat`; 12/12 checks passed (Terminal, Notes, Calculator, Settings theme, Reset Appearance, Gallery, Files listing, Files create/rename/Trash, Calendar month navigation, Activity Monitor refresh, screenshot PNG save, frame compose); `RUSTYOS_SELFTEST_RESULT passed=12 total=12 ok=true`; `RUSTYOS_TEST_DONE uptime_ms=13060 ok=true`; `RUSTYOS_APP_SANDBOX_SELFTEST ok=true profiles=6`; clean power down. The six-profile app-sandbox self-test stays at `profiles=6` |
| Fallback self-test in VM | Direct QEMU boot with `rustyos.test=1 rustyos.display=fbdev rustyos.persistence=off`: `backend=fbdev sync=fbdev`, `RUSTYOS_HOME mode=ram device=tmpfs fs=tmpfs`, `RUSTYOS_SELFTEST_RESULT passed=12 total=12 ok=true`, `RUSTYOS_TEST_DONE uptime_ms=12310 ok=true`, clean power down |
| Reset / restore self-tests in VM | Reset-on-disk backs up `/home/rusty`, mirrors/prunes, then removes contents (12/12 pass); restore self-test lists and restores that backup as uid 1000 under Landlock + seccomp (`RUSTYOS_RESTORE_SELFTEST ok=true`, sentinel removed, README restored, no staging leftovers). On ext4, `RUSTYOS_RESTORE_PRIVATE_SELFTEST` proves a 0600 private backup file restores as uid 1000 with mode 0600 and owner 1000, from the local ext4 root and from the ext4 off-disk mirror via `--offdisk` |
| Off-disk backup modes | Blank 80 MiB `/dev/vdb` with `rustyos.backup_install=1 rustyos.backup_keep=2 rustyos.reset=1`: ext4 install/fsck/mount at `/mnt/backup`, `RUSTYOS_OFFDISK_BACKUP path=/mnt/backup/rustyos-backups/reset-9370`, prune logs on both roots, 12/12 checks. Fresh home disk with `rustyos.backup_install=1 rustyos.restore=offdisk:latest` on the populated backup disk: `RUSTYOS_INSTALL ... status=existing`, `RUSTYOS_BACKUP_INSTALL ... status=existing`, `RUSTYOS_BOOT_RESTORE backup=/mnt/backup/rustyos-backups/reset-9370 path=/home/rusty files=6 bytes=1592 removed=0 status=ok`, 12/12 checks (no reformat of existing ext4) |
| Ext4 install self-test | Blank MBR `0x83` target with `rustyos.install=1 rustyos.test=1`: `RUSTYOS_INSTALL ... fs=ext4 status=ok`, `RUSTYOS_FSCK ... fs=ext4 status=ok`, `RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4`, 12/12 checks pass, clean power down |
| Ext4 reboot fsck self-test | Same ext4 target with `rustyos.test=1`: `RUSTYOS_FSCK ... status=ok`, ext4 `/home` mount, no reinstall, 12/12 checks pass, clean power down |
| Recovery shell test | `rustyos.recovery=1 rustyos.poweroff_on_shell_exit=1` on the ext4 target: `RUSTYOS_RECOVERY_READY mode=rescue`, ext4 `/home` mounted rw, `id -u` = 0, `/home/.rustyos-auth` present, no session/DRM/sandbox markers, clean power down |
| Crash / timeout / splash tests | `rustyos.test=crash` and `rustyos.test=timeout` fall back to the shell self-test; `rustyos.test=1 rustyos.splash_ms=2500` holds the splash at least 2500 ms; all pass |
| Legacy superfloppy / `desktop=off` | Legacy FAT16 superfloppy mounts `/dev/vda` with 12/12 checks; `desktop=off` serial shell runs `echo`/`uname`, exits, powers off with no tty warning and no session sandbox |
| Guest uptime at shutdown request (full smoke flow, 2026-12-22 run) | 485,300 ms (TCG; includes 31 screenshots, fixed settle waits, window motion, 42 Terminal commands covering app-sandbox checks, every seeded CLI format, and negative/staging/disabled-MSI fixtures, and the Installer install/run/remove flows including the Alpine `.apk`, RPM, xz and zstd Debian packages, the 120 s Wine timeout, and the second-boot installed-app run check) |
| VM screenshots and logs | 31 smoke PNGs plus `vm-bios-boot.png` in `artifacts/vm-*.png`, including `vm-lock-screen.png`, `vm-calendar.png`, `vm-activity.png`, and `vm-installer-{available,invalid,installed,run,apk-run,rpm-run,xz-run,zstd-run,wine-run,wine-removed,wine-timeout}.png`; VirtualBox screenshots and logs in `artifacts/vbox-*-lock.png`, `vbox-*-desktop.png`, `vbox-*-serial.log`, and trimmed `vbox-*-VBox-excerpt.log`; logs `artifacts/qemu-desktop.log`, `qemu-persistence.log`, `qemu-selftest*.log` (including ext4-install/ext4-reboot/ext4-restore-offdisk/offdisk-install/offdisk-restore), `qemu-recovery.log`, `qemu-desktop-off.log`, and `qemu-bios-boot.log` |
| ISO | `test.iso`, 111,380,480 bytes, SHA-256 `c949492edd235d53381769249463af364e53d6b0c1fc7c055fbaf28e3385c3b2` (BIOS + UEFI El Torito entries, expanded display drivers, nine-app desktop with App Installer and macOS-style motion, bundled xz 5.8.5 and 64-bit Wine 11.21 runtime, `/bin/rustyos-run`). The ISO is a build output and is not tracked in Git |
| Summary | `test.json`, 1,010 bytes, SHA-256 `e80323f581f8d973d9aab746deef9efa1d66fbd8c1bfc40235f978263c050177`; includes `xz_sha256` and `wine_sha256` |
| Initramfs | 94,274,244 bytes, SHA-256 `b594b6b6de89669a21c806a6044ef2bffd3353de19a2f6c1a47b21032a98e5e5` |
| Data disk | `rustyos-data.img`, 67,108,864 bytes (64 MiB), SHA-256 `74dda2daa7bdcf84a1a983d3598fc0d5007a555fba013af17769dfa236be305d`; MBR partition `0x0E` LBA 2048..131072, 32,184 clusters, 126 FAT sectors, 4 sectors/cluster; fresh `data` output byte-identical |
| Host tests / lint / policy | `cargo fmt --check`, clippy workspace host + musl `-D warnings`, 214 workspace tests passed (87 shell including 26 compatibility-engine tests plus installer layout/state, 34 image-builder, 30 init, 17 design-tokens, 21+2 glass-render, 6 framebuffer, 6 compositor, 8 sys, 3 linux-input; 2 Unix-only init tests compile under musl clippy but do not run on this Windows host; includes scaled/alpha blit, animation progression, zoom motion, close ghost, Dock hover, overlay pop-in, and Reduce Motion tests); 23/23 pinned asset digests verified; desktop smoke PASS on the 2026-12-22 `test.iso` (13 frames presented, idle check +156 ms); direct `rustyos.test=1` DRM+FAT16 selftest PASS 12/12 on an earlier installer ISO (`uptime_ms=13060`, six-profile app-sandbox selftest ok); 21/21 boot modes passed earlier with the 8-check self-test (updated 12/12 matrix rerun is blocked by Windows Defender on temporary ISOs). BIOS boot, VirtualBox display, the actual-VM check, direct selftest, fbdev+RAM selftest, and the full boot matrix were not rerun for the 2026-12-22 App Installer follow-up build; they passed on earlier builds |

The 5-second boot target is **still not met on this host**. In the latest default-cmdline smoke run (2026-12-22 follow-up build), Rust init started at 14,090 ms and desktop-ready was 20,383 ms under TCG; the larger initramfs carries the bundled Wine runtime. Earlier builds took 13–21 s (15,852 ms with the 6 MB initramfs); host load shifts the numbers. Direct `mount(2)`/`finit_module(2)` calls, splash/desktop overlap, DRM page flips, the non-root session handoff, broker, and sandbox kept desktop-ready wall time in that range on the same TCG host. Phase breakdown is in [blockers.md](blockers.md), B-001. No accelerated KVM/WHPX host was available. Full redraw frames with several glass windows are slow under pure TCG; these numbers are not GPU or real-hardware performance claims.

The 21-mode boot-matrix rerun on final-ISO temporary files was blocked before the first boot: Windows Defender rejected the temporary ISO with a virus/PUA warning, so the script timed out waiting for the serial port. This is a host security block, not a test assertion failure. Earlier temporary ISOs passed all 21 modes with the 8-check self-test; the script expectations now require 12/12. The updated 12-check self-test passed directly in QEMU on DRM + FAT16 disk and on fbdev + RAM (table above).

For the renderer and frame protocol details, see [architecture.md](architecture.md), [ADR 0003](adr/0003-software-renderer.md), and [ADR 0012](adr/0012-page-flip-broker-app-profiles-offdisk-backup.md).

## Manual QEMU commands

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

For legacy BIOS mode, omit both `-drive if=pflash` lines. A minimal legacy-BIOS boot with QEMU's default standard VGA and PS/2 input also works:

```sh
qemu-system-x86_64 -machine q35 -cpu qemu64,-tsc -m 1024 -smp 2 -nic none -cdrom test.iso
```

On Windows, run `qemu-system-x86_64.exe` with the same arguments. Omit `-cpu qemu64,-tsc` under KVM. Attach the data disk with `-drive if=virtio,format=raw,file=<copy of rustyos-data.img>` to keep `/home` across reboots. Omit `-vga none` to use the standard VGA fallback, or add `-serial stdio` to see extra consoles. Initramfs modules cover QEMU standard VGA (bochs), Cirrus, QXL, virtio-gpu, VirtualBox VMSVGA/VBoxSVGA, VMware SVGA, Hyper-V, and the generic UEFI simple-framebuffer driver.

The `-cpu qemu64,-tsc` option disables the guest TSC under QEMU TCG so Linux's boot timer check cannot falsely time out when the host stalls (B-002). The test scripts add it only for TCG, and the default kernel command line stays clean.

## VirtualBox setup options

`image/build-and-boot-vbox.sh` builds `test.iso` and creates a registered VirtualBox VM with the verified settings: 1024 MB RAM, 2 vCPUs, 64 MB VRAM, 3D acceleration off, VMSVGA (or VBoxSVGA), legacy BIOS (or UEFI), PS/2 keyboard and mouse, no network, no audio, a serial port at 0x3F8 (needed by the guest console), and the ISO on a SATA CD-ROM as the first boot device. No data disk is attached, so `/home` is RAM-only. The default VM name is `RustyOS`; the lock-screen password is `rusty`.

```sh
bash image/build-and-boot-vbox.sh              # build ISO, create VM, start it
bash image/build-and-boot-vbox.sh --no-build   # use the existing test.iso
bash image/build-and-boot-vbox.sh --replace    # delete and recreate the VM
bash image/build-and-boot-vbox.sh --no-start   # create the VM without starting
```

Options: `--iso <path>`, `--name <name>`, `--base-dir <dir>`, `--no-build`, `--replace`, `--no-start`, `--vmsvga`/`--vboxsvga`, `--bios`/`--efi`, and `--help`. The script refuses to overwrite an existing VM unless `--replace` is given; `--replace` powers off and deletes the existing VM, including its snapshots and attached disk files. Set `VBM=/path/to/VBoxManage` if VirtualBox is not auto-detected.

## Boot options and guest commands

The default kernel command line is `console=ttyS0 quiet loglevel=3 rdinit=/init`. The test scripts add `-cpu qemu64,-tsc` only for QEMU TCG (B-002); omit it under KVM. Edit `boot/limine/limine.conf` and rebuild to change the kernel command line, or pass `--cmdline` to `rustyos-image-builder iso`.

To try the ext4 install path, build a blank target with `target/release/rustyos-image-builder data --layout ext4 --size-mib 64 --out /tmp/rustyos-target.img` and boot a test ISO whose command line adds `rustyos.install=1`; the target is formatted as ext4, checked with `e2fsck`, and mounted on `/home`. Add `rustyos.recovery=1 rustyos.poweroff_on_shell_exit=1` to a kernel command line to boot the root rescue shell with `/home` mounted.

| Option | Effect |
|:--|:--|
| `rustyos.desktop=off` | Root BusyBox rescue shell without graphics or `/home` (so restore runs from Terminal in a normal desktop boot) |
| `rustyos.recovery=1` | Loads persistence modules, checks and mounts `/home`, and starts the root rescue shell with `/home` mounted (use `rustyos-install [device]` there to format an ext4 target) |
| `rustyos.install=1` | Formats a blank target or an existing RustyOS-layout `/dev/vda1` as ext4, requires `BLKRRPART` success after writing a new MBR, refuses foreign partition tables, and runs `e2fsck` before mounting; a failed `e2fsck` skips the read-write mount and uses RAM `/home` |
| `rustyos.lock=0` | Skips the lock screen for debug or automated boots |
| `rustyos.backup_install=1` | Formats (if blank) and mounts an ext4 backup disk at `/dev/vdb1` on `/mnt/backup` |
| `rustyos.backup_keep=<n>` | Sets backup retention (1..=100, default 3) |
| `rustyos.restore=<latest\|reset-<ms>>` | Restores before the desktop; `local:...` and `offdisk:...` prefixes are also accepted |
| `rustyos.persistence=off` | Forces a RAM-only `/home` |
| `rustyos.display=fbdev` | Forces the `/dev/fb0` fallback |
| `rustyos.reset=1` | Copies `/home/rusty` to `/home/.rustyos-backups/reset-<ms>`, then removes its contents before seeding defaults. A failed backup skips the reset, a clean reset boot writes the home schema v2 marker |
| `rustyos.splash_ms=<ms>` | Changes the minimum splash hold |
| `rustyos.test=1` | Runs the scripted 12-check desktop self-test plus the six-profile app-sandbox self-test, then powers off |
| `rustyos.test=restore`, `rustyos.test=restore-offdisk` | Run the restore-command self-test in the sandboxed session, then power off; off-disk uses `/mnt/backup/rustyos-backups` with `--offdisk` |
| `rustyos.test=crash`, `rustyos.test=timeout` | Run the session recovery tests, then power off |
| `rustyos.test=broker-disconnect`, `rustyos.test=present-fail`, `rustyos.test=present-fail-after-first`, `rustyos.test=present-fail-after-first-clock` | Make the broker exit after frame 1, reject every frame, or reject frames after frame 1, and verify that the session exits with no-display code 12. The input mode moves the pointer; the clock mode sends no input, so the minute-rollover clock present fails |

Guest commands:

- `rustyos-restore [list | latest | reset-<ms> | prune [n] | delete reset-<ms>]` manages reset backups (also installed as `/bin/rustyos-restore`). `rustyos-restore --offdisk ...` works on the off-disk root. Prune and delete need root because the session keeps backups read-only.
- `rustyos-init restore ...` restores or manages backups with the same backup operations; prune and delete need root.
- `rustyos-install [block-device]` (also `/bin/rustyos-install`) formats a disk as ext4 as root.

## Test scripts and environment overrides

- `tests/qemu-smoke.mjs` copies `rustyos-data.img` to a temporary directory, boots `test.iso`, checks the DRM backend, `/dev/vda1` home mount, non-root session (uid 1000), and active Landlock + seccomp probes, verifies that the lock screen rejects a wrong password and unlocks with `rusty`, drives the desktop with QMP input, checks the Terminal app-sandbox marker and raw device denials, verifies a Landlock-denied write in Terminal, runs `rustyos-run` CLI commands in Terminal (info/scan/install/run/list/remove for the tar.gz; install/run for xz, zstd, RPM, Alpine `.apk`, and `Hello-Windows.exe`; CLI remove for the native formats; invalid AppImage install exit 1; install/stage/remove for the DMG, Android APK, and MSI stub; DMG/Android launch exit 1 without a runtime; MSI launch exits 1 with the disabled error) plus `/init compat runtimes`, drives the Calendar, Activity Monitor, and App Installer apps, clicks Refresh, checks the invalid-AppImage UI error, installs/runs the seeded Linux tar.gz (`Hello from RustyOS!`; kept installed for the reboot check), installs/runs/removes the Alpine `.apk` (`id=hello-rustyos-alpine ... output="Hello from RustyOS Alpine!"`), the RPM (`id=hello-rustyos-rpm ... output="Hello from RustyOS RPM!"`), the xz Debian package (`id=hello-rustyos-xz ... output="Hello from RustyOS XZ!"`), the zstd Debian package (`id=hello-rustyos-zstd ... output="Hello from RustyOS ZSTD!"`), and `Hello-Windows.exe` through bundled Wine (`id=hello-windows backend=wine exit=0 ok=true timed_out=false output="Hello from Windows on Wine!"`, 180 s marker wait), accepts `Sleep-Windows.exe` until `RUSTYOS_INSTALLER_RUN id=sleep-windows backend=wine exit=none ok=false timed_out=true` after 120 s and removes it, takes the Control Center screenshot, checks that notes, settings, and the installed-app manifest reach the data disk, shuts down through the confirmation dialog, then boots a second VM on the same data disk, unlocks, opens App Installer, and verifies the kept app runs (`output="Hello from RustyOS!"`) with restored settings. It saves 31 screenshots, including `vm-installer-available.png`, `vm-installer-invalid.png`, `vm-installer-run.png`, `vm-installer-apk-run.png`, `vm-installer-rpm-run.png`, `vm-installer-xz-run.png`, `vm-installer-zstd-run.png`, `vm-installer-wine-run.png`, `vm-installer-wine-removed.png`, and `vm-installer-wine-timeout.png`. The MSI stub is staged, its disabled launch is checked (CLI exit 1), and it is removed; MSI launch is disabled because `wine msiexec /i` on the stub ended the desktop session during testing.
- `tests/qemu-boot-modes.mjs` builds temporary ISOs with `--cmdline` and verifies 21 modes: DRM/disk self-test (12/12, broker sandbox and frame-1 `sync=page-flip`, six-profile app-sandbox self-test, sandbox probes blocked), fbdev/RAM fallback (12/12), reset-on-existing-disk (12/12, prune), restore-command self-test on that backup, ext4 install self-test (12/12, ext4 fsck/mount), ext4 reboot fsck self-test (12/12), ext4 reset backup of a 0600 private fixture (local plus ext4 off-disk mirror), ext4 local restore and ext4 off-disk restore of that backup as uid 1000 (0600 content/mode/owner checked), recovery shell (root uid 0, ext4 `/home` mounted, auth file present), session crash recovery, session timeout recovery, broker disconnect after frame 1 (session exit code 12), broker frame-present failure on every frame and after frame 1 (input-triggered and clock-triggered second present; all session exit code 12), splash hold timing (`splash_ms=2500`), legacy FAT16 superfloppy on `/dev/vda` (12/12), off-disk backup install/mirror/prune (`rustyos.backup_install=1` on a blank 80 MiB `/dev/vdb`), off-disk boot restore from a fresh home disk (`rustyos.restore=offdisk:latest`), and an interactive `desktop=off` serial shell with no tty warning and no session sandbox.
- `tests/qemu-bios-boot.mjs` boots `test.iso` with QEMU's default legacy BIOS firmware (SeaBIOS, no OVMF/pflash), waits for the init, `/dev/vda1` home mount, and `RUSTYOS_DESKTOP_READY` markers, rejects any kernel panic, and exits cleanly through the monitor.
- `tests/virtualbox-display.mjs` creates temporary headless VirtualBox VMs (1024 MB RAM, 2 vCPUs, SATA CD-ROM, no data disk) for both VMSVGA and VBoxSVGA under legacy BIOS and UEFI firmware. For each VM it waits for the DRM page-flip desktop markers, takes a lock-screen PNG, unlocks with `rusty`, takes an unlocked-desktop PNG, and fails if either screenshot is nearly black, has fewer than 16 sampled colors, or leaves the desktop identical to the lock screen. It saves screenshots, serial logs, and trimmed VBox log excerpts as `artifacts/vbox-*-{lock.png,desktop.png,serial.log,VBox-excerpt.log}` and removes the temporary VM.

Smoke-test environment overrides: `QEMU_BIN`, `QEMU_L` (`-L <dir>`), `QEMU_ACCEL` (`kvm`, `tcg,thread=multi`), `OVMF_CODE`, `OVMF_VARS`, `ISO` (default `test.iso`), and `TIMEOUT_MS` (default 360000). The boot-mode script also accepts `IMAGE_BUILDER_BIN` and `INIT_BIN`. `tests/qemu-bios-boot.mjs` accepts `QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `ISO`, and `TIMEOUT_MS` (default 180000). When `QEMU_ACCEL` is unset or starts with `tcg`, all four Node QEMU scripts add `-cpu qemu64,-tsc` (B-002). `tests/virtualbox-display.mjs` accepts `VBOXMANAGE_BIN` (auto-detected when omitted), `ISO`, `TIMEOUT_MS` (default 180000), `VBOX_FIRMWARE` (`bios`, `uefi`, or `both`; default `both`), `VBOX_CONTROLLERS` (default `vmsvga,vboxsvga`), `VBOX_VRAM_MB` (default 64), `VBOX_ACCELERATE_3D` (`on` or `off`; default `off`), `VBOX_ARTIFACT_PREFIX` (default `vbox`), and `ARTIFACTS_DIR` (default `artifacts`). Example 16 MB VRAM / 3D-on BIOS profile: `VBOX_FIRMWARE=bios VBOX_VRAM_MB=16 VBOX_ACCELERATE_3D=on VBOX_ARTIFACT_PREFIX=vbox-default node tests/virtualbox-display.mjs`.

## Developer commands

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

# Preview the desktop without booting a VM (26 PNGs: /tmp/rustyos-preview-<scenario>.png)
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

On the Windows verification host, the QEMU runs used QEMU 11.1.0 installed in a temporary directory from the official installer and its `share/edk2-x86_64-code.fd` firmware:

```sh
QDIR="C:/tmp/rustyos-qemu"
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/qemu-smoke.mjs
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/qemu-boot-modes.mjs
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/qemu-bios-boot.mjs
QEMU_BIN="$QDIR/qemu-system-x86_64.exe" QEMU_L="$QDIR/share" \
  node tests/run-vm.mjs
# VirtualBox 7.2.24 auto-detected at C:/Program Files/Oracle/VirtualBox
node tests/virtualbox-display.mjs
```
