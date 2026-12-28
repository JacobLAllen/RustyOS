//! Static ELF64 program parser and loader.
//!
//! The loader accepts little-endian x86-64 ET_EXEC files with a small number
//! of PT_LOAD program headers. It validates the whole image before allocating,
//! maps each page into a fresh user PML4 with RX, RO, or RW+NX permissions,
//! copies file bytes, and leaves BSS zeroed. On any error every frame
//! allocated for the address space is returned to the physical allocator.

use crate::memory::PAGE_SIZE;
use crate::paging;

const ELF_HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const MAX_SEGMENTS: usize = 8;
/// Upper bound on mapped user image pages to prevent a malformed program
/// header from exhausting physical memory during a load.
const MAX_IMAGE_PAGES: u64 = 256;

const ET_EXEC: u16 = 2;
const EM_X86_64: u16 = 0x3e;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

#[derive(Clone, Copy)]
struct Segment {
    offset: u64,
    virtual_address: u64,
    file_size: u64,
    memory_size: u64,
    flags: u32,
}

impl Segment {
    const ZERO: Self = Self {
        offset: 0,
        virtual_address: 0,
        file_size: 0,
        memory_size: 0,
        flags: 0,
    };
}

/// Information about a successfully loaded static ELF program.
pub struct LoadedElf {
    pub pml4: u64,
    pub entry: u64,
    pub segments: usize,
    pub rx_pages: u64,
    pub ro_pages: u64,
    pub rw_pages: u64,
    pub bss_bytes: u64,
    pub file_bytes: u64,
    pub rx_start: u64,
    pub ro_start: u64,
    pub rw_start: u64,
    pub image_end: u64,
}

fn read_u16(image: &[u8], offset: usize) -> Result<u16, &'static str> {
    let bytes: [u8; 2] = image
        .get(offset..offset + 2)
        .ok_or("truncated-elf")?
        .try_into()
        .map_err(|_| "truncated-elf")?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_u32(image: &[u8], offset: usize) -> Result<u32, &'static str> {
    let bytes: [u8; 4] = image
        .get(offset..offset + 4)
        .ok_or("truncated-elf")?
        .try_into()
        .map_err(|_| "truncated-elf")?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64(image: &[u8], offset: usize) -> Result<u64, &'static str> {
    let bytes: [u8; 8] = image
        .get(offset..offset + 8)
        .ok_or("truncated-elf")?
        .try_into()
        .map_err(|_| "truncated-elf")?;
    Ok(u64::from_le_bytes(bytes))
}

struct ParsedElf {
    entry: u64,
    segments: [Segment; MAX_SEGMENTS],
    count: usize,
}

fn align_down(value: u64, align: u64) -> u64 {
    value & !(align - 1)
}

fn align_up(value: u64, align: u64) -> Result<u64, &'static str> {
    value
        .checked_add(align - 1)
        .map(|rounded| rounded & !(align - 1))
        .ok_or("address-overflow")
}

fn page_range(segment: &Segment) -> Result<(u64, u64), &'static str> {
    let end = segment
        .virtual_address
        .checked_add(segment.memory_size)
        .ok_or("address-overflow")?;
    let start = align_down(segment.virtual_address, PAGE_SIZE);
    let mapped_end = align_up(end, PAGE_SIZE)?;
    if start >= mapped_end {
        return Err("empty-segment");
    }
    Ok((start, mapped_end))
}

fn parse(image: &[u8]) -> Result<ParsedElf, &'static str> {
    if image.len() < ELF_HEADER_SIZE {
        return Err("truncated-elf");
    }
    if image[0..4] != [0x7f, b'E', b'L', b'F'] {
        return Err("bad-magic");
    }
    if image[4] != 2 {
        return Err("not-64-bit");
    }
    if image[5] != 1 {
        return Err("not-little-endian");
    }
    if image[6] != 1 {
        return Err("bad-ident-version");
    }
    let elf_type = read_u16(image, 16)?;
    let machine = read_u16(image, 18)?;
    let version = read_u32(image, 20)?;
    if elf_type != ET_EXEC {
        return Err("bad-type");
    }
    if machine != EM_X86_64 {
        return Err("bad-machine");
    }
    if version != 1 {
        return Err("bad-version");
    }
    let entry = read_u64(image, 24)?;
    let program_offset = read_u64(image, 32)?;
    let header_size = read_u16(image, 52)?;
    let program_entry_size = read_u16(image, 54)?;
    let program_count = read_u16(image, 56)?;
    if header_size as usize != ELF_HEADER_SIZE {
        return Err("bad-header-size");
    }
    if program_entry_size as usize != PROGRAM_HEADER_SIZE {
        return Err("bad-phentsize");
    }
    if program_count == 0 {
        return Err("no-program-headers");
    }
    let table_end = program_offset
        .checked_add(
            (program_count as u64)
                .checked_mul(PROGRAM_HEADER_SIZE as u64)
                .ok_or("bad-program-table")?,
        )
        .ok_or("bad-program-table")?;
    if table_end > image.len() as u64 {
        return Err("bad-program-table");
    }

    let mut segments = [Segment::ZERO; MAX_SEGMENTS];
    let mut count = 0usize;
    for index in 0..program_count as usize {
        let header = program_offset as usize + index * PROGRAM_HEADER_SIZE;
        let kind = read_u32(image, header)?;
        let flags = read_u32(image, header + 4)?;
        if kind == PT_INTERP || kind == PT_DYNAMIC {
            return Err("dynamic");
        }
        if kind != PT_LOAD {
            continue;
        }
        let offset = read_u64(image, header + 8)?;
        let virtual_address = read_u64(image, header + 16)?;
        let file_size = read_u64(image, header + 32)?;
        let memory_size = read_u64(image, header + 40)?;
        if flags & !(PF_R | PF_W | PF_X) != 0 || flags & PF_R == 0 {
            return Err("bad-segment-flags");
        }
        if flags & PF_W != 0 && flags & PF_X != 0 {
            return Err("wx-segment");
        }
        if memory_size == 0 {
            return Err("empty-segment");
        }
        if file_size > memory_size {
            return Err("segment-file-larger-than-memory");
        }
        let file_end = offset.checked_add(file_size).ok_or("segment-file-range")?;
        if file_end > image.len() as u64 {
            return Err("segment-file-range");
        }
        if virtual_address == 0 || virtual_address >= paging::USER_TOP {
            return Err("bad-segment-address");
        }
        let memory_end = virtual_address
            .checked_add(memory_size)
            .ok_or("address-overflow")?;
        if memory_end > paging::USER_STACK_GUARD {
            return Err("segment-overlaps-stack");
        }
        let (_, mapped_end) = page_range(&Segment {
            offset,
            virtual_address,
            file_size,
            memory_size,
            flags,
        })?;
        if mapped_end > paging::USER_STACK_GUARD {
            return Err("segment-overlaps-stack");
        }
        if mapped_end > paging::USER_IMAGE_LIMIT {
            return Err("segment-outside-image-area");
        }
        if count >= MAX_SEGMENTS {
            return Err("too-many-segments");
        }
        segments[count] = Segment {
            offset,
            virtual_address,
            file_size,
            memory_size,
            flags,
        };
        count += 1;
    }
    if count == 0 {
        return Err("no-load-segments");
    }
    let mut total_pages = 0u64;
    for segment in segments.iter().take(count) {
        let (start, end) = page_range(segment)?;
        total_pages = total_pages
            .checked_add((end - start) / PAGE_SIZE)
            .ok_or("image-too-large")?;
        if total_pages > MAX_IMAGE_PAGES {
            return Err("image-too-large");
        }
    }
    // Reject segments that share a page, because their permissions and file
    // data would conflict in one leaf mapping.
    for first in 0..count {
        let (first_start, first_end) = page_range(&segments[first])?;
        for second in segments.iter().take(count).skip(first + 1) {
            let (second_start, second_end) = page_range(second)?;
            if first_start < second_end && second_start < first_end {
                return Err("overlapping-segments");
            }
        }
    }
    let entry_ok = entry != 0
        && entry < paging::USER_TOP
        && (0..count).any(|index| {
            let segment = &segments[index];
            segment.flags & PF_X != 0
                && entry >= segment.virtual_address
                && entry < segment.virtual_address + segment.memory_size
        });
    if !entry_ok {
        return Err("bad-entry");
    }
    Ok(ParsedElf {
        entry,
        segments,
        count,
    })
}

fn page_flags(flags: u32) -> u64 {
    let executable = flags & PF_X != 0;
    let writable = flags & PF_W != 0;
    if executable {
        paging::FLAGS_USER_RX
    } else if writable {
        paging::FLAGS_USER_RW_NX
    } else {
        paging::FLAGS_USER_RO_NX
    }
}

fn load_segments(image: &[u8], root: u64, parsed: &ParsedElf) -> Result<LoadedElf, &'static str> {
    let hhdm = paging::hhdm_base();
    if hhdm == 0 {
        return Err("no-hhdm");
    }
    let mut loaded = LoadedElf {
        pml4: root,
        entry: parsed.entry,
        segments: parsed.count,
        rx_pages: 0,
        ro_pages: 0,
        rw_pages: 0,
        bss_bytes: 0,
        file_bytes: 0,
        rx_start: 0,
        ro_start: 0,
        rw_start: 0,
        image_end: 0,
    };
    for segment in parsed.segments.iter().take(parsed.count) {
        let flags = page_flags(segment.flags);
        let (start, end) = page_range(segment)?;
        loaded.image_end = loaded.image_end.max(end);
        let file_end = segment.virtual_address + segment.file_size;
        let mut page = start;
        while page < end {
            let frame = paging::map_user_page(root, page, flags)?;
            let page_end = page + PAGE_SIZE;
            let copy_start = page.max(segment.virtual_address);
            let copy_end = page_end.min(file_end);
            if copy_start < copy_end {
                let source_offset =
                    (segment.offset + (copy_start - segment.virtual_address)) as usize;
                let length = (copy_end - copy_start) as usize;
                let source = image
                    .get(source_offset..source_offset + length)
                    .ok_or("segment-file-range")?;
                let destination = (hhdm + frame + (copy_start - page)) as *mut u8;
                // SAFETY: `destination` points into the freshly allocated
                // zeroed frame through the HHDM, `length` stays inside this
                // page, and `source` is a validated slice inside the image.
                unsafe {
                    core::ptr::copy_nonoverlapping(source.as_ptr(), destination, length);
                }
                loaded.file_bytes += length as u64;
            }
            if segment.flags & PF_X != 0 {
                loaded.rx_pages += 1;
                if loaded.rx_start == 0 {
                    loaded.rx_start = start;
                }
            } else if segment.flags & PF_W != 0 {
                loaded.rw_pages += 1;
                if loaded.rw_start == 0 {
                    loaded.rw_start = start;
                }
            } else {
                loaded.ro_pages += 1;
                if loaded.ro_start == 0 {
                    loaded.ro_start = start;
                }
            }
            page = page_end;
        }
        loaded.bss_bytes += segment.memory_size - segment.file_size;
    }
    let entry_leaf = paging::user_leaf_info(root, parsed.entry).ok_or("entry-not-mapped")?;
    if !entry_leaf.executable || entry_leaf.writable {
        return Err("entry-permission");
    }
    Ok(loaded)
}

/// Validate and load one static ELF image into a fresh user address space.
/// On error, no page-table frames from the failed load remain allocated.
pub fn load_static_elf(image: &[u8]) -> Result<LoadedElf, &'static str> {
    let parsed = parse(image)?;
    let root = paging::create_user_tables()?;
    match load_segments(image, root, &parsed) {
        Ok(loaded) => Ok(loaded),
        Err(reason) => {
            let _ = paging::destroy_user_tables(root);
            Err(reason)
        }
    }
}
