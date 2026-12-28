//! Four-level x86-64 page tables built from the Limine memory map.
//!
//! The kernel creates a fresh PML4, maps the HHDM-covered memory map regions
//! and the kernel image, then switches CR3. Page-table frames come from the
//! physical allocator and are accessed through the HHDM.

use crate::limine::{self, ExecutableInfo, MemoryMapTable};
use crate::memory::{PhysAllocator, PAGE_SIZE};
use crate::sync::SpinLock;

const PAGE_SIZE_2M: u64 = 2 * 1024 * 1024;
const PAGE_SIZE_1G: u64 = 1024 * 1024 * 1024;

const FLAG_PRESENT: u64 = 1 << 0;
const FLAG_WRITABLE: u64 = 1 << 1;
const FLAG_HUGE: u64 = 1 << 7;
const FLAG_NX: u64 = 1 << 63;

/// Permission flags accepted for a leaf mapping.
/// Read-only executable leaf mapping (kernel text).
pub const FLAGS_READ_EXECUTE: u64 = 0;
/// Read-only non-executable leaf mapping (kernel rodata).
pub const FLAGS_READ_ONLY_NX: u64 = FLAG_NX;
/// Writable, non-executable leaf mapping.
pub const FLAGS_READ_WRITE_NX: u64 = FLAG_WRITABLE | FLAG_NX;

const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;
const ADDR_MASK_2M: u64 = ADDR_MASK & !(PAGE_SIZE_2M - 1);
const ADDR_MASK_1G: u64 = ADDR_MASK & !(PAGE_SIZE_1G - 1);

const fn align_down(value: u64, align: u64) -> u64 {
    value & !(align - 1)
}

fn align_up(value: u64, align: u64) -> Result<u64, &'static str> {
    value
        .checked_add(align - 1)
        .map(|rounded| rounded & !(align - 1))
        .ok_or("align-overflow")
}

fn pml4_index(virtual_address: u64) -> usize {
    ((virtual_address >> 39) & 0x1ff) as usize
}

fn pdpt_index(virtual_address: u64) -> usize {
    ((virtual_address >> 30) & 0x1ff) as usize
}

fn pd_index(virtual_address: u64) -> usize {
    ((virtual_address >> 21) & 0x1ff) as usize
}

fn pt_index(virtual_address: u64) -> usize {
    ((virtual_address >> 12) & 0x1ff) as usize
}

fn is_canonical(virtual_address: u64) -> bool {
    let upper = virtual_address >> 48;
    if (virtual_address >> 47) & 1 == 1 {
        upper == 0xffff
    } else {
        upper == 0
    }
}

extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __kernel_end: u8;
}

fn linker_symbol_address(symbol: *const u8) -> u64 {
    symbol as u64
}

fn kernel_symbols() -> (u64, u64, u64, u64, u64, u64) {
    // These linker-defined symbols mark kernel section boundaries. Only
    // their addresses are taken; the sections are never read here.
    (
        linker_symbol_address(core::ptr::addr_of!(__text_start)),
        linker_symbol_address(core::ptr::addr_of!(__text_end)),
        linker_symbol_address(core::ptr::addr_of!(__rodata_start)),
        linker_symbol_address(core::ptr::addr_of!(__rodata_end)),
        linker_symbol_address(core::ptr::addr_of!(__data_start)),
        linker_symbol_address(core::ptr::addr_of!(__kernel_end)),
    )
}

/// Leaf translation details for a virtual address.
#[derive(Clone, Copy)]
pub struct LeafInfo {
    pub physical: u64,
    pub permissions: u64,
    pub huge: bool,
}

impl LeafInfo {
    /// True when the leaf has the writable bit set.
    pub fn writable(&self) -> bool {
        self.permissions & FLAG_WRITABLE != 0
    }

    /// True when the leaf has the no-execute bit set.
    pub fn non_executable(&self) -> bool {
        self.permissions & FLAG_NX != 0
    }
}

/// Fresh 4-level page table rooted at a physical PML4 frame.
pub struct PageTables {
    hhdm: u64,
    pml4: u64,
    mapped_2m: u64,
    mapped_4k: u64,
}

impl PageTables {
    /// Allocate and zero a fresh PML4 frame.
    pub fn new(allocator: &mut PhysAllocator) -> Result<Self, &'static str> {
        let hhdm = allocator.hhdm();
        let pml4 = allocator.alloc()?;
        Ok(Self {
            hhdm,
            pml4,
            mapped_2m: 0,
            mapped_4k: 0,
        })
    }

    fn table_ptr(&self, phys: u64) -> Result<*mut u64, &'static str> {
        if !phys.is_multiple_of(PAGE_SIZE) {
            return Err("unaligned-table");
        }
        let address = self.hhdm.checked_add(phys).ok_or("hhdm-overflow")?;
        Ok(address as *mut u64)
    }

    fn read_table_entry(&self, table: u64, index: usize) -> Result<u64, &'static str> {
        let pointer = self.table_ptr(table)?;
        // SAFETY: `table` is an HHDM-mapped page-table frame and `index` is
        // within its 512 entries.
        Ok(unsafe { core::ptr::read_volatile(pointer.add(index)) })
    }

    fn write_table_entry(&self, table: u64, index: usize, value: u64) -> Result<(), &'static str> {
        let pointer = self.table_ptr(table)?;
        // SAFETY: `table` is an HHDM-mapped page-table frame and `index` is
        // within its 512 entries.
        unsafe {
            core::ptr::write_volatile(pointer.add(index), value);
        }
        Ok(())
    }

    fn ensure_next_table(
        &mut self,
        allocator: &mut PhysAllocator,
        table: u64,
        index: usize,
    ) -> Result<u64, &'static str> {
        let entry = self.read_table_entry(table, index)?;
        if entry & FLAG_PRESENT != 0 {
            if entry & FLAG_HUGE != 0 {
                return Err("unexpected-huge-page");
            }
            return Ok(entry & ADDR_MASK);
        }
        let next = allocator.alloc()?;
        self.write_table_entry(table, index, next | FLAG_PRESENT | FLAG_WRITABLE)?;
        Ok(next)
    }

    fn check_mapping_arguments(
        virtual_address: u64,
        phys: u64,
        flags: u64,
    ) -> Result<(), &'static str> {
        if !is_canonical(virtual_address) {
            return Err("non-canonical");
        }
        if flags & !(FLAG_WRITABLE | FLAG_NX) != 0 {
            return Err("bad-flags");
        }
        if !phys.is_multiple_of(PAGE_SIZE) {
            return Err("unaligned-phys");
        }
        Ok(())
    }

    fn next_table_or_alloc(
        &mut self,
        allocator: &mut PhysAllocator,
        table: u64,
        index: usize,
    ) -> Result<(u64, bool), &'static str> {
        let entry = self.read_table_entry(table, index)?;
        if entry & FLAG_PRESENT != 0 {
            if entry & FLAG_HUGE != 0 {
                return Err("unexpected-huge-page");
            }
            return Ok((entry & ADDR_MASK, false));
        }
        let next = allocator.alloc()?;
        self.write_table_entry(table, index, next | FLAG_PRESENT | FLAG_WRITABLE)?;
        Ok((next, true))
    }

    fn drop_table_entry(&mut self, allocator: &mut PhysAllocator, table: u64, index: usize) {
        if let Ok(entry) = self.read_table_entry(table, index) {
            let frame = entry & ADDR_MASK;
            if self.write_table_entry(table, index, 0).is_ok() {
                // SAFETY: `frame` is a table frame allocated during this
                // failed mapping call, and the entry that referenced it is
                // now clear. The table is empty, so no TLB entry can exist.
                let _ = unsafe { allocator.free(frame) };
            }
        }
    }

    /// Map one 4 KiB page. Returns an error if the page is already mapped;
    /// table frames allocated by a failed call are freed before return.
    pub fn map_4k(
        &mut self,
        allocator: &mut PhysAllocator,
        virtual_address: u64,
        phys: u64,
        flags: u64,
    ) -> Result<(), &'static str> {
        Self::check_mapping_arguments(virtual_address, phys, flags)?;
        if !virtual_address.is_multiple_of(PAGE_SIZE) {
            return Err("unaligned-virt");
        }
        let pml4_slot = pml4_index(virtual_address);
        let pdpt_slot = pdpt_index(virtual_address);
        let pd_slot = pd_index(virtual_address);
        let slot = pt_index(virtual_address);
        let (pdpt, made_pdpt) = self.next_table_or_alloc(allocator, self.pml4, pml4_slot)?;
        let (pd, made_pd) = match self.next_table_or_alloc(allocator, pdpt, pdpt_slot) {
            Ok(result) => result,
            Err(reason) => {
                if made_pdpt {
                    self.drop_table_entry(allocator, self.pml4, pml4_slot);
                }
                return Err(reason);
            }
        };
        let (pt, made_pt) = match self.next_table_or_alloc(allocator, pd, pd_slot) {
            Ok(result) => result,
            Err(reason) => {
                if made_pd {
                    self.drop_table_entry(allocator, pdpt, pdpt_slot);
                }
                if made_pdpt {
                    self.drop_table_entry(allocator, self.pml4, pml4_slot);
                }
                return Err(reason);
            }
        };
        if self.read_table_entry(pt, slot)? & FLAG_PRESENT != 0 {
            if made_pt {
                self.drop_table_entry(allocator, pd, pd_slot);
            }
            if made_pd {
                self.drop_table_entry(allocator, pdpt, pdpt_slot);
            }
            if made_pdpt {
                self.drop_table_entry(allocator, self.pml4, pml4_slot);
            }
            return Err("already-mapped");
        }
        let leaf = phys | flags | FLAG_PRESENT;
        if let Err(reason) = self.write_table_entry(pt, slot, leaf) {
            if made_pt {
                self.drop_table_entry(allocator, pd, pd_slot);
            }
            if made_pd {
                self.drop_table_entry(allocator, pdpt, pdpt_slot);
            }
            if made_pdpt {
                self.drop_table_entry(allocator, self.pml4, pml4_slot);
            }
            return Err(reason);
        }
        self.mapped_4k += 1;
        Ok(())
    }

    /// Map one 2 MiB page. Returns an error if the page is already mapped.
    pub fn map_2m(
        &mut self,
        allocator: &mut PhysAllocator,
        virtual_address: u64,
        phys: u64,
        flags: u64,
    ) -> Result<(), &'static str> {
        Self::check_mapping_arguments(virtual_address, phys, flags)?;
        if !virtual_address.is_multiple_of(PAGE_SIZE_2M) || !phys.is_multiple_of(PAGE_SIZE_2M) {
            return Err("unaligned-2m");
        }
        let pdpt = self.ensure_next_table(allocator, self.pml4, pml4_index(virtual_address))?;
        let pd = self.ensure_next_table(allocator, pdpt, pdpt_index(virtual_address))?;
        let slot = pd_index(virtual_address);
        if self.read_table_entry(pd, slot)? & FLAG_PRESENT != 0 {
            return Err("already-mapped");
        }
        let leaf = phys | flags | FLAG_PRESENT | FLAG_HUGE;
        self.write_table_entry(pd, slot, leaf)?;
        self.mapped_2m += 1;
        Ok(())
    }

    fn can_map_2m(&self, virtual_address: u64) -> Result<bool, &'static str> {
        if !virtual_address.is_multiple_of(PAGE_SIZE_2M) || !is_canonical(virtual_address) {
            return Ok(false);
        }
        let pml4_entry = self.read_table_entry(self.pml4, pml4_index(virtual_address))?;
        if pml4_entry & FLAG_PRESENT == 0 {
            return Ok(true);
        }
        let pdpt_entry =
            self.read_table_entry(pml4_entry & ADDR_MASK, pdpt_index(virtual_address))?;
        if pdpt_entry & FLAG_PRESENT == 0 {
            return Ok(true);
        }
        if pdpt_entry & FLAG_HUGE != 0 {
            return Ok(false);
        }
        let pd_entry = self.read_table_entry(pdpt_entry & ADDR_MASK, pd_index(virtual_address))?;
        if pd_entry & FLAG_PRESENT == 0 {
            return Ok(true);
        }
        // Existing 2 MiB or 4 KiB mappings occupy this slot; fall back to
        // per-page mapping so existing mappings are preserved.
        Ok(false)
    }

    fn map_region(
        &mut self,
        allocator: &mut PhysAllocator,
        virtual_start: u64,
        phys_start: u64,
        length: u64,
        flags: u64,
    ) -> Result<(), &'static str> {
        if !virtual_start.is_multiple_of(PAGE_SIZE) || !phys_start.is_multiple_of(PAGE_SIZE) {
            return Err("unaligned-region");
        }
        let virtual_end = virtual_start.checked_add(length).ok_or("range-overflow")?;
        phys_start.checked_add(length).ok_or("phys-overflow")?;
        let mut virtual_address = virtual_start;
        let mut phys = phys_start;
        while virtual_address < virtual_end {
            let remaining = virtual_end - virtual_address;
            let can_use_2m = remaining >= PAGE_SIZE_2M
                && virtual_address.is_multiple_of(PAGE_SIZE_2M)
                && phys.is_multiple_of(PAGE_SIZE_2M)
                && self.can_map_2m(virtual_address)?;
            if can_use_2m {
                self.map_2m(allocator, virtual_address, phys, flags)?;
                virtual_address += PAGE_SIZE_2M;
                phys += PAGE_SIZE_2M;
            } else {
                if let Some(existing) = self.leaf_info(virtual_address) {
                    if existing.physical != phys || existing.permissions != flags {
                        return Err("conflicting-mapping");
                    }
                } else {
                    self.map_4k(allocator, virtual_address, phys, flags)?;
                }
                virtual_address += PAGE_SIZE;
                phys += PAGE_SIZE;
            }
        }
        Ok(())
    }

    /// Map every memory-map region that Limine maps into the HHDM for base
    /// revision 3: usable, bootloader reclaimable, executable/modules, and
    /// framebuffer memory.
    pub fn map_hhdm_regions(
        &mut self,
        allocator: &mut PhysAllocator,
        map: &MemoryMapTable,
    ) -> Result<u64, &'static str> {
        let mut regions = 0u64;
        for index in 0..map.len() {
            let entry = map.get(index)?;
            let should_map = matches!(
                entry.entry_type,
                limine::MEMMAP_USABLE
                    | limine::MEMMAP_BOOTLOADER_RECLAIMABLE
                    | limine::MEMMAP_EXECUTABLE_AND_MODULES
                    | limine::MEMMAP_FRAMEBUFFER
            );
            if !should_map || entry.length == 0 {
                continue;
            }
            let start = align_down(entry.base, PAGE_SIZE);
            let raw_end = entry
                .base
                .checked_add(entry.length)
                .ok_or("range-overflow")?;
            let end = align_up(raw_end, PAGE_SIZE)?;
            let virtual_start = self.hhdm.checked_add(start).ok_or("hhdm-overflow")?;
            self.hhdm.checked_add(end).ok_or("hhdm-overflow")?;
            self.map_region(
                allocator,
                virtual_start,
                start,
                end - start,
                FLAGS_READ_WRITE_NX,
            )?;
            regions += 1;
        }
        Ok(regions)
    }

    fn kernel_phys(executable: &ExecutableInfo, virtual_address: u64) -> Result<u64, &'static str> {
        if virtual_address < executable.virtual_base {
            return Err("below-image");
        }
        executable
            .physical_base
            .checked_add(virtual_address - executable.virtual_base)
            .ok_or("phys-overflow")
    }

    /// Map the kernel text RX, rodata R NX, and data/bss RW NX at its linked
    /// higher-half address using the Limine executable address response.
    pub fn map_kernel_image(
        &mut self,
        allocator: &mut PhysAllocator,
        executable: &ExecutableInfo,
    ) -> Result<(), &'static str> {
        if !executable.physical_base.is_multiple_of(PAGE_SIZE) {
            return Err("unaligned-image");
        }
        let (text_start, text_end, rodata_start, rodata_end, data_start, kernel_end) =
            kernel_symbols();
        if text_end < text_start
            || rodata_start < text_end
            || rodata_end < rodata_start
            || data_start < rodata_end
            || kernel_end < data_start
        {
            return Err("bad-linker-layout");
        }
        if !text_start.is_multiple_of(PAGE_SIZE)
            || !rodata_start.is_multiple_of(PAGE_SIZE)
            || !data_start.is_multiple_of(PAGE_SIZE)
        {
            return Err("unaligned-symbols");
        }
        let text_map_end = align_up(text_end, PAGE_SIZE)?;
        if text_map_end > rodata_start {
            return Err("overlapping-sections");
        }
        let rodata_map_end = align_up(rodata_end, PAGE_SIZE)?;
        if rodata_map_end > data_start {
            return Err("overlapping-sections");
        }
        let kernel_map_end = align_up(kernel_end, PAGE_SIZE)?;
        let regions = [
            (text_start, text_map_end, FLAGS_READ_EXECUTE),
            (rodata_start, rodata_map_end, FLAGS_READ_ONLY_NX),
            (data_start, kernel_map_end, FLAGS_READ_WRITE_NX),
        ];
        for (start, end, flags) in regions {
            if end > start {
                let phys = Self::kernel_phys(executable, start)?;
                self.map_region(allocator, start, phys, end - start, flags)?;
            }
        }
        Ok(())
    }

    /// Check that the kernel text, rodata, and data mappings exist at the
    /// expected physical addresses with the expected permissions.
    pub fn verify_kernel_image(&self, executable: &ExecutableInfo) -> Result<(), &'static str> {
        let (text_start, _text_end, rodata_start, _rodata_end, data_start, _kernel_end) =
            kernel_symbols();
        let text_phys = Self::kernel_phys(executable, text_start)?;
        let text = self.leaf_info(text_start).ok_or("missing-kernel-text")?;
        if text.physical != text_phys || text.permissions != FLAGS_READ_EXECUTE {
            return Err("bad-kernel-text");
        }
        let rodata_phys = Self::kernel_phys(executable, rodata_start)?;
        let rodata = self
            .leaf_info(rodata_start)
            .ok_or("missing-kernel-rodata")?;
        if rodata.physical != rodata_phys || rodata.permissions != FLAGS_READ_ONLY_NX {
            return Err("bad-kernel-rodata");
        }
        let data_phys = Self::kernel_phys(executable, data_start)?;
        let data = self.leaf_info(data_start).ok_or("missing-kernel-data")?;
        if data.physical != data_phys || data.permissions != FLAGS_READ_WRITE_NX {
            return Err("bad-kernel-data");
        }
        Ok(())
    }

    /// Walk the page tables and return the leaf details for a virtual address.
    pub fn leaf_info(&self, virtual_address: u64) -> Option<LeafInfo> {
        if !is_canonical(virtual_address) {
            return None;
        }
        let pml4_entry = self
            .read_table_entry(self.pml4, pml4_index(virtual_address))
            .ok()?;
        if pml4_entry & FLAG_PRESENT == 0 {
            return None;
        }
        let pdpt_entry = self
            .read_table_entry(pml4_entry & ADDR_MASK, pdpt_index(virtual_address))
            .ok()?;
        if pdpt_entry & FLAG_PRESENT == 0 {
            return None;
        }
        if pdpt_entry & FLAG_HUGE != 0 {
            return Some(LeafInfo {
                physical: (pdpt_entry & ADDR_MASK_1G) | (virtual_address & (PAGE_SIZE_1G - 1)),
                permissions: pdpt_entry & (FLAG_WRITABLE | FLAG_NX),
                huge: true,
            });
        }
        let pd_entry = self
            .read_table_entry(pdpt_entry & ADDR_MASK, pd_index(virtual_address))
            .ok()?;
        if pd_entry & FLAG_PRESENT == 0 {
            return None;
        }
        if pd_entry & FLAG_HUGE != 0 {
            return Some(LeafInfo {
                physical: (pd_entry & ADDR_MASK_2M) | (virtual_address & (PAGE_SIZE_2M - 1)),
                permissions: pd_entry & (FLAG_WRITABLE | FLAG_NX),
                huge: true,
            });
        }
        let pt_entry = self
            .read_table_entry(pd_entry & ADDR_MASK, pt_index(virtual_address))
            .ok()?;
        if pt_entry & FLAG_PRESENT == 0 {
            return None;
        }
        Some(LeafInfo {
            physical: (pt_entry & ADDR_MASK) | (virtual_address & (PAGE_SIZE - 1)),
            permissions: pt_entry & (FLAG_WRITABLE | FLAG_NX),
            huge: false,
        })
    }

    /// Walk the page tables and return the physical address mapped at
    /// `virtual_address`, if any.
    pub fn translate(&self, virtual_address: u64) -> Option<u64> {
        self.leaf_info(virtual_address).map(|info| info.physical)
    }

    /// Remove a 4 KiB mapping and return the physical frame it used.
    pub fn unmap_4k(&mut self, virtual_address: u64) -> Result<Option<u64>, &'static str> {
        if !is_canonical(virtual_address) {
            return Err("non-canonical");
        }
        if !virtual_address.is_multiple_of(PAGE_SIZE) {
            return Err("unaligned-virt");
        }
        let pml4_entry = self.read_table_entry(self.pml4, pml4_index(virtual_address))?;
        if pml4_entry & FLAG_PRESENT == 0 {
            return Ok(None);
        }
        if pml4_entry & FLAG_HUGE != 0 {
            return Err("unexpected-huge-page");
        }
        let pdpt_entry =
            self.read_table_entry(pml4_entry & ADDR_MASK, pdpt_index(virtual_address))?;
        if pdpt_entry & FLAG_PRESENT == 0 {
            return Ok(None);
        }
        if pdpt_entry & FLAG_HUGE != 0 {
            return Err("huge-mapping");
        }
        let pd_entry = self.read_table_entry(pdpt_entry & ADDR_MASK, pd_index(virtual_address))?;
        if pd_entry & FLAG_PRESENT == 0 {
            return Ok(None);
        }
        if pd_entry & FLAG_HUGE != 0 {
            return Err("huge-mapping");
        }
        let pt = pd_entry & ADDR_MASK;
        let slot = pt_index(virtual_address);
        let pt_entry = self.read_table_entry(pt, slot)?;
        if pt_entry & FLAG_PRESENT == 0 {
            return Ok(None);
        }
        self.write_table_entry(pt, slot, 0)?;
        self.mapped_4k -= 1;
        Ok(Some(pt_entry & ADDR_MASK))
    }

    /// Find a free high-half PML4 slot and return a canonical test address
    /// inside it. Slots used by the HHDM or kernel are skipped.
    pub fn free_high_virtual_address(&self) -> Option<u64> {
        for index in 256..511usize {
            let entry = self.read_table_entry(self.pml4, index).ok()?;
            if entry & FLAG_PRESENT == 0 {
                return Some((0xffffu64 << 48) | ((index as u64) << 39));
            }
        }
        None
    }

    /// Switch CR3 to this page table hierarchy.
    pub fn activate(&self) {
        // SAFETY: The PML4 is a fully initialized physical frame, and all
        // code, stack, HHDM, and data needed after the switch are mapped in
        // the new hierarchy. The instruction does not touch the stack.
        unsafe {
            core::arch::asm!(
                "mov cr3, {}",
                in(reg) self.pml4,
                options(nostack, preserves_flags)
            );
        }
    }

    /// Reload CR3 to flush non-global TLB entries after changing mappings.
    pub fn flush_tlb(&self) {
        self.activate();
    }

    /// Current CR3 value.
    pub fn current_cr3() -> u64 {
        let value: u64;
        // SAFETY: Reading CR3 is allowed in ring 0 and does not touch memory
        // or the stack.
        unsafe {
            core::arch::asm!(
                "mov {}, cr3",
                out(reg) value,
                options(nostack, preserves_flags)
            );
        }
        value
    }

    /// Physical address of the PML4 frame.
    pub fn pml4(&self) -> u64 {
        self.pml4
    }

    /// Number of 2 MiB leaf mappings created.
    pub fn mapped_2m(&self) -> u64 {
        self.mapped_2m
    }

    /// Number of 4 KiB leaf mappings currently present.
    pub fn mapped_4k(&self) -> u64 {
        self.mapped_4k
    }
}

struct KernelMemory {
    allocator: PhysAllocator,
    tables: PageTables,
}

static KERNEL_MEMORY: SpinLock<Option<KernelMemory>> = SpinLock::new(None);

/// Move the boot physical allocator and the active page tables into global
/// state so later subsystems can reserve virtual space and map pages.
pub fn install_memory(allocator: PhysAllocator, tables: PageTables) {
    *KERNEL_MEMORY.lock() = Some(KernelMemory { allocator, tables });
}

/// Reserve one unused high-half PML4 slot and return its base address.
pub fn reserve_high_region() -> Result<u64, &'static str> {
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    memory
        .tables
        .free_high_virtual_address()
        .ok_or("no-free-pml4-slot")
}

/// Allocate one physical frame and map it at `virtual_address` as a writable,
/// non-executable 4 KiB page. Flushes the TLB on success and frees the frame
/// when the mapping fails.
pub fn map_kernel_page(virtual_address: u64) -> Result<u64, &'static str> {
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    let frame = memory.allocator.alloc()?;
    if let Err(reason) = memory.tables.map_4k(
        &mut memory.allocator,
        virtual_address,
        frame,
        FLAGS_READ_WRITE_NX,
    ) {
        // SAFETY: `frame` was just allocated and `map_4k` did not install it.
        unsafe {
            memory.allocator.free(frame)?;
        }
        return Err(reason);
    }
    memory.tables.flush_tlb();
    Ok(frame)
}

/// Free and total physical frame counts.
pub fn frame_stats() -> Option<(u64, u64)> {
    let guard = KERNEL_MEMORY.lock();
    guard.as_ref().map(|memory| {
        (
            memory.allocator.free_frames(),
            memory.allocator.total_frames(),
        )
    })
}

/// Find a 2 MiB-aligned physical address inside an HHDM-mapped memory-map
/// region. Returns the HHDM virtual address and matching physical address.
pub fn find_hhdm_2m_probe(map: &MemoryMapTable, hhdm: u64) -> Option<(u64, u64)> {
    for index in 0..map.len() {
        let entry = map.get(index).ok()?;
        let should_map = matches!(
            entry.entry_type,
            limine::MEMMAP_USABLE
                | limine::MEMMAP_BOOTLOADER_RECLAIMABLE
                | limine::MEMMAP_EXECUTABLE_AND_MODULES
                | limine::MEMMAP_FRAMEBUFFER
        );
        if !should_map || entry.length == 0 {
            continue;
        }
        let raw_end = entry.base.checked_add(entry.length)?;
        let start = align_up(entry.base, PAGE_SIZE_2M).ok()?;
        let end = align_down(raw_end, PAGE_SIZE_2M);
        if start == 0 || start >= end {
            continue;
        }
        let virtual_address = hhdm.checked_add(start)?;
        if !virtual_address.is_multiple_of(PAGE_SIZE_2M) {
            continue;
        }
        return Some((virtual_address, start));
    }
    None
}
