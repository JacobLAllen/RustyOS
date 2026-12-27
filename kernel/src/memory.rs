//! Physical frame allocator built from the Limine memory map.
//!
//! Usable RAM frames are linked into an intrusive free list through the
//! higher-half direct map (HHDM). Frame 0 stays reserved so a freed-list
//! pointer is never null. Every allocated frame is zeroed before it is
//! returned.

use crate::limine::{self, MemoryMapTable};

/// Architectural page size used by the frame allocator.
pub const PAGE_SIZE: u64 = 4096;

/// Physical frame allocator with a singly linked free list.
pub struct PhysAllocator {
    hhdm: u64,
    head: u64,
    total_frames: u64,
    free_frames: u64,
}

impl PhysAllocator {
    /// Build the free list from all page-aligned usable memory map entries.
    pub fn init(hhdm: u64, map: &MemoryMapTable) -> Result<Self, &'static str> {
        if hhdm == 0 {
            return Err("no-hhdm");
        }
        let mut allocator = Self {
            hhdm,
            head: 0,
            total_frames: 0,
            free_frames: 0,
        };
        for index in 0..map.len() {
            let entry = map.get(index)?;
            if entry.entry_type != limine::MEMMAP_USABLE || entry.length == 0 {
                continue;
            }
            if !entry.base.is_multiple_of(PAGE_SIZE) || !entry.length.is_multiple_of(PAGE_SIZE) {
                return Err("unaligned-usable");
            }
            let end = entry
                .base
                .checked_add(entry.length)
                .ok_or("range-overflow")?;
            let mut frame = entry.base;
            while frame < end {
                // Keep frame 0 reserved: it doubles as the free-list sentinel
                // and prevents handing out a null physical address.
                if frame != 0 {
                    allocator.push_free(frame)?;
                }
                frame = frame.checked_add(PAGE_SIZE).ok_or("range-overflow")?;
            }
        }
        if allocator.free_frames == 0 {
            return Err("no-frames");
        }
        Ok(allocator)
    }

    fn frame_ptr(&self, frame: u64) -> Result<*mut u8, &'static str> {
        let address = self.hhdm.checked_add(frame).ok_or("hhdm-overflow")?;
        Ok(address as *mut u8)
    }

    fn push_free(&mut self, frame: u64) -> Result<(), &'static str> {
        let pointer = self.frame_ptr(frame)? as *mut u64;
        // SAFETY: `frame` is usable RAM mapped through the HHDM, is 4 KiB
        // aligned, and is not currently allocated. Storing the next pointer
        // at its start is valid and 8-byte aligned.
        unsafe {
            core::ptr::write_volatile(pointer, self.head);
        }
        self.head = frame;
        self.total_frames += 1;
        self.free_frames += 1;
        Ok(())
    }

    /// Allocate one zeroed physical frame.
    pub fn alloc(&mut self) -> Result<u64, &'static str> {
        if self.head == 0 {
            return Err("out-of-frames");
        }
        let frame = self.head;
        let pointer = self.frame_ptr(frame)? as *const u64;
        // SAFETY: The head frame was placed on the free list by `push_free`
        // or `free`, which stored the next frame number at this address.
        let next = unsafe { core::ptr::read_volatile(pointer) };
        self.head = next;
        self.free_frames -= 1;
        self.zero_frame(frame)?;
        Ok(frame)
    }

    /// Return a physical frame to the free list.
    ///
    /// # Safety
    ///
    /// `frame` must be a frame currently allocated from this allocator and
    /// must not have been freed already. Freeing any other frame, or freeing
    /// the same frame twice, corrupts the free list. Frame 0 and unaligned
    /// addresses are still rejected before touching memory.
    pub unsafe fn free(&mut self, frame: u64) -> Result<(), &'static str> {
        if frame == 0 || !frame.is_multiple_of(PAGE_SIZE) {
            return Err("invalid-frame");
        }
        let pointer = self.frame_ptr(frame)? as *mut u64;
        // SAFETY: By the caller contract, `frame` is a live allocation from
        // this allocator, so its HHDM address is valid writable RAM and is
        // not currently on the free list.
        unsafe {
            core::ptr::write_volatile(pointer, self.head);
        }
        self.head = frame;
        self.free_frames = self
            .free_frames
            .checked_add(1)
            .ok_or("frame-count-overflow")?;
        Ok(())
    }

    fn zero_frame(&self, frame: u64) -> Result<(), &'static str> {
        let pointer = self.frame_ptr(frame)? as *mut u64;
        for index in 0..(PAGE_SIZE / 8) as usize {
            // SAFETY: `frame` is 4 KiB aligned mapped RAM; writing all
            // 512 aligned u64 words covers the frame exactly.
            unsafe {
                core::ptr::write_volatile(pointer.add(index), 0);
            }
        }
        Ok(())
    }

    /// Write one aligned 64-bit value through the HHDM.
    pub fn write_phys_u64(&self, phys: u64, value: u64) -> Result<(), &'static str> {
        if !phys.is_multiple_of(8) {
            return Err("unaligned-phys");
        }
        let pointer = self.frame_ptr(phys)? as *mut u64;
        // SAFETY: `phys` is mapped RAM and 8-byte aligned.
        unsafe {
            core::ptr::write_volatile(pointer, value);
        }
        Ok(())
    }

    /// Read one aligned 64-bit value through the HHDM.
    pub fn read_phys_u64(&self, phys: u64) -> Result<u64, &'static str> {
        if !phys.is_multiple_of(8) {
            return Err("unaligned-phys");
        }
        let pointer = self.frame_ptr(phys)? as *const u64;
        // SAFETY: `phys` is mapped RAM and 8-byte aligned.
        Ok(unsafe { core::ptr::read_volatile(pointer) })
    }

    /// HHDM offset owned by this allocator.
    pub fn hhdm(&self) -> u64 {
        self.hhdm
    }

    /// Total allocatable frames found at initialization.
    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    /// Frames currently on the free list.
    pub fn free_frames(&self) -> u64 {
        self.free_frames
    }
}
