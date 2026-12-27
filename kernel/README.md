# RustyOS custom kernel (phase 1)

This folder is an experimental, freestanding Rust kernel. It is a separate
Cargo workspace and does not replace the Linux-based RustyOS desktop image.

Phase 1 covers boot bring-up only:

- Limine boot protocol base revision 3 tag and request markers.
- COM1 serial output.
- Bootloader, framebuffer, memory map, and higher-half direct map requests.
- Startup markers and a halt loop.
- A QEMU automated boot check.

It has no memory allocator, interrupts, timer, scheduler, drivers, file system,
or compatibility layers yet. Those come in later phases.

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
`artifacts/qemu-kernel-boot.log`. Run `node tests/qemu-kernel-boot.mjs
--self-test` to check that the marker check rejects missing markers, failed
checks, and panics.

Environment variables: `QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `OVMF_CODE`, `OVMF_VARS`, and `TIMEOUT_MS`.

Manual ISO build (does not change the Linux desktop ISO):

```sh
cargo run --release --locked -p rustyos-image-builder -- kernel-iso \
  --kernel-bin target/x86_64-unknown-none/release/rustyos-kernel \
  --out rustyos-kernel.iso
```
