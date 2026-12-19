# ADR 0002 — UEFI-First Boot with Limine and a Pinned Bootstrap Kernel

- Status: Accepted; amended 2026-12-19 for BIOS + UEFI hybrid ISO boot
- Date: 2026-12-17
- Owner: lead systems engineer
- Superseded in part by: ADR 0009 (kernel command line — `no_timer_check`
  removed on 2026-12-18)

## Context

M0 needs the smallest reproducible bootable image that reaches a Linux
userspace and a Rust graphical splash with software rendering. The target
architecture is UEFI first, x86-64 first. A custom `linux-rustyos` fork,
signed UKI layout, measured boot, and a Rust UEFI loader are long-term goals
but are larger than the M0 skeleton. The verification environment is QEMU with
UEFI firmware (edk2/OVMF).

## Decision

- Boot **UEFI x86-64 only** for M0. BIOS boot is deferred.
- Use **Limine 12.12.0** from the pinned release archive
  (`limine-binary-12.12.0.tar.gz`, SHA-256 `c79f417d...`) as the UEFI loader.
- Use Limine's prebuilt El Torito image `limine-uefi-cd.bin` as the EFI boot
  image (`RUSTYOS.IMG`), with the config and Linux payload in the ISO 9660
  root: `/limine.conf`, `/vmlinuz.bin`, `/initrd.bin`.
- Config: `timeout: 0`, one Linux entry, `console=ttyS0 quiet loglevel=3
  rdinit=/init no_timer_check`. (ADR 0009 removed `no_timer_check` on
  2026-12-18; the current command line is
  `console=ttyS0 quiet loglevel=3 rdinit=/init`.)
- Use the pinned prebuilt **Alpine Linux 7.3.9-0-virt** kernel image as the
  M0 bootstrap kernel. Record it as a bootstrap in docs and reports; it is not
  yet the RustyOS kernel fork.

## Findings that shaped the layout

- Limine asks for `/limine.conf`. Our first ISO used the 8.3 name
  `LIMINE.CON;1`, which is truncated and does not match; Limine showed
  `[config file not found]`. The full name `limine.conf` works.
- On El Torito CD boot, UEFI exposes the boot image as a logical partition
  whose device path has a `CDROM` node. Limine selects the whole-CD ISO 9660
  volume through its CD-ROM fallback, not just the FAT boot image. Therefore
  the payload and config belong on the ISO volume.
- QEMU TCG on the verification host panicked with `IO-APIC + timer doesn't
  work!` before init in an earlier run unless `no_timer_check` was on the
  kernel command line. That was a TCG workaround, not a kernel configuration
  fix; it was removed on 2026-12-18 after clean runs without it (all 5 boot
  modes and both smoke boots; see ADR 0009 and B-002).

## Alternatives

- GRUB 2: capable, but a larger boot chain and config for the same result.
- systemd-boot: needs a UKI and more tooling; a better fit once
  `linux-rustyos` and signed UKIs exist.
- Custom Rust UEFI loader: aligns with Rust-first and future signing, but too
  large for M0. It remains the likely M1/M2 replacement for Limine.
- Limine's BIOS path or SeaBIOS: not needed for UEFI-first M0.

## Consequences

- The ISO boots only on UEFI x86-64 firmware; OVMF is required in QEMU.
- The boot chain is not yet signed or measured-boot ready, and the loader is
  not Rust. Both are tracked in `docs/blockers.md` and `docs/backlog.md`.
- Keep the builder tests that pin the config paths and names so a future
  layout change cannot silently break Limine lookup.

## Amendment (2026-12-19): legacy BIOS boot

A UEFI-only El Torito catalog cannot boot in a VM using default legacy BIOS
firmware (SeaBIOS reports no bootable device). The ISO now carries two El
Torito entries in one boot catalog: a BIOS initial entry using Limine's
`limine-bios-cd.bin` with an El Torito Boot Information Table, and the
existing EFI section entry using `limine-uefi-cd.bin`. The ISO root also holds
`limine-bios.sys` for the Limine BIOS stage 3. The original EFI entry and
kernel command line are unchanged. QEMU legacy BIOS and QEMU UEFI both boot
the hybrid ISO to `RUSTYOS_DESKTOP_READY`. UEFI remains the verification
profile for the OVMF-based test scripts.
