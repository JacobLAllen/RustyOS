//! Writable RustyFS volume with a write-ahead journal and crash recovery.
//!
//! The volume uses fixed 4096-byte blocks and a small fixed metadata area:
//! - blocks 0 and 1: superblock copies, one per committed generation;
//! - block 2: sorted directory (64 entries of 64 bytes);
//! - block 3: allocation bitmap (one bit per block, 1 = used);
//! - block 4: journal header;
//! - blocks 5..24: journal payload blocks for up to 20 target blocks;
//! - blocks 25..: file data blocks.
//!
//! Each update builds a complete new directory and bitmap, writes every
//! changed block to the journal, flushes, writes the journal header and
//! flushes, copies the payloads to their target blocks and flushes, writes
//! the next superblock copy and flushes, then clears the journal. A valid
//! journal with a newer sequence is replayed on mount. A torn or invalid
//! journal header is ignored, which leaves the previous committed
//! superblock and its data in place. The two superblock copies and per-block
//! CRC-32 fields catch torn metadata writes.
//!
//! File extents are contiguous and copy-on-write inside a transaction. A
//! single transaction can change the directory, the bitmap, and up to 16
//! data blocks, so a 64 KiB file update fits in the 20-entry journal.

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::block::{BlockDevice, BLOCK_SIZE};
use crate::store_format::{crc32, valid_name};
use crate::sync::SpinLock;
use crate::virtio_blk::{self, VirtioBlk};

/// Superblock magic for the writable volume format.
pub const MAGIC: [u8; 8] = *b"RUSTYFS2";
/// Journal header magic.
pub const JOURNAL_MAGIC: [u8; 8] = *b"RFS2JRNL";
/// Writable volume format version.
pub const VERSION: u32 = 2;
/// Journal header version.
pub const JOURNAL_VERSION: u32 = 1;

/// First superblock copy.
pub const SUPERBLOCK_A: u64 = 0;
/// Second superblock copy.
pub const SUPERBLOCK_B: u64 = 1;
/// Directory block.
pub const DIR_BLOCK: u64 = 2;
/// Allocation bitmap block.
pub const BITMAP_BLOCK: u64 = 3;
/// Journal header block.
pub const JOURNAL_HEADER_BLOCK: u64 = 4;
/// First journal payload block.
pub const JOURNAL_DATA_START: u64 = 5;
/// Maximum number of blocks changed by one transaction.
pub const MAX_TXN_BLOCKS: usize = 20;
/// First file data block.
pub const DATA_START: u64 = JOURNAL_DATA_START + MAX_TXN_BLOCKS as u64;
/// Maximum number of directory entries.
pub const MAX_FILES: usize = 64;
/// Directory entry size in bytes.
pub const ENTRY_SIZE: usize = 64;
/// Maximum size of one writable file in bytes.
pub const MAX_FILE_SIZE: usize = 16 * BLOCK_SIZE;
/// Maximum number of blocks in one file.
pub const MAX_FILE_BLOCKS: u64 = (MAX_FILE_SIZE / BLOCK_SIZE) as u64;
/// Directory entry kind for a regular file.
pub const KIND_FILE: u32 = 1;
/// Maximum number of blocks addressable by the 4096-byte bitmap.
pub const MAX_VOLUME_BLOCKS: u64 = (BLOCK_SIZE * 8) as u64;
const RESERVED_BITMAP_BYTES: usize = 4096;

const SUPERBLOCK_RESERVED_START: usize = 40;
const SUPERBLOCK_RESERVED_END: usize = 60;
const SUPERBLOCK_CRC_OFFSET: usize = 60;
const SUPERBLOCK_HEADER_BYTES: usize = 64;

const JOURNAL_RESERVED_START: usize = 24;
const JOURNAL_RESERVED_END: usize = 32;
const JOURNAL_TARGETS_OFFSET: usize = 32;
const JOURNAL_CRCS_OFFSET: usize = 112;
const JOURNAL_CRC_OFFSET: usize = 192;
const JOURNAL_HEADER_BYTES: usize = 196;

fn read_u32(data: &[u8], offset: usize) -> u32 {
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&data[offset..offset + 4]);
    u32::from_le_bytes(bytes)
}

fn read_u64(data: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[offset..offset + 8]);
    u64::from_le_bytes(bytes)
}

fn write_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(data: &mut [u8], offset: usize, value: u64) {
    data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn zero_block() -> Vec<u8> {
    vec![0u8; BLOCK_SIZE]
}

fn is_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&byte| byte == 0)
}

fn slot_for(generation: u64) -> u64 {
    if generation & 1 == 1 {
        SUPERBLOCK_A
    } else {
        SUPERBLOCK_B
    }
}

fn bit_is_set(bitmap: &[u8], block: u64) -> bool {
    let index = block as usize;
    (bitmap[index / 8] >> (index % 8)) & 1 != 0
}

fn set_bit(bitmap: &mut [u8], block: u64) {
    let index = block as usize;
    bitmap[index / 8] |= 1 << (index % 8);
}

fn clear_bit(bitmap: &mut [u8], block: u64) {
    let index = block as usize;
    bitmap[index / 8] &= !(1 << (index % 8));
}

fn blocks_for_size(size: u64) -> u64 {
    size.div_ceil(BLOCK_SIZE as u64)
}

#[derive(Clone, Copy)]
struct Superblock {
    generation: u64,
    total_blocks: u64,
    dir_crc: u32,
    bitmap_crc: u32,
}

impl Superblock {
    fn encode(&self) -> Vec<u8> {
        let mut block = zero_block();
        block[0..8].copy_from_slice(&MAGIC);
        write_u32(&mut block, 8, VERSION);
        write_u32(&mut block, 12, BLOCK_SIZE as u32);
        write_u64(&mut block, 16, self.generation);
        write_u64(&mut block, 24, self.total_blocks);
        write_u32(&mut block, 32, self.dir_crc);
        write_u32(&mut block, 36, self.bitmap_crc);
        let crc = crc32(&block[..SUPERBLOCK_CRC_OFFSET]);
        write_u32(&mut block, SUPERBLOCK_CRC_OFFSET, crc);
        block
    }

    fn parse(block: &[u8]) -> Result<Self, &'static str> {
        if block.len() != BLOCK_SIZE {
            return Err("bad-superblock");
        }
        if block[0..8] != MAGIC {
            return Err("bad-magic");
        }
        if read_u32(block, 8) != VERSION {
            return Err("bad-version");
        }
        if read_u32(block, 12) != BLOCK_SIZE as u32 {
            return Err("bad-block-size");
        }
        if !is_zero(&block[SUPERBLOCK_RESERVED_START..SUPERBLOCK_RESERVED_END])
            || !is_zero(&block[SUPERBLOCK_HEADER_BYTES..])
        {
            return Err("bad-superblock");
        }
        if crc32(&block[..SUPERBLOCK_CRC_OFFSET]) != read_u32(block, SUPERBLOCK_CRC_OFFSET) {
            return Err("bad-superblock-crc");
        }
        Ok(Self {
            generation: read_u64(block, 16),
            total_blocks: read_u64(block, 24),
            dir_crc: read_u32(block, 32),
            bitmap_crc: read_u32(block, 36),
        })
    }
}

#[derive(Clone, Copy)]
struct JournalHeader {
    sequence: u64,
    count: usize,
    targets: [u32; MAX_TXN_BLOCKS],
    crcs: [u32; MAX_TXN_BLOCKS],
}

impl JournalHeader {
    fn encode(&self) -> Vec<u8> {
        let mut block = zero_block();
        block[0..8].copy_from_slice(&JOURNAL_MAGIC);
        write_u32(&mut block, 8, JOURNAL_VERSION);
        write_u32(&mut block, 12, self.count as u32);
        write_u64(&mut block, 16, self.sequence);
        for index in 0..self.count {
            write_u32(
                &mut block,
                JOURNAL_TARGETS_OFFSET + index * 4,
                self.targets[index],
            );
            write_u32(
                &mut block,
                JOURNAL_CRCS_OFFSET + index * 4,
                self.crcs[index],
            );
        }
        let crc = crc32(&block[..JOURNAL_CRC_OFFSET]);
        write_u32(&mut block, JOURNAL_CRC_OFFSET, crc);
        block
    }

    fn parse(block: &[u8]) -> Result<Self, &'static str> {
        if block.len() != BLOCK_SIZE {
            return Err("bad-journal");
        }
        if block[0..8] != JOURNAL_MAGIC {
            return Err("bad-journal-magic");
        }
        if read_u32(block, 8) != JOURNAL_VERSION {
            return Err("bad-journal-version");
        }
        let count = read_u32(block, 12) as usize;
        if count == 0 || count > MAX_TXN_BLOCKS {
            return Err("bad-journal-count");
        }
        if !is_zero(&block[JOURNAL_RESERVED_START..JOURNAL_RESERVED_END])
            || !is_zero(&block[JOURNAL_HEADER_BYTES..])
        {
            return Err("bad-journal");
        }
        if crc32(&block[..JOURNAL_CRC_OFFSET]) != read_u32(block, JOURNAL_CRC_OFFSET) {
            return Err("bad-journal-crc");
        }
        let mut targets = [0u32; MAX_TXN_BLOCKS];
        let mut crcs = [0u32; MAX_TXN_BLOCKS];
        for index in 0..count {
            targets[index] = read_u32(block, JOURNAL_TARGETS_OFFSET + index * 4);
            crcs[index] = read_u32(block, JOURNAL_CRCS_OFFSET + index * 4);
        }
        Ok(Self {
            sequence: read_u64(block, 16),
            count,
            targets,
            crcs,
        })
    }
}

#[derive(Clone, Copy)]
struct DirEntry {
    name: [u8; 32],
    name_len: usize,
    size: u32,
    first_block: u32,
    kind: u32,
    data_crc: u32,
}

impl DirEntry {
    fn name_slice(&self) -> &[u8] {
        &self.name[..self.name_len]
    }

    fn empty() -> Self {
        Self {
            name: [0; 32],
            name_len: 0,
            size: 0,
            first_block: 0,
            kind: KIND_FILE,
            data_crc: 0,
        }
    }
}

/// File details returned by `stat` and `list`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileStat {
    pub size: u64,
    pub blocks: u64,
    pub crc32: u32,
}

/// Directory listing entry with a NUL-padded 32-byte name.
pub struct FileInfo {
    pub name: [u8; 32],
    pub size: u64,
}

fn parse_entry(block: &[u8], index: usize) -> Result<Option<DirEntry>, &'static str> {
    if block.len() != BLOCK_SIZE || index >= MAX_FILES {
        return Err("bad-directory");
    }
    let base = index * ENTRY_SIZE;
    let raw = &block[base..base + ENTRY_SIZE];
    if raw[0] == 0 {
        if !is_zero(raw) {
            return Err("bad-entry");
        }
        return Ok(None);
    }
    let Some(nul) = raw[..32].iter().position(|&byte| byte == 0) else {
        return Err("bad-name");
    };
    if nul == 0 || !is_zero(&raw[nul..32]) {
        return Err("bad-name");
    }
    let name = &raw[..nul];
    if !valid_name(name) {
        return Err("bad-name");
    }
    let kind = read_u32(raw, 40);
    if kind != KIND_FILE {
        return Err("bad-kind");
    }
    if !is_zero(&raw[48..ENTRY_SIZE]) {
        return Err("bad-entry");
    }
    let mut name_bytes = [0u8; 32];
    name_bytes[..nul].copy_from_slice(name);
    Ok(Some(DirEntry {
        name: name_bytes,
        name_len: nul,
        size: read_u32(raw, 32),
        first_block: read_u32(raw, 36),
        kind,
        data_crc: read_u32(raw, 44),
    }))
}

fn write_entry(block: &mut [u8], index: usize, entry: &DirEntry) {
    let base = index * ENTRY_SIZE;
    block[base..base + ENTRY_SIZE].fill(0);
    block[base..base + entry.name_len].copy_from_slice(&entry.name[..entry.name_len]);
    write_u32(block, base + 32, entry.size);
    write_u32(block, base + 36, entry.first_block);
    write_u32(block, base + 40, entry.kind);
    write_u32(block, base + 44, entry.data_crc);
}

fn parse_entries(dir: &[u8]) -> Result<Vec<DirEntry>, &'static str> {
    let mut entries = Vec::new();
    let mut ended = false;
    for index in 0..MAX_FILES {
        match parse_entry(dir, index)? {
            Some(entry) => {
                if ended {
                    return Err("unsorted-directory");
                }
                if let Some(previous) = entries.last() {
                    let previous: &DirEntry = previous;
                    match previous.name_slice().cmp(entry.name_slice()) {
                        Ordering::Less => {}
                        Ordering::Equal => return Err("duplicate-name"),
                        Ordering::Greater => return Err("unsorted-directory"),
                    }
                }
                entries.push(entry);
            }
            None => ended = true,
        }
    }
    Ok(entries)
}

fn validate_entry_range(entry: &DirEntry, total_blocks: u64) -> Result<u64, &'static str> {
    let size = u64::from(entry.size);
    if size > MAX_FILE_SIZE as u64 {
        return Err("bad-file-size");
    }
    if size == 0 {
        if entry.first_block != 0 || entry.data_crc != 0 {
            return Err("bad-file-range");
        }
        return Ok(0);
    }
    let blocks = blocks_for_size(size);
    if blocks > MAX_FILE_BLOCKS {
        return Err("bad-file-size");
    }
    let first = u64::from(entry.first_block);
    let end = first.checked_add(blocks).ok_or("bad-file-range")?;
    if first < DATA_START || end > total_blocks {
        return Err("bad-file-range");
    }
    Ok(blocks)
}

fn expected_bitmap(entries: &[DirEntry], total_blocks: u64) -> Result<Vec<u8>, &'static str> {
    let mut bitmap = vec![0u8; RESERVED_BITMAP_BYTES];
    for block in 0..DATA_START {
        set_bit(&mut bitmap, block);
    }
    for entry in entries {
        let blocks = validate_entry_range(entry, total_blocks)?;
        let first = u64::from(entry.first_block);
        for block in first..first + blocks {
            if bit_is_set(&bitmap, block) {
                return Err("overlapping-files");
            }
            set_bit(&mut bitmap, block);
        }
    }
    Ok(bitmap)
}

fn read_entry_contents<D: BlockDevice>(
    disk: &mut D,
    entry: &DirEntry,
) -> Result<Vec<u8>, &'static str> {
    let size = entry.size as usize;
    let mut out = vec![0u8; size];
    if size == 0 {
        return Ok(out);
    }
    let blocks = blocks_for_size(size as u64);
    let mut block_buffer = vec![0u8; BLOCK_SIZE];
    for index in 0..blocks {
        disk.read_block(u64::from(entry.first_block) + index, &mut block_buffer)?;
        let start = index as usize * BLOCK_SIZE;
        let count = (size - start).min(BLOCK_SIZE);
        out[start..start + count].copy_from_slice(&block_buffer[..count]);
    }
    Ok(out)
}

fn validate_fs<D: BlockDevice>(
    disk: &mut D,
    dir: &[u8],
    bitmap: &[u8],
    total_blocks: u64,
) -> Result<Vec<DirEntry>, &'static str> {
    if dir.len() != BLOCK_SIZE || bitmap.len() != BLOCK_SIZE {
        return Err("bad-metadata");
    }
    let entries = parse_entries(dir)?;
    let expected = expected_bitmap(&entries, total_blocks)?;
    if bitmap != expected.as_slice() {
        return Err("bad-bitmap");
    }
    for entry in &entries {
        if entry.size == 0 {
            continue;
        }
        let data = read_entry_contents(disk, entry)?;
        if crc32(&data) != entry.data_crc {
            return Err("bad-file-crc");
        }
    }
    Ok(entries)
}

fn write_superblock<D: BlockDevice>(
    disk: &mut D,
    slot: u64,
    superblock: &Superblock,
) -> Result<(), &'static str> {
    disk.write_block(slot, &superblock.encode())
}

/// Validate directory, bitmap, and file CRCs for a journal transaction before
/// any target block or the recovered superblock is written. Data blocks in
/// the transaction are read from the journal payload; untouched blocks are
/// read from the disk.
fn validate_recovered<D: BlockDevice>(
    disk: &mut D,
    header: &JournalHeader,
    payloads: &[Vec<u8>],
    dir_index: usize,
    bitmap_index: usize,
    total_blocks: u64,
) -> Result<(), &'static str> {
    let dir = &payloads[dir_index];
    let bitmap = &payloads[bitmap_index];
    if dir.len() != BLOCK_SIZE || bitmap.len() != BLOCK_SIZE {
        return Err("bad-metadata");
    }
    let entries = parse_entries(dir)?;
    let expected = expected_bitmap(&entries, total_blocks)?;
    if bitmap[..] != expected[..] {
        return Err("bad-bitmap");
    }
    let mut block_buffer = vec![0u8; BLOCK_SIZE];
    for entry in &entries {
        if entry.size == 0 {
            continue;
        }
        let size = entry.size as usize;
        let blocks = blocks_for_size(entry.size as u64);
        let first = u64::from(entry.first_block);
        let mut data = vec![0u8; size];
        for index in 0..blocks {
            let target = first + index;
            let journal_pos = header.targets[..header.count]
                .iter()
                .position(|&block| u64::from(block) == target);
            let source: &[u8] = if let Some(position) = journal_pos {
                &payloads[position]
            } else {
                disk.read_block(target, &mut block_buffer)?;
                &block_buffer
            };
            let start = index as usize * BLOCK_SIZE;
            let count = (size - start).min(BLOCK_SIZE);
            data[start..start + count].copy_from_slice(&source[..count]);
        }
        if crc32(&data) != entry.data_crc {
            return Err("bad-file-crc");
        }
    }
    Ok(())
}

fn valid_journal_target(target: u64, total_blocks: u64) -> bool {
    target == DIR_BLOCK || target == BITMAP_BLOCK || (target >= DATA_START && target < total_blocks)
}

struct JournalTarget {
    block: u64,
    data: Vec<u8>,
}

/// An open writable RustyFS volume.
pub struct Rfs<D: BlockDevice> {
    disk: D,
    total_blocks: u64,
    generation: u64,
    dir: Vec<u8>,
    bitmap: Vec<u8>,
    failed: bool,
}

/// Mount details returned when a volume is opened or formatted.
pub struct MountInfo {
    pub fresh: bool,
}

impl<D: BlockDevice> Rfs<D> {
    /// Format a blank device as RustyFS version 2.
    fn format(mut disk: D) -> Result<Self, &'static str> {
        let total_blocks = disk.block_count().min(MAX_VOLUME_BLOCKS);
        if total_blocks <= DATA_START {
            return Err("disk-too-small");
        }
        let dir = zero_block();
        let mut bitmap = zero_block();
        for block in 0..DATA_START {
            set_bit(&mut bitmap, block);
        }
        let journal = zero_block();
        disk.write_block(DIR_BLOCK, &dir)?;
        disk.write_block(BITMAP_BLOCK, &bitmap)?;
        disk.write_block(JOURNAL_HEADER_BLOCK, &journal)?;
        disk.write_block(SUPERBLOCK_B, &zero_block())?;
        let superblock = Superblock {
            generation: 1,
            total_blocks,
            dir_crc: crc32(&dir),
            bitmap_crc: crc32(&bitmap),
        };
        write_superblock(&mut disk, SUPERBLOCK_A, &superblock)?;
        disk.flush()?;
        Ok(Self {
            disk,
            total_blocks,
            generation: 1,
            dir,
            bitmap,
            failed: false,
        })
    }

    fn read_two_superblocks(disk: &mut D) -> Result<(Vec<u8>, Vec<u8>), &'static str> {
        let mut first = zero_block();
        let mut second = zero_block();
        disk.read_block(SUPERBLOCK_A, &mut first)?;
        disk.read_block(SUPERBLOCK_B, &mut second)?;
        Ok((first, second))
    }

    /// Open an existing volume, recover a pending journal, or format a blank
    /// device.
    pub fn open_or_format(mut disk: D) -> Result<(Self, MountInfo), &'static str> {
        let (first, second) = Self::read_two_superblocks(&mut disk)?;
        let first_ok = Superblock::parse(&first).ok();
        let second_ok = Superblock::parse(&second).ok();
        let mut superblock = match (first_ok, second_ok) {
            (Some(a), Some(b)) => {
                if b.generation > a.generation {
                    b
                } else {
                    a
                }
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => {
                if is_zero(&first) && is_zero(&second) {
                    let volume = Self::format(disk)?;
                    return Ok((volume, MountInfo { fresh: true }));
                }
                return Err("bad-superblock");
            }
        };
        if superblock.generation == 0 {
            return Err("bad-superblock");
        }
        if superblock.total_blocks <= DATA_START || superblock.total_blocks > disk.block_count() {
            return Err("bad-total-blocks");
        }
        if superblock.total_blocks > MAX_VOLUME_BLOCKS {
            return Err("bad-total-blocks");
        }
        let total_blocks = superblock.total_blocks;

        let mut journal_block = zero_block();
        disk.read_block(JOURNAL_HEADER_BLOCK, &mut journal_block)?;
        if journal_block[0..8] == JOURNAL_MAGIC {
            if let Ok(header) = JournalHeader::parse(&journal_block) {
                if header.sequence >= superblock.generation {
                    if header.sequence > superblock.generation.saturating_add(1) {
                        return Err("bad-journal-sequence");
                    }
                    let mut payloads: Vec<Vec<u8>> = Vec::new();
                    let mut dir_index = None;
                    let mut bitmap_index = None;
                    for index in 0..header.count {
                        let target = u64::from(header.targets[index]);
                        if !valid_journal_target(target, total_blocks) {
                            return Err("bad-journal-target");
                        }
                        for earlier in 0..index {
                            if header.targets[earlier] == header.targets[index] {
                                return Err("bad-journal-target");
                            }
                        }
                        let mut payload = zero_block();
                        disk.read_block(JOURNAL_DATA_START + index as u64, &mut payload)?;
                        if crc32(&payload) != header.crcs[index] {
                            return Err("bad-journal-crc");
                        }
                        if target == DIR_BLOCK {
                            dir_index = Some(index);
                        } else if target == BITMAP_BLOCK {
                            bitmap_index = Some(index);
                        }
                        payloads.push(payload);
                    }
                    let (Some(dir_index), Some(bitmap_index)) = (dir_index, bitmap_index) else {
                        return Err("bad-journal-target");
                    };
                    validate_recovered(
                        &mut disk,
                        &header,
                        &payloads,
                        dir_index,
                        bitmap_index,
                        total_blocks,
                    )
                    .map_err(|_| "bad-recovered-fs")?;
                    for (index, payload) in payloads.iter().enumerate() {
                        disk.write_block(u64::from(header.targets[index]), payload)?;
                    }
                    disk.flush()?;
                    if header.sequence > superblock.generation {
                        superblock = Superblock {
                            generation: header.sequence,
                            total_blocks,
                            dir_crc: crc32(&payloads[dir_index]),
                            bitmap_crc: crc32(&payloads[bitmap_index]),
                        };
                        write_superblock(&mut disk, slot_for(superblock.generation), &superblock)?;
                        disk.flush()?;
                    }
                    disk.write_block(JOURNAL_HEADER_BLOCK, &zero_block())?;
                    disk.flush()?;
                }
            }
        }

        let mut dir = zero_block();
        let mut bitmap = zero_block();
        disk.read_block(DIR_BLOCK, &mut dir)?;
        disk.read_block(BITMAP_BLOCK, &mut bitmap)?;
        if crc32(&dir) != superblock.dir_crc
            || crc32(&bitmap) != superblock.bitmap_crc
            || dir.len() != BLOCK_SIZE
            || bitmap.len() != BLOCK_SIZE
        {
            return Err("bad-metadata");
        }
        validate_fs(&mut disk, &dir, &bitmap, total_blocks)?;
        let info = MountInfo { fresh: false };
        Ok((
            Self {
                disk,
                total_blocks,
                generation: superblock.generation,
                dir,
                bitmap,
                failed: false,
            },
            info,
        ))
    }

    /// Total blocks in this volume.
    pub fn total_blocks(&self) -> u64 {
        self.total_blocks
    }

    /// Current committed generation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Borrow the backing device (used by crash-recovery tests).
    pub fn device(&self) -> &D {
        &self.disk
    }

    fn find_index(&self, name: &[u8]) -> Result<Option<usize>, &'static str> {
        if !valid_name(name) {
            return Err("bad-name");
        }
        let entries = parse_entries(&self.dir)?;
        for (index, entry) in entries.iter().enumerate() {
            if entry.name_slice() == name {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    fn ensure_healthy(&self) -> Result<(), &'static str> {
        if self.failed {
            return Err("io-failed");
        }
        Ok(())
    }

    /// Number of files in the volume.
    pub fn file_count(&self) -> u64 {
        if self.failed {
            return 0;
        }
        parse_entries(&self.dir)
            .map(|e| e.len() as u64)
            .unwrap_or(0)
    }

    /// List one file by directory index.
    pub fn list(&self, index: u64) -> Result<Option<FileInfo>, &'static str> {
        self.ensure_healthy()?;
        let entries = parse_entries(&self.dir)?;
        let Ok(index) = usize::try_from(index) else {
            return Ok(None);
        };
        let Some(entry) = entries.get(index) else {
            return Ok(None);
        };
        validate_entry_range(entry, self.total_blocks)?;
        Ok(Some(FileInfo {
            name: entry.name,
            size: u64::from(entry.size),
        }))
    }

    /// File size, block count, and CRC-32 by name.
    pub fn stat(&self, name: &[u8]) -> Result<FileStat, &'static str> {
        self.ensure_healthy()?;
        let Some(index) = self.find_index(name)? else {
            return Err("not-found");
        };
        let entries = parse_entries(&self.dir)?;
        let entry = &entries[index];
        Ok(FileStat {
            size: u64::from(entry.size),
            blocks: validate_entry_range(entry, self.total_blocks)?,
            crc32: entry.data_crc,
        })
    }

    /// Read at most `buffer.len()` bytes at `offset`. An offset past the end
    /// is rejected; reading at exactly the end returns zero bytes.
    pub fn read_at(
        &mut self,
        name: &[u8],
        offset: u64,
        buffer: &mut [u8],
    ) -> Result<usize, &'static str> {
        self.ensure_healthy()?;
        let Some(index) = self.find_index(name)? else {
            return Err("not-found");
        };
        let entries = parse_entries(&self.dir)?;
        let entry = entries[index];
        let size = u64::from(entry.size);
        if offset > size {
            return Err("bad-offset");
        }
        let available = size - offset;
        let count = (buffer.len() as u64).min(available) as usize;
        if count == 0 {
            return Ok(0);
        }
        let mut block_buffer = vec![0u8; BLOCK_SIZE];
        let mut copied = 0usize;
        while copied < count {
            let position = offset + copied as u64;
            let relative_block = position / BLOCK_SIZE as u64;
            let in_block = (position % BLOCK_SIZE as u64) as usize;
            let chunk = (count - copied).min(BLOCK_SIZE - in_block);
            self.disk.read_block(
                u64::from(entry.first_block) + relative_block,
                &mut block_buffer,
            )?;
            buffer[copied..copied + chunk]
                .copy_from_slice(&block_buffer[in_block..in_block + chunk]);
            copied += chunk;
        }
        Ok(count)
    }

    /// Read a complete file into a new byte vector.
    pub fn read_file(&mut self, name: &[u8]) -> Result<Vec<u8>, &'static str> {
        self.ensure_healthy()?;
        let Some(index) = self.find_index(name)? else {
            return Err("not-found");
        };
        let entries = parse_entries(&self.dir)?;
        read_entry_contents(&mut self.disk, &entries[index])
    }

    /// Create an empty file. Fails with `exists` if the name is already used.
    pub fn create(&mut self, name: &[u8]) -> Result<(), &'static str> {
        self.ensure_healthy()?;
        if !valid_name(name) {
            return Err("bad-name");
        }
        let entries = parse_entries(&self.dir)?;
        for entry in &entries {
            if entry.name_slice() == name {
                return Err("exists");
            }
        }
        let used = entries.len();
        if used >= MAX_FILES {
            return Err("too-many-files");
        }
        let mut insert_at = used;
        for (index, entry) in entries.iter().enumerate() {
            if name < entry.name_slice() {
                insert_at = index;
                break;
            }
        }
        let mut proposed = self.dir.clone();
        for index in (insert_at..used).rev() {
            let source = index * ENTRY_SIZE;
            let destination = (index + 1) * ENTRY_SIZE;
            proposed.copy_within(source..source + ENTRY_SIZE, destination);
        }
        let mut new_entry = DirEntry::empty();
        new_entry.name_len = name.len();
        new_entry.name[..name.len()].copy_from_slice(name);
        write_entry(&mut proposed, insert_at, &new_entry);
        self.commit(proposed, self.bitmap.clone(), Vec::new())
    }

    /// Remove a file and release its data blocks.
    pub fn remove(&mut self, name: &[u8]) -> Result<(), &'static str> {
        self.ensure_healthy()?;
        let Some(index) = self.find_index(name)? else {
            return Err("not-found");
        };
        let entries = parse_entries(&self.dir)?;
        let entry = entries[index];
        let blocks = validate_entry_range(&entry, self.total_blocks)?;
        let mut proposed_dir = self.dir.clone();
        for slot in index..entries.len() - 1 {
            let source = (slot + 1) * ENTRY_SIZE;
            let destination = slot * ENTRY_SIZE;
            proposed_dir.copy_within(source..source + ENTRY_SIZE, destination);
        }
        let last = (entries.len() - 1) * ENTRY_SIZE;
        proposed_dir[last..last + ENTRY_SIZE].fill(0);
        let mut proposed_bitmap = self.bitmap.clone();
        let first = u64::from(entry.first_block);
        for block in first..first + blocks {
            clear_bit(&mut proposed_bitmap, block);
        }
        self.commit(proposed_dir, proposed_bitmap, Vec::new())
    }

    fn alloc_extent(bitmap: &mut [u8], total_blocks: u64, blocks: u64) -> Option<u64> {
        let mut run = 0u64;
        for block in DATA_START..total_blocks {
            if bit_is_set(bitmap, block) {
                run = 0;
            } else {
                run += 1;
                if run == blocks {
                    let start = block + 1 - blocks;
                    for allocated in start..=block {
                        set_bit(bitmap, allocated);
                    }
                    return Some(start);
                }
            }
        }
        None
    }

    /// Write bytes at `offset`, extending the file if needed. The existing
    /// extent is replaced by a newly allocated extent inside one journaled
    /// transaction.
    pub fn write_at(
        &mut self,
        name: &[u8],
        offset: u64,
        data: &[u8],
    ) -> Result<usize, &'static str> {
        self.ensure_healthy()?;
        let Some(index) = self.find_index(name)? else {
            return Err("not-found");
        };
        let entries = parse_entries(&self.dir)?;
        let entry = entries[index];
        let old_size = u64::from(entry.size);
        let old_blocks = validate_entry_range(&entry, self.total_blocks)?;
        if offset > old_size {
            return Err("bad-offset");
        }
        if data.is_empty() {
            return Ok(0);
        }
        let end = offset.checked_add(data.len() as u64).ok_or("too-large")?;
        let new_size = old_size.max(end);
        if new_size > MAX_FILE_SIZE as u64 {
            return Err("too-large");
        }
        let mut new_contents = vec![0u8; new_size as usize];
        if old_size > 0 {
            let old_contents = read_entry_contents(&mut self.disk, &entry)?;
            new_contents[..old_contents.len()].copy_from_slice(&old_contents);
        }
        new_contents[offset as usize..end as usize].copy_from_slice(data);

        let new_blocks = blocks_for_size(new_size);
        let mut proposed_bitmap = self.bitmap.clone();
        let old_first = u64::from(entry.first_block);
        for block in old_first..old_first + old_blocks {
            clear_bit(&mut proposed_bitmap, block);
        }
        let first_block = if new_blocks == 0 {
            0
        } else {
            Self::alloc_extent(&mut proposed_bitmap, self.total_blocks, new_blocks)
                .ok_or("no-space")?
        };

        let mut updated = entry;
        updated.size = new_size as u32;
        updated.first_block = first_block as u32;
        updated.data_crc = crc32(&new_contents);
        let mut proposed_dir = self.dir.clone();
        write_entry(&mut proposed_dir, index, &updated);

        let mut data_blocks = Vec::new();
        for block_index in 0..new_blocks {
            let mut block = zero_block();
            let start = block_index as usize * BLOCK_SIZE;
            let count = (new_contents.len() - start).min(BLOCK_SIZE);
            block[..count].copy_from_slice(&new_contents[start..start + count]);
            data_blocks.push(JournalTarget {
                block: first_block + block_index,
                data: block,
            });
        }
        self.commit(proposed_dir, proposed_bitmap, data_blocks)?;
        Ok(data.len())
    }

    /// Flush the backing device.
    pub fn sync(&mut self) -> Result<(), &'static str> {
        self.ensure_healthy()?;
        self.disk.flush()
    }

    fn commit(
        &mut self,
        new_dir: Vec<u8>,
        new_bitmap: Vec<u8>,
        data_blocks: Vec<JournalTarget>,
    ) -> Result<(), &'static str> {
        if self.failed {
            return Err("io-failed");
        }
        let result = self.commit_inner(new_dir, new_bitmap, data_blocks);
        if result.is_err() {
            // The journal or disk may now hold a partial transaction. Refuse
            // later calls until the volume is mounted again and recovered.
            self.failed = true;
        }
        result
    }

    fn commit_inner(
        &mut self,
        new_dir: Vec<u8>,
        new_bitmap: Vec<u8>,
        data_blocks: Vec<JournalTarget>,
    ) -> Result<(), &'static str> {
        let count = 2 + data_blocks.len();
        if count > MAX_TXN_BLOCKS {
            return Err("too-many-blocks");
        }
        let new_generation = self
            .generation
            .checked_add(1)
            .ok_or("generation-overflow")?;
        let mut targets: Vec<JournalTarget> = Vec::new();
        targets.push(JournalTarget {
            block: DIR_BLOCK,
            data: new_dir,
        });
        targets.push(JournalTarget {
            block: BITMAP_BLOCK,
            data: new_bitmap,
        });
        targets.extend(data_blocks);
        for index in 0..targets.len() {
            if targets[index].data.len() != BLOCK_SIZE {
                return Err("bad-block-buffer");
            }
            for earlier in 0..index {
                if targets[earlier].block == targets[index].block {
                    return Err("duplicate-target");
                }
            }
        }

        let mut header = JournalHeader {
            sequence: new_generation,
            count,
            targets: [0; MAX_TXN_BLOCKS],
            crcs: [0; MAX_TXN_BLOCKS],
        };
        for (index, target) in targets.iter().enumerate() {
            header.targets[index] = target.block as u32;
            header.crcs[index] = crc32(&target.data);
            self.disk
                .write_block(JOURNAL_DATA_START + index as u64, &target.data)?;
        }
        self.disk
            .write_block(JOURNAL_HEADER_BLOCK, &header.encode())?;
        self.disk.flush()?;

        for target in &targets {
            self.disk.write_block(target.block, &target.data)?;
        }
        self.disk.flush()?;

        let superblock = Superblock {
            generation: new_generation,
            total_blocks: self.total_blocks,
            dir_crc: crc32(&targets[0].data),
            bitmap_crc: crc32(&targets[1].data),
        };
        write_superblock(&mut self.disk, slot_for(new_generation), &superblock)?;
        self.disk.flush()?;

        self.disk.write_block(JOURNAL_HEADER_BLOCK, &zero_block())?;
        self.disk.flush()?;

        self.dir = core::mem::take(&mut targets[0].data);
        self.bitmap = core::mem::take(&mut targets[1].data);
        self.generation = new_generation;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Mounted volume and kernel API
// ---------------------------------------------------------------------------

static VOLUME: SpinLock<Option<Rfs<VirtioBlk>>> = SpinLock::new(None);

/// True when the persistent volume is mounted.
pub fn is_mounted() -> bool {
    VOLUME.lock().is_some()
}

fn with_volume<T>(
    operation: impl FnOnce(&mut Rfs<VirtioBlk>) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let mut guard = VOLUME.lock();
    let volume = guard.as_mut().ok_or("not-mounted")?;
    operation(volume)
}

/// Create an empty file on the mounted volume.
pub fn create(name: &[u8]) -> Result<(), &'static str> {
    with_volume(|volume| volume.create(name))
}

/// Read from a mounted file.
pub fn read_at(name: &[u8], offset: u64, buffer: &mut [u8]) -> Result<usize, &'static str> {
    with_volume(|volume| volume.read_at(name, offset, buffer))
}

/// Read a complete mounted file.
pub fn read_file(name: &[u8]) -> Result<Vec<u8>, &'static str> {
    with_volume(|volume| volume.read_file(name))
}

/// Write to a mounted file.
pub fn write_at(name: &[u8], offset: u64, data: &[u8]) -> Result<usize, &'static str> {
    with_volume(|volume| volume.write_at(name, offset, data))
}

/// Remove a file from the mounted volume.
pub fn remove(name: &[u8]) -> Result<(), &'static str> {
    with_volume(|volume| volume.remove(name))
}

/// Stat a file on the mounted volume.
pub fn stat(name: &[u8]) -> Result<FileStat, &'static str> {
    with_volume(|volume| volume.stat(name))
}

/// List one entry on the mounted volume.
pub fn list(index: u64) -> Result<Option<FileInfo>, &'static str> {
    with_volume(|volume| volume.list(index))
}

/// Flush the mounted volume.
pub fn sync() -> Result<(), &'static str> {
    with_volume(|volume| volume.sync())
}

/// Return the current file count, or zero when no volume is mounted.
pub fn file_count() -> u64 {
    with_volume(|volume| Ok(volume.file_count())).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Format tests, API tests, and crash-recovery tests
// ---------------------------------------------------------------------------

/// Results of virtio-blk probe, volume format/mount, API checks, and crash
/// tests.
pub struct VolumeInitResult {
    pub ok: bool,
    pub driver_ok: bool,
    pub driver_reason: &'static str,
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub io_base: u16,
    pub device_features: u32,
    pub queue_size: u16,
    pub flush: bool,
    pub capacity_sectors: u64,
    pub driver_blocks: u64,
    pub volume_ok: bool,
    pub reason: &'static str,
    pub fresh: bool,
    pub total_blocks: u64,
    pub journal_entries: u64,
    pub generation: u64,
    pub files: u64,
    pub boot_count: u64,
    pub previous_count: u64,
    pub persisted: bool,
    pub api_checks: u64,
    pub api_ok: bool,
    pub crash_cases: u64,
    pub crash_ok: bool,
    pub corrupt_rejected: u64,
    pub corrupt_ok: bool,
    pub sync_ok: bool,
}

impl VolumeInitResult {
    fn empty() -> Self {
        Self {
            ok: false,
            driver_ok: false,
            driver_reason: "none",
            bus: 0,
            slot: 0,
            function: 0,
            io_base: 0,
            device_features: 0,
            queue_size: 0,
            flush: false,
            capacity_sectors: 0,
            driver_blocks: 0,
            volume_ok: false,
            reason: "none",
            fresh: false,
            total_blocks: 0,
            journal_entries: MAX_TXN_BLOCKS as u64,
            generation: 0,
            files: 0,
            boot_count: 0,
            previous_count: 0,
            persisted: false,
            api_checks: 0,
            api_ok: false,
            crash_cases: 0,
            crash_ok: false,
            corrupt_rejected: 0,
            corrupt_ok: false,
            sync_ok: false,
        }
    }
}

struct CheckLog {
    checks: u64,
    ok: bool,
}

impl CheckLog {
    fn new() -> Self {
        Self {
            checks: 0,
            ok: true,
        }
    }

    fn check(&mut self, passed: bool) {
        self.checks += 1;
        if !passed {
            self.ok = false;
        }
    }
}

fn run_real_api_tests<D: BlockDevice>(volume: &mut Rfs<D>) -> Result<u64, &'static str> {
    let mut checks = CheckLog::new();
    let _ = volume.remove(b"selftest");
    let _ = volume.remove(b"selftest_big");

    let small = b"rustyfs phase 10\n";
    checks.check(volume.create(b"selftest").is_ok());
    checks.check(volume.create(b"selftest") == Err("exists"));
    checks.check(volume.write_at(b"selftest", 0, small) == Ok(small.len()));
    checks.check(volume.write_at(b"selftest", small.len() as u64, b"append") == Ok(6));
    let mut buffer = [0u8; 32];
    checks.check(matches!(
        volume.read_at(b"selftest", 0, &mut buffer),
        Ok(23) if &buffer[..23] == b"rustyfs phase 10\nappend"
    ));
    let mut part = [0u8; 7];
    checks.check(matches!(
        volume.read_at(b"selftest", 8, &mut part),
        Ok(7) if &part == b"phase 1"
    ));
    checks.check(volume.read_at(b"selftest", 23, &mut buffer) == Ok(0));
    checks.check(volume.read_at(b"selftest", 24, &mut buffer) == Err("bad-offset"));
    checks.check(
        volume
            .stat(b"selftest")
            .is_ok_and(|stat| stat.size == 23 && stat.blocks == 1),
    );
    checks.check(volume.stat(b"missing") == Err("not-found"));
    checks.check(parse_entries(&volume.dir).is_ok_and(|entries| {
        entries
            .iter()
            .any(|entry| entry.name_slice() == b"selftest" && entry.size == 23)
    }));

    let big: Vec<u8> = (0..9000).map(|index| ((index * 7) % 251) as u8).collect();
    checks.check(volume.create(b"selftest_big").is_ok());
    checks.check(volume.write_at(b"selftest_big", 0, &big) == Ok(big.len()));
    checks.check(
        volume
            .read_file(b"selftest_big")
            .is_ok_and(|contents| contents == big),
    );
    checks.check(
        volume
            .stat(b"selftest_big")
            .is_ok_and(|stat| stat.size == 9000 && stat.blocks == 3),
    );
    checks.check(volume.write_at(b"selftest", 30, b"x") == Err("bad-offset"));
    checks.check(volume.write_at(b"missing", 0, b"x") == Err("not-found"));
    checks.check(volume.create(b"Bad") == Err("bad-name"));
    let too_large = vec![0u8; MAX_FILE_SIZE + 1];
    checks.check(volume.write_at(b"selftest_big", 0, &too_large) == Err("too-large"));
    checks.check(volume.remove(b"selftest").is_ok());
    checks.check(volume.remove(b"selftest") == Err("not-found"));
    checks.check(volume.remove(b"selftest_big").is_ok());
    checks.check(volume.stat(b"selftest_big") == Err("not-found"));
    checks.check(volume.sync().is_ok());
    if checks.ok {
        Ok(checks.checks)
    } else {
        Err("api-check-failed")
    }
}

fn update_boot_counter<D: BlockDevice>(
    volume: &mut Rfs<D>,
    fresh: bool,
) -> Result<(u64, u64, bool), &'static str> {
    if fresh {
        volume.create(b"boot_count")?;
        volume.write_at(b"boot_count", 0, b"1")?;
        let readback = volume.read_file(b"boot_count")?;
        if readback != b"1" {
            return Err("boot-counter-readback");
        }
        volume.sync()?;
        return Ok((1, 0, false));
    }
    let old = volume.read_file(b"boot_count")?;
    let text = core::str::from_utf8(&old).map_err(|_| "bad-boot-counter")?;
    let previous: u64 = text.trim().parse().map_err(|_| "bad-boot-counter")?;
    if previous == 0 {
        return Err("bad-boot-counter");
    }
    let next = previous.checked_add(1).ok_or("boot-counter-overflow")?;
    let next_text = format!("{next}");
    volume.write_at(b"boot_count", 0, next_text.as_bytes())?;
    let readback = volume.read_file(b"boot_count")?;
    if readback != next_text.as_bytes() {
        return Err("boot-counter-readback");
    }
    volume.sync()?;
    Ok((next, previous, true))
}

#[derive(Clone, Copy)]
enum TestFailMode {
    Skip,
    Torn(usize),
}

struct TestDisk {
    bytes: Vec<u8>,
    total_blocks: u64,
    ops: u64,
    fail_at: Option<u64>,
    fail_mode: Option<TestFailMode>,
}

impl TestDisk {
    fn blank(total_blocks: u64) -> Self {
        Self {
            bytes: vec![0u8; total_blocks as usize * BLOCK_SIZE],
            total_blocks,
            ops: 0,
            fail_at: None,
            fail_mode: None,
        }
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(BLOCK_SIZE) {
            return Err("bad-test-disk");
        }
        Ok(Self {
            bytes: bytes.to_vec(),
            total_blocks: (bytes.len() / BLOCK_SIZE) as u64,
            ops: 0,
            fail_at: None,
            fail_mode: None,
        })
    }

    fn failing(bytes: &[u8], fail_at: u64, mode: TestFailMode) -> Result<Self, &'static str> {
        let mut disk = Self::from_bytes(bytes)?;
        disk.fail_at = Some(fail_at);
        disk.fail_mode = Some(mode);
        Ok(disk)
    }

    fn fail(&mut self) -> bool {
        let current = self.ops;
        self.ops += 1;
        self.fail_at == Some(current)
    }
}

impl BlockDevice for TestDisk {
    fn block_count(&self) -> u64 {
        self.total_blocks
    }

    fn read_block(&mut self, block: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        if buffer.len() != BLOCK_SIZE {
            return Err("bad-block-buffer");
        }
        if block >= self.total_blocks {
            return Err("bad-block");
        }
        let start = block as usize * BLOCK_SIZE;
        buffer.copy_from_slice(&self.bytes[start..start + BLOCK_SIZE]);
        Ok(())
    }

    fn write_block(&mut self, block: u64, data: &[u8]) -> Result<(), &'static str> {
        if data.len() != BLOCK_SIZE {
            return Err("bad-block-buffer");
        }
        if block >= self.total_blocks {
            return Err("bad-block");
        }
        if self.fail() {
            if let Some(TestFailMode::Torn(count)) = self.fail_mode {
                let start = block as usize * BLOCK_SIZE;
                let count = count.min(BLOCK_SIZE);
                self.bytes[start..start + count].copy_from_slice(&data[..count]);
            }
            return Err("injected-io");
        }
        let start = block as usize * BLOCK_SIZE;
        self.bytes[start..start + BLOCK_SIZE].copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), &'static str> {
        if self.fail() {
            return Err("injected-io");
        }
        Ok(())
    }
}

fn crash_scenario(
    base_bytes: &[u8],
    name: &[u8],
    old_expected: &[u8],
    new_expected: &[u8],
    other_name: &[u8],
    other_expected: &[u8],
    total_ops: u64,
) -> Result<u64, &'static str> {
    let mut cases = 0u64;
    let modes = [TestFailMode::Skip, TestFailMode::Torn(137)];
    for mode in modes {
        for fail_at in 0..total_ops {
            let disk = TestDisk::failing(base_bytes, fail_at, mode)?;
            let (mut volume, _) = Rfs::open_or_format(disk)?;
            if volume.write_at(name, 0, new_expected).is_ok() {
                return Err("crash-not-triggered");
            }
            let snapshot = volume.device().bytes.clone();
            if volume.write_at(name, 0, b"poisoned").is_ok()
                || volume.sync().is_ok()
                || volume.device().bytes != snapshot
            {
                return Err("volume-not-poisoned");
            }
            drop(volume);
            let recovered_disk = TestDisk::from_bytes(&snapshot)?;
            drop(snapshot);
            let (mut recovered, _) = Rfs::open_or_format(recovered_disk)?;
            let content = recovered.read_file(name)?;
            if content != old_expected && content != new_expected {
                return Err("bad-crash-state");
            }
            if recovered.read_file(other_name)? != other_expected {
                return Err("bad-crash-other-file");
            }
            recovered.write_at(name, 0, b"after-crash")?;
            if !recovered.read_file(name)?.starts_with(b"after-crash") {
                return Err("crash-recovery-write-failed");
            }
            cases += 1;
        }
    }
    Ok(cases)
}

fn crash_create_scenario(
    base_bytes: &[u8],
    name: &[u8],
    alpha: &[u8],
    keep: &[u8],
    total_ops: u64,
) -> Result<u64, &'static str> {
    let mut cases = 0u64;
    let modes = [TestFailMode::Skip, TestFailMode::Torn(137)];
    for mode in modes {
        for fail_at in 0..total_ops {
            let disk = TestDisk::failing(base_bytes, fail_at, mode)?;
            let (mut volume, _) = Rfs::open_or_format(disk)?;
            if volume.create(name).is_ok() {
                return Err("crash-create-not-triggered");
            }
            let snapshot = volume.device().bytes.clone();
            if volume.create(name).is_ok()
                || volume.sync().is_ok()
                || volume.device().bytes != snapshot
            {
                return Err("volume-not-poisoned");
            }
            drop(volume);
            let (mut recovered, _) = Rfs::open_or_format(TestDisk::from_bytes(&snapshot)?)?;
            if recovered.read_file(b"alpha")? != alpha || recovered.read_file(b"keep")? != keep {
                return Err("bad-create-crash-other-file");
            }
            match recovered.stat(name) {
                Ok(stat) if stat.size == 0 && stat.blocks == 0 => {}
                Err("not-found") => {}
                _ => return Err("bad-create-crash-state"),
            }
            recovered.create(b"after-crash")?;
            recovered.write_at(b"after-crash", 0, b"ok")?;
            if recovered.read_file(b"after-crash")? != b"ok" {
                return Err("crash-create-recovery-write-failed");
            }
            cases += 1;
        }
    }
    Ok(cases)
}

fn crash_remove_scenario(
    base_bytes: &[u8],
    name: &[u8],
    old_expected: &[u8],
    keep: &[u8],
    total_ops: u64,
) -> Result<u64, &'static str> {
    let mut cases = 0u64;
    let modes = [TestFailMode::Skip, TestFailMode::Torn(137)];
    for mode in modes {
        for fail_at in 0..total_ops {
            let disk = TestDisk::failing(base_bytes, fail_at, mode)?;
            let (mut volume, _) = Rfs::open_or_format(disk)?;
            if volume.remove(name).is_ok() {
                return Err("crash-remove-not-triggered");
            }
            let snapshot = volume.device().bytes.clone();
            if volume.remove(name).is_ok()
                || volume.sync().is_ok()
                || volume.device().bytes != snapshot
            {
                return Err("volume-not-poisoned");
            }
            drop(volume);
            let (mut recovered, _) = Rfs::open_or_format(TestDisk::from_bytes(&snapshot)?)?;
            match recovered.read_file(name) {
                Ok(content) if content == old_expected => {}
                Err("not-found") => {}
                _ => return Err("bad-remove-crash-state"),
            }
            if recovered.read_file(b"keep")? != keep {
                return Err("bad-remove-crash-other-file");
            }
            recovered.create(b"after-crash")?;
            recovered.write_at(b"after-crash", 0, b"ok")?;
            if recovered.read_file(b"after-crash")? != b"ok" {
                return Err("crash-remove-recovery-write-failed");
            }
            cases += 1;
        }
    }
    Ok(cases)
}

fn run_crash_tests() -> Result<(u64, u64), &'static str> {
    const SMALL_BLOCKS: u64 = 48;
    let old_alpha = b"old-alpha".to_vec();
    let new_alpha = b"new-alpha-value".to_vec();
    let old_keep: Vec<u8> = (0..5000).map(|index| (index % 251) as u8).collect();
    let new_keep: Vec<u8> = (0..9000).map(|index| ((index * 3) % 251) as u8).collect();
    let base_bytes = {
        let (mut base, _) = Rfs::open_or_format(TestDisk::blank(SMALL_BLOCKS))?;
        base.create(b"alpha")?;
        base.write_at(b"alpha", 0, &old_alpha)?;
        base.create(b"keep")?;
        base.write_at(b"keep", 0, &old_keep)?;
        base.device().bytes.clone()
    };

    let ops_a = {
        let (mut clean_a, _) = Rfs::open_or_format(TestDisk::from_bytes(&base_bytes)?)?;
        clean_a.write_at(b"alpha", 0, &new_alpha)?;
        clean_a.device().ops
    };
    let cases_a = crash_scenario(
        &base_bytes,
        b"alpha",
        &old_alpha,
        &new_alpha,
        b"keep",
        &old_keep,
        ops_a,
    )?;

    let ops_b = {
        let (mut clean_b, _) = Rfs::open_or_format(TestDisk::from_bytes(&base_bytes)?)?;
        clean_b.write_at(b"keep", 0, &new_keep)?;
        clean_b.device().ops
    };
    let cases_b = crash_scenario(
        &base_bytes,
        b"keep",
        &old_keep,
        &new_keep,
        b"alpha",
        &old_alpha,
        ops_b,
    )?;

    let ops_create = {
        let (mut clean_create, _) = Rfs::open_or_format(TestDisk::from_bytes(&base_bytes)?)?;
        clean_create.create(b"created")?;
        clean_create.device().ops
    };
    let cases_create =
        crash_create_scenario(&base_bytes, b"created", &old_alpha, &old_keep, ops_create)?;
    let ops_remove = {
        let (mut clean_remove, _) = Rfs::open_or_format(TestDisk::from_bytes(&base_bytes)?)?;
        clean_remove.remove(b"alpha")?;
        clean_remove.device().ops
    };
    let cases_remove =
        crash_remove_scenario(&base_bytes, b"alpha", &old_alpha, &old_keep, ops_remove)?;

    let mut corrupt_rejected = 0u64;
    let mut bad_super = base_bytes.clone();
    bad_super[0] ^= 0xff;
    bad_super[BLOCK_SIZE] ^= 0xff;
    if Rfs::open_or_format(TestDisk::from_bytes(&bad_super)?).is_err() {
        corrupt_rejected += 1;
    }
    let mut bad_dir = base_bytes.clone();
    bad_dir[DIR_BLOCK as usize * BLOCK_SIZE] ^= 1;
    if matches!(
        Rfs::open_or_format(TestDisk::from_bytes(&bad_dir)?),
        Err("bad-metadata")
    ) {
        corrupt_rejected += 1;
    }
    let mut bad_bitmap = base_bytes.clone();
    bad_bitmap[BITMAP_BLOCK as usize * BLOCK_SIZE] ^= 1;
    if matches!(
        Rfs::open_or_format(TestDisk::from_bytes(&bad_bitmap)?),
        Err("bad-metadata")
    ) {
        corrupt_rejected += 1;
    }

    let journal_index = 5u64;
    let crash_journal = TestDisk::failing(&base_bytes, journal_index, TestFailMode::Skip)?;
    let (mut journal_volume, _) = Rfs::open_or_format(crash_journal)?;
    if journal_volume.write_at(b"alpha", 0, &new_alpha).is_ok() {
        return Err("journal-crash-not-triggered");
    }
    let journal_snapshot = journal_volume.device().bytes.clone();
    drop(journal_volume);
    let mut bad_payload = journal_snapshot.clone();
    bad_payload[JOURNAL_DATA_START as usize * BLOCK_SIZE] ^= 0xff;
    if matches!(
        Rfs::open_or_format(TestDisk::from_bytes(&bad_payload)?),
        Err("bad-journal-crc")
    ) {
        corrupt_rejected += 1;
    }
    let mut bad_header = journal_snapshot.clone();
    bad_header[JOURNAL_HEADER_BLOCK as usize * BLOCK_SIZE] ^= 0xff;
    if let Ok((mut invalid, _)) = Rfs::open_or_format(TestDisk::from_bytes(&bad_header)?) {
        if invalid.read_file(b"alpha")? == old_alpha {
            corrupt_rejected += 1;
        }
    }
    // A journal with valid CRCs whose recovered directory is invalid must be
    // rejected before any target or recovered superblock is written.
    let mut bad_recovered = journal_snapshot.clone();
    let header_start = JOURNAL_HEADER_BLOCK as usize * BLOCK_SIZE;
    let payload_start = JOURNAL_DATA_START as usize * BLOCK_SIZE;
    bad_recovered[payload_start] ^= 1;
    let payload_crc = crc32(&bad_recovered[payload_start..payload_start + BLOCK_SIZE]);
    write_u32(
        &mut bad_recovered,
        header_start + JOURNAL_CRCS_OFFSET,
        payload_crc,
    );
    let header_crc = crc32(&bad_recovered[header_start..header_start + JOURNAL_CRC_OFFSET]);
    write_u32(
        &mut bad_recovered,
        header_start + JOURNAL_CRC_OFFSET,
        header_crc,
    );
    if matches!(
        Rfs::open_or_format(TestDisk::from_bytes(&bad_recovered)?),
        Err("bad-recovered-fs")
    ) {
        corrupt_rejected += 1;
    }

    Ok((
        cases_a + cases_b + cases_create + cases_remove,
        corrupt_rejected,
    ))
}

/// Probe virtio-blk, mount or format the volume, test the file API, run
/// synthetic torn-write crash tests, update the persistent boot counter, and
/// publish the mounted volume for system calls.
pub fn init_and_test() -> VolumeInitResult {
    let mut result = VolumeInitResult::empty();
    let device = match virtio_blk::probe() {
        Ok(device) => device,
        Err(reason) => {
            result.driver_reason = reason;
            result.reason = reason;
            return result;
        }
    };
    result.driver_ok = true;
    result.driver_reason = "none";
    result.bus = device.bus;
    result.slot = device.slot;
    result.function = device.function;
    result.io_base = device.io_base;
    result.device_features = device.device_features;
    result.queue_size = device.queue_size;
    result.flush = device.flush;
    result.capacity_sectors = device.capacity_sectors;
    result.driver_blocks = device.total_blocks;

    let (mut volume, info) = match Rfs::open_or_format(device) {
        Ok(opened) => opened,
        Err(reason) => {
            result.reason = reason;
            return result;
        }
    };
    result.volume_ok = true;
    result.fresh = info.fresh;
    result.total_blocks = volume.total_blocks();
    result.generation = volume.generation();
    let (boot_count, previous_count, persisted) = match update_boot_counter(&mut volume, info.fresh)
    {
        Ok(values) => values,
        Err(reason) => {
            result.volume_ok = false;
            result.reason = reason;
            return result;
        }
    };
    result.boot_count = boot_count;
    result.previous_count = previous_count;
    result.persisted = persisted;

    match run_real_api_tests(&mut volume) {
        Ok(checks) => {
            result.api_checks = checks;
            result.api_ok = true;
        }
        Err(reason) => {
            result.volume_ok = false;
            result.reason = reason;
            return result;
        }
    }
    result.sync_ok = volume.sync().is_ok();
    if !result.sync_ok {
        result.volume_ok = false;
        result.reason = "sync-failed";
        return result;
    }
    match run_crash_tests() {
        Ok((cases, corrupt_rejected)) => {
            result.crash_cases = cases;
            result.crash_ok = cases >= 10;
            result.corrupt_rejected = corrupt_rejected;
            result.corrupt_ok = corrupt_rejected == 6;
            if !result.crash_ok || !result.corrupt_ok {
                result.volume_ok = false;
                result.reason = "crash-test-failed";
                return result;
            }
        }
        Err(reason) => {
            result.volume_ok = false;
            result.reason = reason;
            return result;
        }
    }
    result.generation = volume.generation();
    result.files = volume.file_count();
    result.ok = result.driver_ok
        && result.volume_ok
        && result.api_ok
        && result.crash_ok
        && result.corrupt_ok
        && result.sync_ok;
    if result.ok {
        *VOLUME.lock() = Some(volume);
    }
    result
}
