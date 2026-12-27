# RustyOS custom kernel (phase 2)

This folder is an experimental, freestanding Rust kernel. It is a separate
Cargo workspace and does not replace the Linux-based RustyOS desktop image.

Phase 1 covers boot bring-up:

- Limine boot protocol base revision 3 tag and request markers.
- COM1 serial output.
- Bootloader, framebuffer, memory map, and higher-half direct map requests.
- Startup markers and a halt loop.
- A QEMU automated boot check.

Phase 2 adds physical memory management and page tables from the Limine
memory map:

- A physical frame allocator with a 4096-byte page size. It builds an
  intrusive free list from usable memory-map entries through the HHDM and
  reserves physical frame 0. Allocated frames are zeroed.
- Fresh four-level x86-64 page tables. HHDM-covered memory-map regions
  (usable, bootloader reclaimable, executable/modules, framebuffer) are
  mapped writable and non-executable with 2 MiB pages where aligned and
  4 KiB pages for edges and small regions.
- The kernel image is mapped from the Limine executable address response:
  text read-only executable, rodata read-only non-executable, and data/bss
  writable non-executable.
- The boot path verifies a real HHDM 2 MiB page and the kernel text, rodata,
  and data translations and permissions before switching CR3.
- CR3 is switched to the new page tables. A self-test allocates and frees
  frames, checks zeroing and reuse, maps a test page in a free high-half PML4
  slot, reads and writes through it, unmaps it, and checks frame reuse.
- Serial markers report PMM and paging results; the QEMU check validates them.

It has no interrupts, timer, scheduler, drivers, file system, or compatibility
layers yet. Those come in later phases.

## Build

```sh
rustup target add x86_64-unknown-none
CARGO_TARGET_DIR=target cargo build --release --manifest-path kernel/Cargo.toml --target x86_64-unknown-none --locked
```

The kernel binary is `target/x86_64-unknown-none/release/rustyos-kernel`.

## Boot check

```sh
node tests/qemu-kernel-boot.mjs
```

The script builds the kernel, wraps it in a minimal Limine ISO with
`rustyos-image-builder kernel-iso`, boots it under legacy BIOS/SeaBIOS and
UEFI/OVMF in QEMU, and checks the serial markers. It saves the serial log to
`artifacts/qemu-kernel-boot.log`. The check requires PMM initialization,
frame allocator tests, HHDM and kernel page mappings (2 MiB and 4 KiB), a
matching CR3 switch, and the paging map/read/write/unmap test. Run `node
tests/qemu-kernel-boot.mjs --self-test` to check that the marker check rejects
missing markers, failed checks, and bad PMM or paging results.

Environment variables: `QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `OVMF_CODE`, `OVMF_VARS`, and `TIMEOUT_MS`.

Manual ISO build (does not change the Linux desktop ISO):

```sh
cargo run --release --locked -p rustyos-image-builder -- kernel-iso \
  --kernel-bin target/x86_64-unknown-none/release/rustyos-kernel \
  --out rustyos-kernel.iso
```
