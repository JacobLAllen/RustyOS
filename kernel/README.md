# RustyOS custom kernel (phase 10)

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
  after thread and scheduler checks, at 93 after the program store checks, at
  95 after user-mode checks, at 97 after user memory and process checks, at 98
  after persistent storage checks, and at 100 with "Boot checks passed" before
  the final boot marker. The 100% splash is the screen left on halt.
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
  vector 48 for yield, sleep, join, and exit.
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

Phase 7 adds ring-3 user mode, per-process page tables, system calls, and a
static ELF program loader:

- The GDT grows to seven entries: ring-3 code selector `0x2b` and ring-3 data
  selector `0x33` join the kernel selectors and TSS, so the GDT limit is 55.
  The TSS RSP0 field is updated on every thread switch to the next thread's
  kernel stack top, so ring-3 interrupts and system calls enter the kernel on
  that process's own kernel stack.
- Every user process has a private PML4. Creating a user address space copies
  the kernel's upper-half PML4 entries (256..511) and leaves the lower half
  empty. User mappings set the user bit on the leaf and every intermediate
  page-table level, reject addresses outside the lower half, reject 2 MiB user
  mappings, and use only RX, read-only NX, or writable NX permissions; the
  paging API itself rejects writable executable user mappings. A user address space is destroyed, and all
  of its remaining table and leaf frames are returned to the physical
  allocator, when its process is joined or when loading fails.
- A user process is one scheduler thread with a private PML4 and a nonzero
  PID. The initial interrupt frame returns to ring 3 with `iretq`: CS `0x2b`,
  SS `0x33`, RFLAGS with interrupts enabled, and RSP at the user stack. Each
  user stack has four 4 KiB pages at `0x7fffffff_b000..0x7fffffff_f000`; the
  page below it (`0x7fffffff_a000`) is an unmapped guard page. Thread switches
  load the next thread's PML4 into CR3 (the kernel PML4 for kernel threads);
  `join` reaps a user process's page tables after switching away from it.
- Interrupt vector 128 is a DPL-3 interrupt gate for system calls
  (`int 0x80`), received by the existing ISR stub and frame dispatcher. The IDT
  has 50 handlers (49 core handlers plus vector 128). The ABI uses `rax` for
  the call number, `rdi`, `rsi`, and `rdx` for arguments, and returns a signed
  result in `rax`. Calls: 0 `exit`, 1 `write`, 2 `yield`, 3 `sleep`, 4
  `getpid`. Errors are `-1` fault, `-2` bad fd, `-3` too long, `-4` no such
  call, and `-5` invalid. `write` accepts only fd 1 or 2, at most 256 bytes of
  valid UTF-8 copied from the caller's address space through its page table
  and the HHDM, zero length returns 0, and output appends to the kernel output
  log and goes to serial and console.
- The static ELF loader accepts little-endian x86-64 `ET_EXEC` ELF64 files with
  1 to 8 `PT_LOAD` segments. It rejects bad magic, class, endianness, ident
  version, type, machine, version, header size, program-header entry size,
  truncated program tables, `PT_INTERP` or `PT_DYNAMIC`, bad segment flags,
  writable-executable segments, empty segments, filesz larger than memsz, file
  ranges outside the image, bad or high addresses, stack overlap, more than
  8 `PT_LOAD` segments, images over 256 pages, overlapping segments, missing
  load segments, and bad entry points. Non-load program headers are allowed.
  Each segment is mapped RX, read-only NX, or writable NX according to its
  flags; file bytes are copied through the HHDM, BSS is left zeroed, and any
  error destroys the new address space and all frames it allocated.
- The phase 7 static user programs are `hello`, `fault_read`, `fault_priv`,
  `fault_write`, and `fault_kernel`. `build.rs` builds each from
  `kernel/user/*.rs` with `rustc`, `rust-lld`, and the shared
  `kernel/user/user.ld` linker script.
- CPU faults raised in ring 3 (CS RPL 3) are routed to the user fault handler
  instead of the kernel panic path. The handler prints
  `RUSTYOS_KERNEL_USER_FAULT` with the PID, vector, name, error code, RIP, CS,
  RFLAGS, CR2, RSP, and fault exit code, then ends only that process with exit
  code `0xfa000000 | vector`. Kernel faults still panic as before.
- User mode self-tests check 25 malformed ELF cases, acceptance of an extra
  non-load program header, user page permissions, writable-executable user
  mapping rejection, user stack pages and the unmapped guard page, same-address
  isolation between two loaded processes, and complete frame cleanup. They run three copies of `hello` (one alone and two concurrently),
  check the exit code `0x700d`, three 18-byte output lines, successful and
  failing system calls, distinct PIDs, CR3 selection on every call, yield,
  sleep ticks, and system call counters. They run four faulting programs:
  reading an unmapped address, writing read-only data, a privileged
  instruction, and reading a kernel address. All four must report ring-3 CS,
  the expected vector, error code, and CR2, and the expected fault exit code.
  The tests also confirm that frame and heap usage returns to baseline, two
  threads remain (main and idle), CR3 is restored to the kernel root, and the
  scheduler invariants hold.
- Serial markers: `RUSTYOS_KERNEL_GDT_TSS` reports `gdt_limit=55 user_cs=0x2b
  user_data=0x33`; `RUSTYOS_KERNEL_IDT` reports `handlers=50
  syscall_vector=128 syscall_dpl=3`; `RUSTYOS_KERNEL_USER_INIT` reports user
  limits, selectors, system call vector, and stack geometry;
  `RUSTYOS_KERNEL_USER_ELF` reports loader validation, permissions, isolation,
  and frame cleanup; each `RUSTYOS_KERNEL_USER_FAULT` reports one fault; and
  `RUSTYOS_KERNEL_USER` summarizes the hello and fault test results. The splash
  adds stage 95 ("User mode ready" or "User mode check failed") before the
  100% "Boot checks passed" screen.

Phase 8 adds user memory calls, process creation from ELF files, `exec`, and
`wait`/reap:

- New system calls: 5 `mmap(addr, len, prot)`, 6 `brk(new_break)`, 7
  `unmap(addr, len)`, 8 `mprotect(addr, len, prot)`, 9 `spawn(name_ptr, len)`,
  10 `exec(name_ptr, len)`, and 11 `wait(pid, status_ptr)`. New errors are `-6`
  no memory, `-7` not found, `-8` bad range, and `-9` permission. Protection
  bits are read 1, write 2, and execute 4; read is required, and writable
  executable mappings are rejected by one central check on every call.
- User address layout: images end below `0x2000_0000`, the heap break starts
  after the image and stops below `0x3000_0000`, and the mmap arena is
  `0x4000_0000..0x5000_0000`. A zero mmap hint finds a free range; a nonzero
  page-aligned hint must fit in the arena. Limits are 1024 pages per break or
  mmap call and 1024 mapped mmap pages per process.
- The ELF loader reports each image end and rejects segments outside the image
  area. `build.rs` builds 16 named static ELF programs (15 from phase 8 plus
  the phase 10 `fstest` program); phase 9 packs them into the read-only
  program store, and `spawn` and `exec` load them by exact name from the
  mounted file system.
- `spawn` creates a child process with a fresh address space and stack and
  records its parent PID. `wait` validates that the target is a child, checks
  the status pointer first, blocks through the scheduler join path until the
  child exits, writes the 64-bit exit code, and reaps the child. When a parent
  exits or faults, the kernel detaches and reaps all of its descendants,
  including their page tables and stacks. `exec`
  replaces the current image with a new ELF, stack, address space, and thread
  metadata, resets the ring-3 entry frame, switches CR3, and frees the old
  page tables.
- Phase 8 self-tests run `memtest` (exit code `0x800d`), cover brk growth and
  shrink, mmap hints, unmap, mprotect, invalid ranges, bad protections, and
  writable-executable rejection. Two faulting programs, `fault_unmap` and
  `fault_mprotect` (PIDs 8 and 9), check a ring-3 read fault and write fault in
  the mmap arena, both with CR2 `0x4000_0000`. `exec_start` replaces itself
  with `exec_target` (exit code `0x810d`); `spawn_parent` spawns `wait_slow`
  (exit code `0x8202`) and `wait_child` (exit code `0x8201`), blocks in wait,
  reaps both, leaves one unwaited `wait_child` child, and exits `0x8a5e`; the
  kernel must reap that orphan when the parent exits. `spawn_exec_parent`
  spawns `spawn_exec_child`, which grows the heap, maps an old fixed page,
  sleeps, and execs `exec_target`; the parent blocks in wait, checks status
  `0x810d`, reaps the child, and exits `0x8b0e`. The old child page tables must
  be freed, the child exec counters must show one success with freed frames,
  and frame and heap usage must return to baseline. The exec and spawn tests
  print `exec ok` twice, `spawn wait ok`, and `spawn exec ok` (44 bytes total).
  Two threads remain and the scheduler invariants hold.
- New serial markers: `RUSTYOS_KERNEL_USER_MEM` reports memory call counts,
  rejection counts, the two new faults, caps, and layout constants;
  `RUSTYOS_KERNEL_USER_PROC` reports program store and process results, `exec`,
  child exec cleanup, `spawn`, `wait`, orphan reaping, output length, cleanup,
  and invariants. The splash adds stage 97 ("User memory and processes
  ready" or "User memory and process check failed") before the 100% screen.

Phase 9 adds a read-only program store and file system support:

- `build.rs` packs the 16 static ELF programs, sorted by name, into one
  read-only RustyFS image at
  `target/x86_64-unknown-none/release/programs.rfs`. `kernel/src/store_format.rs`
  is compiled into both `build.rs` and the kernel, so the packer and the
  kernel validate with one set of constants, program names, name rules, and
  CRC-32 code. The 32-byte header holds
  the magic `RUSTYFS\0`, version 1, header size 32, entry size 64, file count,
  and total size. Each 64-byte directory entry holds a 32-byte NUL-padded
  name, data offset, data size, CRC-32 of the data, kind (1 = program), and 16
  zero reserved bytes. File data follows the directory.
- The kernel requests Limine boot modules and mounts the module whose path ends
  in `/programs.rfs` from HHDM memory. Mounting validates the header sizes,
  file count (1..=64), total size, sorted unique names, name characters, file
  ranges, overlap, kind, reserved bytes, and every CRC-32 before the store is
  published. The store has no write path.
- `kernel/src/fs.rs` provides `lookup` (a full file slice, counted), `read`
  (offset reads with EOF and bad-offset handling), file count, and stats.
  `spawn` and `exec` load programs from the mounted store by exact name; the
  embedded program table is gone.
- Phase 9 self-tests check the real store (16 files, a 1056-byte directory,
  ELF headers, the CRC-32 known vector `123456789` = `0xcbf4_3926`, lookups,
  reads, EOF, and missing and bad names) and 25 malformed synthetic archives:
  truncated header, bad magic, version, header size, entry size, count, or
  total size, truncated directory, bad names, unsorted and duplicate names,
  bad kind, nonzero reserved bytes, empty file, bad file size, bad ranges,
  overlap, and bad CRC. All 25 must be rejected. The phase 8 process tests
  must show 15 store lookups (12 hits and 3 misses) and nonzero bytes served
  by the store.
- New serial marker `RUSTYOS_KERNEL_FS` reports mount, geometry, validation,
  read, lookup, and byte counters. `RUSTYOS_KERNEL_USER_PROC` adds
  `fs_lookups`, `fs_hits`, `fs_misses`, and `fs_bytes` for the phase 8 load
  delta. Stage 93 ("Program store ready" or "Program store check failed") sits
  between stage 90 and stage 95; phase 10 raises the splash total to nine
  stages with stage 98.

Phase 10 adds a virtio-blk block driver, a writable crash-safe RustyFS
volume, and file-system system calls:

- `kernel/src/block.rs` defines the 4096-byte block device trait (`block_count`,
  synchronous `read_block` and `write_block`, and `flush`).
- `kernel/src/pci.rs` scans PCI configuration mechanism #1 buses 0..=7, slots,
  and functions for a vendor/device pair, reads an I/O BAR0, and enables I/O
  space and bus-master DMA. `kernel/src/port.rs` adds 16-bit and 32-bit port
  helpers.
- `kernel/src/virtio_blk.rs` probes the transitional virtio-blk device
  (`1af4:1001`; modern-only devices are rejected), resets it, requires the
  flush feature (bit 9), rejects read-only devices, and sets up legacy queue
  0. Legacy QEMU keeps its maximum queue size when QueueNum is written, so the
  driver reads back 256 entries and lays out the descriptor table, available
  ring, and page-aligned used ring from that value inside static page-aligned
  DMA buffers (four queue pages and an 8 KiB I/O buffer). DMA physical
  addresses come from the Limine executable address response. Requests are
  synchronous and poll the used ring: read/write requests chain a 16-byte
  header, one 4096-byte data block, and a one-byte status; flush requests chain
  a header and status. Completion checks the used ID, used length, and status
  byte. The driver reports `RUSTYOS_KERNEL_VIRTIO_BLK` with PCI location, I/O
  base, capacity sectors (8192 for the test disk), blocks (1024), queue size
  (256), flush support, and host features.
- `kernel/src/rfs.rs` implements RustyFS version 2 with magic `RUSTYFS2` and
  4096-byte blocks: superblock copies in blocks 0 and 1, a sorted 64-entry
  directory in block 2 (64-byte entries: 32-byte NUL-padded name, size,
  first block, kind 1, data CRC-32, 16 zero reserved bytes), an allocation
  bitmap in block 3, a journal header in block 4, 20 journal payload slots in
  blocks 5..24, and file data from block 25. Each 64-byte superblock header
  holds magic, version 2, block size, generation, total blocks, directory and
  bitmap CRCs, 20 zero reserved bytes, and a CRC-32 over bytes 0..60; odd
  generations use copy A and even generations use copy B. The journal header
  (magic `RFS2JRNL`, version 1, count, sequence, 20 target blocks, 20 payload
  CRCs, and a header CRC) changes at most 20 blocks per transaction. A write
  rewrites the directory and bitmap and copies file data to a newly allocated
  contiguous extent inside one transaction: write payloads to the journal and
  flush, write the journal header and flush, apply targets and flush, write
  the next superblock copy and flush, then clear the journal and flush.
- Mount selects the valid superblock copy with the highest generation and
  replays a valid journal with `sequence >= generation` after checking its
  target bounds, duplicates, and payload CRCs; a newer journal also writes
  its recovered superblock and clears the journal. A torn, invalid, or stale
  (`sequence < generation`) journal header is ignored. Directory and bitmap
  CRCs, entry names and sorted order, file sizes (at most 64 KiB, 16 blocks),
  ranges, overlap, bitmap bits, and every file CRC are validated. Before a
  newer journal is applied or its superblock is written, the recovered
  directory entries, bitmap, and file CRCs are validated from the journal
  payloads and untouched disk blocks; an invalid recovered file system is
  rejected with `bad-recovered-fs` without writing any target or superblock.
  A blank disk (both superblock blocks zero) formats a fresh generation-1
  volume; a non-blank disk without a valid superblock is rejected. No corrupt
  disk is auto-formatted. If any commit write or flush fails, the open volume
  is marked failed and later calls return `io-failed` (`-12` to ring 3)
  without touching the disk, so stale in-memory state cannot start another
  transaction; the next mount recovers from the journal. The API provides
  `create`, `read_at`, `read_file`, `write_at` (overwrite or append at offsets
  up to the current size, up to 64 KiB), `remove`, `stat`, `list`, `sync`, and
  `file_count` behind a locked global mounted volume.
- The volume self-test runs 24 API checks on the real QEMU disk (create,
  append, partial reads, bad offsets, stat, listing, a 9000-byte three-block
  file, size/name errors, removal, and sync), updates a persistent
  `boot_count` file (fresh: create and write `1`; existing: parse, write the
  previous count + 1, read it back), and runs 104 deterministic crash cases on
  a 48-block RAM test disk. The crash cases rewrite a one-block file, rewrite
  a two-block file, create a file, and remove a file; for every write/flush
  operation they fail the operation with either a skip or a 137-byte torn
  write, check that the failed volume refuses a second write, sync, and disk
  change, snapshot the disk, remount, require the old or new state plus the
  untouched files, and then require a later commit to succeed. Six corruption
  cases require rejection or safe fallback: both superblocks corrupt,
  directory CRC, bitmap CRC, bad journal payload CRC, an invalid journal
  header ignored with the old state restored, and a valid-CRC journal whose
  recovered directory is invalid rejected before any target or superblock
  write.
- New system calls use the extended ABI with arguments in `rdi`, `rsi`,
  `rdx`, `r10`, and `r8`: 12 `fs_create(name, len)`, 13 `fs_read(name, len,
  offset, buf, buf_len)`, 14 `fs_write(name, len, offset, data, data_len)`,
  15 `fs_remove(name, len)`, 16 `fs_stat(name, len, out_ptr)` (writes size and
  block count as two `u64` values), 17 `fs_list(index, name_ptr, size_ptr)`
  (writes a NUL-padded 32-byte name and size, returns 1 or 0 at the end), and
  18 `fs_sync()`. New errors are `-10` exists, `-11` no space, and `-12` I/O.
  Calls copy names, data, and results through the user page-table helpers,
  validate writable output buffers, reject I/O over 64 KiB, and count calls,
  successes, errors, bytes read and written, and pointer faults.
- `kernel/user/fstest.rs` runs through the system call gate and exits `0x900d`
  on success. Its deterministic totals are create 3/2/1, read 7/5/2 (60 bytes),
  write 6/3/3 (37 bytes), remove 2/1/1, stat 2/1/1, list 4/3/1, sync 1/1/0,
  and 2 pointer faults, leaving `boot_count` and `syscall_note` (content
  `written by ring 3\n`) on disk and confirming `syscall_temp` is removed.
  `RUSTYOS_KERNEL_USER_FS` reports these counts, file state, frame and heap
  baselines, zero leaks, two live threads, restored CR3, and invariants. The
  100% boot check and splash stage 98 ("Persistent storage ready" or
  "Persistent storage check failed") include the volume and user file-system
  results; a corrupt program store skips user mode and prints
  `RUSTYOS_KERNEL_USER_FS ok=false reason=fs` with a failed nine-stage splash.
- `RUSTYOS_KERNEL_VOLUME` reports fresh/mounted state, total blocks, block
  size, journal entry count, generation, file count, boot count and previous
  count, persistence flag, API checks and flags, crash case count and flag,
  corruption rejection count and flag, and sync status. The QEMU check attaches
  a 4 MiB raw disk image to every boot mode: BIOS and UEFI get fresh disks,
  and a second BIOS boot reuses the first BIOS disk. The first BIOS boot must
  report fresh volume generation 10, boot count 1, persisted false; the reboot
  must report generation 24, boot count 2, previous count 1, persisted true,
  and two files at the volume marker. It parses superblock copies 0 and 1,
  header CRCs, directory and bitmap CRCs, generation parity, the highest
  generation, and the on-disk `boot_count` and `syscall_note` file contents
  directly from the disk image: generation 16 (older 15) after a fresh boot
  and generation 31 (older 30, boot count `2`) after the reboot. UEFI, corrupt
  store, fatal-fault, and Rust panic boots each get their own fresh disk. A
  further BIOS boot uses a non-blank disk with invalid superblocks; the kernel
  must print `RUSTYOS_KERNEL_VOLUME ok=false reason=bad-superblock`, skip user
  file-system calls, fail stage 98 and the nine-stage splash, and leave every
  disk byte unchanged (no auto-format).

It has a read-only in-memory program store, a writable journaled RustyFS
volume on a virtio-blk disk, and no compatibility layers, keyboard driver,
network stack, or SMP support yet.

## Build

```sh
rustup target add x86_64-unknown-none
CARGO_TARGET_DIR=target cargo build --release --manifest-path kernel/Cargo.toml --target x86_64-unknown-none --locked
```

The kernel binary is `target/x86_64-unknown-none/release/rustyos-kernel`. The
build script also writes the read-only program store image
`target/x86_64-unknown-none/release/programs.rfs`, which the custom-kernel ISO
loads as a Limine module.

## Boot check

```sh
node tests/qemu-kernel-boot.mjs
```

The script builds the kernel and its `programs.rfs` program store (16
programs), wraps the kernel in a minimal Limine ISO with
`rustyos-image-builder kernel-iso --module .../programs.rfs`, attaches a fresh
4 MiB raw disk image as a virtio-blk device to every boot, and boots under
legacy BIOS/SeaBIOS and UEFI/OVMF in QEMU while checking the serial markers.
It then boots BIOS a second time on the same disk image to verify that the
volume is not formatted again, `boot_count` advances from 1 to 2, the oldest
superblock copy is retained, and the generation advances. It also builds a
BIOS ISO with a corrupted `programs.rfs` (one flipped byte) and requires
`RUSTYOS_KERNEL_FS ok=false reason=bad-crc`, failed user markers with
`reason=fs` including `RUSTYOS_KERNEL_USER_FS ok=false reason=fs`, a failed
nine-stage splash, and `RUSTYOS_KERNEL_BOOT ok=false` without a panic. A TCP
QEMU monitor socket takes screendumps of the finished splash screen; the
script parses the PPM images, checks their pixels, and saves them as PNGs in
`artifacts/kernel-bios-splash.png`, `artifacts/kernel-bios-persist-splash.png`,
and `artifacts/kernel-uefi-splash.png`.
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
pixels, a loaded GDT/TSS with IST1 and ring-3 selectors, a loaded IDT with 50
handlers including the DPL-3 vector 128 system call gate, the PIC remap, 100 Hz PIT setup, at least 10 timer ticks with interrupts enabled,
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
yields, quiet idle thread), the program store mount and file system marker
(16 files, header and entry sizes, CRCs, reads, lookups, 25 malformed archives
rejected), the virtio-blk marker (PCI location, I/O BAR, 8192 sectors, 1024
blocks, queue size 256, flush support, feature bits), the volume marker
(total 1024 blocks, block size 4096, 20 journal entries, generation, file and
boot counts, persistence, 24 API checks, 104 crash cases, 6 corruption cases,
sync), the user init, ELF validation, user fault, user
mode, user memory, and user process markers (three hello processes, 15
writes, six ring-3 faults, memory and process results, 15 file-store lookups,
restored frames and heap, two live threads), the user file-system marker
(seven call groups with exact call/ok/error counts, 60 bytes read, 37 bytes
written, 2 pointer faults, file check, zero frame and heap leaks, two live
threads), the splash marker with nine stages and "Boot checks passed", the
fatal double-fault crash screen and panic path, the Rust
panic screen path, the corrupted-volume-disk failure path, the
corrupted-store failure path, the persistent reboot, and all screenshots.
The corrupted-volume boot also requires the disk image to stay byte-for-byte
unchanged, proving that no blank format ran. The boot check also parses each persistent disk image
directly to verify both superblock copies, their header CRCs, the directory
and bitmap CRCs, generation parity, the expected newest/older generations,
and the on-disk `boot_count` and `syscall_note` contents. Run
`node tests/qemu-kernel-boot.mjs --self-test` to check that the marker check
rejects missing markers, failed checks, bad display, console, heap, lock,
scheduler, preemption, program store, virtio-blk, volume, user mode, user
memory, user process, user file system, ELF loader, user fault, splash, or
crash screen results, bad PMM, paging, GDT/TSS, interrupt, register, timer,
and fault diagnostics results, and that the screenshot checks reject wrong
sizes, blank or uniform images, missing colors, inverted gradients, and
splash and panic images swapped for each other. Console geometry is accepted
from 640x480 (52x29 cells) upward; a 1280x800 framebuffer gives 105x49 cells.

Environment variables: `QEMU_BIN`, `QEMU_L`, `QEMU_ACCEL`, `OVMF_CODE`, `OVMF_VARS`, and `TIMEOUT_MS`.

Manual ISO build (does not change the Linux desktop ISO):

```sh
cargo run --release --locked -p rustyos-image-builder -- kernel-iso \
  --kernel-bin target/x86_64-unknown-none/release/rustyos-kernel \
  --module target/x86_64-unknown-none/release/programs.rfs \
  --out rustyos-kernel.iso
```
