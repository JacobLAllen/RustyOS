//! Read-only RustyFS program store mounted from a Limine boot module.
//!
//! Format (all values little-endian):
//! - Header, 32 bytes: magic `RUSTYFS\0`, version 1, header size 32, entry
//!   size 64, file count, and total archive size.
//! - Directory: `file_count` entries of 64 bytes each. An entry holds the
//!   name (32 bytes, NUL-padded ASCII), data offset, data size, CRC-32 of the
//!   data, kind (1 = program), and 16 reserved zero bytes. Names are sorted
//!   in strictly ascending byte order.
//! - Data: file contents after the directory.
//!
//! The store is read-only: it has no write path. Mounting validates the
//! header, every name, name order, file ranges, overlap, kind, reserved
//! bytes, and every CRC-32 before the store is published. `spawn` and `exec`
//! load ELF images from the mounted store by name.

use core::cmp::Ordering;
use core::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use alloc::vec::Vec;

use crate::paging;
use crate::sync::SpinLock;

pub use crate::store_format::crc32;
pub use crate::store_format::PROGRAM_NAMES as EXPECTED_FILES;
use crate::store_format::{
    valid_name, ENTRY_SIZE, HEADER_SIZE, KIND_PROGRAM, MAGIC, MAX_FILES, MAX_FILE_SIZE,
    MAX_STORE_BYTES, NAME_BYTES, VERSION,
};

/// One validated directory entry.
#[derive(Clone, Copy)]
pub struct FileEntry {
    name: [u8; NAME_BYTES],
    name_len: usize,
    pub offset: u64,
    pub size: u64,
    pub crc32: u32,
    pub kind: u32,
}

impl FileEntry {
    /// File name bytes without the NUL padding.
    pub fn name(&self) -> &[u8] {
        &self.name[..self.name_len]
    }
}

/// Summary of a validated store.
#[derive(Clone, Copy)]
pub struct Summary {
    pub files: u64,
    pub header_size: u64,
    pub entry_size: u64,
    pub name_bytes: u64,
    pub total_bytes: u64,
    pub directory_bytes: u64,
    pub data_bytes: u64,
    pub max_name_len: u64,
}

/// A validated view over one read-only RustyFS image.
pub struct Store<'a> {
    image: &'a [u8],
    count: u32,
}

fn read_u32(image: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = image.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64(image: &[u8], offset: usize) -> Option<u64> {
    let bytes: [u8; 8] = image.get(offset..offset + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// Parse a NUL-padded 32-byte name field and return its length.
fn parse_name(raw: &[u8]) -> Result<usize, &'static str> {
    let Some(nul) = raw.iter().position(|&byte| byte == 0) else {
        return Err("bad-name");
    };
    if nul == 0 || raw[nul..].iter().any(|&byte| byte != 0) {
        return Err("bad-name");
    }
    if !valid_name(&raw[..nul]) {
        return Err("bad-name");
    }
    Ok(nul)
}

impl<'a> Store<'a> {
    /// Validate a full store image and return a read-only view over it.
    pub fn parse(image: &'a [u8]) -> Result<Self, &'static str> {
        if image.len() < HEADER_SIZE {
            return Err("truncated-header");
        }
        if image[0..8] != MAGIC {
            return Err("bad-magic");
        }
        if read_u32(image, 8).ok_or("truncated-header")? != VERSION {
            return Err("bad-version");
        }
        if read_u32(image, 12).ok_or("truncated-header")? != HEADER_SIZE as u32 {
            return Err("bad-header-size");
        }
        if read_u32(image, 16).ok_or("truncated-header")? != ENTRY_SIZE as u32 {
            return Err("bad-entry-size");
        }
        let count = read_u32(image, 20).ok_or("truncated-header")?;
        if count == 0 || count > MAX_FILES {
            return Err("bad-file-count");
        }
        let total = read_u64(image, 24).ok_or("truncated-header")?;
        if total != image.len() as u64 {
            return Err("bad-total-size");
        }
        let directory_end = HEADER_SIZE as u64 + u64::from(count) * ENTRY_SIZE as u64;
        if directory_end > total {
            return Err("bad-directory");
        }
        let mut previous = [0u8; NAME_BYTES];
        let mut previous_len = 0usize;
        let mut ranges = [(0u64, 0u64); MAX_FILES as usize];
        for index in 0..count as usize {
            let base = HEADER_SIZE + index * ENTRY_SIZE;
            let raw = &image[base..base + ENTRY_SIZE];
            let name_len = parse_name(&raw[..NAME_BYTES])?;
            let name = &raw[..name_len];
            if index > 0 {
                match previous[..previous_len].cmp(name) {
                    Ordering::Less => {}
                    Ordering::Equal => return Err("duplicate-name"),
                    Ordering::Greater => return Err("unsorted-directory"),
                }
            }
            let kind = read_u32(raw, 44).ok_or("bad-entry")?;
            if kind != KIND_PROGRAM {
                return Err("bad-kind");
            }
            if raw[48..ENTRY_SIZE].iter().any(|&byte| byte != 0) {
                return Err("bad-reserved");
            }
            let offset = u64::from(read_u32(raw, 32).ok_or("bad-entry")?);
            let size = u64::from(read_u32(raw, 36).ok_or("bad-entry")?);
            if size == 0 {
                return Err("empty-file");
            }
            if size > u64::from(MAX_FILE_SIZE) {
                return Err("bad-file-size");
            }
            let end = offset.checked_add(size).ok_or("bad-file-range")?;
            if offset < directory_end || end > total {
                return Err("bad-file-range");
            }
            for &(earlier_offset, earlier_size) in ranges.iter().take(index) {
                if offset < earlier_offset + earlier_size && earlier_offset < end {
                    return Err("overlapping-files");
                }
            }
            ranges[index] = (offset, size);
            let stored_crc = read_u32(raw, 40).ok_or("bad-entry")?;
            let data = &image[offset as usize..end as usize];
            if crc32(data) != stored_crc {
                return Err("bad-crc");
            }
            previous[..name_len].copy_from_slice(name);
            previous_len = name_len;
        }
        Ok(Self { image, count })
    }

    /// Number of files in the store.
    pub fn file_count(&self) -> u32 {
        self.count
    }

    /// Validated directory entry by index.
    pub fn entry(&self, index: u32) -> Option<FileEntry> {
        if index >= self.count {
            return None;
        }
        let base = HEADER_SIZE + index as usize * ENTRY_SIZE;
        let raw = self.image.get(base..base + ENTRY_SIZE)?;
        let mut name = [0u8; NAME_BYTES];
        name.copy_from_slice(&raw[..NAME_BYTES]);
        let name_len = parse_name(&raw[..NAME_BYTES]).ok()?;
        Some(FileEntry {
            name,
            name_len,
            offset: u64::from(read_u32(raw, 32)?),
            size: u64::from(read_u32(raw, 36)?),
            crc32: read_u32(raw, 40)?,
            kind: read_u32(raw, 44)?,
        })
    }

    /// Find a file by its exact name.
    pub fn find(&self, name: &[u8]) -> Option<FileEntry> {
        if !valid_name(name) {
            return None;
        }
        let mut low = 0u32;
        let mut high = self.count;
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = self.entry(middle)?;
            match entry.name().cmp(name) {
                Ordering::Less => low = middle + 1,
                Ordering::Greater => high = middle,
                Ordering::Equal => return Some(entry),
            }
        }
        None
    }

    /// Borrow the complete contents of a file by exact name.
    pub fn lookup(&self, name: &[u8]) -> Option<&'a [u8]> {
        let entry = self.find(name)?;
        let start = entry.offset as usize;
        let end = start.checked_add(entry.size as usize)?;
        let image = self.image;
        image.get(start..end)
    }

    /// Read at most `buffer.len()` bytes at `offset` from a named file.
    /// Reading at exactly the file size returns zero bytes. An offset past the
    /// file end is rejected with `bad-offset`.
    pub fn read(&self, name: &[u8], offset: u64, buffer: &mut [u8]) -> Result<usize, &'static str> {
        let entry = self.find(name).ok_or("not-found")?;
        if offset > entry.size {
            return Err("bad-offset");
        }
        let available = (entry.size - offset) as usize;
        let count = available.min(buffer.len());
        let start = (entry.offset + offset) as usize;
        let source = self
            .image
            .get(start..start + count)
            .ok_or("bad-file-range")?;
        buffer[..count].copy_from_slice(source);
        Ok(count)
    }

    /// Compute the store summary from its validated directory.
    pub fn summary(&self) -> Summary {
        let mut data_bytes = 0u64;
        let mut max_name_len = 0u64;
        for index in 0..self.count {
            if let Some(entry) = self.entry(index) {
                data_bytes += entry.size;
                max_name_len = max_name_len.max(entry.name().len() as u64);
            }
        }
        Summary {
            files: u64::from(self.count),
            header_size: HEADER_SIZE as u64,
            entry_size: ENTRY_SIZE as u64,
            name_bytes: NAME_BYTES as u64,
            total_bytes: self.image.len() as u64,
            directory_bytes: HEADER_SIZE as u64 + u64::from(self.count) * ENTRY_SIZE as u64,
            data_bytes,
            max_name_len,
        }
    }
}

#[derive(Clone, Copy)]
struct Mounted {
    valid: bool,
    base: u64,
    size: u64,
    count: u32,
}

const UNMOUNTED: Mounted = Mounted {
    valid: false,
    base: 0,
    size: 0,
    count: 0,
};

static MOUNTED: SpinLock<Mounted> = SpinLock::new(UNMOUNTED);

static LOOKUPS: AtomicU64 = AtomicU64::new(0);
static LOOKUP_HITS: AtomicU64 = AtomicU64::new(0);
static LOOKUP_MISSES: AtomicU64 = AtomicU64::new(0);
static BYTES_SERVED: AtomicU64 = AtomicU64::new(0);
static READ_CALLS: AtomicU64 = AtomicU64::new(0);
static READ_BYTES: AtomicU64 = AtomicU64::new(0);
static READ_ERRORS: AtomicU64 = AtomicU64::new(0);

fn mounted_view() -> Option<Store<'static>> {
    let mounted = *MOUNTED.lock();
    if !mounted.valid || mounted.base == 0 || mounted.size == 0 {
        return None;
    }
    // SAFETY: `mount_image` validated this Limine HHDM module range before
    // publishing it, the bootloader owns the memory for the kernel lifetime,
    // and the store is read-only so shared access is sound.
    let image =
        unsafe { core::slice::from_raw_parts(mounted.base as *const u8, mounted.size as usize) };
    Some(Store {
        image,
        count: mounted.count,
    })
}

/// Mount the Limine module whose path ends in `programs.rfs`.
pub fn mount_limine_module() -> Result<Summary, &'static str> {
    let module = crate::limine::module_file(b"programs.rfs")?;
    mount_image(module.address, module.size)
}

/// Validate and publish a read-only store from an HHDM-backed module image.
pub fn mount_image(address: u64, size: u64) -> Result<Summary, &'static str> {
    let hhdm = paging::hhdm_base();
    if address == 0 || size == 0 || hhdm == 0 || address < hhdm {
        return Err("bad-module-address");
    }
    if size > MAX_STORE_BYTES {
        return Err("module-too-large");
    }
    let end = address.checked_add(size).ok_or("bad-module-address")?;
    if end > 0xffff_ffff_ffff_f000 {
        return Err("bad-module-address");
    }
    // SAFETY: Limine reports the module in mapped HHDM memory owned by the
    // bootloader for the kernel lifetime; the range is bounds-checked above.
    let image = unsafe { core::slice::from_raw_parts(address as *const u8, size as usize) };
    let store = Store::parse(image)?;
    let summary = store.summary();
    {
        let mut mounted = MOUNTED.lock();
        if mounted.valid {
            return Err("already-mounted");
        }
        *mounted = Mounted {
            valid: true,
            base: address,
            size,
            count: store.file_count(),
        };
    }
    Ok(summary)
}

/// Number of files in the mounted store.
pub fn file_count() -> u64 {
    u64::from(MOUNTED.lock().count)
}

/// Look up a file by exact name in the mounted store. Counts every lookup.
pub fn lookup(name: &[u8]) -> Option<&'static [u8]> {
    LOOKUPS.fetch_add(1, AtomicOrdering::Relaxed);
    let Some(store) = mounted_view() else {
        LOOKUP_MISSES.fetch_add(1, AtomicOrdering::Relaxed);
        return None;
    };
    match store.lookup(name) {
        Some(data) => {
            LOOKUP_HITS.fetch_add(1, AtomicOrdering::Relaxed);
            BYTES_SERVED.fetch_add(data.len() as u64, AtomicOrdering::Relaxed);
            Some(data)
        }
        None => {
            LOOKUP_MISSES.fetch_add(1, AtomicOrdering::Relaxed);
            None
        }
    }
}

/// Read a named file at `offset` into `buffer` through the mounted store.
pub fn read(name: &[u8], offset: u64, buffer: &mut [u8]) -> Result<usize, &'static str> {
    READ_CALLS.fetch_add(1, AtomicOrdering::Relaxed);
    let Some(store) = mounted_view() else {
        READ_ERRORS.fetch_add(1, AtomicOrdering::Relaxed);
        return Err("not-mounted");
    };
    match store.read(name, offset, buffer) {
        Ok(count) => {
            READ_BYTES.fetch_add(count as u64, AtomicOrdering::Relaxed);
            Ok(count)
        }
        Err(reason) => {
            READ_ERRORS.fetch_add(1, AtomicOrdering::Relaxed);
            Err(reason)
        }
    }
}

/// Snapshot of the mounted store counters.
pub struct FsStats {
    pub lookups: u64,
    pub lookup_hits: u64,
    pub lookup_misses: u64,
    pub bytes_served: u64,
    pub reads: u64,
    pub read_bytes: u64,
    pub read_errors: u64,
}

/// Read-only access counters for load checks.
pub fn stats() -> FsStats {
    FsStats {
        lookups: LOOKUPS.load(AtomicOrdering::SeqCst),
        lookup_hits: LOOKUP_HITS.load(AtomicOrdering::SeqCst),
        lookup_misses: LOOKUP_MISSES.load(AtomicOrdering::SeqCst),
        bytes_served: BYTES_SERVED.load(AtomicOrdering::SeqCst),
        reads: READ_CALLS.load(AtomicOrdering::SeqCst),
        read_bytes: READ_BYTES.load(AtomicOrdering::SeqCst),
        read_errors: READ_ERRORS.load(AtomicOrdering::SeqCst),
    }
}

/// Verify that the mounted store has all expected program files with ELF
/// headers. Does not change lookup counters.
pub fn self_check() -> bool {
    let Some(store) = mounted_view() else {
        return false;
    };
    store.file_count() as usize == EXPECTED_FILES.len()
        && EXPECTED_FILES.iter().all(|name| {
            store.lookup(name.as_bytes()).is_some_and(|data| {
                data.len() >= 64 && data[0..4] == [0x7f, b'E', b'L', b'F'] && data[4] == 2
            })
        })
}

/// Results of the phase 9 program store mount and file system tests.
pub struct FsTestResult {
    pub ok: bool,
    pub mounted: bool,
    pub reason: &'static str,
    pub files: u64,
    pub total_bytes: u64,
    pub directory_bytes: u64,
    pub data_bytes: u64,
    pub header_size: u64,
    pub entry_size: u64,
    pub name_bytes: u64,
    pub max_name_len: u64,
    pub crc32_ok: bool,
    pub sorted: bool,
    pub read_only: bool,
    pub elf_headers: bool,
    pub names_ok: bool,
    pub validation_cases: u64,
    pub validation_rejected: u64,
    pub synthetic_ok: bool,
    pub read_checks: u64,
    pub read_ok: u64,
    pub eof_checks: u64,
    pub missing_rejected: u64,
    pub bad_names_rejected: u64,
    pub lookups: u64,
    pub lookup_hits: u64,
    pub lookup_misses: u64,
    pub bytes_served: u64,
    pub reads: u64,
    pub read_bytes: u64,
    pub read_errors: u64,
}

fn write_u32(image: &mut [u8], offset: usize, value: u32) {
    image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(image: &mut [u8], offset: usize, value: u64) {
    image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn build_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let count = entries.len();
    let directory_bytes = HEADER_SIZE + count * ENTRY_SIZE;
    let data_bytes: usize = entries.iter().map(|(_, data)| data.len()).sum();
    let total = directory_bytes + data_bytes;
    let mut image = alloc::vec![0u8; total];
    image[0..8].copy_from_slice(&MAGIC);
    write_u32(&mut image, 8, VERSION);
    write_u32(&mut image, 12, HEADER_SIZE as u32);
    write_u32(&mut image, 16, ENTRY_SIZE as u32);
    write_u32(&mut image, 20, count as u32);
    write_u64(&mut image, 24, total as u64);
    let mut offset = directory_bytes;
    for (index, (name, data)) in entries.iter().enumerate() {
        let base = HEADER_SIZE + index * ENTRY_SIZE;
        let name_bytes = name.as_bytes();
        image[base..base + name_bytes.len()].copy_from_slice(name_bytes);
        write_u32(&mut image, base + 32, offset as u32);
        write_u32(&mut image, base + 36, data.len() as u32);
        write_u32(&mut image, base + 40, crc32(data));
        write_u32(&mut image, base + 44, KIND_PROGRAM);
        image[offset..offset + data.len()].copy_from_slice(data);
        offset += data.len();
    }
    image
}

/// Mount the real program store and exercise directory validation, corrupted
/// archive rejection, lookup, reads, and CRC checks.
pub fn run_fs_tests() -> FsTestResult {
    for counter in [
        &LOOKUPS,
        &LOOKUP_HITS,
        &LOOKUP_MISSES,
        &BYTES_SERVED,
        &READ_CALLS,
        &READ_BYTES,
        &READ_ERRORS,
    ] {
        counter.store(0, AtomicOrdering::SeqCst);
    }
    let mut result = FsTestResult {
        ok: false,
        mounted: false,
        reason: "none",
        files: 0,
        total_bytes: 0,
        directory_bytes: 0,
        data_bytes: 0,
        header_size: 0,
        entry_size: 0,
        name_bytes: 0,
        max_name_len: 0,
        crc32_ok: false,
        sorted: false,
        read_only: true,
        elf_headers: false,
        names_ok: false,
        validation_cases: 0,
        validation_rejected: 0,
        synthetic_ok: false,
        read_checks: 0,
        read_ok: 0,
        eof_checks: 0,
        missing_rejected: 0,
        bad_names_rejected: 0,
        lookups: 0,
        lookup_hits: 0,
        lookup_misses: 0,
        bytes_served: 0,
        reads: 0,
        read_bytes: 0,
        read_errors: 0,
    };

    let summary = match mount_limine_module() {
        Ok(summary) => summary,
        Err(reason) => {
            result.reason = reason;
            return result;
        }
    };
    result.mounted = true;
    result.files = summary.files;
    result.total_bytes = summary.total_bytes;
    result.directory_bytes = summary.directory_bytes;
    result.data_bytes = summary.data_bytes;
    result.header_size = summary.header_size;
    result.entry_size = summary.entry_size;
    result.name_bytes = summary.name_bytes;
    result.max_name_len = summary.max_name_len;

    let Some(store) = mounted_view() else {
        result.reason = "no-store";
        return result;
    };

    let mut names_ok = summary.files as usize == EXPECTED_FILES.len();
    let mut elf_headers = names_ok;
    for (index, expected) in EXPECTED_FILES.iter().enumerate() {
        let Some(entry) = store.entry(index as u32) else {
            names_ok = false;
            elf_headers = false;
            continue;
        };
        if entry.name() != expected.as_bytes() || entry.kind != KIND_PROGRAM {
            names_ok = false;
        }
        let Some(data) = store.lookup(expected.as_bytes()) else {
            elf_headers = false;
            continue;
        };
        if data.len() < 64
            || data[0..4] != [0x7f, b'E', b'L', b'F']
            || data[4] != 2
            || data[5] != 1
            || entry.crc32 != crc32(data)
        {
            elf_headers = false;
        }
    }
    result.names_ok = names_ok;
    result.sorted = names_ok;
    result.elf_headers = elf_headers;

    for name in EXPECTED_FILES {
        if let Some(data) = lookup(name.as_bytes()) {
            if data.len() >= 64 && data[0..4] == [0x7f, b'E', b'L', b'F'] {
                result.lookup_hits += 1;
            }
        }
    }
    if result.lookup_hits != EXPECTED_FILES.len() as u64 {
        result.names_ok = false;
    }

    let missing: [&[u8]; 2] = [b"missing", b"programs.rfs"];
    for name in missing {
        if lookup(name).is_none() {
            result.missing_rejected += 1;
        }
    }
    let bad_names: [&[u8]; 5] = [
        b"",
        b"hello\0",
        b"../hello",
        b"HELLO",
        b"012345678901234567890123456789012",
    ];
    for name in bad_names {
        if lookup(name).is_none() {
            result.missing_rejected += 1;
            result.bad_names_rejected += 1;
        }
    }

    let Some(hello) = store.lookup(b"hello") else {
        result.reason = "missing-hello";
        return result;
    };
    let mut first = [0u8; 64];
    result.read_checks += 1;
    match read(b"hello", 0, &mut first) {
        Ok(64) if first == hello[..64] => result.read_ok += 1,
        _ => {}
    }
    let mut middle = [0u8; 32];
    result.read_checks += 1;
    match read(b"hello", 16, &mut middle) {
        Ok(32) if middle == hello[16..48] => result.read_ok += 1,
        _ => {}
    }
    let mut eof = [0u8; 8];
    if let Ok(0) = read(b"hello", hello.len() as u64, &mut eof) {
        result.eof_checks += 1;
    }
    if read(b"hello", hello.len() as u64 + 1, &mut eof) == Err("bad-offset") {
        result.read_errors += 1;
    }
    if read(b"missing", 0, &mut eof) == Err("not-found") {
        result.read_errors += 1;
    }

    result.crc32_ok = crc32(b"123456789") == 0xcbf4_3926;

    let valid = build_archive(&[("alpha", b"hello"), ("beta", b"world!!")]);
    let synthetic = match Store::parse(&valid) {
        Ok(parsed) => {
            let mut buffer = [0u8; 5];
            parsed.file_count() == 2
                && parsed.lookup(b"alpha") == Some(&b"hello"[..])
                && parsed.lookup(b"beta") == Some(&b"world!!"[..])
                && parsed.read(b"beta", 5, &mut buffer) == Ok(2)
                && buffer[..2] == *b"!!"
                && parsed.lookup(b"gamma").is_none()
        }
        Err(_) => false,
    };
    result.synthetic_ok = synthetic;

    let mut cases = 0u64;
    let mut rejected = 0u64;
    let mut check = |image: &[u8], expected: &str| {
        cases += 1;
        if matches!(Store::parse(image), Err(reason) if reason == expected) {
            rejected += 1;
        }
    };
    check(&[], "truncated-header");
    check(&valid[..16], "truncated-header");
    let mut image = valid.clone();
    image[0] = b'X';
    check(&image, "bad-magic");
    let mut image = valid.clone();
    write_u32(&mut image, 8, 2);
    check(&image, "bad-version");
    let mut image = valid.clone();
    write_u32(&mut image, 12, 31);
    check(&image, "bad-header-size");
    let mut image = valid.clone();
    write_u32(&mut image, 16, 32);
    check(&image, "bad-entry-size");
    let mut image = valid.clone();
    write_u32(&mut image, 20, 0);
    check(&image, "bad-file-count");
    let mut image = valid.clone();
    write_u32(&mut image, 20, MAX_FILES + 1);
    check(&image, "bad-file-count");
    let mut image = valid.clone();
    write_u64(&mut image, 24, valid.len() as u64 + 1);
    check(&image, "bad-total-size");
    let mut image = valid[..100].to_vec();
    write_u64(&mut image, 24, 100);
    check(&image, "bad-directory");
    let mut image = valid.clone();
    image[HEADER_SIZE] = 0;
    check(&image, "bad-name");
    let mut image = valid.clone();
    image[HEADER_SIZE..HEADER_SIZE + 5].copy_from_slice(b"al/ha");
    check(&image, "bad-name");
    let mut image = valid.clone();
    image[HEADER_SIZE] = b'A';
    check(&image, "bad-name");
    let mut image = valid.clone();
    image[HEADER_SIZE..HEADER_SIZE + NAME_BYTES].fill(b'a');
    check(&image, "bad-name");
    let mut image = valid.clone();
    image[HEADER_SIZE + 6] = b'x';
    check(&image, "bad-name");
    let mut image = valid.clone();
    let first_entry = image[HEADER_SIZE..HEADER_SIZE + ENTRY_SIZE].to_vec();
    let second_entry = image[HEADER_SIZE + ENTRY_SIZE..HEADER_SIZE + 2 * ENTRY_SIZE].to_vec();
    image[HEADER_SIZE..HEADER_SIZE + ENTRY_SIZE].copy_from_slice(&second_entry);
    image[HEADER_SIZE + ENTRY_SIZE..HEADER_SIZE + 2 * ENTRY_SIZE].copy_from_slice(&first_entry);
    check(&image, "unsorted-directory");
    let mut image = valid.clone();
    image[HEADER_SIZE + ENTRY_SIZE..HEADER_SIZE + 2 * ENTRY_SIZE].copy_from_slice(&first_entry);
    check(&image, "duplicate-name");
    let mut image = valid.clone();
    write_u32(&mut image, HEADER_SIZE + 44, 2);
    check(&image, "bad-kind");
    let mut image = valid.clone();
    image[HEADER_SIZE + ENTRY_SIZE - 1] = 1;
    check(&image, "bad-reserved");
    let mut image = valid.clone();
    write_u32(&mut image, HEADER_SIZE + 36, 0);
    check(&image, "empty-file");
    let mut image = valid.clone();
    write_u32(&mut image, HEADER_SIZE + 32, 0);
    check(&image, "bad-file-range");
    let mut image = valid.clone();
    write_u32(&mut image, HEADER_SIZE + 36, 1000);
    check(&image, "bad-file-range");
    let mut image = valid.clone();
    write_u32(&mut image, HEADER_SIZE + 36, MAX_FILE_SIZE + 1);
    check(&image, "bad-file-size");
    let mut image = valid.clone();
    let first_offset = read_u32(&image, HEADER_SIZE + 32).unwrap_or(0);
    write_u32(&mut image, HEADER_SIZE + ENTRY_SIZE + 32, first_offset);
    check(&image, "overlapping-files");
    let mut image = valid.clone();
    let data_start = HEADER_SIZE + 2 * ENTRY_SIZE;
    image[data_start] ^= 0xff;
    check(&image, "bad-crc");
    result.validation_cases = cases;
    result.validation_rejected = rejected;

    let stats = self::stats();
    result.lookups = stats.lookups;
    result.lookup_hits = stats.lookup_hits;
    result.lookup_misses = stats.lookup_misses;
    result.bytes_served = stats.bytes_served;
    result.reads = stats.reads;
    result.read_bytes = stats.read_bytes;
    result.read_errors = stats.read_errors;

    result.ok = result.mounted
        && result.files == EXPECTED_FILES.len() as u64
        && result.header_size == HEADER_SIZE as u64
        && result.entry_size == ENTRY_SIZE as u64
        && result.name_bytes == NAME_BYTES as u64
        && result.directory_bytes == HEADER_SIZE as u64 + result.files * ENTRY_SIZE as u64
        && result.data_bytes > 0
        && result.total_bytes == result.directory_bytes + result.data_bytes
        && result.max_name_len == 17
        && result.crc32_ok
        && result.sorted
        && result.read_only
        && result.elf_headers
        && result.names_ok
        && result.validation_cases >= 20
        && result.validation_cases == result.validation_rejected
        && result.synthetic_ok
        && result.read_checks >= 2
        && result.read_ok == result.read_checks
        && result.eof_checks >= 1
        && result.missing_rejected >= 6
        && result.bad_names_rejected >= 4
        && result.lookups == result.lookup_hits + result.lookup_misses
        && result.lookup_hits >= EXPECTED_FILES.len() as u64
        && result.lookup_misses >= 6
        && result.bytes_served > 0
        && result.reads >= 4
        && result.read_bytes >= 96
        && result.read_errors >= 2;
    result
}
