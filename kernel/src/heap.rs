//! Page-backed kernel heap and the Rust global allocator.
//!
//! The heap reserves one free high-half PML4 slot and maps 4 KiB pages there
//! on demand. Each page comes from the boot physical frame allocator and is
//! mapped writable non-executable. Blocks carry a header with boundary tags,
//! and free blocks live in one address-ordered doubly linked free list. That
//! lets `alloc`, `dealloc`, and `realloc` reuse freed memory, honor
//! alignments up to one page, split blocks, and merge adjacent free blocks.
//!
//! Every allocation has a small prefix just before the returned pointer with
//! the block header address and a magic value, so `dealloc` can validate the
//! pointer and layout before it touches the free list.

use core::alloc::{GlobalAlloc, Layout};
use core::mem::size_of;
use core::ptr;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::paging;
use crate::sync::SpinLock;

const HEAP_PAGE_SIZE: usize = 4096;
const ALIGN_STEP: usize = 16;
const PREFIX_SIZE: usize = 16;
const PREFIX_MAGIC: usize = 0x5052_4546_4958_4d41; // "PREFIXMA"
const BLOCK_MAGIC: u32 = 0x4b48_4c42; // "KHLB"
const STATE_FREE: u32 = 0x4652_4545; // "FREE"
const STATE_USED: u32 = 0x5553_4544; // "USED"
const MAX_ALIGN: usize = HEAP_PAGE_SIZE;
/// Largest single allocation request the heap accepts.
const MAX_ALLOCATION: usize = 4 * 1024 * 1024;
/// Upper bound on mapped heap pages (4 MiB), so a runaway request cannot
/// consume all physical memory one page at a time.
const MAX_HEAP_PAGES: u64 = 1024;

#[repr(C, align(16))]
struct BlockHeader {
    size: usize,
    prev_size: usize,
    prev_free: usize,
    next_free: usize,
    state: u32,
    magic: u32,
}

const HEADER_SIZE: usize = size_of::<BlockHeader>();
const MIN_BLOCK_SIZE: usize = HEADER_SIZE + PREFIX_SIZE + ALIGN_STEP;
const _: () = assert!(HEADER_SIZE == 48);
const _: () = assert!(MIN_BLOCK_SIZE == 5 * ALIGN_STEP);

struct HeapState {
    initialized: bool,
    base: usize,
    size: usize,
    tail: usize,
    first_free: usize,
    pages: u64,
    peak_pages: u64,
    grows: u64,
    allocs: u64,
    frees: u64,
    failed: u64,
    invalid_frees: u64,
    live_allocs: u64,
    live_bytes: u64,
}

impl HeapState {
    const fn new() -> Self {
        Self {
            initialized: false,
            base: 0,
            size: 0,
            tail: 0,
            first_free: 0,
            pages: 0,
            peak_pages: 0,
            grows: 0,
            allocs: 0,
            frees: 0,
            failed: 0,
            invalid_frees: 0,
            live_allocs: 0,
            live_bytes: 0,
        }
    }

    fn end(&self) -> usize {
        self.base + self.size
    }
}

static HEAP: SpinLock<HeapState> = SpinLock::new(HeapState::new());

/// Geometry of a freshly initialized heap.
pub struct HeapInfo {
    pub base: u64,
    pub pages: u64,
    pub capacity: u64,
}

/// Snapshot of heap counters and geometry.
#[derive(Clone, Copy)]
pub struct HeapStats {
    pub pages: u64,
    pub peak_pages: u64,
    pub grows: u64,
    pub allocs: u64,
    pub frees: u64,
    pub failed: u64,
    pub invalid_frees: u64,
    pub live_allocs: u64,
    pub live_bytes: u64,
}

/// Current heap counters and geometry.
pub fn stats() -> HeapStats {
    let heap = HEAP.lock();
    HeapStats {
        pages: heap.pages,
        peak_pages: heap.peak_pages,
        grows: heap.grows,
        allocs: heap.allocs,
        frees: heap.frees,
        failed: heap.failed,
        invalid_frees: heap.invalid_frees,
        live_allocs: heap.live_allocs,
        live_bytes: heap.live_bytes,
    }
}

fn align_up(value: usize, align: usize) -> usize {
    (value + (align - 1)) & !(align - 1)
}

// Block header readers. Callers only pass addresses of mapped, 16-aligned
// block headers inside the heap region.

fn header_size(address: usize) -> usize {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe { (*(address as *const BlockHeader)).size }
}

fn header_prev_size(address: usize) -> usize {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe { (*(address as *const BlockHeader)).prev_size }
}

fn header_state(address: usize) -> u32 {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe { (*(address as *const BlockHeader)).state }
}

fn header_magic(address: usize) -> u32 {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe { (*(address as *const BlockHeader)).magic }
}

fn prev_free(address: usize) -> usize {
    // SAFETY: The caller guarantees `address` is a valid free block header.
    unsafe { (*(address as *const BlockHeader)).prev_free }
}

fn next_free(address: usize) -> usize {
    // SAFETY: The caller guarantees `address` is a valid free block header.
    unsafe { (*(address as *const BlockHeader)).next_free }
}

fn set_header_size(address: usize, size: usize) {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe {
        (*(address as *mut BlockHeader)).size = size;
    }
}

fn set_prev_size(address: usize, size: usize) {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe {
        (*(address as *mut BlockHeader)).prev_size = size;
    }
}

fn set_free_links(address: usize, previous: usize, next: usize) {
    // SAFETY: The caller guarantees `address` is a valid block header.
    unsafe {
        (*(address as *mut BlockHeader)).prev_free = previous;
        (*(address as *mut BlockHeader)).next_free = next;
    }
}

fn init_header(address: usize, size: usize, prev_size: usize, state: u32) {
    // SAFETY: The caller guarantees `address` is a mapped, 16-aligned block
    // header address with room for the full header inside the heap.
    unsafe {
        ptr::write(
            address as *mut BlockHeader,
            BlockHeader {
                size,
                prev_size,
                prev_free: 0,
                next_free: 0,
                state,
                magic: BLOCK_MAGIC,
            },
        );
    }
}

fn insert_free(heap: &mut HeapState, address: usize) {
    let mut previous = 0usize;
    let mut current = heap.first_free;
    while current != 0 && current < address {
        previous = current;
        current = next_free(current);
    }
    set_free_links(address, previous, current);
    if previous == 0 {
        heap.first_free = address;
    } else {
        let previous_previous = prev_free(previous);
        set_free_links(previous, previous_previous, address);
    }
    if current != 0 {
        set_free_links(current, address, next_free(current));
    }
}

fn remove_free(heap: &mut HeapState, address: usize) {
    let previous = prev_free(address);
    let next = next_free(address);
    if previous == 0 {
        heap.first_free = next;
    } else {
        set_free_links(previous, prev_free(previous), next);
    }
    if next != 0 {
        set_free_links(next, previous, next_free(next));
    }
    set_free_links(address, 0, 0);
}

fn find_fit(heap: &HeapState, needed: usize) -> usize {
    let mut current = heap.first_free;
    while current != 0 {
        if header_magic(current) == BLOCK_MAGIC && header_size(current) >= needed {
            return current;
        }
        current = next_free(current);
    }
    0
}

/// Round a layout up to a block size that fits the header, the pointer
/// prefix, alignment padding, and the payload. Returns `None` for layouts the
/// heap cannot serve.
fn block_size_for(layout: Layout) -> Option<usize> {
    let align = layout.align();
    let size = layout.size();
    if !align.is_power_of_two() || align > MAX_ALIGN || size == 0 || size > MAX_ALLOCATION {
        return None;
    }
    let effective_align = align.max(ALIGN_STEP);
    let total = HEADER_SIZE
        .checked_add(PREFIX_SIZE)?
        .checked_add(effective_align - 1)?
        .checked_add(size)?;
    let rounded = total.checked_add(ALIGN_STEP - 1)? & !(ALIGN_STEP - 1);
    if rounded > MAX_ALLOCATION {
        return None;
    }
    Some(rounded.max(MIN_BLOCK_SIZE))
}

fn valid_block_address(heap: &HeapState, address: usize) -> bool {
    address >= heap.base
        && address
            .checked_add(HEADER_SIZE)
            .is_some_and(|end| end <= heap.end())
        && (address - heap.base).is_multiple_of(ALIGN_STEP)
}

fn grow(heap: &mut HeapState) -> Result<(), &'static str> {
    if !heap.initialized {
        return Err("heap-not-initialized");
    }
    if heap.pages >= MAX_HEAP_PAGES {
        return Err("heap-limit");
    }
    let new_address = heap.base.checked_add(heap.size).ok_or("heap-overflow")?;
    paging::map_kernel_page(new_address as u64)?;
    heap.size = heap
        .size
        .checked_add(HEAP_PAGE_SIZE)
        .ok_or("heap-overflow")?;
    heap.pages += 1;
    if heap.pages > heap.peak_pages {
        heap.peak_pages = heap.pages;
    }
    heap.grows += 1;
    if heap.tail == 0 {
        init_header(new_address, HEAP_PAGE_SIZE, 0, STATE_FREE);
        heap.tail = new_address;
        insert_free(heap, new_address);
    } else {
        let tail = heap.tail;
        if header_magic(tail) == BLOCK_MAGIC && header_state(tail) == STATE_FREE {
            set_header_size(tail, header_size(tail) + HEAP_PAGE_SIZE);
        } else {
            init_header(new_address, HEAP_PAGE_SIZE, header_size(tail), STATE_FREE);
            heap.tail = new_address;
            insert_free(heap, new_address);
        }
    }
    Ok(())
}

/// Reserve a high-half heap region and map its first page.
pub fn init() -> Result<HeapInfo, &'static str> {
    let mut heap = HEAP.lock();
    if heap.initialized {
        return Err("already-initialized");
    }
    let base = paging::reserve_high_region()?;
    *heap = HeapState {
        initialized: true,
        base: base as usize,
        ..HeapState::new()
    };
    if let Err(reason) = grow(&mut heap) {
        *heap = HeapState::new();
        return Err(reason);
    }
    Ok(HeapInfo {
        base: heap.base as u64,
        pages: heap.pages,
        capacity: heap.size as u64,
    })
}

fn allocate(heap: &mut HeapState, layout: Layout) -> *mut u8 {
    if !heap.initialized {
        return ptr::null_mut();
    }
    let Some(needed) = block_size_for(layout) else {
        heap.failed += 1;
        return ptr::null_mut();
    };
    let mut block = find_fit(heap, needed);
    while block == 0 {
        if grow(heap).is_err() {
            heap.failed += 1;
            return ptr::null_mut();
        }
        block = find_fit(heap, needed);
    }
    let block_size = header_size(block);
    let previous_size = header_prev_size(block);
    let end = heap.end();
    remove_free(heap, block);
    let allocated_size = if block_size - needed >= MIN_BLOCK_SIZE {
        let rest = block + needed;
        let rest_size = block_size - needed;
        init_header(block, needed, previous_size, STATE_USED);
        init_header(rest, rest_size, needed, STATE_FREE);
        let after = rest + rest_size;
        if after < end {
            set_prev_size(after, rest_size);
        } else {
            heap.tail = rest;
        }
        insert_free(heap, rest);
        needed
    } else {
        init_header(block, block_size, previous_size, STATE_USED);
        block_size
    };
    let effective_align = layout.align().max(ALIGN_STEP);
    let payload = align_up(block + HEADER_SIZE + PREFIX_SIZE, effective_align);
    debug_assert!(payload >= block + HEADER_SIZE + PREFIX_SIZE);
    debug_assert!(payload + layout.size() <= block + allocated_size);
    // SAFETY: The prefix slot sits between the block header and the payload,
    // is 16-aligned, and is inside the allocated block.
    unsafe {
        let prefix = (payload - PREFIX_SIZE) as *mut usize;
        ptr::write(prefix, block);
        ptr::write(prefix.add(1), PREFIX_MAGIC);
    }
    heap.allocs += 1;
    heap.live_allocs += 1;
    heap.live_bytes += layout.size() as u64;
    payload as *mut u8
}

fn release(heap: &mut HeapState, pointer: *mut u8, layout: Layout) {
    let payload = pointer as usize;
    if payload == 0 || !heap.initialized {
        return;
    }
    let align = layout.align();
    let end = heap.end();
    if !align.is_power_of_two()
        || align > MAX_ALIGN
        || !payload.is_multiple_of(align.max(ALIGN_STEP))
        || payload < heap.base + HEADER_SIZE + PREFIX_SIZE
        || payload >= end
    {
        heap.invalid_frees += 1;
        return;
    }
    let prefix_address = payload - PREFIX_SIZE;
    // SAFETY: The bounds check above places the prefix inside the heap and
    // the alignment check makes it 16-aligned.
    let (block, prefix_magic) = unsafe {
        let prefix = prefix_address as *const usize;
        (ptr::read(prefix), ptr::read(prefix.add(1)))
    };
    if prefix_magic != PREFIX_MAGIC
        || !valid_block_address(heap, block)
        || prefix_address < block + HEADER_SIZE
        || header_magic(block) != BLOCK_MAGIC
        || header_state(block) != STATE_USED
    {
        heap.invalid_frees += 1;
        return;
    }
    let block_size = header_size(block);
    let Some(after_block) = block.checked_add(block_size) else {
        heap.invalid_frees += 1;
        return;
    };
    if block_size < MIN_BLOCK_SIZE
        || !block_size.is_multiple_of(ALIGN_STEP)
        || after_block > end
        || payload + layout.size() > after_block
    {
        heap.invalid_frees += 1;
        return;
    }
    // Clear the prefix so a stale free fails the magic check.
    // SAFETY: The prefix is inside the released block and writable.
    unsafe {
        let prefix = prefix_address as *mut usize;
        ptr::write(prefix, 0);
        ptr::write(prefix.add(1), 0);
    }
    let previous_size = header_prev_size(block);
    init_header(block, block_size, previous_size, STATE_FREE);
    heap.frees += 1;
    heap.live_allocs = heap.live_allocs.saturating_sub(1);
    heap.live_bytes = heap.live_bytes.saturating_sub(layout.size() as u64);

    // Merge with the next block when it is free.
    let mut merged = block;
    let mut merged_size = block_size;
    let next = merged + merged_size;
    if next < end && header_magic(next) == BLOCK_MAGIC && header_state(next) == STATE_FREE {
        remove_free(heap, next);
        merged_size += header_size(next);
    }
    // Merge with the previous block when it is free.
    if previous_size != 0 && block >= heap.base + previous_size {
        let previous = block - previous_size;
        if valid_block_address(heap, previous)
            && header_magic(previous) == BLOCK_MAGIC
            && header_state(previous) == STATE_FREE
            && header_size(previous) == previous_size
        {
            remove_free(heap, previous);
            merged = previous;
            merged_size += previous_size;
        }
    }
    let merged_previous_size = header_prev_size(merged);
    init_header(merged, merged_size, merged_previous_size, STATE_FREE);
    let after = merged + merged_size;
    if after < end {
        set_prev_size(after, merged_size);
    } else {
        heap.tail = merged;
    }
    insert_free(heap, merged);
}

fn realloc_raw(pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
    if pointer.is_null() {
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return ptr::null_mut();
        };
        return alloc_layout(new_layout);
    }
    if new_size == 0 {
        dealloc_layout(pointer, layout);
        return ptr::null_mut();
    }
    let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
        return ptr::null_mut();
    };
    let new_pointer = alloc_layout(new_layout);
    if new_pointer.is_null() {
        return new_pointer;
    }
    let copy_size = layout.size().min(new_size);
    // SAFETY: Both pointers are valid for `copy_size` bytes and the new
    // allocation is live and distinct from the old one, so they do not
    // overlap.
    unsafe {
        ptr::copy_nonoverlapping(pointer, new_pointer, copy_size);
    }
    dealloc_layout(pointer, layout);
    new_pointer
}

fn alloc_layout(layout: Layout) -> *mut u8 {
    let mut heap = HEAP.lock();
    allocate(&mut heap, layout)
}

fn dealloc_layout(pointer: *mut u8, layout: Layout) {
    let mut heap = HEAP.lock();
    release(&mut heap, pointer, layout);
}

struct KernelAllocator;

#[global_allocator]
static KERNEL_ALLOCATOR: KernelAllocator = KernelAllocator;

// SAFETY: The allocator forwards to the page-backed heap. Allocations honor
// the requested alignment and size, stay disjoint while live, and are
// recycled only after matching dealloc or realloc calls.
unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        alloc_layout(layout)
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        dealloc_layout(pointer, layout);
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = alloc_layout(layout);
        if !pointer.is_null() {
            // SAFETY: `pointer` points to `layout.size()` writable bytes.
            unsafe {
                ptr::write_bytes(pointer, 0, layout.size());
            }
        }
        pointer
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        realloc_raw(pointer, layout, new_size)
    }
}

/// Walk the heap blocks and free list and confirm their invariants.
pub fn validate() -> Result<(), &'static str> {
    let heap = HEAP.lock();
    if !heap.initialized {
        return Err("not-initialized");
    }
    if heap.size == 0 || !heap.size.is_multiple_of(HEAP_PAGE_SIZE) || heap.first_free == 0 {
        return Err("bad-heap-bounds");
    }
    let end = heap.end();
    let mut address = heap.base;
    let mut expected_previous = 0usize;
    let mut blocks = 0usize;
    let mut free_blocks = 0usize;
    let mut last = 0usize;
    while address < end {
        if header_magic(address) != BLOCK_MAGIC {
            return Err("bad-magic");
        }
        let size = header_size(address);
        if size < MIN_BLOCK_SIZE || !size.is_multiple_of(ALIGN_STEP) {
            return Err("bad-block-size");
        }
        let next = address.checked_add(size).ok_or("heap-overflow")?;
        if next > end {
            return Err("block-overrun");
        }
        if header_prev_size(address) != expected_previous {
            return Err("bad-prev-size");
        }
        let state = header_state(address);
        if state == STATE_FREE {
            free_blocks += 1;
            if next < end && header_state(next) == STATE_FREE {
                return Err("adjacent-free");
            }
        } else if state == STATE_USED {
            if prev_free(address) != 0 || next_free(address) != 0 {
                return Err("used-block-links");
            }
        } else {
            return Err("bad-block-state");
        }
        expected_previous = size;
        last = address;
        address = next;
        blocks += 1;
        if blocks > heap.size / MIN_BLOCK_SIZE + 1 {
            return Err("block-cycle");
        }
    }
    if address != end || last != heap.tail {
        return Err("bad-tail");
    }
    let mut current = heap.first_free;
    let mut previous = 0usize;
    let mut listed = 0usize;
    while current != 0 {
        if current < heap.base
            || current >= end
            || !(current - heap.base).is_multiple_of(ALIGN_STEP)
        {
            return Err("free-out-of-range");
        }
        if header_magic(current) != BLOCK_MAGIC || header_state(current) != STATE_FREE {
            return Err("bad-free-block");
        }
        if prev_free(current) != previous {
            return Err("free-prev-link");
        }
        if previous != 0 && current <= previous {
            return Err("free-unsorted");
        }
        previous = current;
        listed += 1;
        if listed > blocks {
            return Err("free-list-cycle");
        }
        current = next_free(current);
    }
    if listed != free_blocks {
        return Err("free-count-mismatch");
    }
    Ok(())
}

/// Result of the heap stress and behavior self-test.
pub struct HeapTestResult {
    pub ok: bool,
    pub base: u64,
    pub pages: u64,
    pub peak_pages: u64,
    pub grows: u64,
    pub allocs: u64,
    pub frees: u64,
    pub failed: u64,
    pub alignments: u32,
    pub aligned: bool,
    pub readback: bool,
    pub reuse: bool,
    pub coalesce: bool,
    pub large: bool,
    pub blocks: bool,
    pub boxed: bool,
    pub vec: bool,
    pub string: bool,
    pub zeroed: bool,
    pub realloc_ok: bool,
    pub oom: bool,
    pub integrity: bool,
    pub leak_free: bool,
    pub exhaust: bool,
    pub invalid_probe: bool,
    pub live_allocs: u64,
    pub live_bytes: u64,
    pub invalid_frees: u64,
    pub free_frames: u64,
    pub total_frames: u64,
}

impl HeapTestResult {
    const fn empty() -> Self {
        Self {
            ok: false,
            base: 0,
            pages: 0,
            peak_pages: 0,
            grows: 0,
            allocs: 0,
            frees: 0,
            failed: 0,
            alignments: 0,
            aligned: false,
            readback: false,
            reuse: false,
            coalesce: false,
            large: false,
            blocks: false,
            boxed: false,
            vec: false,
            string: false,
            zeroed: false,
            realloc_ok: false,
            oom: false,
            integrity: false,
            leak_free: false,
            exhaust: false,
            invalid_probe: false,
            live_allocs: 0,
            live_bytes: 0,
            invalid_frees: 0,
            free_frames: 0,
            total_frames: 0,
        }
    }

    fn compute_ok(&self) -> bool {
        self.aligned
            && self.readback
            && self.reuse
            && self.coalesce
            && self.large
            && self.blocks
            && self.boxed
            && self.vec
            && self.string
            && self.zeroed
            && self.realloc_ok
            && self.oom
            && self.integrity
            && self.leak_free
            && self.exhaust
            && self.invalid_probe
            && self.alignments == 13
            && self.pages >= 1
            && self.grows == self.pages
            && self.frees == self.allocs
            && self.live_allocs == 0
            && self.live_bytes == 0
            && self.invalid_frees == 2
    }
}

fn finalize(result: &mut HeapTestResult) {
    let snapshot = stats();
    result.pages = snapshot.pages;
    result.peak_pages = snapshot.peak_pages;
    result.grows = snapshot.grows;
    result.allocs = snapshot.allocs;
    result.frees = snapshot.frees;
    result.failed = snapshot.failed;
    result.live_allocs = snapshot.live_allocs;
    result.live_bytes = snapshot.live_bytes;
    result.invalid_frees = snapshot.invalid_frees;
    if let Some((free, total)) = paging::frame_stats() {
        result.free_frames = free;
        result.total_frames = total;
    }
    result.ok = result.compute_ok();
}

/// Exercise the heap through the global allocator: raw readback, 13
/// alignments, block reuse and coalescing, large multi-page blocks, 250
/// concurrent small blocks, `Box`/`Vec`/`String`, zeroed memory, `realloc`,
/// out-of-memory rejection, integrity, and leak checks.
pub fn run_heap_tests() -> HeapTestResult {
    let mut result = HeapTestResult::empty();
    let info = match init() {
        Ok(info) => info,
        Err(_) => {
            finalize(&mut result);
            return result;
        }
    };
    result.base = info.base;
    let initial_geometry_ok = info.pages >= 1
        && info.pages <= MAX_HEAP_PAGES
        && info.capacity == info.pages * HEAP_PAGE_SIZE as u64;

    // Basic raw allocation, readback, and free.
    let basic_layout = Layout::from_size_align(64, 8).unwrap();
    let basic = unsafe { alloc::alloc::alloc(basic_layout) };
    if !basic.is_null() {
        let mut ok = (basic as usize).is_multiple_of(8);
        for index in 0..64usize {
            // SAFETY: `basic` points to 64 writable bytes from the allocator.
            unsafe {
                basic.add(index).write_volatile(0xa0 ^ index as u8);
            }
        }
        for index in 0..64usize {
            // SAFETY: Same live allocation as above.
            let value = unsafe { basic.add(index).read_volatile() };
            if value != (0xa0 ^ index as u8) {
                ok = false;
            }
        }
        // SAFETY: `basic` is a live allocation with the same layout.
        unsafe {
            alloc::alloc::dealloc(basic, basic_layout);
        }
        result.readback = ok;
        result.aligned = ok && initial_geometry_ok;
    }

    // Alignment sweep: 1 byte through one page.
    let alignments: [usize; 13] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096];
    let mut aligned_count = 0u32;
    let mut all_aligned = true;
    for &align in &alignments {
        let size = 40 + (align & 0x3f);
        let Ok(layout) = Layout::from_size_align(size, align) else {
            all_aligned = false;
            continue;
        };
        let pointer = unsafe { alloc::alloc::alloc(layout) };
        if pointer.is_null() {
            all_aligned = false;
            continue;
        }
        let address = pointer as usize;
        if !address.is_multiple_of(align) {
            all_aligned = false;
        } else {
            aligned_count += 1;
        }
        // SAFETY: The allocation is live for `size` bytes.
        let readback = unsafe {
            pointer.write_volatile(0x5a);
            pointer.add(size - 1).write_volatile(0xa5);
            pointer.read_volatile() == 0x5a && pointer.add(size - 1).read_volatile() == 0xa5
        };
        if !readback {
            all_aligned = false;
        }
        // SAFETY: Same live allocation and layout.
        unsafe {
            alloc::alloc::dealloc(pointer, layout);
        }
    }
    result.alignments = aligned_count;
    result.aligned = result.aligned && all_aligned && aligned_count == 13;

    // Reuse and coalescing: free two adjacent blocks and fit a merged block.
    let block_layout = Layout::from_size_align(128, 8).unwrap();
    let merged_layout = Layout::from_size_align(336, 8).unwrap();
    let pages_before = stats().pages;
    let first = unsafe { alloc::alloc::alloc(block_layout) };
    let second = unsafe { alloc::alloc::alloc(block_layout) };
    let third = unsafe { alloc::alloc::alloc(block_layout) };
    if !first.is_null() && !second.is_null() && !third.is_null() {
        // SAFETY: All three pointers are live allocations with `block_layout`.
        unsafe {
            alloc::alloc::dealloc(first, block_layout);
            alloc::alloc::dealloc(second, block_layout);
        }
        let merged = unsafe { alloc::alloc::alloc(merged_layout) };
        let coalesced_ok = !merged.is_null() && merged == first;
        if !merged.is_null() {
            // SAFETY: `merged` is live with `merged_layout`.
            unsafe {
                alloc::alloc::dealloc(merged, merged_layout);
            }
        }
        // SAFETY: `third` is still a live allocation with `block_layout`.
        unsafe {
            alloc::alloc::dealloc(third, block_layout);
        }
        let after = stats().pages;
        result.reuse = coalesced_ok && after == pages_before;
        result.coalesce = coalesced_ok && validate().is_ok();
    } else {
        // Free whichever blocks were obtained so later checks stay clean.
        for pointer in [first, second, third] {
            if !pointer.is_null() {
                // SAFETY: The pointer is a live allocation with `block_layout`.
                unsafe {
                    alloc::alloc::dealloc(pointer, block_layout);
                }
            }
        }
    }

    // One large block that spans pages.
    let large_layout = Layout::from_size_align(6000, 8).unwrap();
    let large = unsafe { alloc::alloc::alloc(large_layout) };
    if !large.is_null() {
        for index in 0..6000usize {
            // SAFETY: `large` points to 6000 writable bytes.
            unsafe {
                large
                    .add(index)
                    .write_volatile((index as u8).wrapping_mul(7));
            }
        }
        let mut ok = true;
        for index in 0..6000usize {
            // SAFETY: Same live allocation.
            let value = unsafe { large.add(index).read_volatile() };
            if value != (index as u8).wrapping_mul(7) {
                ok = false;
                break;
            }
        }
        // SAFETY: `large` is live with `large_layout`.
        unsafe {
            alloc::alloc::dealloc(large, large_layout);
        }
        result.large = ok;
    }

    // 250 concurrent small blocks with boundary bytes to catch overlap.
    let mut pointers = [0usize; 250];
    let small_layout = Layout::from_size_align(40, 8).unwrap();
    let mut count = 0usize;
    let mut blocks_ok = true;
    for slot in pointers.iter_mut() {
        let pointer = unsafe { alloc::alloc::alloc(small_layout) };
        if pointer.is_null() {
            blocks_ok = false;
            break;
        }
        *slot = pointer as usize;
        // SAFETY: `pointer` is live for 40 bytes.
        unsafe {
            pointer.write_volatile(0x10);
            pointer.add(39).write_volatile(0x20);
        }
        count += 1;
    }
    for &address in pointers.iter().take(count) {
        if address == 0 {
            blocks_ok = false;
            continue;
        }
        // SAFETY: Every recorded address is a live allocation of 40 bytes.
        let intact = unsafe {
            let pointer = address as *const u8;
            pointer.read_volatile() == 0x10 && pointer.add(39).read_volatile() == 0x20
        };
        if !intact {
            blocks_ok = false;
        }
    }
    for left in 0..count {
        for right in (left + 1)..count {
            if pointers[left] == pointers[right] {
                blocks_ok = false;
            }
        }
    }
    for &address in pointers.iter().take(count) {
        // SAFETY: Each recorded address is a live allocation; each is freed
        // once here.
        unsafe {
            alloc::alloc::dealloc(address as *mut u8, small_layout);
        }
    }
    result.blocks = blocks_ok && count == 250;

    // Rust alloc types through the global allocator.
    {
        let boxed = Box::new(0x1234_5678_9abc_def0u64);
        result.boxed = *boxed == 0x1234_5678_9abc_def0u64;
    }
    {
        let mut values: Vec<u32> = Vec::new();
        let mut sum = 0u64;
        for value in 0..1000u32 {
            values.push(value);
            sum += u64::from(value);
        }
        let mut extended: Vec<u8> = Vec::with_capacity(8);
        extended.extend_from_slice(&[1, 2, 3]);
        extended.resize(300, 7);
        result.vec = values.len() == 1000
            && sum == 499_500
            && values.iter().map(|&value| u64::from(value)).sum::<u64>() == 499_500
            && values[999] == 999
            && values[0] == 0
            && extended.len() == 300
            && extended[0] == 1
            && extended[2] == 3
            && extended[299] == 7;
    }
    {
        use core::fmt::Write as _;
        let mut text = String::from("heap");
        let _ = write!(text, "-{}", 42);
        text.push_str("-kernel");
        result.string = text == "heap-42-kernel"
            && text.len() == 14
            && alloc::format!("{}:{}", text.len(), text) == "14:heap-42-kernel";
    }

    // Zeroed allocation must clear reused memory.
    let zero_layout = Layout::from_size_align(512, 8).unwrap();
    let scratch = unsafe { alloc::alloc::alloc(zero_layout) };
    if !scratch.is_null() {
        // SAFETY: `scratch` is live for 512 bytes.
        unsafe {
            ptr::write_bytes(scratch, 0xaa, 512);
            alloc::alloc::dealloc(scratch, zero_layout);
        }
        let zeroed = unsafe { alloc::alloc::alloc_zeroed(zero_layout) };
        if !zeroed.is_null() {
            // SAFETY: `zeroed` is live for 512 bytes.
            let all_zero = unsafe { (0..512).all(|index| zeroed.add(index).read() == 0) };
            // SAFETY: Same live allocation.
            unsafe {
                alloc::alloc::dealloc(zeroed, zero_layout);
            }
            result.zeroed = all_zero;
        }
    }

    // Realloc must preserve the old bytes when growing and shrinking.
    let realloc_layout = Layout::from_size_align(32, 8).unwrap();
    let realloc_pointer = unsafe { alloc::alloc::alloc(realloc_layout) };
    if !realloc_pointer.is_null() {
        for index in 0..32usize {
            // SAFETY: `realloc_pointer` is live for 32 bytes.
            unsafe {
                realloc_pointer
                    .add(index)
                    .write((index as u8).wrapping_mul(3));
            }
        }
        let bigger = unsafe { alloc::alloc::realloc(realloc_pointer, realloc_layout, 1024) };
        if bigger.is_null() {
            // SAFETY: Failed realloc leaves the original allocation live.
            unsafe {
                alloc::alloc::dealloc(realloc_pointer, realloc_layout);
            }
        } else {
            let big_layout = Layout::from_size_align(1024, 8).unwrap();
            // SAFETY: `bigger` is live for 1024 bytes.
            let preserved = unsafe {
                (0..32).all(|index| bigger.add(index).read() == (index as u8).wrapping_mul(3))
            };
            let smaller = unsafe { alloc::alloc::realloc(bigger, big_layout, 64) };
            if smaller.is_null() {
                // SAFETY: Failed realloc leaves `bigger` live.
                unsafe {
                    alloc::alloc::dealloc(bigger, big_layout);
                }
            } else {
                let small_layout = Layout::from_size_align(64, 8).unwrap();
                // SAFETY: `smaller` is live for 64 bytes.
                let kept = unsafe {
                    (0..32).all(|index| smaller.add(index).read() == (index as u8).wrapping_mul(3))
                };
                // SAFETY: Same live allocation and layout as the last realloc.
                unsafe {
                    alloc::alloc::dealloc(smaller, small_layout);
                }
                result.realloc_ok = preserved && kept;
            }
        }
    }
    // A failed realloc must keep the original allocation and its bytes.
    let keep_layout = Layout::from_size_align(32, 8).unwrap();
    let keep = unsafe { alloc::alloc::alloc(keep_layout) };
    let mut realloc_failure_ok = false;
    if !keep.is_null() {
        for index in 0..32usize {
            // SAFETY: `keep` is live for 32 bytes.
            unsafe {
                keep.add(index).write((index as u8) ^ 0x5a);
            }
        }
        let failed = unsafe { alloc::alloc::realloc(keep, keep_layout, 1 << 40) };
        if failed.is_null() {
            // SAFETY: `keep` is live for 32 bytes and failed realloc keeps it.
            let intact =
                unsafe { (0..32).all(|index| keep.add(index).read() == (index as u8) ^ 0x5a) };
            // SAFETY: Failed realloc leaves the original allocation live.
            unsafe {
                alloc::alloc::dealloc(keep, keep_layout);
            }
            realloc_failure_ok = intact;
        }
    }
    result.realloc_ok = result.realloc_ok && realloc_failure_ok;

    // Out-of-memory and unsupported layouts must fail cleanly.
    let before_failed = stats();
    let huge_layout = Layout::from_size_align(1 << 40, 8).unwrap();
    let huge_pointer = unsafe { alloc::alloc::alloc(huge_layout) };
    let bad_align_layout = Layout::from_size_align(16, 8192).unwrap();
    let bad_align_pointer = unsafe { alloc::alloc::alloc(bad_align_layout) };
    let after_failed = stats();
    result.oom = huge_pointer.is_null()
        && bad_align_pointer.is_null()
        && after_failed.failed >= before_failed.failed + 2
        && after_failed.pages == before_failed.pages;

    // Leak check: a final allocate/free loop must reuse existing pages.
    let before_leak = stats();
    for _ in 0..3 {
        let pointer = unsafe { alloc::alloc::alloc(realloc_layout) };
        if pointer.is_null() {
            break;
        }
        // SAFETY: `pointer` is live for 32 bytes.
        unsafe {
            pointer.write_volatile(0x77);
            alloc::alloc::dealloc(pointer, realloc_layout);
        }
    }
    let after_leak = stats();
    result.integrity = validate().is_ok();
    result.leak_free = after_leak.live_allocs == 0
        && after_leak.live_bytes == 0
        && after_leak.invalid_frees == 0
        && after_leak.pages == before_leak.pages
        && result.integrity;

    // Defensive free checks: a stale double free and a non-heap pointer must
    // be rejected without touching the free list.
    let before_invalid = stats();
    let bogus_layout = Layout::from_size_align(16, 8).unwrap();
    let stale = unsafe { alloc::alloc::alloc(bogus_layout) };
    let mut invalid_probe = false;
    if !stale.is_null() {
        // SAFETY: `stale` is a live allocation with `bogus_layout`.
        unsafe {
            alloc::alloc::dealloc(stale, bogus_layout);
        }
        // SAFETY: Deliberate stale double free; the cleared prefix must make
        // the allocator reject it without changing the heap.
        unsafe {
            alloc::alloc::dealloc(stale, bogus_layout);
        }
        #[repr(align(16))]
        struct StackScratch([u8; 32]);
        let scratch = StackScratch([0; 32]);
        let stack_pointer = scratch.0.as_ptr() as *mut u8;
        // SAFETY: Deliberate non-heap pointer; the bounds check must reject
        // it without reading through it.
        unsafe {
            alloc::alloc::dealloc(stack_pointer, bogus_layout);
        }
        let after_invalid = stats();
        invalid_probe =
            after_invalid.invalid_frees == before_invalid.invalid_frees + 2 && validate().is_ok();
    }
    result.invalid_probe = invalid_probe;

    // Real exhaustion: three 1 MiB blocks fill most of the heap; the fourth
    // request grows to the 1024-page cap and fails without overrunning it.
    let big_layout = Layout::from_size_align(1 << 20, 8).unwrap();
    let mut big = [0usize; 3];
    let mut big_count = 0usize;
    for slot in big.iter_mut() {
        let pointer = unsafe { alloc::alloc::alloc(big_layout) };
        if pointer.is_null() {
            break;
        }
        // SAFETY: `pointer` is live for 1 MiB.
        unsafe {
            pointer.write_volatile(0x3c);
            pointer.add((1 << 20) - 1).write_volatile(0xc3);
        }
        *slot = pointer as usize;
        big_count += 1;
    }
    let before_exhaust = stats();
    let over_cap = unsafe { alloc::alloc::alloc(big_layout) };
    let exhausted = stats();
    let mut exhaust_ok = big_count == 3
        && over_cap.is_null()
        && exhausted.pages == MAX_HEAP_PAGES
        && exhausted.peak_pages == MAX_HEAP_PAGES
        && exhausted.grows == MAX_HEAP_PAGES
        && exhausted.failed == before_exhaust.failed + 1;
    for &address in big.iter().take(big_count) {
        if address == 0 {
            exhaust_ok = false;
            continue;
        }
        // SAFETY: `address` is a live 1 MiB allocation.
        let intact = unsafe {
            let pointer = address as *const u8;
            pointer.read_volatile() == 0x3c && pointer.add((1 << 20) - 1).read_volatile() == 0xc3
        };
        if !intact {
            exhaust_ok = false;
        }
    }
    for &address in big.iter().take(big_count) {
        if address != 0 {
            // SAFETY: Each recorded address is a live allocation freed once.
            unsafe {
                alloc::alloc::dealloc(address as *mut u8, big_layout);
            }
        }
    }
    let recovered = unsafe { alloc::alloc::alloc(realloc_layout) };
    let recovered_pages = stats().pages;
    if recovered.is_null() {
        exhaust_ok = false;
    } else {
        // SAFETY: `recovered` is live with `realloc_layout`.
        unsafe {
            alloc::alloc::dealloc(recovered, realloc_layout);
        }
    }
    result.exhaust = exhaust_ok && recovered_pages == MAX_HEAP_PAGES && validate().is_ok();

    finalize(&mut result);
    result
}
