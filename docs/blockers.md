# Blockers

Open issues that block an exit criterion or a verified claim. Each entry
records what was tried and the next concrete step. M0 history is kept in
`docs/reports/M0.md`.

## B-001 — QEMU boot-to-desktop under 5 s not met on verification host

- **Blocks:** boot-time target "QEMU boots to a graphical desktop in under 5 s
  with software rendering".
- **Status:** Open. The desktop boots and is interactive; measured time still
  misses the target on this host. Latest `test.iso` (2026-12-23 Reminders
  build) reached desktop-ready at 21,971 ms under the same TCG
  profile (Rust init 15,785 ms; first frame render 171.06 ms, present 82.33 ms;
  persistence reboot 21,914 ms). Its 94.3 MB initramfs (was 6.3 MB) carries
  the bundled Wine runtime and raises pre-init and boot time. Earlier
  2026-12-19 numbers below remain historical.
- **Evidence (2026-12-18, Windows host, official QEMU 11.1.0 installer in a
  temporary directory, TCG, no KVM/WHPX, UEFI `edk2-x86_64-code.fd`,
  virtio-gpu/keyboard/tablet, DRM/KMS backend, persistent data disk attached):**

  | Stage | Earlier baseline run wall time from QEMU launch |
  |---|---|
  | `RUSTYOS_INIT_START` | 6,600 ms |
  | `RUSTYOS_SPLASH_READY` | 9,280 ms |
  | `RUSTYOS_MODULES_READY` | 9,905 ms |
  | `RUSTYOS_HOME` | 9,952 ms |
  | `RUSTYOS_INPUT_READY devices=4` | 12,411 ms |
  | `RUSTYOS_FRAME_PRESENTED` (frame 1) | 13,027 ms |
  | `RUSTYOS_DESKTOP_READY` | 13,048 ms (smoke wall clock 13,048 ms) |

  Across recent DRM smoke runs, desktop-ready wall time was 15,157 ms on an
  earlier default-ISO run and 16,055 ms on the latest default-ISO run (TCG
  `-cpu qemu64,-tsc`). The latest run's first frame timing was render
  536.42 ms, present 208.58 ms (DMA copy plus DRM page flip through the broker)
  and its persistence reboot reached desktop-ready at 15,124 ms. The broker adds a frame-file
  copy, a `SO_PEERCRED` socket round-trip, and a checksum before presentation.
  The earlier ADR 0008 run measured 12,227 ms desktop-ready with first frame
  render 28.39 ms, present 121.66 ms; the pre-init floor remains about
  6.3–8.1 s across runs.
  The pre-optimization fbdev build (before direct `mount(2)`/`finit_module(2)`
  and splash/desktop overlap) reached desktop-ready at 18,191 ms in its final
  smoke run, with an earlier run at 22,577 ms. Full desktop redraws with
  several glass windows are much slower than the first frame under TCG.
- **What was tried:**
  - Replaced BusyBox mounts/hostname/module commands with direct `mount(2)`,
    `sethostname(2)`, and `finit_module(2)` calls through `rustyos-sys`;
    modules load in `modules.dep` order with a BusyBox fallback.
  - Construct `Desktop` during the remaining splash hold so desktop
    initialisation overlaps the splash time; the splash still stays visible
    for the configured minimum hold.
  - Added DRM/KMS dumb-buffer presentation with fbdev fallback; the final
    build reports `backend=drm` at 1280x800.
  - Split the desktop into a non-root session child with `/tmp` ready/go
    handoff files and a framebuffer release before the session opens DRM;
    boot time stayed in the same ~12 s range on TCG.
  - Automated boot-mode regression coverage: DRM/disk, fbdev/RAM, reset,
    restore, session crash recovery, session timeout recovery, splash hold
    timing, legacy superfloppy, and desktop=off passed (9/9 at that point;
    the later ext4/recovery/lock work expanded coverage to 21 modes; the
    current self-test expectations are 13/13 with seven app profiles).
  - Earlier attempts: `-machine pc` and `-machine q35` (an earlier M0 run
    needed `no_timer_check` under TCG; that workaround was removed after the
    clean 2026-12-18 runs, and B-002 is mitigated for TCG tests by
    `-cpu qemu64,-tsc`); `-smp 1`, `-smp 2`, `-smp 4`;
    `-cpu max`; `-accel tcg,thread=multi` (slower in the earlier M0
    configuration; in the 2026-12-19 QEMU 11.1.0 runs default TCG matched
    explicit `thread=multi`); `-accel whpx` is unavailable (`WHPX: No
    accelerator found`). QEMU 11.2.0-rc4 portable hung at startup; official
    QEMU 11.1.0 works (B-006). No KVM on Windows and no other accelerated
    host.
- **Cause assessment:** 15,785 ms passed before Rust init started in the latest
  smoke run, dominated by QEMU/OVMF boot and loader/kernel startup under TCG.
  Init, session handoff, and the first frame add about 6.2 s on this host
  (21,971 ms desktop-ready); the TCG startup floor remains above 5 s by
  itself.
- **Pre-init investigation (2026-12-19, QEMU 11.1.0 TCG, `-cpu qemu64,-tsc`,
  clean command line):** warm standalone runs of `test.iso` reached
  `RUSTYOS_INIT_START` at 7.4-7.8 s; host load moves runs by several hundred
  ms (the prior smoke run recorded 9.1 s). Phase breakdown from a diagnostic
  ISO (`rustyos-image-builder iso ... --cmdline
  "console=ttyS0 loglevel=7 rdinit=/init"`), recording the wall time of each
  serial byte from QEMU launch with the smoke-test QEMU arguments minus
  QMP/monitor; verbose serial logging adds some overhead:

  | Phase | Wall time |
  |---|---|
  | QEMU launch -> OVMF `BdsDxe` boot entry | ~2.8-3.3 s |
  | `BdsDxe` -> first Linux line (Limine loads the 13.5 MB / 13,521,408-byte kernel, 5.25 MB / 5,254,808-byte initramfs, and 3.15 MB / 3,145,728-byte boot image and starts the decompressed kernel) | ~1.9-2.1 s |
  | First Linux line -> `Unpacking initramfs...` | ~1.6-2.9 s (1.6 s typical; host-dependent) |
  | Initramfs unpack -> `Freeing initrd memory` | ~0.6-0.8 s |
  | `Freeing initrd memory` -> `Run /init` | ~0.35-0.4 s |
  | `Run /init` -> Rust `RUSTYOS_INIT_START` | ~20 ms |

  Most pre-init time is OVMF (~3 s), Limine plus kernel decompression (~2 s),
  and the pinned generic kernel's own setup (~2.5 s).
- **Cuts tested and not adopted (2026-12-19):**
  - Slower: `-cpu max,-tsc` (~9.1-9.2 s vs ~7.8 s), `-machine pc` (~9.8 s),
    256 MB RAM (~8.7 s), and `tcg,thread=single` (7.95 s vs 7.54 s in one
    sampled pair).
  - No reliable gain in single or noisy samples: 512 MB RAM, 1/3/4 vCPUs,
    `-nodefaults`, `smm=off`, `usb=off,smbus=off,vmport=off`,
    `tcg,tb-size=512` or `1024`, `nokaslr`, extra qemu64 features
    (`+ssse3,+sse4.1,+sse4.2,+popcnt,+cx16,+movbe`), OVMF vars pflash, and
    virtio legacy/modern flags.
  - Feature loss: removing the data disk or virtio display/input devices saved
    ~0.2-0.3 s in verbose runs but those devices are required.
  - Image changes: trimming the Limine boot image from 3.15 MB to 1.90 MB
    (1,900,544 bytes) saved ~0.05-0.15 s. A 1.26 MB (1,259,984-byte)
    diagnostic initramfs with only `/init` cut unpack by ~0.5 s and total
    pre-init by ~0.3-0.6 s but drops modules, BusyBox, and e2fsprogs. zstd
    (3.98 MB / 3,981,911 bytes) and raw (15.4 MB / 15,394,352 bytes)
    initramfs variants gave no reliable net pre-init gain because Limine load
    time traded against kernel unpack time.

  Small trims were rejected as sub-percent risk/reward. No safe material cut
  was found with the current pinned UEFI/Limine/kernel inputs; the timer
  mitigation and clean command line were unchanged.
- **Next step:** run `node tests/qemu-smoke.mjs` on a Linux host with usable
  KVM (the CI workflow exports `QEMU_ACCEL=kvm` when `/dev/kvm` is writable;
  the 2026-12-23 CI run `51453743167` passed under TCG only, with desktop
  ready at 19,822 ms, so no accelerated measurement exists yet), record wall
  times there, then optimize the slowest measured stage (early graphics,
  module load, or renderer caching). Do not claim the 5 s target
  until it is measured on an accelerated reference profile. The remaining
  TCG pre-init levers are the M1 kernel/bootloader work (B-003) or an
  accelerated host. Legacy BIOS boot is also supported by the hybrid ISO
  (added 2026-12-19, ADR 0002 amendment), but it does not change this TCG
  pre-init floor.

## B-002 — Kernel timer panic under QEMU TCG

- **Blocks:** clean default kernel command line without `no_timer_check`.
- **Status:** Mitigated on 2026-12-18 for the boot-mode and smoke suites and
  the documented VM launcher. Root cause is isolated and reproduced, but the
  fix is a TCG QEMU option, not a guest or kernel change. The guest command
  line is unchanged and clean: `console=ttyS0 quiet loglevel=3 rdinit=/init`.
  Under TCG the scripts now pass `-cpu qemu64,-tsc` so the guest does not
  expose the host-rate TSC. A direct TCG launch without that option, KVM, and
  real hardware are not covered by this fix.
- **Root cause:** the pinned Linux `7.3.9-0-virt` kernel has `HZ=1000`. In
  `timer_irq_works()` (`arch/x86/kernel/apic/io_apic.c`) it enables interrupts,
  waits until either `jiffies > t1 + 4` or 40,000,000 TSC cycles have passed
  (`delay_with_tsc()`), then requires `jiffies > t1 + 4`. With `loglevel=7`
  the kernel calibrates its TSC at 2999.99 MHz under QEMU 11.1.0 TCG, so the
  window is only 13.3 ms. TCG advances the guest TSC from host wall time, while
  emulated PIT/IO-APIC interrupts are delivered by the vCPU thread. When the
  host scheduler stalls that thread for more than 13.3 ms during early boot,
  the TSC jumps past the window with only a coalesced tick or two, all four
  `check_timer()` fallbacks fail the same check, and the kernel panics at about
  0.01 s with `IO-APIC + timer doesn't work!`. This explains why the panic
  appeared only when the host was busy and why `no_timer_check` avoided it by
  skipping the check.
- **Reproducer and verification:** suspending and resuming the QEMU process for
  20 ms off and 3 ms on, starting at Limine's `Loading kernel` line, reproduced
  the exact panic at `[0.011000]` on a diagnostic ISO with `loglevel=7` using
  the default TCG CPU. The same pulses with `-cpu qemu64,-tsc` booted through
  to `RUSTYOS_DESKTOP_READY`; the diagnostic log shows no TSC lines and the
  HPET clocksource. `-accel tcg,thread=single` and `tcg,thread=multi` both
  remain exposed to whole-vCPU host stalls. `-cpu qemu64,tsc-frequency=...` is
  ignored under TCG (the guest still detects 3 GHz). `-icount` ties the clock
  to instructions but makes guest timing much slower (a 30 s run reached init
  but not desktop) and was not adopted.
- **Fix:** `tests/qemu-args.mjs` returns `-cpu qemu64,-tsc` when
  `QEMU_ACCEL` is unset or starts with `tcg`; `tests/qemu-smoke.mjs`,
  `tests/qemu-boot-modes.mjs`, `tests/qemu-bios-boot.mjs`, and
  `tests/run-vm.mjs` use it. KVM is
  unchanged. Without the TSC CPUID bit Linux takes
  `delay_without_tsc()`, whose delay counts guest execution instead of host
  wall time, and selects the HPET clocksource, so host scheduling stalls do
  not consume the check window. `QEMU_CMDLINE_EXTRA` was removed from the
  boot-mode script. The Linux and Windows QEMU commands in `README.md` include
  the same flag. The kernel command line and `boot/limine/limine.conf` keep no
  timer workaround.
- **Current evidence (2026-12-18, Windows host, QEMU 11.1.0 TCG, default
  cmdline):** `node tests/qemu-boot-modes.mjs` passed all 21 modes on temporary
  ISOs built from the final init (8/8 self-tests, clock-triggered present
  failure ready at 7,350 ms and broker exit at 12,510 ms, test done 12,820 ms);
  `node tests/qemu-smoke.mjs` passed on the default `test.iso` (16,055 ms
  desktop-ready, persistence reboot 15,124 ms, QEMU exit 0, idle +250 ms). No
  kernel panic occurred. Artifact logs in `artifacts/` are from this run.
- **Remaining limit:** a manual QEMU TCG launch without `-cpu qemu64,-tsc` can
  still trigger the kernel's false timer timeout on a stalled host. KVM and
  real hardware were not tested on this host, so whether they need any option
  is unverified. The proper long-term fix is the RustyOS kernel (B-003), which
  can make the timer check robust or use a TCG-friendly clock model.

## B-003 — Bootstrap kernel and bootloader; no custom kernel or signing yet

- **Blocks:** Rust-first kernel/boot claims from the master brief.
- **Status:** Open, accepted for 0.2.
- **Current state:** the ISO uses the pinned prebuilt Alpine Linux
  `7.3.9-0-virt` kernel and the pinned Limine 12.12.0 binary. There is no
  `linux-rustyos` fork, no `rustyos_defconfig`, no kernel Rust support, no
  signed UKI layout, no measured boot, and no early simpledrm/KMS graphics
  before init.
- **Next step:** create the thin kernel fork and defconfig, then add
  signed-UKI-ready boot and early graphics. Keep Limine or replace it with a
  Rust UEFI loader when that becomes the smaller verified path.

## B-004 — No Wayland/GPU stack or hardware verification

- **Blocks:** Wayland/GPU compositor and real-hardware claims.
- **Status:** Open — partially improved. Added double-buffered DRM page
  flips with vblank completion events and a `DIRTYFB` fallback. There is
  still no Wayland, GPU, XWayland, or real-hardware capability.
- **Current state:** the interactive desktop is a CPU software renderer
  presented by the broker through **DRM/KMS dumb buffers** on
  `/dev/dri/card0` (XRGB8888) with a `/dev/fb0` fallback. `framebuffer` now
  allocates two dumb buffers, draws into the back buffer, submits
  `DRM_IOCTL_MODE_PAGE_FLIP` with `DRM_MODE_PAGE_FLIP_EVENT`, and waits up to
  250 ms for the matching `DRM_EVENT_FLIP_COMPLETE` vblank event. If the
  flip fails or times out, it falls back to `SETCRTC` plus full-screen
  `DIRTYFB`; if DRM setup fails, fbdev is used. Logs report `sync=page-flip`,
  `sync=dirtyfb`, or `sync=fbdev`. QEMU logs
  `RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip` and
  `RUSTYOS_BROKER_FRAME frames=1 ... sync=page-flip`, so frame 1 completed a
  page flip on virtio-gpu under TCG. On 2026-12-19 the initramfs gained
  display fallback drivers for common virtual GPUs (`bochs`, `cirrus-qemu`,
  `vboxvideo`, `vmwgfx`, `hyperv_drm`, `qxl`, `simpledrm`) because VMs
  without virtio-gpu previously stayed on a black screen. QEMU standard VGA
  (legacy BIOS and UEFI, 1280x800), Cirrus (800x600), and QXL (1024x768)
  all reached `RUSTYOS_DESKTOP_READY` with `backend=drm sync=page-flip` and
  visible lock screen/desktop screenshots. The standard-VGA path is covered
  by `tests/qemu-bios-boot.mjs`, which takes a 1280x800 monitor screendump
  after desktop-ready, asserts non-black scanout pixels, and saves
  `artifacts/vm-bios-boot.png` (lock screen).   On 2026-12-19 the final
  `test.iso` was also tested in VirtualBox 7.2.24 r175303 (1024 MB RAM,
  2 vCPUs, no data disk) with legacy BIOS and UEFI firmware: with 64 MB VRAM
  and 3D acceleration off, VMSVGA reached the lock screen and unlocked
  desktop at 1280x800 and VBoxSVGA at 1024x768; BIOS runs with 16 MB VRAM
  and 3D acceleration on also reached both desktops. All used
  `backend=drm sync=page-flip` and had non-black screenshots (`artifacts/`
  `vbox-*` screenshots, serial logs, and trimmed VBox log excerpts). VMware
  and Hyper-V were not available for testing. QEMU's own `-vga vmware`
  adapter remains unsupported because `vmwgfx` rejects QEMU as an
  unsupported hypervisor and OVMF exposes no GOP for that adapter; real
  VMware uses `vmwgfx`. The fbdev fallback is exercised by the fallback
  self-test mode (`backend=fbdev`, 8/8 checks).
- **Still open:** no Wayland protocol stack, Vulkan/GLES shader pipeline,
  backdrop blur/refraction, XWayland, damage tracking, multi-plane/overlay
  scanout, or real-hardware/KVM GPU test. `rustyos-compositor` remains
  headless only. Full-frame copies through the broker and the software
  renderer are not GPU performance claims.
- **Next step:** build the Wayland compositor and GPU glass pipeline on top
  of the KMS backend, keep the CPU renderer as fallback, then test page flips
  and fallback paths on real GPU hardware and a KVM host.

## B-005 — CI workflow executed on GitHub

- **Blocks:** "CI green" exit criterion as remotely verified evidence.
- **Status:** Resolved. The `CI` workflow in
  `.github/workflows/ci.yml` passed on `main` at commit `81f70c7` (run
  `52161538518`, both jobs, 2026-12-27). Run `52156961803` at docs commit
  `c9f6a03` failed in the smoke Wine API probe step; `81f70c7` fixes the
  leaked Wine process group and makes the probe fail fast. The previous green
  run was `f4a03c8` (run `52154905516`, both jobs, 2026-12-27); before that
  `846845b` (run `52040620544`, both jobs, 2026-12-27). The first green run
  was `8ad56f4` (run `51453743167`, both jobs, 2026-12-23); before it, the
  workflow had been running on GitHub since 2026-12-19 and its first 13 runs
  all failed. Earlier notes that said this workspace had no git remote were
  out of date.
- **Evidence (latest green run `52161538518`, commit `81f70c7`, `ubuntu-latest`
  runner, 2026-12-27):**
  - `Licenses, bans, advisories, sources`: `EmbarkStudios/cargo-deny-action@v2`
    passed.
  - `Format, lint, test, ISO, QEMU smoke`: `cargo fmt --all -- --check` and
    clippy with `-D warnings` for the host and `x86_64-unknown-linux-musl`
    targets passed; 251 workspace tests passed on Linux (two golden-image tests
    included; 246 on the Windows host); the headless compositor first frame
    matched checksum `d78133824bed0246`; the 30-frame software render
    benchmark ran (first frame 40.29 ms, mean 39.01 ms/frame, p95 40.32 ms);
    the one-command ISO build built `test.iso` (111,673,344 bytes; Linux-built
    `iso_sha256`
    `2007922867db823be09d03ccfbe52ff0d5dc6d57d31b92661270ef9349ffcb55`,
    `initramfs_sha256`
    `5f836bea1dbbad7ff32a761dd26b57d616eaba847cb426f1a688e16083f3e815`,
    94,566,782 bytes), and `bsdtar -tf test.iso` succeeded.
    `tests/qemu-smoke.mjs` passed on that ISO under the clean default command
    line: desktop ready at 19,728 ms by wall clock, first frame 161.58 ms render
    / 91.34 ms present, idle +150 ms of QEMU CPU time over 4 s, 19 frames
    presented (max render 1,592.37 ms, max present 91.34 ms), all 44 smoke
    screenshots, persistence reboot at 19,818 ms, and clean shutdown after
    644,760 ms of guest time. The flow covered Calculator Ctrl+C, the
    notification center (Do Not Disturb and Clear), Preview rotate/slideshow,
    Files copy/cut/paste, Full Screen, Launcher Settings/file search, and the
    Alt+Tab overlay capture. `tests/qemu-bios-boot.mjs` passed (legacy
    BIOS/SeaBIOS, desktop ready at 16,859 ms, 100.0% non-black 1280×800
    screenshot).
  - The job log still does not print the chosen accelerator; boot times in
    this run are consistent with KVM as in run `52040620544`, but KVM use is
    not confirmed and the 5 s boot target remains unverified (B-001).
- **Evidence (earlier green run `52154905516`, commit `f4a03c8`, `ubuntu-latest`
  runner, 2026-12-27):**
  - `Licenses, bans, advisories, sources`: `EmbarkStudios/cargo-deny-action@v2`
    passed.
  - `Format, lint, test, ISO, QEMU smoke`: `cargo fmt --all -- --check` and
    clippy with `-D warnings` for the host and `x86_64-unknown-linux-musl`
    targets passed; 250 workspace tests passed on Linux (two golden-image tests
    included; 246 on the Windows host); the headless compositor first frame
    matched checksum `d78133824bed0246`; the 30-frame software render
    benchmark ran (first frame 40.81 ms, mean 39.06 ms/frame, p95 40.54 ms);
    the one-command ISO build built `test.iso` (111,669,248 bytes; Linux-built
    `iso_sha256`
    `a1a26abee359f38f407d7497d5f65eee4e5191c9c37a1ad4e6ec6740e70a6198`,
    `initramfs_sha256`
    `5d5827d142e10f120a59ce504ddc77d4d9e70f0b022cff995f48464cb516ff85`,
    94,563,293 bytes), and `bsdtar -tf test.iso` succeeded.
    `tests/qemu-smoke.mjs` passed on that ISO under the clean default command
    line: desktop ready at 19,715 ms by wall clock, first frame 179.25 ms render
    / 84.71 ms present, idle +150 ms of QEMU CPU time over 4 s, 18 frames
    presented (max render 1,623.63 ms, max present 84.71 ms), all 44 smoke
    screenshots, persistence reboot at 19,355 ms, and clean shutdown after
    642,580 ms of guest time. The flow covered Calculator Ctrl+C, the
    notification center (Do Not Disturb and Clear), Preview rotate/slideshow,
    Files copy/cut/paste, Full Screen, Launcher Settings/file search, and the
    Alt+Tab overlay capture. `tests/qemu-bios-boot.mjs` passed (legacy
    BIOS/SeaBIOS, desktop ready at 18,300 ms, 100.0% non-black 1280×800
    screenshot).
  - The job log still does not print the chosen accelerator; boot times in
    this run are consistent with KVM as in run `52040620544`, but KVM use is
    not confirmed and the 5 s boot target remains unverified (B-001).
- **Evidence (earlier green run `52040620544`, commit `846845b`, `ubuntu-latest`
  runner, 2026-12-27):**
  - `Licenses, bans, advisories, sources`: `EmbarkStudios/cargo-deny-action@v2`
    passed (`advisories ok, bans ok, licenses ok, sources ok`).
  - `Format, lint, test, ISO, QEMU smoke`: `cargo fmt --all -- --check` and
    clippy with `-D warnings` for the host and `x86_64-unknown-linux-musl`
    targets passed; 237 workspace tests passed on Linux (two golden-image
    tests included; Linux adds five `#[cfg(unix)]` init tests and omits the
    Windows-only stub tests in `framebuffer` and in `sys`, against 234 tests
    on the Windows host); the headless compositor first frame matched checksum
    `d78133824bed0246`; the 30-frame software render benchmark ran (mean
    28.3 ms/frame, p95 29.3 ms, min 28.07 ms, max 29.75 ms); the one-command
    ISO build built `test.iso` from the pinned-input mirror (111,429,632 bytes;
    Linux-built `iso_sha256`
    `c8a24eeabccbfcc311b9e682b6626af2ef11a8cfd8c81f91439150f041cde88b`,
    `initramfs_sha256`
    `4b7e074ac3b3f6e90fa262e9d139dc5f4255a95b49e24da95e7582f61b8a0f53`,
    94,324,265 bytes), and `bsdtar -tf test.iso` succeeded.
    `tests/qemu-smoke.mjs` passed on that ISO under the clean default command
    line: desktop ready at 11,652 ms by wall clock, first frame 99.19 ms
    render / 59.14 ms present, idle +90 ms of QEMU CPU time over 4 s, 25
    frames presented (max render 525.95 ms, max present 59.14 ms), all 37
    smoke screenshots, persistence reboot at 11,530 ms, Reminders, notes,
    settings, and installed-app state restored from the data disk after reboot,
    and clean shutdown after 539,090 ms of guest time.
    `tests/qemu-bios-boot.mjs` passed (legacy BIOS/SeaBIOS, desktop ready at
    10,185 ms, 100.0% non-black 1280×800 screenshot).
  - The workflow exports `QEMU_ACCEL=kvm` for the QEMU steps only when
    `/dev/kvm` is readable and writable. Boot times in run `52040620544` are
    much lower than in the TCG-only run `51453743167` (smoke 11,652 ms vs
    19,822 ms; BIOS 10,185 ms vs 17,518 ms), and the benchmark mean fell from
    38.9 to 28.3 ms/frame. This is consistent with KVM acceleration, but the
    job log does not print the chosen accelerator, so KVM use is not
    confirmed. The 5 s boot target is still unverified on a confirmed
    accelerated host (B-001).
- **Evidence (first green run `51453743167`, commit `8ad56f4`,
  `ubuntu-latest` runner, 2026-12-23):**
  - `Licenses, bans, advisories, sources`: `EmbarkStudios/cargo-deny-action@v2`
    passed.
  - `Format, lint, test, ISO, QEMU smoke`: `cargo fmt --all -- --check` and
    clippy with `-D warnings` for the host and `x86_64-unknown-linux-musl`
    targets passed; 226 workspace tests passed on Linux (two golden-image
    tests included; Linux adds five `#[cfg(unix)]` init tests and omits the
    Windows-only stub test in `framebuffer` and in `sys`, against 223 tests on
    the Windows host); the headless compositor first frame matched checksum
    `d78133824bed0246`; the 30-frame software render benchmark ran (mean
    38.9 ms/frame); the one-command ISO build downloaded all 23 pinned inputs
    from the `pinned-inputs-2026-12-23` release mirror, built `test.iso`
    (111,405,056 bytes; Linux-built `iso_sha256`
    `8dd22f7ba62c664dc44ed9a29da2c6b7e7abb188b9b1ac07d890e0e733f236dc`,
    `initramfs_sha256`
    `afbee5bb947e15e6a1b3f4b7a09e36d59ddd8a054d7b03e70ab1f59a6a39793e`),
    and `bsdtar -tf test.iso` succeeded. `tests/qemu-smoke.mjs` passed on that
    ISO under the clean default command line: desktop ready at 19,822 ms,
    persistence reboot at 19,817 ms, all 32 screenshots, 15 frames presented,
    idle +170 ms of QEMU CPU time over 4 s, Reminders and installed-app state
    restored from the data disk after reboot, and clean shutdown after
    530,060 ms of guest time. `tests/qemu-bios-boot.mjs` passed (legacy
    BIOS/SeaBIOS, desktop ready at 17,518 ms, 100.0% non-black 1280×800
    screenshot).
  - KVM was not active on the runner for this run (`QEMU_ACCEL=kvm` is set
    only when `/dev/kvm` is readable and writable): desktop ready took
    19,822 ms in the smoke test and 17,518 ms in the BIOS boot test, and idle
    QEMU CPU time was +170 ms over 4 s, all in the TCG range measured on the
    Windows host. The 5 s boot target is still unverified on an accelerated
    host (B-001).
- **Fixed to reach green (2026-12-23):**
  - Earlier runs `50517646373` through `51429776099` (2026-12-19 to
    2026-12-23, commits `d362a5b` through `ab48bbe`) had already run on
    GitHub; all ten failed at step 7, `Unit and golden-image tests`. The
    Reminders run below (run 11) failed at the same step.
  - Run `51441398300` (Reminders commit `26e5809`) failed four Linux unit
    tests: Terminal used a hard-coded `/home/rusty` working folder (that
    folder existed on the Windows host and hid the bug), and compat tests
    created fake Wine and ADB runtimes without execute permission. `83e6944`
    made Terminal use the desktop home folder, marked fake runtimes
    executable, and added a Terminal home/prompt/cd test.
  - Run `51450881226` passed the tests but failed the compositor step on the
    stale M0 checksum in `ci.yml`. `a6a37db` pinned `d78133824bed0246`.
  - Run `51451676513` passed the compositor step but failed the ISO build:
    Alpine removed `linux-virt-7.3.9-r0.apk` from the rolling `v3.25/main`
    repository (HTTP 404; it now carries only `7.3.11-r0`). `8ad56f4` points
    `crates/image-builder/src/assets.rs` at the unmodified 23-file mirror in
    the repository's `pinned-inputs-2026-12-23` GitHub release, with the same
    pinned SHA-256 digests, so fresh builds no longer depend on Alpine keeping
    old package versions.
  - Pushing the release tag also triggered run `51453279881` on old commit
    `a6a37db` (the workflow then triggered on every push, tags included); it
    was cancelled. `.github/workflows/ci.yml` now limits `push` runs to
    `main` (`branches: [main]`), so release tags do not start CI.
- **Not covered by CI:** the 21-mode `tests/qemu-boot-modes.mjs` matrix, the
  VirtualBox and interactive launcher scripts, confirmed KVM/accelerated
  timing, and real hardware. The local `test.json` and `test.iso` are from
  `81f70c7` (local `test.iso` 111,671,296 bytes, SHA-256
  `db74688244b5360023b31535934e0157da97adbfb88e163f9bf74497d6464c3e`;
  initramfs 94,566,380 bytes, SHA-256
  `51f12349b953e5c9a43a4377c8d5c448b7368827c231750721fe314e75f9a3dc`),
  while the Linux CI build of the same commit is 111,673,344 bytes with
  SHA-256 `2007922867…` and a 94,566,782-byte initramfs, so cross-host
  byte-for-byte ISO reproducibility is not verified.
- **Next step:** keep the workflow green; add the boot-mode matrix to CI, and
  measure boot time on a runner with confirmed KVM (B-001).

## B-006 — QEMU portable build hung on the verification host

- **Blocks:** nothing now; local test setup only.
- **Status:** Resolved for the current verification run.
- **Current state:** an earlier QEMU 11.2.0-rc4 portable extraction (and a
  QEMU 11.1.4 portable build) hung silently in `qemu-system-x86_64.exe
  --version` on this host, and the portable tree lacked some ROMs/variable
  store data. The official QEMU 11.1.0 Windows installer
  (`qemu-w64-setup-20260811.exe`, SHA-512 checked) installed into a temporary
  directory (`C:/tmp/rustyos-qemu`) and runs normally; its
  `share/edk2-x86_64-code.fd` boots the ISO with a single read-only code
  pflash (no NVRAM persistence). The smoke and boot-mode scripts keep using
  `-nic none -vga none` and `virtio-*` devices, so no option ROMs are
  required. On Linux CI, distribution OVMF + optional `OVMF_VARS` are
  supported by both scripts.

## B-007 — Persistent storage limited to an unencrypted FAT16 data image

- **Blocks:** production-quality persistence and installer claims.
- **Status:** Partially addressed. Ext4 install target, `e2fsck`, native Unix
  permissions, a recovery shell, off-disk ext4 backup mirror, retention
  prune/delete, boot-time restore, a Settings restore button, and a home
  schema marker exist; encryption/key management and a full bootloader or
  partition installer remain open.
- **Current state:** `rustyos-data.img` is a blank 64 MiB MBR-partitioned
  FAT16 disk generated by RustyOS code: partition type `0x0E` at LBA 2048,
  FAT16 BPB hidden sectors 2048, partition LBA 2048..131072, 32,184 clusters,
  126 FAT sectors, 4 sectors per cluster. The generator supports sizes
  8..=1024 MiB (`data --size-mib`, default 64) with dynamic geometry and
  deterministic output; unit tests cover geometry across all advertised sizes
  and build/verify images through 128 MiB. `rustyos-image-builder check
  --image` validates the MBR partition and FAT16 geometry read-only. When
  attached as virtio-blk `/dev/vda`, init mounts `/dev/vda1` on `/home` with
  `uid=1000,gid=1000,umask=022,shortname=mixed,iocharset=utf8` and falls back
  to `/dev/vda` for legacy superfloppy images. Without the disk or with
  `rustyos.persistence=off`, home is a RAM tmpfs. Boot option
  `rustyos.reset=1` backs up `/home/rusty` to
  `/home/.rustyos-backups/reset-<uptime_ms>`, syncs, then removes contents
  and seeds defaults. It logs `RUSTYOS_HOME_BACKUP path=... files=<n>
  bytes=<n>` and `RUSTYOS_HOME_RESET removed=<n> backup=<path|none>`; if the
  backup fails (including a read error), the reset is skipped, files stay in
  place, and it logs `backup=skipped` (ADR 0009). Unit tests cover backup
  copy, empty home, suffix collision, and failure-skip behavior.
  `/bin/rustyos-restore` (symlink to `../init`) and `rustyos-init restore`
  list backups (`rustyos-restore list`) and restore one (`rustyos-restore`,
  `latest`, `reset-<ms>`, or a full path inside `/home/.rustyos-backups`),
  replacing `/home/rusty` contents (ADR 0010). Names are validated, targets
  must be real directories, and missing/empty backups fail without touching
  home. Restore stages the backup in a private `0700` `/tmp` directory,
  copies current home to a `/tmp` rollback copy first, restores that copy if
  a remove/copy fails, removes staging directories, and logs
  `RUSTYOS_HOME_RESTORE backup=... path=/home/rusty files=<n> bytes=<n>
  removed=<n> uptime_ms=<n>` or `RUSTYOS_HOME_RESTORE_FAILED error="..."`. It
  reads the backup and writes only `/home/rusty` and `/tmp`, so it works in
  the sandboxed uid 1000 Terminal without making `/home/.rustyos-backups`
  writable to the session. Run it during a normal desktop boot, where `/home`
  is mounted; `rustyos.desktop=off` skips persistence modules and does not
  mount `/home`. The command is refused outside RustyOS
  (`/etc/rustyos-release` missing). Unit tests cover argument/name
  validation, list/latest, explicit name and full-path selection, replace,
  forced-failure rollback and cleanup, rejected targets, symlinked backups
  (Unix), modification-time ordering (Unix), and missing home.
  Settings has **Reset Appearance** for appearance-only defaults. Verified on
  2026-12-18: smoke test bytes on disk and settings restored after reboot;
  8/8 self-test on DRM/disk, fbdev/RAM, reset-on-disk (`removed=6`, backup
  5 files / 1,582 bytes at `/home/.rustyos-backups/reset-4760`), restore
  self-test as uid 1000 under Landlock + seccomp (`RUSTYOS_HOME_RESTORE
  backup=/home/.rustyos-backups/reset-4760 path=/home/rusty files=5 bytes=1582
  removed=7`, sentinel removed, README restored, no staging leftovers,
  `RUSTYOS_RESTORE_SELFTEST ok=true`), crash/timeout recovery and splash
  timing modes, and a legacy `/dev/vda` superfloppy fallback
  (`device=/dev/vda fs=vfat`).
- **Ext4/recovery work added (ADR 0011, 2026-12-18):**
  - `rustyos-image-builder data --layout ext4 --size-mib <n> --out <path>`
    generates a deterministic blank MBR disk with one Linux `0x83` partition
    (unit test `ext4_target_is_blank_mbr_with_linux_partition`); the legacy
    FAT16 seed is unchanged when `--layout fat16` (default) is used.
  - The initramfs contains seven pinned Alpine 3.25 `e2fsprogs` 1.47.4-r0
    APKs (`mke2fs`, `e2fsck`, libraries, `/etc/mke2fs.conf`, musl loader) and
    the `mbcache`/`crc16`/`jbd2`/`ext4` module closure, plus
    `/bin/rustyos-install -> ../init`.
  - Boot option `rustyos.install=1` validates that `/dev/vda` is a block
    device, accepts an existing RustyOS MBR layout or writes one only for a
    blank target (all-zero first sector) and requires `BLKRRPART` success;
    a foreign partition table is refused. It formats `/dev/vda1` as ext4 with
    `mke2fs`, logs `RUSTYOS_INSTALL device=/dev/vda partition=/dev/vda1
    fs=ext4 status=ok`, runs `e2fsck`, and mounts ext4. Normal ext4 boots
    detect the superblock, run `e2fsck -p` (falling back to `-y`), log
    `RUSTYOS_FSCK device=/dev/vda1 fs=ext4 status=ok`, and mount with
    `MS_NOSUID|MS_NODEV` and Unix permissions; if `e2fsck` fails, init logs
    `RUSTYOS_HOME_EXT4_SKIPPED ... action=no-rw-mount` and uses RAM `/home`
    instead of mounting read-write. `RUSTYOS_HOME mode=disk device=/dev/vda1
    fs=ext4` is verified in QEMU on first install and reboot. The
    `rustyos-install [block-device]` wrapper uses the same function as root
    in recovery; only the boot-option path is directly QEMU-tested.
    `rustyos.recovery=1` still mounts ext4 read-write when fsck passes.
  - `rustyos.recovery=1` loads persistence modules, prepares `/home` (with
    fsck), logs `RUSTYOS_RECOVERY_READY mode=rescue`, and starts the root
    BusyBox shell without graphics. QEMU recovery mode verifies uid 0, the
    ext4 `/home` mount, and `/home/.rustyos-auth` presence, with no session
    sandbox/DRM started.
  - `/home/.rustyos-auth` is seeded as a `0644` lock-screen password record:
    root-owned on ext4/tmpfs, but presented as uid 1000 on the vfat data disk
    because that mount uses `uid=1000`.
  - Boot modes added ext4 install, ext4 reboot fsck, and recovery shell cases
    (12 cases at that point; ADR 0012 extended coverage to 14 with off-disk
    install/mirror/prune and off-disk boot restore).
- **Off-disk backup, retention, boot restore, schema, and UI added
  (ADR 0012, 2026-12-18):**
  - A second virtio-blk disk (`/dev/vdb`) can hold a plain ext4 backup disk
    mounted at `/mnt/backup` with backup root `/mnt/backup/rustyos-backups`.
    `rustyos.backup_install=1` formats blank `/dev/vdb` with the same safe
    installer (reuses a RustyOS ext4 layout and never reformats a partition
    that already holds ext4, logging `status=existing`; refuses foreign
    tables), runs `e2fsck`, and mounts it; otherwise an existing ext4
    `/dev/vdb1` is checked and mounted. `rustyos.install=1` has the same
    existing-ext4 skip. Backup trees are chowned to uid/gid 1000 on Unix so
    uid 1000 restore can read private ext4 files; Landlock keeps both roots
    read-only. Logs `RUSTYOS_BACKUP_DISK device=/dev/vdb1
    mount=/mnt/backup fs=ext4 status=mounted path=...`.
  - Reset and pre-upgrade backups are mirrored to the off-disk root when
    mounted. `rustyos.backup_keep=<n>` (1..=100, default 3) prunes oldest
    valid backups on both roots after a backup, logging
    `RUSTYOS_BACKUP_PRUNE`. `rustyos-restore --offdisk prune [n]` and
    `rustyos-restore [--offdisk] delete reset-<ms>` exist, but are root-only
    in practice: the session and app profiles keep both backup roots
    read-only.
  - `rustyos.restore=<latest|reset-<ms>>` tries the local backup root then
    the off-disk root; `local:` and `offdisk:` force one root. It runs before
    the desktop and logs `RUSTYOS_BOOT_RESTORE ... status=ok`. The same
    selection is used by `rustyos-restore [--offdisk]`.
  - `/home/rusty/.rustyos-schema` stores `version=2`. When the marker is
    missing on a non-reset, non-restore boot with existing home content, init
    first copies `/home/rusty` to a backup and logs `RUSTYOS_HOME_UPGRADE`;
    fresh, reset, and restored homes write the marker without an extra
    pre-upgrade backup. This is a marker plus safety copy, not a migration
    engine.
  - Settings has a **Restore Latest Backup** button that runs
    `rustyos-restore latest`, then `rustyos-restore --offdisk latest` if the
    local restore fails, logging `RUSTYOS_RESTORE_UI`. The button is built
    and rendered but was not clicked by the automated QEMU smoke test.
  - QEMU off-disk install mode verifies blank 80 MiB `/dev/vdb` install,
    mirrored reset backup, and logs `RUSTYOS_OFFDISK_BACKUP`,
    `RUSTYOS_BACKUP_PRUNE ... keep=2`, and `RUSTYOS_HOME_SCHEMA version=2
    status=upgraded`; off-disk boot restore mode boots a fresh home disk and
    logs `RUSTYOS_BOOT_RESTORE backup=/mnt/backup/rustyos-backups/reset-...
    path=/home/rusty files=6 bytes=1592 removed=0 status=ok`; the restore mode
    also passes `rustyos.backup_install=1` on the already-populated backup
    disk and requires `status=existing`, proving no reformat erased backups.
    An ext4 reset boot backs up a hidden 0600 private fixture created by the
    uid 1000 test session and mirrors it to an ext4 off-disk disk; the local
    restore and the `--offdisk` restore (`rustyos.test=restore-offdisk`) each
    require `RUSTYOS_RESTORE_PRIVATE_SELFTEST path=... mode=0600 uid=1000
    content=ok` after restoring it as uid 1000. This covers both backup-tree
    chown sites (local ext4 backup and off-disk mirror) so root-owned 0600
    files restore as uid 1000.
- **Remaining gaps:** no encryption/key management, no full bootloader or
  partition installer (the ext4/backup paths format one partition, not a
  bootloader or full disk layout), no restore UI click test, no merge
  restore, and no migration engine (schema v2 is a marker and pre-upgrade
  backup only). Prune/delete require root/recovery because the session keeps
  backups read-only. The backup disk is a single fixed `/dev/vdb` target,
  plain ext4 and unencrypted; both filesystems are unencrypted. FAT16 remains
  plain and unjournaled; the local reset backup shares the home disk and a
  failed backup skips reset rather than deleting data. Ext4 uses `e2fsck`, so
  `-y` repair can be destructive; if fsck fails, init skips the read-write
  mount and uses RAM `/home` (manual recovery required). Restore replaces all
  current home contents, needs `/tmp` RAM for staged and rollback copies, and
  only validates local/off-disk reset directories matching `reset-<ms>`.
- **Next step:** add disk encryption/key management, a full installer layout
  and bootloader, a restore UI flow with confirmation and QEMU click
  coverage, merge/selective restore, and real schema migrations.

## B-008 — Desktop privilege separation and app sandbox

- **Blocks:** full privilege-separation, login, and sandbox claims.
- **Status:** Partially addressed. A single-user lock screen, a uid 1001
  display/input broker, Landlock profiles for all seven file apps (including
  Reminders), and a dedicated per-app sandbox process with Landlock + seccomp
  for installed apps exist;
  mount namespaces, separate app users, multi-user/login service, and service
  supervision remain open.
- **Current state:** the default desktop no longer runs inside the root PID 1
  process. PID 1 keeps privileged boot work (mounts, modules, `/home`,
  splash), sets `/tmp` mode `1777`, grants the broker device access
  (`root:rusty`, mode `0660`) for `/dev/dri/card0`, `/dev/dri/renderD128`,
  `/dev/fb0`, and `/dev/input/event*`, creates `/run/rustyos` (`0770`,
  `root:rusty`), starts the broker as uid 1001 gid 1000, then spawns a
  separate session process with `CommandExt::uid(1000)`/`gid(1000)`. The
  session logs `RUSTYOS_SESSION_START user=rusty uid=1000` and no longer
  opens DRM or input devices itself; it connects to the broker. Terminal
  commands detect the non-root session UID and run `/bin/busybox sh -c
  <cmd>` directly as `rusty`, logging
  `RUSTYOS_TERMINAL_EXEC user=rusty mode=direct` (a distinct real/effective
  UID parser test covers `0/1000`); BusyBox `su` remains only as a fallback
  when launched privileged. Session exit codes 10/11/12/13/14 carry
  confirmed PowerOff/Reboot/no-display/failed-self-test/sandbox-failure to
  PID 1, which syncs and powers off/reboots. Since ADR 0009 the session also
  fails closed unless Landlock + seccomp are active and both probes block.
  `RUSTYOS_TEST_DONE` is logged only after a completed self-test
  (`ok=true`/`ok=false`). If the session crashes, times out, or
  exits without a power action, PID 1 starts the compatibility shell (or the
  shell test in test mode) instead of powering off silently.
  `rustyos.desktop=off` remains a root rescue shell by design.
- **Sandbox added in ADR 0009 (2026-12-18):** the session first rejects any
  effective UID other than 1000 (exit 14); before building the desktop or
  opening its broker channel, it sets `PR_SET_NO_NEW_PRIVS`, applies a Landlock
  filesystem policy, and installs a seccomp-bpf denylist. Landlock grants
  read/execute on `/`, read/write on the broker channel `/run/rustyos` and
  `/dev/null`, and read/write/execute plus
  create/remove/rename/truncate on `/home/rusty` and `/tmp`; there is no broad
  `/dev` rule, and creating device nodes and writing elsewhere are denied.
  Device nodes and ioctls are reachable only by the broker. Seccomp returns `EPERM` for
  privileged/dangerous syscalls (mount family, module load, reboot/kexec,
  ptrace/process-vm, keyring, bpf, perf, userfaultfd, io_uring, new mount
  API, namespace syscalls, hostname/time changes), `ENOSYS` for `clone3`, and
  `EPERM` for namespace flags on `clone`. The session fails closed with exit
  code 14 if hardening or its probes fail. Final VM logs:
  `RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi=11 no_new_privs=1
  seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked` in all
  self-test modes; Terminal's `echo x > /proc/self/comm` (DAC-allowed for the
  owner, denied by Landlock) exits 1 in the smoke test.
- **Lock screen and Terminal app sandbox added (ADR 0011, 2026-12-18):**
  - `/home/.rustyos-auth` stores `salt`, `iterations` (4096), and iterated
    SHA-256 `hash`; fresh images use password `rusty`. The normal desktop
    starts locked (`rustyos.lock=0` disables it), logs
    `RUSTYOS_LOCK_SCREEN shown=true`, ignores desktop pointer/shortcut input,
    logs `RUSTYOS_LOCK_DENIED` for wrong passwords (without logging the
    password), and logs `RUSTYOS_LOCK_UNLOCKED` on success. System menu →
    Lock Screen re-locks. `crates/shell/src/auth.rs` has unit tests for
    parsing, hashing, and verification; the lock-screen UI test covers input
    blocking, wrong/correct password, and menu locking.
  - Terminal runs `/init --app-sandbox terminal /bin/busybox sh -c <cmd>` as
    uid 1000. The helper applies a second stricter Landlock layer (execute
    under `/`, read/execute on `/bin`, `/sbin`, `/usr`, `/lib`, read-only on
    `/etc`, `/proc`, `/sys`, existing `/home/.rustyos-backups`, read/write on
    `/home/rusty`, `/tmp`, `/dev/null` only), probes `/dev/zero` blocked,
    writes status to `/tmp/rustyos-app-sandbox.status`, and execs the command.
    The shell parent logs `RUSTYOS_APP_SANDBOX app=terminal landlock_abi=11
    probe=/dev/zero:blocked`. Boot self-tests run
    `RUSTYOS_APP_SANDBOX_SELFTEST ok=true`; smoke verifies wrong/correct lock
    passwords, `/dev/zero` and `/dev/dri/card0` open denial, `/dev/null`
    allowance, and the existing home/etc/proc checks.
  - The root rescue policy is unchanged but now explicit: `rustyos.desktop=off`
    is a root shell without graphics or `/home`; `rustyos.recovery=1` is a
    root shell with `/home` mounted (and fsck for ext4); use only on a trusted
    console. The lock screen is a UI gate, not a secure login service: the
    hash file is readable by uid 1000 and there is no rate limiting, multi-user
    support, or encrypted home.
- **Display/input broker and per-app profiles added (ADR 0012, 2026-12-18):**
  - PID 1 creates `/run/rustyos` (`0770`, `root:rusty`) and spawns
    `rustyos-init --broker <width> <height> <drm|fbdev>` as uid 1001 gid 1000
    before the session. The broker applies its own Landlock + seccomp policy
    limited to `/dev` and `/run/rustyos`, probes `/proc/self/comm`,
    `unshare(0)`, and a write outside its policy (all blocked), and owns the
    framebuffer and input devices. QEMU logs `RUSTYOS_BROKER_SPAWN
    user=broker uid=1001 gid=1000`, `RUSTYOS_BROKER_SANDBOX ...
    home_probe=blocked`, `RUSTYOS_BROKER_READY`, both
    `RUSTYOS_BROKER_ACCEPT kind=input|display uid=1000`, and
    `RUSTYOS_BROKER_REAPED code=Some(0)`.
  - The broker binds `/run/rustyos/display.sock` and `input.sock` (checked
    with `SO_PEERCRED` for uid 1000), exposes `/run/rustyos/frame.bin`
    (`width * height * 4` bytes), and writes `/run/rustyos/broker.ready`.
    The session's `DisplayClient` writes a frame to `frame.bin` and sends
    `FRAME <checksum>`; the broker verifies the checksum, copies the frame
    into the framebuffer, and presents it. `InputClient` reads serialized
    input events forwarded by the broker. If the broker fails to start, the
    session logs `RUSTYOS_SESSION_NO_FRAMEBUFFER broker=connect-failed` and
    exits with no display.
  - The session Landlock policy no longer grants `/dev`; it allows only
    `/dev/null` and `/run/rustyos`. The broker shares gid 1000 and device
    nodes remain `root:rusty` `0660`: DAC alone would let uid 1000 open
    them, so the session boundary here is Landlock, not device ownership.
  - `rustyos-init --app-sandbox <profile> <op>` now supports `terminal`,
    `files`, `notes`, `settings`, `calculator`, and `gallery`. Each helper
    applies an additive Landlock layer on top of the session policy, keeps
    `/dev/null`, denies raw `/dev` nodes, and checks a write probe outside the
    profile (blocked for notes/settings/calculator/gallery, allowed for
    files/terminal home writes). Native ops `--list`, `--read`, `--mkdir`,
    `--write` run under the profile. Files listing/read/mkdir, Notes save,
    Settings save, and trash-folder creation go through these helpers;
    Calculator and Gallery profiles are only exercised by the self-test
    because those apps perform no file I/O. Boot logs
    `RUSTYOS_APP_SANDBOX_SELFTEST profile=<name> ...`, and
    `RUSTYOS_APP_SANDBOX_SELFTEST ok=true profiles=7`. Reminders loads and
    saves `~/.config/rustyos/reminders.txt` through its own `reminders`
    profile, which grants only the RustyOS config directory. Installed apps run
    through a separate `--app-sandbox installed <id>` helper process: the app
    root and manifest are read-only, only `Applications/<id>/files` and the
    private `/tmp/rustyos-apps/<id>` temp folder are writable (plus the Wine
    prefix and the app's own `/tmp/.wine-1000/server-<dev>-<ino>` directory for
    Wine; Wine also gets `/tmp` directory creation only and base name reads),
    and `rustyos-run approve/revoke` control read-only home files. Every
    installed app denies signal syscalls (including same-process signals) and
    metadata syscalls with seccomp; native apps also deny all sockets, while
    Wine and other adapters allow only AF_UNIX sockets. The helper probes
    `kill`/`tgkill`, `fchmodat`/`fchmodat2`/`utimensat`, `/dev/zero`, and a
    home-root write under the live filter. On Landlock ABI 9+ the installed-app layer also
    handles `RESOLVE_UNIX`, granted only on writable app paths. QEMU smoke
    runs `SandboxProbe-1.0-linux.tar.gz` to check blocked reads, writes,
    chmod, manifest writes, and `/tmp` reads, own-folder/private-temp writes,
    approved-file read-only access before and after revoke, and the helper's
    `signals=blocked metadata=blocked` status for the native probe app and Wine
    `hello-windows` in CLI and UI runs while Wine still runs `Hello-Windows.exe`
    and times out `Sleep-Windows.exe`. The `Wine-Api-Probe.exe` QEMU check shows
    that under this stricter Wine filter `SetFileTime` and
    `SetFileAttributesW` fail with `ERROR_ACCESS_DENIED` (error 5), while
    `CreateProcessW` and `TerminateProcess` stop a live `--sleep` child process
    (pre-termination wait 258, post-termination wait 0, exit code 7) and the
    probe exits 0; no syscall was relaxed.
  - Broker failure VM tests use `rustyos.test=broker-disconnect` (broker exits
    after frame 1 ACK; session logs `WARN: broker input channel closed; exiting
    session` and `RUSTYOS_SESSION_EXIT code=Some(12)`),
    `rustyos.test=present-fail` (broker rejects every presented frame; session
    logs `WARN: initial desktop present failed` and exit code 12), and
    `rustyos.test=present-fail-after-first` (broker accepts frame 1 and rejects
    later frames; the VM test moves the pointer after `RUSTYOS_DESKTOP_READY`,
    so the input-triggered second present logs `WARN: present failed` and exit
    code 12), and `rustyos.test=present-fail-after-first-clock` (same broker
    rejection with no input; the VM test waits for the minute rollover, so the
    clock-triggered second present logs `WARN: clock present failed` and exit
    code 12). PID 1 then logs `RUSTYOS_NO_FRAMEBUFFER: continuing to shell`,
    runs the shell self-test, and powers off. Both post-frame failure paths
    are VM-tested.
  - The seven built-in app profiles are per-operation file-access profiles inside
    the session process, not separate app processes, mount namespaces, or a
    Wayland client boundary. Installed apps have separate helper processes and
    per-app Landlock + seccomp policies, but they still run as uid 1000 with
    no mount or user namespaces; system paths (`/etc`, `/proc`, `/sys`, tools)
    stay readable; Wine apps get `/tmp` directory creation, can list shared
    Wine base names, and allow AF_UNIX sockets for wineserver, while denying
    signal and metadata syscalls like native apps. Wine was runtime-tested
    with this filter: `SetFileTime` and `SetFileAttributesW` fail with
    `ERROR_ACCESS_DENIED` (error 5), while `CreateProcessW` and
    `TerminateProcess` still stop a live child process (exit 7); other file
    metadata APIs, thread signaling, and signaling unrelated processes were
    not tested, and no Darling or Waydroid/ADB runtime is bundled to test those
    adapters.
- **Remaining gaps:** no mount namespaces or separate app users for installed
  apps; no multi-user/login manager or service supervision; no Wayland/GPU
  stack. Calculator/Gallery profiles have no app file work routed through
  them, and the Settings restore button is not clicked in QEMU. The broker is
  a single fixed-protocol client loop, shares gid 1000 and device DAC group
  access with the session user, and uses a full-frame file copy (not
  shared-memory zero-copy or damage regions). The session Landlock+seccomp
  policy is not isolation against a hostile user inside the allowed
  home/tmp/channel surface, and the seccomp filter remains a denylist.
- **Next step:** add mount namespaces and separate app users, move to a
  minimal seccomp allowlist, replace the frame file
  with a shared-memory buffer protocol with damage regions, add a multi-user
  authentication service and service supervision, and click-test the restore
  UI.
