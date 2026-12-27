# RustyOS custom kernel (phase 3)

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

Phase 3 adds interrupt handling, CPU fault diagnostics, and a timer tick:

- A kernel GDT with 64-bit code and data segments plus a 64-bit TSS. IST1
  points to a 16 KiB double-fault stack, and vector 8 uses IST1. The kernel
  verifies the loaded GDT with `sgdt`, CS with `mov cs`, and TR with `str`.
- A 256-entry IDT with 64-bit interrupt gates for vectors 0..47: 32 CPU
  exception stubs and 16 remapped PIC IRQ stubs. Exception stubs normalize
  the error-code frame, save all general-purpose registers, and return through
  `iretq`. The kernel verifies the loaded IDT register with `sidt`.
- CPU exception diagnostics on serial: vector, name, error code, instruction
  pointer, code segment, flags, CR2 for page faults, stack pointer, whether the
  exception recovered, and a dump of all 16 general-purpose registers. For an
  IST double fault the reported stack pointer is the saved interrupted RSP.
  Unexpected exceptions print the diagnostic marker and register dump, then
  panic; they do not continue silently.
- A controlled page-fault test reads unmapped address `0x1000`. The handler
  records and prints the real page-fault diagnostics and registers, redirects
  the saved instruction pointer to a recovery label, and returns through
  `iretq` to prove that fault handling and register/stack restoration work.
- Legacy 8259 PIC remap to vectors 32..47 with only IRQ 0 unmasked. The timer
  handler sends a master PIC EOI; spurious IRQ 7 is ignored and spurious IRQ 15
  sends only the master EOI after checking the PIC in-service register. The
  8254 PIT channel 0 runs at 100 Hz (divisor 11931) on vector 32.
- The timer test enables interrupts, waits for at least 10 ticks, and checks
  that interrupts are enabled and the tick count stays monotonic.
- Serial markers report GDT/TSS, IDT, PIC, timer setup, timer test, exception
  diagnostics, register dump, and fault recovery; the QEMU check validates them.

It has no scheduler, drivers, user mode, file system, or compatibility layers
yet. Those come in later phases.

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
UEFI/OVMF in QEMU, and checks the serial markers. It also builds a separate
fatal-test kernel with `RUSTYOS_KERNEL_FAULT_TEST=1` in its own target
directory; that build deliberately corrupts RSP and executes an invalid
instruction, creating a double fault on IST1. The script boots it under BIOS
and checks that diagnostics, registers, and the panic marker appear without a
normal boot or halt marker. It saves all serial logs to
`artifacts/qemu-kernel-boot.log`. The check requires PMM initialization, frame
allocator tests, HHDM and kernel page mappings (2 MiB and 4 KiB), a matching
CR3 switch, the paging map/read/write/unmap test, a loaded GDT/TSS with IST1,
a loaded IDT with 48 handlers, the PIC remap, 100 Hz PIT setup, at least 10
timer ticks with interrupts enabled, real page-fault diagnostics and register
dump, recovered fault handling, and the fatal double-fault panic path. Run
`node tests/qemu-kernel-boot.mjs --self-test` to check that the marker check
rejects missing markers, failed checks, and bad PMM, paging, GDT/TSS,
interrupt, register, timer, fault, or fatal diagnostics results.

Environment variables: `QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `OVMF_CODE`, `OVMF_VARS`, and `TIMEOUT_MS`.

Manual ISO build (does not change the Linux desktop ISO):

```sh
cargo run --release --locked -p rustyos-image-builder -- kernel-iso \
  --kernel-bin target/x86_64-unknown-none/release/rustyos-kernel \
  --out rustyos-kernel.iso
```
