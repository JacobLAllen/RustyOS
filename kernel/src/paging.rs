//! Four-level x86-64 page tables built from the Limine memory map.
//!
//! The kernel creates a fresh PML4, maps the HHDM-covered memory map regions
//! and the kernel image, then switches CR3. Page-table frames come from the
//! physical allocator and are accessed through the HHDM.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::limine::{self, ExecutableInfo, MemoryMapTable};
use crate::memory::{PhysAllocator, PAGE_SIZE};
use crate::sync::SpinLock;

const PAGE_SIZE_2M: u64 = 2 * 1024 * 1024;
const PAGE_SIZE_1G: u64 = 1024 * 1024 * 1024;

const FLAG_PRESENT: u64 = 1 << 0;
const FLAG_WRITABLE: u64 = 1 << 1;
const FLAG_USER: u64 = 1 << 2;
const FLAG_HUGE: u64 = 1 << 7;
const FLAG_NX: u64 = 1 << 63;

/// Permission flags accepted for a leaf mapping.
/// Read-only executable leaf mapping (kernel text).
pub const FLAGS_READ_EXECUTE: u64 = 0;
/// Read-only non-executable leaf mapping (kernel rodata).
pub const FLAGS_READ_ONLY_NX: u64 = FLAG_NX;
/// Writable, non-executable leaf mapping.
pub const FLAGS_READ_WRITE_NX: u64 = FLAG_WRITABLE | FLAG_NX;
/// User-accessible read-only, executable leaf mapping.
pub const FLAGS_USER_RX: u64 = FLAG_USER;
/// User-accessible read-only, non-executable leaf mapping.
pub const FLAGS_USER_RO_NX: u64 = FLAG_USER | FLAG_NX;
/// User-accessible writable, non-executable leaf mapping.
pub const FLAGS_USER_RW_NX: u64 = FLAG_USER | FLAG_WRITABLE | FLAG_NX;
/// Exclusive upper bound of the canonical lower (user) half.
pub const USER_TOP: u64 = 0x0000_8000_0000_0000;
/// Top of the user stack mapping (exclusive).
pub const USER_STACK_TOP: u64 = 0x0000_7fff_ffff_f000;
/// Number of 4 KiB pages mapped for a user stack.
pub const USER_STACK_PAGES: u64 = 4;
/// Lowest mapped user stack page.
pub const USER_STACK_BASE: u64 = USER_STACK_TOP - USER_STACK_PAGES * PAGE_SIZE;
/// Unmapped guard page directly below the user stack.
pub const USER_STACK_GUARD: u64 = USER_STACK_BASE - PAGE_SIZE;
/// Exclusive upper bound of the lower user image area.
pub const USER_IMAGE_LIMIT: u64 = 0x2000_0000;
/// Exclusive upper bound of the user heap growth area.
pub const USER_HEAP_LIMIT: u64 = 0x3000_0000;
/// First address of the anonymous user mapping area.
pub const USER_MMAP_BASE: u64 = 0x4000_0000;
/// Exclusive upper bound of the anonymous user mapping area.
pub const USER_MMAP_LIMIT: u64 = 0x5000_0000;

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

/// Leaf translation for a user-accessible page.
#[derive(Clone, Copy)]
pub struct UserLeaf {
    pub physical: u64,
    pub writable: bool,
    pub executable: bool,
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

    fn validate_user_flags(flags: u64) -> Result<(), &'static str> {
        if flags & FLAG_USER == 0 {
            return Err("not-user-page");
        }
        if flags & FLAG_WRITABLE != 0 && flags & FLAG_NX == 0 {
            return Err("wx-user-page");
        }
        if flags & !(FLAG_USER | FLAG_WRITABLE | FLAG_NX) != 0 {
            return Err("bad-user-flags");
        }
        Ok(())
    }

    fn check_mapping_arguments(
        virtual_address: u64,
        phys: u64,
        flags: u64,
    ) -> Result<(), &'static str> {
        if !is_canonical(virtual_address) {
            return Err("non-canonical");
        }
        if flags & !(FLAG_WRITABLE | FLAG_NX | FLAG_USER) != 0 {
            return Err("bad-flags");
        }
        if flags & FLAG_WRITABLE != 0 && flags & FLAG_NX == 0 {
            return Err("wx-mapping");
        }
        if flags & FLAG_USER != 0 && virtual_address >= USER_TOP {
            return Err("user-high-address");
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
        user: bool,
    ) -> Result<(u64, bool), &'static str> {
        let entry = self.read_table_entry(table, index)?;
        if entry & FLAG_PRESENT != 0 {
            if entry & FLAG_HUGE != 0 {
                return Err("unexpected-huge-page");
            }
            if user && entry & FLAG_USER == 0 {
                self.write_table_entry(table, index, entry | FLAG_USER)?;
            }
            return Ok((entry & ADDR_MASK, false));
        }
        let next = allocator.alloc()?;
        let user_bit = if user { FLAG_USER } else { 0 };
        self.write_table_entry(table, index, next | FLAG_PRESENT | FLAG_WRITABLE | user_bit)?;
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
        let user = flags & FLAG_USER != 0;
        let (pdpt, made_pdpt) = self.next_table_or_alloc(allocator, self.pml4, pml4_slot, user)?;
        let (pd, made_pd) = match self.next_table_or_alloc(allocator, pdpt, pdpt_slot, user) {
            Ok(result) => result,
            Err(reason) => {
                if made_pdpt {
                    self.drop_table_entry(allocator, self.pml4, pml4_slot);
                }
                return Err(reason);
            }
        };
        let (pt, made_pt) = match self.next_table_or_alloc(allocator, pd, pd_slot, user) {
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
        if flags & FLAG_USER != 0 {
            return Err("user-2m-unsupported");
        }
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
static HHDM_BASE: AtomicU64 = AtomicU64::new(0);
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

/// Move the boot physical allocator and the active page tables into global
/// state so later subsystems can reserve virtual space and map pages.
pub fn install_memory(allocator: PhysAllocator, tables: PageTables) {
    HHDM_BASE.store(allocator.hhdm(), Ordering::Release);
    KERNEL_ROOT.store(tables.pml4(), Ordering::Release);
    *KERNEL_MEMORY.lock() = Some(KernelMemory { allocator, tables });
}

/// HHDM offset cached at memory installation.
pub fn hhdm_base() -> u64 {
    HHDM_BASE.load(Ordering::Acquire)
}

/// Physical address of the kernel PML4.
pub fn kernel_root() -> u64 {
    KERNEL_ROOT.load(Ordering::Acquire)
}

/// Load a PML4 physical frame into CR3. Loading CR3 flushes non-global TLB
/// entries, so mapping changes in a newly loaded table hierarchy are seen.
pub fn switch_cr3(root: u64) -> Result<(), &'static str> {
    if root == 0 || !root.is_multiple_of(PAGE_SIZE) {
        return Err("bad-root");
    }
    if PageTables::current_cr3() == root {
        return Ok(());
    }
    // SAFETY: `root` is a page-aligned PML4 frame prepared by this module or
    // the kernel boot path. The kernel remains mapped in every root.
    unsafe {
        core::arch::asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags));
    }
    Ok(())
}

/// Create an empty user PML4 and copy the kernel's upper-half entries into
/// it, so kernel text, data, the heap, the HHDM, and the framebuffer stay
/// mapped while the lower half is private to the new process.
pub fn create_user_tables() -> Result<u64, &'static str> {
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    let hhdm = memory.allocator.hhdm();
    let root = memory.allocator.alloc()?;
    let source = (hhdm + memory.tables.pml4) as *const u64;
    let destination = (hhdm + root) as *mut u64;
    for index in 256..512 {
        // SAFETY: Both PML4 frames are 4 KiB aligned RAM mapped through the
        // HHDM, and `index` is inside the 512-entry table.
        unsafe {
            let entry = core::ptr::read_volatile(source.add(index));
            core::ptr::write_volatile(destination.add(index), entry);
        }
    }
    Ok(root)
}

/// Allocate one physical frame, map it into user page tables `root` at
/// `virtual_address`, and return the frame. The mapping is flushed when
/// `root` is the active CR3; otherwise the next CR3 load sees it.
pub fn map_user_page(root: u64, virtual_address: u64, flags: u64) -> Result<u64, &'static str> {
    if root == 0 || !root.is_multiple_of(PAGE_SIZE) {
        return Err("bad-root");
    }
    PageTables::validate_user_flags(flags)?;
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    let hhdm = memory.allocator.hhdm();
    let frame = memory.allocator.alloc()?;
    let mut tables = PageTables {
        hhdm,
        pml4: root,
        mapped_2m: 0,
        mapped_4k: 0,
    };
    if let Err(reason) = tables.map_4k(&mut memory.allocator, virtual_address, frame, flags) {
        // SAFETY: `frame` was just allocated and `map_4k` failed before
        // installing it in a leaf entry.
        unsafe {
            memory.allocator.free(frame)?;
        }
        return Err(reason);
    }
    if PageTables::current_cr3() == root {
        tables.flush_tlb();
    }
    Ok(frame)
}

/// Check that every page in a user range is mapped and, when `write` is
/// true, writable. The range must stay in the lower half.
fn validate_user_range(
    root: u64,
    address: u64,
    length: u64,
    write: bool,
) -> Result<(), &'static str> {
    if length == 0 {
        return Ok(());
    }
    let end = address.checked_add(length).ok_or("bad-user-range")?;
    if address >= USER_TOP || end > USER_TOP {
        return Err("bad-user-range");
    }
    let first_page = align_down(address, PAGE_SIZE);
    let last_page = align_down(end - 1, PAGE_SIZE);
    let mut page = first_page;
    loop {
        let leaf = user_leaf_info(root, page).ok_or("not-mapped")?;
        if write && !leaf.writable {
            return Err("not-writable");
        }
        if page == last_page {
            break;
        }
        page += PAGE_SIZE;
    }
    Ok(())
}

/// True when all pages of a user range are mapped and writable.
pub fn validate_user_write(root: u64, address: u64, length: u64) -> Result<(), &'static str> {
    validate_user_range(root, address, length, true)
}

/// Free and clear every mapped page in a user virtual range. Unmapped pages
/// in the range are skipped. Returns the number of leaf frames freed.
pub fn unmap_user_range(root: u64, start: u64, length: u64) -> Result<u64, &'static str> {
    if root == 0 || !root.is_multiple_of(PAGE_SIZE) {
        return Err("bad-root");
    }
    if root == kernel_root() && root != 0 {
        return Err("kernel-root");
    }
    if !start.is_multiple_of(PAGE_SIZE) || length == 0 || !length.is_multiple_of(PAGE_SIZE) {
        return Err("bad-user-range");
    }
    let end = start.checked_add(length).ok_or("bad-user-range")?;
    if start >= USER_TOP || end > USER_TOP {
        return Err("bad-user-range");
    }
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    let hhdm = memory.allocator.hhdm();
    let mut tables = PageTables {
        hhdm,
        pml4: root,
        mapped_2m: 0,
        mapped_4k: 0,
    };
    let mut freed = 0u64;
    let mut page = start;
    while page < end {
        if user_leaf_info(root, page).is_some() {
            let physical = tables.unmap_4k(page)?.ok_or("not-mapped")?;
            // SAFETY: The leaf frame belonged to this user address space and
            // was removed from its page table before it is returned.
            unsafe {
                memory.allocator.free(physical)?;
            }
            freed += 1;
        }
        page += PAGE_SIZE;
    }
    if freed > 0 && PageTables::current_cr3() == root {
        tables.flush_tlb();
    }
    Ok(freed)
}

fn user_leaf_slot(
    tables: &PageTables,
    root: u64,
    virtual_address: u64,
) -> Result<(u64, usize), &'static str> {
    if !is_canonical(virtual_address) || virtual_address >= USER_TOP {
        return Err("not-mapped");
    }
    let pml4_entry = tables.read_table_entry(root, pml4_index(virtual_address))?;
    if pml4_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER)
        || pml4_entry & FLAG_HUGE != 0
    {
        return Err("not-mapped");
    }
    let pdpt_entry =
        tables.read_table_entry(pml4_entry & ADDR_MASK, pdpt_index(virtual_address))?;
    if pdpt_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER)
        || pdpt_entry & FLAG_HUGE != 0
    {
        return Err("not-mapped");
    }
    let pd_entry = tables.read_table_entry(pdpt_entry & ADDR_MASK, pd_index(virtual_address))?;
    if pd_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER)
        || pd_entry & FLAG_HUGE != 0
    {
        return Err("not-mapped");
    }
    let pt = pd_entry & ADDR_MASK;
    let slot = pt_index(virtual_address);
    let leaf = tables.read_table_entry(pt, slot)?;
    if leaf & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER) {
        return Err("not-mapped");
    }
    Ok((pt, slot))
}

/// Change the permissions of a mapped user range without moving its frames.
/// Every page must already be user-mapped; writable executable mappings are
/// rejected and leave the old permissions unchanged.
pub fn protect_user_range(
    root: u64,
    start: u64,
    length: u64,
    flags: u64,
) -> Result<(), &'static str> {
    if root == 0 || !root.is_multiple_of(PAGE_SIZE) {
        return Err("bad-root");
    }
    if root == kernel_root() && root != 0 {
        return Err("kernel-root");
    }
    PageTables::validate_user_flags(flags)?;
    if !start.is_multiple_of(PAGE_SIZE) || length == 0 || !length.is_multiple_of(PAGE_SIZE) {
        return Err("bad-user-range");
    }
    let end = start.checked_add(length).ok_or("bad-user-range")?;
    if start >= USER_TOP || end > USER_TOP {
        return Err("bad-user-range");
    }
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    let hhdm = memory.allocator.hhdm();
    let tables = PageTables {
        hhdm,
        pml4: root,
        mapped_2m: 0,
        mapped_4k: 0,
    };
    let mut page = start;
    while page < end {
        user_leaf_slot(&tables, root, page)?;
        page += PAGE_SIZE;
    }
    page = start;
    while page < end {
        let (pt, slot) = user_leaf_slot(&tables, root, page)?;
        let old = tables.read_table_entry(pt, slot)?;
        let new_leaf =
            (old & ADDR_MASK) | (flags & (FLAG_WRITABLE | FLAG_NX | FLAG_USER)) | FLAG_PRESENT;
        tables.write_table_entry(pt, slot, new_leaf)?;
        page += PAGE_SIZE;
    }
    if PageTables::current_cr3() == root {
        tables.flush_tlb();
    }
    Ok(())
}

/// Copy bytes from a kernel slice into a user address in `root`. Every page
/// is checked for a present, writable user mapping first; nothing is written
/// if any page is not writable.
pub fn copy_to_user(root: u64, destination: u64, source: &[u8]) -> Result<(), &'static str> {
    validate_user_write(root, destination, source.len() as u64)?;
    if source.is_empty() {
        return Ok(());
    }
    let hhdm = hhdm_base();
    if hhdm == 0 {
        return Err("no-hhdm");
    }
    let mut offset = 0usize;
    while offset < source.len() {
        let address = destination + offset as u64;
        let page = address & !(PAGE_SIZE - 1);
        let leaf = user_leaf_info(root, page).ok_or("not-mapped")?;
        let page_offset = (address & (PAGE_SIZE - 1)) as usize;
        let chunk = (source.len() - offset).min((PAGE_SIZE as usize) - page_offset);
        let bytes = (hhdm + leaf.physical + page_offset as u64) as *mut u8;
        // SAFETY: `leaf.physical + page_offset` is a mapped writable user
        // address returned by a successful page-table walk, and `chunk` stays
        // inside the page.
        unsafe {
            core::ptr::copy_nonoverlapping(source.as_ptr().add(offset), bytes, chunk);
        }
        offset += chunk;
    }
    Ok(())
}

/// Free every user page, page-table frame, and the PML4 frame of an inactive
/// user address space. Returns the number of frames returned to the allocator.
pub fn destroy_user_tables(root: u64) -> Result<u64, &'static str> {
    if root == 0 || !root.is_multiple_of(PAGE_SIZE) {
        return Err("bad-root");
    }
    if root == kernel_root() {
        return Err("kernel-root");
    }
    if PageTables::current_cr3() == root {
        return Err("root-active");
    }
    let mut guard = KERNEL_MEMORY.lock();
    let memory = guard.as_mut().ok_or("memory-not-installed")?;
    let hhdm = memory.allocator.hhdm();
    let tables = PageTables {
        hhdm,
        pml4: root,
        mapped_2m: 0,
        mapped_4k: 0,
    };
    let mut freed = 0u64;
    for pml4_slot in 0..256 {
        let pml4_entry = tables.read_table_entry(root, pml4_slot)?;
        if pml4_entry & FLAG_PRESENT == 0 {
            continue;
        }
        if pml4_entry & FLAG_HUGE != 0 {
            return Err("huge-user-entry");
        }
        let pdpt = pml4_entry & ADDR_MASK;
        for pdpt_slot in 0..512 {
            let pdpt_entry = tables.read_table_entry(pdpt, pdpt_slot)?;
            if pdpt_entry & FLAG_PRESENT == 0 {
                continue;
            }
            if pdpt_entry & FLAG_HUGE != 0 {
                return Err("huge-user-entry");
            }
            let pd = pdpt_entry & ADDR_MASK;
            for pd_slot in 0..512 {
                let pd_entry = tables.read_table_entry(pd, pd_slot)?;
                if pd_entry & FLAG_PRESENT == 0 {
                    continue;
                }
                if pd_entry & FLAG_HUGE != 0 {
                    return Err("huge-user-entry");
                }
                let pt = pd_entry & ADDR_MASK;
                for pt_slot in 0..512 {
                    let pt_entry = tables.read_table_entry(pt, pt_slot)?;
                    if pt_entry & FLAG_PRESENT != 0 {
                        // SAFETY: This leaf frame was allocated by
                        // `map_user_page` for this user root and is not freed
                        // anywhere else.
                        unsafe {
                            memory.allocator.free(pt_entry & ADDR_MASK)?;
                        }
                        freed += 1;
                    }
                }
                // SAFETY: `pt` is a page-table frame allocated for this
                // address space, and all its leaves are handled above.
                unsafe {
                    memory.allocator.free(pt)?;
                }
                freed += 1;
            }
            // SAFETY: `pd` is a page-table frame allocated for this address
            // space, and all its children are handled above.
            unsafe {
                memory.allocator.free(pd)?;
            }
            freed += 1;
        }
        // SAFETY: `pdpt` is a page-table frame allocated for this address
        // space, and all its children are handled above.
        unsafe {
            memory.allocator.free(pdpt)?;
        }
        freed += 1;
    }
    // SAFETY: `root` is the PML4 frame allocated by `create_user_tables` for
    // this address space and is inactive and empty of live lower entries.
    unsafe {
        memory.allocator.free(root)?;
    }
    freed += 1;
    Ok(freed)
}

/// Walk the user half of `root` and return the leaf only if the mapping is
/// present and user-accessible at every level.
pub fn user_leaf_info(root: u64, virtual_address: u64) -> Option<UserLeaf> {
    if root == 0 || !root.is_multiple_of(PAGE_SIZE) {
        return None;
    }
    if !is_canonical(virtual_address) || virtual_address >= USER_TOP {
        return None;
    }
    let hhdm = HHDM_BASE.load(Ordering::Acquire);
    if hhdm == 0 {
        return None;
    }
    let read = |table: u64, index: usize| -> Option<u64> {
        // SAFETY: `table` is a frame referenced by this page-table walk and
        // `index` is within its 512 entries.
        Some(unsafe { core::ptr::read_volatile(((hhdm + table) as *const u64).add(index)) })
    };
    let pml4_entry = read(root, pml4_index(virtual_address))?;
    if pml4_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER)
        || pml4_entry & FLAG_HUGE != 0
    {
        return None;
    }
    let pdpt_entry = read(pml4_entry & ADDR_MASK, pdpt_index(virtual_address))?;
    if pdpt_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER)
        || pdpt_entry & FLAG_HUGE != 0
    {
        return None;
    }
    let pd_entry = read(pdpt_entry & ADDR_MASK, pd_index(virtual_address))?;
    if pd_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER)
        || pd_entry & FLAG_HUGE != 0
    {
        return None;
    }
    let pt_entry = read(pd_entry & ADDR_MASK, pt_index(virtual_address))?;
    if pt_entry & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER) {
        return None;
    }
    Some(UserLeaf {
        physical: (pt_entry & ADDR_MASK) | (virtual_address & (PAGE_SIZE - 1)),
        writable: pt_entry & FLAG_WRITABLE != 0,
        executable: pt_entry & FLAG_NX == 0,
    })
}

/// Copy bytes from a user address in `root` into a kernel buffer. Every page
/// is checked for a present, user-accessible mapping; the copy reads through
/// the HHDM and never dereferences the user address directly.
pub fn copy_from_user(root: u64, source: u64, destination: &mut [u8]) -> Result<(), &'static str> {
    if destination.is_empty() {
        return Ok(());
    }
    let end = source
        .checked_add(destination.len() as u64)
        .ok_or("bad-user-range")?;
    if source >= USER_TOP || end > USER_TOP {
        return Err("bad-user-range");
    }
    let hhdm = hhdm_base();
    if hhdm == 0 {
        return Err("no-hhdm");
    }
    let mut offset = 0usize;
    while offset < destination.len() {
        let address = source + offset as u64;
        let page = address & !(PAGE_SIZE - 1);
        let leaf = user_leaf_info(root, page).ok_or("not-mapped")?;
        let page_offset = (address & (PAGE_SIZE - 1)) as usize;
        let chunk = (destination.len() - offset).min((PAGE_SIZE as usize) - page_offset);
        let bytes = (hhdm + leaf.physical + page_offset as u64) as *const u8;
        // SAFETY: `leaf.physical + page_offset` is a mapped physical address
        // returned by a successful user page-table walk, and `chunk` stays
        // inside the page.
        unsafe {
            core::ptr::copy_nonoverlapping(bytes, destination.as_mut_ptr().add(offset), chunk);
        }
        offset += chunk;
    }
    Ok(())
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
