//! RustyOS custom kernel bring-up.
//!
//! This is a separate experimental kernel loaded by Limine using the Limine
//! boot protocol. It initializes the COM1 serial port, checks the base
//! revision tag, reads the bootloader, framebuffer, memory map, and HHDM
//! responses, builds a physical frame allocator and fresh page tables, tests
//! them, prints startup markers to serial, and halts. It does not replace
//! the working Linux-based RustyOS image.

#![no_std]
#![no_main]
#![deny(unsafe_op_in_unsafe_fn)]

mod limine;
mod memory;
mod paging;
mod serial;

use core::fmt::Write as _;
use core::panic::PanicInfo;

use memory::{PhysAllocator, PAGE_SIZE};
use paging::{find_hhdm_2m_probe, PageTables, FLAGS_READ_WRITE_NX};
use serial::Serial;

const MAX_STRING_BYTES: usize = 128;

macro_rules! kprintln {
    ($($arg:tt)*) => {{
        let _ = core::writeln!(Serial, $($arg)*);
    }};
}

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

fn check_paging(map: &limine::MemoryMapTable, hhdm: u64, allocator: &mut PhysAllocator) -> bool {
    let executable = match limine::executable_address() {
        Ok(executable) => executable,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
            return false;
        }
    };
    let mut tables = match PageTables::new(allocator) {
        Ok(tables) => tables,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
            return false;
        }
    };
    let regions = match tables.map_hhdm_regions(allocator, map) {
        Ok(regions) => regions,
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
            return false;
        }
    };
    if let Err(reason) = tables.map_kernel_image(allocator, &executable) {
        kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
        return false;
    }
    if let Err(reason) = tables.verify_kernel_image(&executable) {
        kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason={reason}");
        return false;
    }
    let hhdm_probe_ok = find_hhdm_2m_probe(map, hhdm).is_some_and(|(virtual_address, phys)| {
        tables.leaf_info(virtual_address).is_some_and(|info| {
            info.physical == phys && info.permissions == FLAGS_READ_WRITE_NX && info.huge
        })
    });
    if !hhdm_probe_ok {
        kprintln!("RUSTYOS_KERNEL_PAGING_MAP ok=false reason=bad-hhdm-2m");
        return false;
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
        return false;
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
        return false;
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
            ok
        }
        Err(reason) => {
            kprintln!("RUSTYOS_KERNEL_PAGING_TEST ok=false reason={reason}");
            false
        }
    }
}

fn halt() -> ! {
    kprintln!("RUSTYOS_KERNEL_HALT");
    loop {
        // SAFETY: `hlt` is a privileged ring-0 instruction and is safe here
        // after boot handoff. The kernel has no interrupts set up yet, so this
        // stops the CPU until QEMU is terminated by the test harness.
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
                    paging_ok = check_paging(&map, hhdm, &mut allocator);
                }
            }
            Err(reason) => {
                kprintln!("RUSTYOS_KERNEL_PMM_INIT ok=false reason={reason}");
            }
        }
    }

    let phase1_ok =
        base_ok && bootloader_ok && framebuffer_ok && memmap.is_some() && hhdm.is_some();
    let ok = phase1_ok && pmm_ok && paging_ok;
    kprintln!("RUSTYOS_KERNEL_BOOT ok={}", ok);
    halt();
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
    kprintln!("RUSTYOS_KERNEL_PANIC {}", info.message());
    loop {
        // SAFETY: Stop the CPU after an unrecoverable kernel panic.
        unsafe {
            core::arch::asm!("cli", "hlt", options(nomem, nostack, preserves_flags));
        }
    }
}
