//! RustyOS custom kernel bring-up.
//!
//! This is a separate experimental kernel loaded by Limine using the Limine
//! boot protocol. It initializes the COM1 serial port, checks the base
//! revision tag, reads the bootloader, framebuffer, memory map, and HHDM
//! responses, builds a physical frame allocator and fresh page tables, sets up
//! interrupts, CPU fault diagnostics, and a periodic timer, initializes the
//! page-backed kernel heap and lock primitives, starts kernel threads with a
//! preemptive round-robin scheduler, mounts a read-only program store from a
//! Limine module, runs ring-3 user processes with user memory calls and
//! file-system-backed process creation, tests them, prints startup markers to
//! serial, and halts. It does not replace the working Linux-based RustyOS
//! image.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

extern crate alloc;

macro_rules! kprintln {
    ($($arg:tt)*) => {{
        $crate::serial::print_fmt(core::format_args!($($arg)*));
    }};
}

mod block;
mod console;
mod elf;
mod font;
mod fs;
mod graphics;
mod heap;
mod interrupts;
mod limine;
mod memory;
mod paging;
mod panic_screen;
mod pci;
mod port;
mod rfs;
mod scheduler;
mod serial;
mod splash;
mod store_format;
mod sync;
mod timer;
mod user;
mod virtio_blk;

use core::fmt::Write as _;
use core::panic::PanicInfo;

use memory::{PhysAllocator, PAGE_SIZE};
use paging::{find_hhdm_2m_probe, PageTables, FLAGS_READ_WRITE_NX};
use serial::Serial;

const MAX_STRING_BYTES: usize = 128;
const TIMER_TEST_TARGET: u64 = 10;

fn write_cstr(writer: &mut Serial, pointer: *const u8) {
    if pointer.is_null() {
        let _ = writer.write_str("<null>");
        return;
    }
    for index in 0..MAX_STRING_BYTES {
        // SAFETY: Limine response strings are NUL-terminated ASCII strings in
        // mapped bootloader-reclaimable memory; we read at most 128 bytes.
        let byte = unsafe { core::ptr::read_volatile(pointer.add(index)) };
        if byte == 0 {
            break;
        }
        let ch = if (0x20..=0x7e).contains(&byte) {
            byte as char
        } else {
            '?'
        };
        let _ = writer.write_char(ch);
    }
}

fn cstr_nonempty(pointer: *const u8) -> bool {
    if pointer.is_null() {
        return false;
    }
    // SAFETY: Limine response strings are NUL-terminated in mapped memory.
    unsafe { core::ptr::read_volatile(pointer) != 0 }
}

fn cstr_equals(pointer: *const u8, expected: &[u8]) -> bool {
    if pointer.is_null() {
        return false;
    }
    for (index, &want) in expected.iter().enumerate() {
        // SAFETY: The string is NUL-terminated in mapped memory. `expected`
        // is a short ASCII literal; reading past it stops at the NUL check.
        let byte = unsafe { core::ptr::read_volatile(pointer.add(index)) };
        if byte != want {
            return false;
        }
    }
    // SAFETY: The NUL byte after the expected prefix is within the string.
    unsafe { core::ptr::read_volatile(pointer.add(expected.len())) == 0 }
}

fn check_base_revision() -> bool {
    let ok = limine::base_revision_supported();
    kprintln!(
        "RUSTYOS_KERNEL_BASE_REVISION requested={} ok={}",
        limine::REQUESTED_BASE_REVISION,
        ok
    );
    ok
}

fn check_bootloader() -> bool {
    let (name, version) = match limine::bootloader_strings() {
        Ok(strings) => strings,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_BOOTLOADER ok=false reason={reason}");
            return false;
        }
    };
    let ok = cstr_equals(name, b"Limine") && cstr_nonempty(version);
    let mut writer = Serial;
    let _ = writer.write_str(if ok {
        "RUSTYOS_KERNEL_BOOTLOADER ok=true name="
    } else {
        "RUSTYOS_KERNEL_BOOTLOADER ok=false name="
    });
    write_cstr(&mut writer, name);
    let _ = writer.write_str(" version=");
    write_cstr(&mut writer, version);
    let _ = writer.write_char('\n');
    ok
}

fn check_framebuffer() -> bool {
    let info = match limine::framebuffer_info() {
        Ok(info) => info,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_FRAMEBUFFER ok=false reason={reason}");
            return false;
        }
    };
    let ok = !info.address.is_null()
        && info.count >= 1
        && info.width > 0
        && info.height > 0
        && info.pitch > 0
        && info.bpp >= 24;
    kprintln!(
        "RUSTYOS_KERNEL_FRAMEBUFFER ok={} count={} width={} height={} bpp={} pitch={}",
        ok,
        info.count,
        info.width,
        info.height,
        info.bpp,
        info.pitch
    );
    ok
}

fn check_memmap() -> Option<limine::MemoryMapTable> {
    let map = match limine::memory_map() {
        Ok(map) => map,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_MEMMAP ok=false reason={reason}");
            return None;
        }
    };
    let summary = match map.summary() {
        Ok(summary) => summary,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_MEMMAP ok=false reason={reason}");
            return None;
        }
    };
    let ok = summary.usable_bytes > 0;
    kprintln!(
        "RUSTYOS_KERNEL_MEMMAP ok={} entries={} usable_bytes={}",
        ok,
        summary.entries,
        summary.usable_bytes
    );
    if ok {
        Some(map)
    } else {
        None
    }
}

fn check_hhdm() -> Option<u64> {
    let offset = match limine::hhdm_offset() {
        Ok(offset) => offset,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_HHDM ok=false reason={reason}");
            return None;
        }
    };
    let ok = offset != 0;
    kprintln!("RUSTYOS_KERNEL_HHDM ok={} offset=0x{:x}", ok, offset);
    if ok {
        Some(offset)
    } else {
        None
    }
}

struct PmmTestResult {
    first: u64,
    second: u64,
    aligned: bool,
    distinct: bool,
    zeroed: bool,
    readback: bool,
    reused: bool,
    free_restored: bool,
}

impl PmmTestResult {
    fn ok(&self) -> bool {
        self.aligned
            && self.distinct
            && self.zeroed
            && self.readback
            && self.reused
            && self.free_restored
    }
}

fn pmm_test(allocator: &mut PhysAllocator) -> Result<PmmTestResult, &'static str> {
    let first = allocator.alloc()?;
    let second = allocator.alloc()?;
    let aligned = first % PAGE_SIZE == 0 && second % PAGE_SIZE == 0;
    let distinct = first != 0 && second != 0 && first != second;
    let zeroed = allocator.read_phys_u64(first)? == 0 && allocator.read_phys_u64(second)? == 0;
    allocator.write_phys_u64(first, 0x1122_3344_5566_7788)?;
    allocator.write_phys_u64(second, 0x8877_6655_4433_2211)?;
    let readback = allocator.read_phys_u64(first)? == 0x1122_3344_5566_7788
        && allocator.read_phys_u64(second)? == 0x8877_6655_4433_2211;
    // SAFETY: `first` and `second` are live allocations from this allocator.
    unsafe {
        allocator.free(first)?;
        allocator.free(second)?;
    }
    let reused_frame = allocator.alloc()?;
    let reused = reused_frame == second;
    // SAFETY: `reused_frame` is the live allocation just returned by `alloc`.
    unsafe {
        allocator.free(reused_frame)?;
    }
    let free_restored = allocator.free_frames() == allocator.total_frames();
    Ok(PmmTestResult {
        first,
        second,
        aligned,
        distinct,
        zeroed,
        readback,
        reused,
        free_restored,
    })
}

fn run_pmm_tests(allocator: &mut PhysAllocator) -> bool {
    match pmm_test(allocator) {
        Ok(result) => {
            let ok = result.ok();
            kprintln!(
                "RUSTYOS_KERNEL_PMM_TEST ok={} first=0x{:x} second=0x{:x} aligned={} distinct={} zeroed={} readback={} reused={} free_restored={} free_frames={} total_frames={}",
                ok,
                result.first,
                result.second,
                result.aligned,
                result.distinct,
                result.zeroed,
                result.readback,
                result.reused,
                result.free_restored,
                allocator.free_frames(),
                allocator.total_frames()
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PMM_TEST ok=false reason={reason}");
            false
        }
    }
}

struct PagingTestResult {
    virt: u64,
    phys: u64,
    translated: bool,
    readback: bool,
    unmapped: bool,
    reused: bool,
    free_frames: u64,
}

impl PagingTestResult {
    fn ok(&self) -> bool {
        self.translated && self.readback && self.unmapped && self.reused
    }
}

fn paging_test(
    tables: &mut PageTables,
    allocator: &mut PhysAllocator,
) -> Result<PagingTestResult, &'static str> {
    let virt = tables
        .free_high_virtual_address()
        .ok_or("no-free-pml4-slot")?;
    let frame = allocator.alloc()?;
    tables.map_4k(allocator, virt, frame, FLAGS_READ_WRITE_NX)?;
    tables.flush_tlb();
    let translated = tables.translate(virt) == Some(frame);
    let pattern = 0xdead_beef_cafe_babe_u64;
    // SAFETY: `virt` is a fresh high-half page mapped writable above with
    // NX and no conflicting mapping; it is 8-byte aligned and canonical.
    unsafe {
        core::ptr::write_volatile(virt as *mut u64, pattern);
    }
    // SAFETY: The mapping is still active and maps the allocated writable
    // frame; reading back through the new virtual address is valid.
    let readback = unsafe { core::ptr::read_volatile(virt as *const u64) } == pattern;
    let unmapped_phys = tables.unmap_4k(virt)?;
    tables.flush_tlb();
    let unmapped = unmapped_phys == Some(frame) && tables.translate(virt).is_none();
    // SAFETY: `frame` was just allocated above and removed from the page
    // tables, so it is a live allocation returned exactly once.
    unsafe {
        allocator.free(frame)?;
    }
    let reused_frame = allocator.alloc()?;
    let reused = reused_frame == frame;
    // SAFETY: `reused_frame` is the live allocation just returned by `alloc`.
    unsafe {
        allocator.free(reused_frame)?;
    }
    Ok(PagingTestResult {
        virt,
        phys: frame,
        translated,
        readback,
        unmapped,
        reused,
        free_frames: allocator.free_frames(),
    })
}

fn check_paging(
    map: &limine::MemoryMapTable,
    hhdm: u64,
    allocator: &mut PhysAllocator,
) -> Option<PageTables> {
    let executable = match limine::executable_address() {
        Ok(executable) => executable,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
            return None;
        }
    };
    let mut tables = match PageTables::new(allocator) {
        Ok(tables) => tables,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
            return None;
        }
    };
    let regions = match tables.map_hhdm_regions(allocator, map) {
        Ok(regions) => regions,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
            return None;
        }
    };
    if let Err(reason) = tables.map_kernel_image(allocator, &executable) {
        kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
        return None;
    }
    if let Err(reason) = tables.verify_kernel_image(&executable) {
        kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
        return None;
    }
    let hhdm_probe_ok = find_hhdm_2m_probe(map, hhdm).is_some_and(|(virtual_address, phys)| {
        tables.leaf_info(virtual_address).is_some_and(|info| {
            info.physical == phys && info.permissions == FLAGS_READ_WRITE_NX && info.huge
        })
    });
    if !hhdm_probe_ok {
        kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason=bad-hhdm-2m");
        return None;
    }
    let map_ok = regions > 0 && tables.mapped_2m() > 0 && tables.mapped_4k() > 0;
    kprintln!(
        "RUSTYOS_KERNEL_PAGING_MAP ok={} regions={} mapped_2m={} mapped_4k={} hhdm_2m={} kernel_text=true kernel_rodata=true kernel_data=true",
        map_ok,
        regions,
        tables.mapped_2m(),
        tables.mapped_4k(),
        hhdm_probe_ok
    );
    if !map_ok {
        return None;
    }
    let pml4 = tables.pml4();
    tables.activate();
    let cr3 = PageTables::current_cr3();
    let switch_ok = cr3 == pml4 && pml4 != 0;
    kprintln!(
        "RUSTYOS_KERNEL_PAGING_SWITCH ok={} cr3=0x{:x} pml4=0x{:x}",
        switch_ok,
        cr3,
        pml4
    );
    if !switch_ok {
        return None;
    }
    match paging_test(&mut tables, allocator) {
        Ok(result) => {
            let ok = result.ok();
            kprintln!(
                "RUSTYOS_KERNEL_PAGING_TEST ok={} virt=0x{:x} phys=0x{:x} translated={} readback={} unmapped={} reused={} free_frames={}",
                ok,
                result.virt,
                result.phys,
                result.translated,
                result.readback,
                result.unmapped,
                result.reused,
                result.free_frames
            );
            if ok {
                Some(tables)
            } else {
                None
            }
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_TEST ok=false reason={reason}");
            None
        }
    }
}

fn check_display(tables: &PageTables) -> bool {
    let info = match limine::framebuffer_info() {
        Ok(info) => info,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_DISPLAY ok=false reason={reason}");
            return false;
        }
    };
    match graphics::init(&info, tables) {
        Ok(display) => {
            let ok = display.width >= 640
                && display.height >= 480
                && display.pages > 0
                && display.readback;
            kprintln!(
                "RUSTYOS_KERNEL_DISPLAY ok={} width={} height={} bpp={} pitch={} bytes={} address=0x{:x} pages={} mapped=true writable=true nx=true readback={} red_size={} red_shift={} green_size={} green_shift={} blue_size={} blue_shift={} memory_model={}",
                ok,
                display.width,
                display.height,
                display.bpp,
                display.pitch,
                display.bytes,
                display.address,
                display.pages,
                display.readback,
                display.red_size,
                display.red_shift,
                display.green_size,
                display.green_shift,
                display.blue_size,
                display.blue_shift,
                display.memory_model
            );
            ok
        }
        Err(reason) => {
            kprintln!(
                "RUSTYOS_KERNEL_DISPLAY ok=false reason={reason} address=0x{:x}",
                info.address as u64
            );
            false
        }
    }
}

fn check_console() -> bool {
    let result = console::run_console_test();
    let ok = result.ok();
    kprintln!(
        "RUSTYOS_KERNEL_CONSOLE_TEST ok={} cols={} rows={} cell_w={} cell_h={} glyphs={} chars={} wraps={} scrolls={} wrapped={} scrolled={} colored={} cleared={} glyphs_drawn={}",
        ok,
        result.cols,
        result.rows,
        console::CELL_WIDTH,
        console::CELL_HEIGHT,
        result.glyphs,
        result.chars,
        result.wraps,
        result.scrolls,
        result.wrapped,
        result.scrolled,
        result.colored,
        result.cleared,
        result.glyphs_drawn
    );
    ok
}

fn check_heap() -> bool {
    let result = heap::run_heap_tests();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_HEAP ok={} base=0x{:x} pages={} peak_pages={} grows={} allocs={} frees={} failed={} alignments={} aligned={} readback={} reuse={} coalesce={} large={} blocks={} boxed={} vec={} string={} zeroed={} realloc={} oom={} integrity={} leak_free={} exhaust={} invalid_probe={} live_allocs={} live_bytes={} invalid_frees={} free_frames={} total_frames={}",
        ok,
        result.base,
        result.pages,
        result.peak_pages,
        result.grows,
        result.allocs,
        result.frees,
        result.failed,
        result.alignments,
        result.aligned,
        result.readback,
        result.reuse,
        result.coalesce,
        result.large,
        result.blocks,
        result.boxed,
        result.vec,
        result.string,
        result.zeroed,
        result.realloc_ok,
        result.oom,
        result.integrity,
        result.leak_free,
        result.exhaust,
        result.invalid_probe,
        result.live_allocs,
        result.live_bytes,
        result.invalid_frees,
        result.free_frames,
        result.total_frames
    );
    ok
}

fn check_sync() -> bool {
    let result = sync::run_sync_test();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_SYNC ok={} spin={} spin_masked={} spin_restore={} init_once={} init_calls={} ring_fifo={} ring_wrap={} ring_full={} ring_drop={} ring_capacity={}",
        ok,
        result.spin,
        result.spin_masked,
        result.spin_restore,
        result.init_once,
        result.init_calls,
        result.ring_fifo,
        result.ring_wrap,
        result.ring_full,
        result.ring_drop,
        result.ring_capacity
    );
    ok
}

fn check_sync_irq() -> bool {
    let result = sync::run_irq_lock_test();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_SYNC_IRQ ok={} masked={} restored={} quiet={} try_lock={} ticks_advanced={} ticks_before={} ticks_during={} ticks_after={}",
        ok,
        result.masked,
        result.restored,
        result.quiet,
        result.try_lock,
        result.ticks_advanced,
        result.ticks_before,
        result.ticks_during,
        result.ticks_after
    );
    ok
}

fn check_scheduler_init() -> bool {
    match scheduler::init() {
        Ok(info) => {
            let ok = info.max_threads == scheduler::MAX_THREADS
                && info.stack_bytes == scheduler::STACK_SIZE
                && info.stack_align == scheduler::STACK_ALIGN
                && info.yield_vector == scheduler::YIELD_VECTOR
                && info.main_slot == 0
                && info.idle_slot == 1
                && info.idle_stack >= 0xffff_8000_0000_0000
                && info
                    .idle_stack
                    .is_multiple_of(scheduler::STACK_ALIGN as u64)
                && info.preempt_enabled;
            kprintln!(
                "RUSTYOS_KERNEL_SCHED_INIT ok={} max_threads={} stack_bytes={} stack_align={} yield_vector={} main_slot={} idle_slot={} idle_stack=0x{:x} preempt={}",
                ok,
                info.max_threads,
                info.stack_bytes,
                info.stack_align,
                info.yield_vector,
                info.main_slot,
                info.idle_slot,
                info.idle_stack,
                info.preempt_enabled
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_SCHED_INIT ok=false reason={reason}");
            false
        }
    }
}

fn check_scheduler() -> bool {
    let result = scheduler::run_scheduler_tests();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_SCHED ok={} initialized={} max_threads={} stack_bytes={} created={} exited={} joined={} yields={} blocks={} switches={} sleeps={} wakes={} round_robin={} args={} exit_codes={} join_blocked={} join_errors={} sleep_delta={} sleep_wake={} idle_ran={} capacity={} capacity_full={} slots_reused={} stacks_aligned={} guards={} guard_probe={} guard_checks={} reap={} heap_live_before={} heap_live_after={} alive={} preempts={} invariants={}",
        ok,
        result.initialized,
        result.max_threads,
        result.stack_bytes,
        result.created,
        result.exited,
        result.joined,
        result.yields,
        result.blocks,
        result.switches,
        result.sleeps,
        result.wakes,
        result.round_robin,
        result.args,
        result.exit_codes,
        result.join_blocked,
        result.join_errors,
        result.sleep_delta,
        result.sleep_wake,
        result.idle_ran,
        result.capacity,
        result.capacity_full,
        result.slots_reused,
        result.stacks_aligned,
        result.guards,
        result.guard_probe,
        result.guard_checks,
        result.reap,
        result.heap_live_before,
        result.heap_live_after,
        result.alive,
        result.preempts,
        result.invariants
    );
    ok
}

fn check_scheduler_preempt() -> bool {
    let result = scheduler::run_preempt_test();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_SCHED_PREEMPT ok={} workers={} target_ticks={} p_code={} q_code={} p_ticks={} q_ticks={} both_ran={} preempts={} yields={} switches={} ticks_before={} ticks_after={} idle_before={} idle_after={} idle_quiet={} preempt_enabled={}",
        ok,
        result.workers,
        result.target_ticks,
        result.p_code,
        result.q_code,
        result.p_ticks,
        result.q_ticks,
        result.both_ran,
        result.preempts,
        result.yields,
        result.switches,
        result.ticks_before,
        result.ticks_after,
        result.idle_before,
        result.idle_after,
        result.idle_quiet,
        result.preempt_enabled
    );
    ok
}

fn check_fs() -> bool {
    let result = fs::run_fs_tests();
    let ok = result.ok;
    if result.mounted {
        kprintln!(
            "RUSTYOS_KERNEL_FS ok={} files={} total_bytes={} directory_bytes={} data_bytes={} header_size={} entry_size={} name_bytes={} max_name_len={} crc32={} sorted={} read_only={} elf_headers={} names_ok={} validation_cases={} validation_rejected={} synthetic_ok={} read_checks={} read_ok={} eof_checks={} missing_rejected={} bad_names_rejected={} lookups={} lookup_hits={} lookup_misses={} bytes_served={} reads={} read_bytes={} read_errors={}",
            ok,
            result.files,
            result.total_bytes,
            result.directory_bytes,
            result.data_bytes,
            result.header_size,
            result.entry_size,
            result.name_bytes,
            result.max_name_len,
            result.crc32_ok,
            result.sorted,
            result.read_only,
            result.elf_headers,
            result.names_ok,
            result.validation_cases,
            result.validation_rejected,
            result.synthetic_ok,
            result.read_checks,
            result.read_ok,
            result.eof_checks,
            result.missing_rejected,
            result.bad_names_rejected,
            result.lookups,
            result.lookup_hits,
            result.lookup_misses,
            result.bytes_served,
            result.reads,
            result.read_bytes,
            result.read_errors
        );
    } else {
        kprintln!("RUSTYOS_KERNEL_FS ok=false reason={}", result.reason);
    }
    ok
}

fn check_volume() -> rfs::VolumeInitResult {
    let result = rfs::init_and_test();
    if result.driver_ok {
        kprintln!(
            "RUSTYOS_KERNEL_VIRTIO_BLK ok=true pci={:02x}:{:02x}.{} io=0x{:x} capacity_sectors={} blocks={} queue_size={} flush={} features=0x{:x}",
            result.bus,
            result.slot,
            result.function,
            result.io_base,
            result.capacity_sectors,
            result.driver_blocks,
            result.queue_size,
            result.flush,
            result.device_features
        );
    } else {
        kprintln!(
            "RUSTYOS_KERNEL_VIRTIO_BLK ok=false reason={}",
            result.driver_reason
        );
    }
    if result.volume_ok {
        kprintln!(
            "RUSTYOS_KERNEL_VOLUME ok={} fresh={} total_blocks={} block_size={} journal_entries={} generation={} files={} boot_count={} previous_count={} persisted={} api_checks={} api_ok={} crash_cases={} crash_ok={} corrupt_rejected={} corrupt_ok={} sync_ok={}",
            result.ok,
            result.fresh,
            result.total_blocks,
            block::BLOCK_SIZE,
            result.journal_entries,
            result.generation,
            result.files,
            result.boot_count,
            result.previous_count,
            result.persisted,
            result.api_checks,
            result.api_ok,
            result.crash_cases,
            result.crash_ok,
            result.corrupt_rejected,
            result.corrupt_ok,
            result.sync_ok
        );
    } else {
        kprintln!("RUSTYOS_KERNEL_VOLUME ok=false reason={}", result.reason);
    }
    result
}

fn check_user_fs() -> bool {
    let result = user::run_user_fs_tests();
    if result.ok {
        kprintln!(
            "RUSTYOS_KERNEL_USER_FS ok=true code={} create_calls={} create_ok={} create_errors={} read_calls={} read_ok={} read_errors={} write_calls={} write_ok={} write_errors={} remove_calls={} remove_ok={} remove_errors={} stat_calls={} stat_ok={} stat_errors={} list_calls={} list_ok={} list_errors={} sync_calls={} sync_ok={} sync_errors={} bytes_read={} bytes_written={} fault_errors={} file_ok={} frames_before={} frames_after={} frame_leak={} heap_before={} heap_after={} heap_leak={} alive={} cr3_restored={} invariants={}",
            result.code,
            result.create_calls,
            result.create_ok,
            result.create_errors,
            result.read_calls,
            result.read_ok,
            result.read_errors,
            result.write_calls,
            result.write_ok,
            result.write_errors,
            result.remove_calls,
            result.remove_ok,
            result.remove_errors,
            result.stat_calls,
            result.stat_ok,
            result.stat_errors,
            result.list_calls,
            result.list_ok,
            result.list_errors,
            result.sync_calls,
            result.sync_ok,
            result.sync_errors,
            result.bytes_read,
            result.bytes_written,
            result.fault_errors,
            result.file_ok,
            result.frames_before,
            result.frames_after,
            result.frame_leak,
            result.heap_before,
            result.heap_after,
            result.heap_leak,
            result.alive,
            result.cr3_restored,
            result.invariants
        );
    } else {
        kprintln!("RUSTYOS_KERNEL_USER_FS ok=false reason={}", result.reason);
    }
    result.ok
}

fn check_user_init() -> bool {
    let info = user::init_info();
    let ok = info.max_processes == scheduler::MAX_THREADS - 2
        && info.max_processes > 0
        && info.user_code == 0x2b
        && info.user_data == 0x33
        && info.syscall_vector == 128
        && info.stack_pages == 4
        && info.stack_top == 0x0000_7fff_ffff_f000
        && info.stack_top.is_multiple_of(4096)
        && info.stack_guard == info.stack_top - (info.stack_pages + 1) * 4096;
    kprintln!(
        "RUSTYOS_KERNEL_USER_INIT ok={} max_processes={} user_code=0x{:x} user_data=0x{:x} syscall_vector={} stack_pages={} stack_top=0x{:x} stack_guard=0x{:x}",
        ok,
        info.max_processes,
        info.user_code,
        info.user_data,
        info.syscall_vector,
        info.stack_pages,
        info.stack_top,
        info.stack_guard
    );
    ok
}

fn check_user_elf() -> bool {
    let result = user::run_elf_tests();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_USER_ELF ok={} entry=0x{:x} segments={} rx_pages={} ro_pages={} rw_pages={} bss_bytes={} file_bytes={} permissions={} stack_mapping={} validation_cases={} validation_rejected={} header_ok={} isolation={} tables_freed={} frames_before={} frames_after={}",
        ok,
        result.entry,
        result.segments,
        result.rx_pages,
        result.ro_pages,
        result.rw_pages,
        result.bss_bytes,
        result.file_bytes,
        result.permissions,
        result.stack_mapping,
        result.validation_cases,
        result.validation_rejected,
        result.header_ok,
        result.isolation,
        result.tables_freed,
        result.frames_before,
        result.frames_after
    );
    ok
}

fn check_user() -> bool {
    let result = user::run_user_tests();
    let ok = result.ok;
    kprintln!(
        "RUSTYOS_KERNEL_USER ok={} hello_code={} concurrent_a={} concurrent_b={} output_match={} output_bytes={} write_calls={} write_bytes={} zero_writes={} bad_pointer={} bad_fd={} bad_length={} bad_number={} yields={} sleeps={} getpids={} exits={} pids={} ring3_calls={} cr3_matches={} cr3_mismatches={} sleep_ticks={} faults={} read_vec={} read_error={} read_cr2=0x{:x} write_vec={} write_error={} write_cr2_ok={} priv_vec={} priv_error={} kernel_vec={} kernel_error={} kernel_cr2=0x{:x} user_fault_cs={} fault_names={} fault_codes={} frames_before={} frames_after={} frame_leak={} heap_before={} heap_after={} heap_leak={} alive={} cr3_restored={} invariants={}",
        ok,
        result.hello_code,
        result.concurrent_a,
        result.concurrent_b,
        result.output_match,
        result.output_bytes,
        result.write_calls,
        result.write_bytes,
        result.zero_writes,
        result.bad_pointer,
        result.bad_fd,
        result.bad_length,
        result.bad_number,
        result.yields,
        result.sleeps,
        result.getpids,
        result.exits,
        result.pids,
        result.ring3_calls,
        result.cr3_matches,
        result.cr3_mismatches,
        result.sleep_ticks,
        result.faults,
        result.read_vec,
        result.read_error,
        result.read_cr2,
        result.write_vec,
        result.write_error,
        result.write_cr2_ok,
        result.priv_vec,
        result.priv_error,
        result.kernel_vec,
        result.kernel_error,
        result.kernel_cr2,
        result.user_fault_cs,
        result.fault_names,
        result.fault_codes,
        result.frames_before,
        result.frames_after,
        result.frame_leak,
        result.heap_before,
        result.heap_after,
        result.heap_leak,
        result.alive,
        result.cr3_restored,
        result.invariants
    );
    ok
}

fn print_phase8(result: &user::Phase8Result) {
    kprintln!(
        "RUSTYOS_KERNEL_USER_MEM ok={} mem_code={} brk_calls={} brk_ok={} brk_errors={} mmap_calls={} mmap_ok={} mmap_errors={} unmap_calls={} unmap_ok={} unmap_errors={} mprotect_calls={} mprotect_ok={} mprotect_errors={} wx_rejected={} bad_range_rejected={} invalid_prot_rejected={} faults={} unmap_fault_pid={} unmap_fault_vec={} unmap_fault_error={} unmap_cr2_ok={} unmap_code_ok={} mprotect_fault_pid={} mprotect_fault_vec={} mprotect_fault_error={} mprotect_cr2_ok={} mprotect_code_ok={} user_fault_cs={} max_brk_pages={} max_mmap_pages={} mmap_base=0x{:x} mmap_limit=0x{:x} image_limit=0x{:x}",
        result.mem_ok,
        result.mem_code,
        result.brk_calls,
        result.brk_ok,
        result.brk_errors,
        result.mmap_calls,
        result.mmap_ok,
        result.mmap_errors,
        result.unmap_calls,
        result.unmap_ok,
        result.unmap_errors,
        result.mprotect_calls,
        result.mprotect_ok,
        result.mprotect_errors,
        result.wx_rejected,
        result.bad_range_rejected,
        result.invalid_prot_rejected,
        result.faults,
        result.unmap_fault_pid,
        result.unmap_fault_vec,
        result.unmap_fault_error,
        result.unmap_cr2_ok,
        result.unmap_code_ok,
        result.mprotect_fault_pid,
        result.mprotect_fault_vec,
        result.mprotect_fault_error,
        result.mprotect_cr2_ok,
        result.mprotect_code_ok,
        result.user_fault_cs,
        user::MAX_BRK_PAGES,
        user::MAX_MMAP_PAGES,
        paging::USER_MMAP_BASE,
        paging::USER_MMAP_LIMIT,
        paging::USER_IMAGE_LIMIT
    );
    kprintln!(
        "RUSTYOS_KERNEL_USER_PROC ok={} files={} files_ok={} fs_lookups={} fs_hits={} fs_misses={} fs_bytes={} exec_code={} spawn_code={} spawn_exec_code={} exec_calls={} exec_ok={} exec_errors={} exec_freed_frames={} child_exec_calls={} child_exec_ok={} child_exec_freed_frames={} spawn_calls={} spawn_ok={} spawn_errors={} wait_calls={} wait_reaped={} wait_errors={} wait_blocks={} orphans_reaped={} output_match={} output_bytes={} frames_before={} frames_after={} frame_leak={} heap_before={} heap_after={} heap_leak={} alive={} cr3_restored={} invariants={}",
        result.proc_ok,
        result.files,
        result.files_ok,
        result.fs_lookups,
        result.fs_hits,
        result.fs_misses,
        result.fs_bytes,
        result.exec_code,
        result.spawn_code,
        result.spawn_exec_code,
        result.exec_calls,
        result.exec_ok,
        result.exec_errors,
        result.exec_freed_frames,
        result.child_exec_calls,
        result.child_exec_ok,
        result.child_exec_freed_frames,
        result.spawn_calls,
        result.spawn_ok,
        result.spawn_errors,
        result.wait_calls,
        result.wait_reaped,
        result.wait_errors,
        result.wait_blocks,
        result.orphans_reaped,
        result.output_match,
        result.output_bytes,
        result.frames_before,
        result.frames_after,
        result.frame_leak,
        result.heap_before,
        result.heap_after,
        result.heap_leak,
        result.alive,
        result.cr3_restored,
        result.invariants
    );
}

fn check_phase8() -> (bool, bool) {
    let result = user::run_phase8_tests();
    print_phase8(&result);
    (result.mem_ok, result.proc_ok)
}

fn check_gdt_tss() -> bool {
    match interrupts::init_gdt_tss() {
        Ok(info) => {
            let ok = info.gdt_limit == 55
                && info.gdt_base != 0
                && info.tss_base != 0
                && info.ist1_top != 0
                && info.cs == 0x08
                && info.tr == 0x18
                && info.user_cs == 0x2b
                && info.user_data == 0x33;
            kprintln!(
                "RUSTYOS_KERNEL_GDT_TSS ok={} gdt_limit={} gdt_base=0x{:x} tss_base=0x{:x} ist1_top=0x{:x} cs=0x{:x} tr=0x{:x} user_cs=0x{:x} user_data=0x{:x}",
                ok,
                info.gdt_limit,
                info.gdt_base,
                info.tss_base,
                info.ist1_top,
                info.cs,
                info.tr,
                info.user_cs,
                info.user_data
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_GDT_TSS ok=false reason={reason}");
            false
        }
    }
}

fn check_idt() -> bool {
    match interrupts::init_idt() {
        Ok(info) => {
            let ok = info.entries == 256
                && info.handlers == 50
                && info.limit == 4095
                && info.base != 0
                && info.cs == 0x08
                && info.syscall_vector == 128
                && info.syscall_dpl == 3;
            kprintln!(
                "RUSTYOS_KERNEL_IDT ok={} entries={} handlers={} limit={} base=0x{:x} cs=0x{:x} syscall_vector={} syscall_dpl={}",
                ok,
                info.entries,
                info.handlers,
                info.limit,
                info.base,
                info.cs,
                info.syscall_vector,
                info.syscall_dpl
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_IDT ok=false reason={reason}");
            false
        }
    }
}

fn check_pic() -> bool {
    match timer::init_pic() {
        Ok(info) => {
            let ok = info.master_vector == 32
                && info.slave_vector == 40
                && info.master_mask == 0xfe
                && info.slave_mask == 0xff;
            kprintln!(
                "RUSTYOS_KERNEL_PIC ok={} master_vector={} slave_vector={} master_mask=0x{:x} slave_mask=0x{:x}",
                ok,
                info.master_vector,
                info.slave_vector,
                info.master_mask,
                info.slave_mask
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PIC ok=false reason={reason}");
            false
        }
    }
}

fn check_timer_init() -> bool {
    match timer::init_pit() {
        Ok(info) => {
            let ok = info.frequency_hz == 100
                && info.divisor == 11931
                && info.vector == 32
                && info.irq == 0;
            kprintln!(
                "RUSTYOS_KERNEL_TIMER_INIT ok={} frequency_hz={} divisor={} vector={} irq={}",
                ok,
                info.frequency_hz,
                info.divisor,
                info.vector,
                info.irq
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_TIMER_INIT ok=false reason={reason}");
            false
        }
    }
}

fn check_timer_test() -> bool {
    match timer::run_tick_test(TIMER_TEST_TARGET) {
        Ok(result) => {
            let ok = result.ticks >= result.target
                && result.target == TIMER_TEST_TARGET
                && result.interrupts_enabled
                && result.monotonic;
            kprintln!(
                "RUSTYOS_KERNEL_TIMER_TEST ok={} ticks={} target={} vector=32 interrupts_enabled={} monotonic={}",
                ok,
                result.ticks,
                result.target,
                result.interrupts_enabled,
                result.monotonic
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_TIMER_TEST ok=false reason={reason}");
            false
        }
    }
}

fn check_fault_test() -> bool {
    match interrupts::run_fault_test() {
        Ok(result) => {
            let ok = result.ok();
            kprintln!(
                "RUSTYOS_KERNEL_FAULT_TEST ok={} vector={} name={} cr2=0x{:x} error=0x{:x} recovered={} cs=0x{:x} rip=0x{:x} rflags=0x{:x} rsp=0x{:x}",
                ok,
                result.vector,
                result.name,
                result.cr2,
                result.error,
                result.recovered,
                result.cs,
                result.rip,
                result.rflags,
                result.rsp
            );
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_FAULT_TEST ok=false reason={reason}");
            false
        }
    }
}

fn check_interrupts() -> bool {
    let gdt_ok = check_gdt_tss();
    if !gdt_ok {
        return false;
    }
    let idt_ok = check_idt();
    if !idt_ok {
        return false;
    }
    let pic_ok = check_pic();
    if !pic_ok {
        return false;
    }
    let timer_init_ok = check_timer_init();
    if !timer_init_ok {
        return false;
    }
    interrupts::enable_interrupts();
    let timer_ok = check_timer_test();
    let fault_ok = check_fault_test();
    timer_ok && fault_ok
}

fn halt() -> ! {
    kprintln!("RUSTYOS_KERNEL_HALT");
    loop {
        // SAFETY: `hlt` is a privileged ring-0 instruction. Clearing IF first
        // stops timer interrupts while the test harness shuts QEMU down.
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack, preserves_flags));
        }
    }
}

fn kernel_main() -> ! {
    serial::init();
    kprintln!("RUSTYOS_KERNEL_START");
    let base_ok = check_base_revision();
    let bootloader_ok = check_bootloader();
    let framebuffer_ok = check_framebuffer();
    let memmap = check_memmap();
    let hhdm = check_hhdm();

    let mut pmm_ok = false;
    let mut paging_ok = false;
    let mut display_ok = false;
    let mut console_ok = false;
    let mut heap_ok = false;
    let mut sync_ok = false;
    let mut phase3_ok = false;
    let mut sync_irq_ok = false;
    let mut sched_init_ok = false;
    let mut sched_ok = false;
    let mut preempt_ok = false;
    let mut user_init_ok = false;
    let mut fs_ok = false;
    let mut user_elf_ok = false;
    let mut user_ok = false;
    let mut phase8_mem_ok = false;
    let mut phase8_proc_ok = false;
    let mut volume_ok = false;
    let mut user_fs_ok = false;
    let mut splash_stages = 0u32;
    if let (Some(map), Some(hhdm)) = (memmap, hhdm) {
        match PhysAllocator::init(hhdm, &map) {
            Ok(mut allocator) => {
                let init_ok = allocator.total_frames() > 0
                    && allocator.free_frames() == allocator.total_frames();
                kprintln!(
                    "RUSTYOS_KERNEL_PMM_INIT ok={} page_size={} total_frames={} free_frames={}",
                    init_ok,
                    PAGE_SIZE,
                    allocator.total_frames(),
                    allocator.free_frames()
                );
                pmm_ok = init_ok && run_pmm_tests(&mut allocator);
                if pmm_ok {
                    if let Some(tables) = check_paging(&map, hhdm, &mut allocator) {
                        paging_ok = true;
                        display_ok = check_display(&tables);
                        paging::install_memory(allocator, tables);
                        if display_ok {
                            console_ok = check_console();
                            if splash::draw(35, "Memory and display ready").drawn {
                                splash_stages += 1;
                            }
                        }
                        heap_ok = check_heap();
                        sync_ok = check_sync();
                        if display_ok {
                            let stage = if heap_ok && sync_ok {
                                "Heap and locks ready"
                            } else {
                                "Heap or locks failed"
                            };
                            if splash::draw(55, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                        phase3_ok = check_interrupts();
                        if display_ok {
                            let stage = if phase3_ok {
                                "Interrupts and timer ready"
                            } else {
                                "Interrupt check failed"
                            };
                            if splash::draw(80, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                        if phase3_ok {
                            sync_irq_ok = check_sync_irq();
                        }
                        if phase3_ok && sync_irq_ok && heap_ok {
                            sched_init_ok = check_scheduler_init();
                            if sched_init_ok {
                                sched_ok = check_scheduler();
                                if sched_ok {
                                    preempt_ok = check_scheduler_preempt();
                                }
                            }
                        }
                        if display_ok {
                            let stage = if sched_init_ok && sched_ok && preempt_ok {
                                "Threads and scheduler ready"
                            } else {
                                "Scheduler check failed"
                            };
                            if splash::draw(90, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                        if sched_init_ok && sched_ok && preempt_ok {
                            fs_ok = check_fs();
                        }
                        if display_ok {
                            let stage = if fs_ok {
                                "Program store ready"
                            } else {
                                "Program store check failed"
                            };
                            if splash::draw(93, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                        if heap_ok && paging_ok {
                            let volume = check_volume();
                            volume_ok = volume.ok;
                        } else {
                            kprintln!("RUSTYOS_KERNEL_VIRTIO_BLK ok=false reason=heap");
                            kprintln!("RUSTYOS_KERNEL_VOLUME ok=false reason=heap");
                        }
                        if sched_init_ok && sched_ok && preempt_ok {
                            if !fs_ok {
                                kprintln!("RUSTYOS_KERNEL_USER_ELF ok=false reason=fs");
                                kprintln!("RUSTYOS_KERNEL_USER ok=false reason=fs");
                                kprintln!("RUSTYOS_KERNEL_USER_MEM ok=false reason=fs");
                                kprintln!("RUSTYOS_KERNEL_USER_PROC ok=false reason=fs");
                                kprintln!("RUSTYOS_KERNEL_USER_FS ok=false reason=fs");
                            } else {
                                user_init_ok = check_user_init();
                                if user_init_ok {
                                    user_elf_ok = check_user_elf();
                                    user_ok = check_user();
                                    if user_elf_ok && user_ok {
                                        let (mem_ok, proc_ok) = check_phase8();
                                        phase8_mem_ok = mem_ok;
                                        phase8_proc_ok = proc_ok;
                                        if mem_ok && proc_ok {
                                            user_fs_ok = check_user_fs();
                                        } else {
                                            kprintln!(
                                                "RUSTYOS_KERNEL_USER_FS ok=false reason=phase8"
                                            );
                                        }
                                    } else {
                                        kprintln!("RUSTYOS_KERNEL_USER_MEM ok=false reason=user");
                                        kprintln!("RUSTYOS_KERNEL_USER_PROC ok=false reason=user");
                                        kprintln!("RUSTYOS_KERNEL_USER_FS ok=false reason=user");
                                    }
                                } else {
                                    kprintln!("RUSTYOS_KERNEL_USER_ELF ok=false reason=user-init");
                                    kprintln!("RUSTYOS_KERNEL_USER ok=false reason=user-init");
                                    kprintln!("RUSTYOS_KERNEL_USER_MEM ok=false reason=user-init");
                                    kprintln!("RUSTYOS_KERNEL_USER_PROC ok=false reason=user-init");
                                    kprintln!("RUSTYOS_KERNEL_USER_FS ok=false reason=user-init");
                                }
                            }
                        }
                        if display_ok {
                            let stage = if user_init_ok && user_elf_ok && user_ok {
                                "User mode ready"
                            } else {
                                "User mode check failed"
                            };
                            if splash::draw(95, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                        if display_ok {
                            let stage = if phase8_mem_ok && phase8_proc_ok {
                                "User memory and processes ready"
                            } else {
                                "User memory check failed"
                            };
                            if splash::draw(97, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                        if display_ok {
                            let stage = if volume_ok && user_fs_ok {
                                "Persistent storage ready"
                            } else {
                                "Persistent storage check failed"
                            };
                            if splash::draw(98, stage).drawn {
                                splash_stages += 1;
                            }
                        }
                    }
                }
            }
            Err(reason) => {
                kprintln!("RUSTYOS_KERNEL_PMM_INIT ok=false reason={reason}");
            }
        }
    }

    let phase1_ok =
        base_ok && bootloader_ok && framebuffer_ok && memmap.is_some() && hhdm.is_some();
    let mut splash_ok = false;
    if display_ok {
        let checks_ok = phase1_ok
            && pmm_ok
            && paging_ok
            && console_ok
            && heap_ok
            && sync_ok
            && phase3_ok
            && sync_irq_ok
            && sched_init_ok
            && sched_ok
            && preempt_ok
            && fs_ok
            && user_init_ok
            && user_elf_ok
            && user_ok
            && phase8_mem_ok
            && phase8_proc_ok
            && volume_ok
            && user_fs_ok;
        let stage = if checks_ok {
            "Boot checks passed"
        } else {
            "Boot checks failed"
        };
        let info = splash::draw(100, stage);
        if info.drawn {
            splash_stages += 1;
        }
        splash_ok = info.drawn && info.progress == 100 && splash_stages >= 9 && checks_ok;
        kprintln!(
            "RUSTYOS_KERNEL_SPLASH ok={} stages={} progress={} width={} height={} logo={} wordmark={} bar={} footer={} stage=\"{}\"",
            splash_ok,
            splash_stages,
            info.progress,
            info.width,
            info.height,
            info.logo,
            info.wordmark,
            info.bar,
            info.footer,
            info.stage
        );
    } else {
        kprintln!(
            "RUSTYOS_KERNEL_SPLASH ok=false stages=0 progress=0 width=0 height=0 logo=false wordmark=false bar=false footer=false stage=\"No display\""
        );
    }
    let ok = phase1_ok
        && pmm_ok
        && paging_ok
        && display_ok
        && console_ok
        && heap_ok
        && sync_ok
        && phase3_ok
        && sync_irq_ok
        && sched_init_ok
        && sched_ok
        && preempt_ok
        && fs_ok
        && user_init_ok
        && user_elf_ok
        && user_ok
        && phase8_mem_ok
        && phase8_proc_ok
        && volume_ok
        && user_fs_ok
        && splash_ok;
    #[cfg(rustyos_fatal_fault_test)]
    if ok {
        run_fatal_fault_test();
    }
    #[cfg(rustyos_panic_screen_test)]
    if ok {
        run_panic_screen_test();
    }
    kprintln!("RUSTYOS_KERNEL_BOOT ok={}", ok);
    halt();
}

/// Fatal-fault test build mode: deliberately corrupt RSP and execute an invalid
/// instruction so exception delivery faults and becomes a double fault on
/// IST1. The fatal exception path must print diagnostics, dump registers, and
/// panic instead of rebooting or silently halting.
#[cfg(rustyos_fatal_fault_test)]
fn run_fatal_fault_test() -> ! {
    kprintln!("RUSTYOS_KERNEL_FATAL_TEST armed=true mode=double-fault");
    // SAFETY: This build mode is only for the QEMU negative test. Clearing RSP
    // and executing UD2 intentionally triggers a fatal double fault; the
    // kernel is expected to halt after printing the diagnostics and panic.
    unsafe {
        core::arch::asm!("xor esp, esp", "ud2", options(noreturn));
    }
}

/// Panic-screen test build mode: trigger a Rust panic after boot checks pass
/// so the panic handler draws the panic screen, reports the crash screen
/// marker, logs the panic marker, and halts.
#[cfg(rustyos_panic_screen_test)]
fn run_panic_screen_test() -> ! {
    kprintln!("RUSTYOS_KERNEL_PANIC_TEST armed=true mode=rust-panic");
    panic!("deliberate test panic for the kernel panic screen");
}

/// Limine enters this symbol with a valid bootloader stack and `rsp` aligned
/// for a normal System V call.
///
/// SAFETY: Limine guarantees the machine state documented by the Limine boot
/// protocol (x86-64, ring 0, interrupts disabled, valid stack).
#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start() -> ! {
    kernel_main()
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    let screen = panic_screen::show_panic(format_args!("{}", info.message()));
    kprintln!(
        "RUSTYOS_KERNEL_CRASH_SCREEN ok={} source=panic width={} height={} title={} details={} registers={}",
        screen.ok,
        screen.width,
        screen.height,
        screen.title,
        screen.details,
        screen.registers
    );
    kprintln!("RUSTYOS_KERNEL_PANIC {}", info.message());
    loop {
        // SAFETY: Stop the CPU after an unrecoverable kernel panic.
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack, preserves_flags));
        }
    }
}
