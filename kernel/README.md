# RustyOS custom kernel (phase 6)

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

Phase 4 adds framebuffer graphics, a text console, and splash and panic
screens:

- The Limine framebuffer (1280x800, 32 bpp, pitch 5120 on both BIOS and UEFI)
  is brought up by verifying every framebuffer page through the kernel page
  tables: present, writable, non-executable, and physically contiguous.
  Channel packing is computed from the Limine RGB masks, and a pixel write,
  readback, and restore probe confirms the mapping before the display is
  marked ready.
- Drawing primitives fill rectangles, vertical gradients, rounded rectangles,
  and circles with packed pixels. A built-in 5x7 ASCII bitmap font (95 glyphs,
  0x20..=0x7e) draws text at integer scales.
- A scrollable text console uses the font at scale 2 (12x16 cells, 105x49
  cells at 1280x800) and handles newlines, carriage returns, tabs, line
  wrapping, and scrolling. Its self-test writes the printable ASCII glyph set
  and a colored line, forces a wrap and a scroll, and checks rendered pixels
  through framebuffer readback.
- The RustyOS splash screen uses the design-token colors: a dark blue
  gradient with warm and cool glows, a copper rounded-square logo mark with a
  white "R" and ice dot, the "RustyOS" wordmark, a caption, a staged progress
  bar, and a footer. It is drawn at progress 35 after memory and display, at
  55 after the heap and lock checks, at 80 after interrupts and timer, at 90
  after thread and scheduler checks, and at 100 with "Boot checks passed"
  before the final boot marker. The 100% splash is the screen left on halt.
- Unrecoverable CPU exceptions and Rust panics draw a panic screen before the
  serial panic marker and halt: a dark maroon gradient, a red top band, the
  "KERNEL PANIC" title, and console text with the fault details and a
  four-line register grid, or the panic message.
- Serial markers report the display (`RUSTYOS_KERNEL_DISPLAY`: geometry,
  bytes, HHDM address, pages, page permissions, readback, channel masks),
  the console self-test (`RUSTYOS_KERNEL_CONSOLE_TEST`: geometry, glyph
  count, wrap/scroll/color/clear results), the splash screen
  (`RUSTYOS_KERNEL_SPLASH`: stages, progress, geometry, drawn elements, final
  stage), and the crash screen (`RUSTYOS_KERNEL_CRASH_SCREEN`: `source`,
  vector and name for exceptions, geometry, and pixel-checked drawn
  elements). The splash and panic screen flags come from framebuffer pixel
  checks, not constants.

Phase 5 adds the kernel heap and lock primitives:

- The kernel reserves one free high-half PML4 slot and maps 4 KiB heap
  pages there on demand from the boot physical frame allocator. Each page is
  mapped writable and non-executable, and each growth flushes the TLB. The
  heap accepts alignments from 1 byte up to 4096 bytes, splits blocks, reuses
  freed blocks, and merges adjacent free blocks. Blocks carry a 48-byte
  header with size, previous-size boundary tag, free-list links, state, and
  magic. A 16-byte prefix before each returned pointer stores the block
  address and a magic value, so `dealloc` validates the pointer and layout
  before it changes the free list. Invalid frees are counted and ignored;
  the self-test double-frees a block and frees a stack pointer, and expects
  `invalid_frees=2`.
- `#[global_allocator]` connects the heap to Rust's `alloc` crate. `Box`,
  `Vec`, `String`, and `format!` work in the kernel, and `alloc_zeroed` and
  `realloc` are implemented. Requests whose block (payload plus header and
  alignment padding) would exceed 4 MiB, alignments above 4096 bytes, or
  requests past the 1024-page cap fail with a null pointer and only increment
  the failure count.
- A spin lock saves RFLAGS, clears IF before it acquires the lock, and
  restores the saved interrupt state when the guard drops. `lock`,
  `try_lock`, and `is_locked` are available. An init-once cell runs its
  initializer at most once under a lock and publishes the value with Release
  ordering. A fixed-capacity ring buffer stores items first-in-first-out,
  wraps around, returns the item on a full push, and drops stored items on
  clear or drop.
- The heap self-test checks raw readback, 13 alignments (1 to 4096 bytes),
  block reuse and coalescing, a large multi-page block, 250 concurrent small
  blocks, `Box`/`Vec`/`String`/`format!`, zeroed memory, `realloc` byte
  preservation and failed-`realloc` retention, size and alignment rejection,
  block and free-list integrity, and a leak check that ends with zero live
  allocations, zero live bytes, and no new pages on a final allocate/free
  loop. It then double-frees a block and frees a stack pointer to confirm the
  two invalid frees are rejected and counted (`invalid_frees=2`). Last, it
  fills the heap with three 1 MiB blocks, confirms the fourth block grows the
  heap to the 1024-page cap and then fails with a null pointer and one new
  failure, frees the blocks, validates the merged free block, and allocates
  again from the existing pages without growth.
- The lock self-test checks lock and try-lock behavior, masked interrupts, the
  init-once call count, ring FIFO order, wrap, full rejection, and item drops.
  A second lock test runs after interrupts are enabled: the guard masks
  interrupts, the timer tick count stays unchanged while the lock is held and
  spinning, `try_lock` fails while held, and the previous enabled state
  returns after unlock so timer ticks advance again.
- Serial markers report heap stress results (`RUSTYOS_KERNEL_HEAP`: base
  address, pages, peak pages, growth count, allocation and free counts,
  failure count, alignment count, behavior flags, live counts, invalid free
  count, free frames, and total frames), lock and ring results
  (`RUSTYOS_KERNEL_SYNC`), and the interrupt-masked lock test
  (`RUSTYOS_KERNEL_SYNC_IRQ`: flags and tick counts before, during, and after
  the locked section). The QEMU check validates all of them and their order.

Phase 6 adds kernel threads and a preemptive round-robin scheduler:

- Each created kernel thread gets a zeroed 16 KiB kernel stack from the
  kernel heap, aligned to 4096 bytes, with four 64-bit guard words at the
  base. The guard words are checked on context switches and during scheduler
  validation; a self-test corrupts and restores one guard word to show that
  corruption is detected. Thread stacks are checked for alignment and bounds,
  and joining a thread frees its stack.
- The thread table has 16 slots. Slot 0 is the boot context (the main
  thread), slot 1 is the idle thread, and 14 slots are free for kernel
  threads. Thread IDs combine the slot index with a generation counter, so a
  stale ID is rejected after a slot is reused. The idle thread runs `sti; hlt`
  in a loop and yields after each wake; the scheduler picks it only when no
  other thread is ready.
- A thread saves its context as an interrupt stack frame on its own stack.
  The interrupt dispatcher returns the frame pointer that the assembly
  epilogue restores, so a context switch returns directly into the next
  thread through `iretq`. New threads start at a trampoline with interrupts
  enabled, one argument in RDI, and return an exit code that is stored in
  their control block. The IDT gains a ring-0 software interrupt gate at
  vector 48 (49 handlers total) for yield, sleep, join, and exit.
- The 100 Hz timer interrupt drives round-robin preemption when preemption
  is enabled: the running thread becomes ready, the next ready thread runs,
  and sleeping threads become ready when their wake tick is reached. Yield,
  sleep, and join requests are applied inside the vector 48 handler, so a
  timer tick between a request and the software interrupt cannot lose a
  wake-up or deadlock. Preemption can be disabled for deterministic tests.
- `sleep` blocks the current thread until at least the requested number of
  timer ticks has passed. `join` blocks the caller until the target exits,
  checks the target generation, returns its exit code, and releases the slot
  and stack. Invalid joins (main thread, idle thread, self, stale ID, double
  join, out-of-range slot) return distinct errors. `sleep(0)` is rejected.
- The scheduler self-test checks `RUSTYOS_KERNEL_SCHED`: three workers with
  arguments A, B, and C each yield twice and return distinct exit codes; the
  shared log is exactly `ABCABCABC`;   join blocks and then returns each code;
  a sleeper sleeps 4 ticks and wakes with a delta of 4 ticks while the idle
  thread runs; the full table rejects the 15th worker with
  `thread-table-full`; 14 sleeping workers all return their codes; slots and
  stacks are reused with a new generation; stale, double, and self joins are
  rejected (a worker joins its own ID and gets `join-self`), and `sleep(0)`
  returns `zero-sleep`; stack alignment, guard words, the guard-corruption
  probe, block/frame invariants, and a two-thread live set (main and idle) are
  checked; and heap live bytes return to the idle-stack baseline (16384
  bytes). Preemption is disabled for this test, so its `preempts` delta must
  be 0.
- The preemption self-test checks `RUSTYOS_KERNEL_SCHED_PREEMPT`: with
  preemption enabled, two CPU-bound workers spin until each has seen 4 timer
  ticks without calling yield or sleep. The timer must switch between them
  (5 preemptions were observed on the verification host), both must run and
  return exit code 24589 (`0x600d`), yields must stay 0, and the idle thread
  must not run while a worker is ready.
- Serial markers report scheduler initialization
  (`RUSTYOS_KERNEL_SCHED_INIT`: thread limit, stack size and alignment, yield
  vector, main and idle slots, idle stack address, preemption default), the
  thread and scheduling results (`RUSTYOS_KERNEL_SCHED`), and timer
  preemption results (`RUSTYOS_KERNEL_SCHED_PREEMPT`). The QEMU check
  validates all of them and their order.

It has no drivers, user mode, file system, or compatibility layers yet. Those
come in later phases.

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
UEFI/OVMF in QEMU, and checks the serial markers. A TCP QEMU monitor socket
takes screendumps of the finished splash screen; the script parses the PPM
images, checks their pixels, and saves them as PNGs in
`artifacts/kernel-bios-splash.png` and `artifacts/kernel-uefi-splash.png`.
The splash screenshot must match the framebuffer dimensions, be at least 90%
non-black, have at least 64 distinct colors, contain copper logo, white
wordmark, and ice accent pixels, have a visibly darker top than bottom in the
blue channel, and be blue-dominated.

It also builds a separate fatal-test kernel with `RUSTYOS_KERNEL_FAULT_TEST=1`
in its own target directory; that build deliberately corrupts RSP and executes
an invalid instruction, creating a double fault on IST1. The script boots it
under BIOS, checks that the crash screen marker (`source=exception`) appears
between the register dump and the panic marker, checks the panic marker, and
requires the crash screen to match the display dimensions without a normal
boot or halt marker. The fatal panic screen is captured to
`artifacts/kernel-fatal-panic.png` and checked for at least 90% non-black
pixels, at least 8 colors, a red banner, light text, and red dominance.

A third build uses `RUSTYOS_KERNEL_FAULT_TEST=panic` in its own target
directory. After all boot checks pass and the 100% splash is drawn, it calls
`panic!("deliberate test panic for the kernel panic screen")` so the Rust
panic handler draws the panic screen with the panic message. The script boots
it under BIOS, requires the splash, `RUSTYOS_KERNEL_PANIC_TEST`,
`RUSTYOS_KERNEL_CRASH_SCREEN ok=true source=panic ... registers=false`, and
the `RUSTYOS_KERNEL_PANIC` message in order, with no normal boot or halt
marker, and captures the screen to `artifacts/kernel-rust-panic.png` with the
same pixel checks.

All serial logs are saved to `artifacts/qemu-kernel-boot.log`. The check
requires PMM initialization, frame allocator tests, HHDM and kernel page
mappings (2 MiB and 4 KiB), a matching CR3 switch, the paging
map/read/write/unmap test, the display page mapping and pixel readback, a
console self-test with wrapping, scrolling, color, clearing, and drawn
pixels, a loaded GDT/TSS with IST1, a loaded IDT with 49 handlers, the PIC
remap, 100 Hz PIT setup, at least 10 timer ticks with interrupts enabled,
real page-fault diagnostics and register dump, recovered fault handling, the
heap stress marker with 13 alignments, reuse, coalescing, allocator types,
zeroed memory, `realloc`, rejected double and non-heap frees, integrity, zero
leaks, and real exhaustion at the 1024-page cap followed by recovery, the lock
and ring marker, the interrupt-masked lock tick test, the scheduler init
marker (16 slots, 16 KiB stacks, 4096-byte alignment, yield vector 48, a
high-half idle stack), the thread marker (21 created, exited, and joined
threads, exact round-robin order, arguments and exit codes, blocking join,
sleep/wake delta, idle execution, full table capacity 14, slot reuse, stack
alignment, guards, the guard-corruption probe, zero leaked heap bytes, and
two live threads), the timer
preemption marker (two workers, 4 ticks each, at least 4 preemptions, zero
yields, quiet idle thread), the splash marker with five stages and "Boot
checks passed", the fatal double-fault crash screen and panic path, the Rust
panic screen path, and all three screenshots. Run
`node tests/qemu-kernel-boot.mjs --self-test` to check that the marker check
rejects missing markers, failed checks, bad display, console, heap, lock,
scheduler, preemption, splash, or crash screen results, bad PMM, paging,
GDT/TSS, interrupt, register, timer, and fault diagnostics results, and that
the screenshot checks reject wrong
sizes, blank or uniform images, missing colors, inverted gradients, and
splash and panic images swapped for each other. Console geometry is accepted
from 640x480 (52x29 cells) upward; a 1280x800 framebuffer gives 105x49 cells.

Environment variables: `QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `OVMF_CODE`, `OVMF_VARS`, and `TIMEOUT_MS`.

Manual ISO build (does not change the Linux desktop ISO):

```sh
cargo run --release --locked -p rustyos-image-builder -- kernel-iso \
  --kernel-bin target/x86_64-unknown-none/release/rustyos-kernel \
  --out rustyos-kernel.iso
```
