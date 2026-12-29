//! Ring-3 user processes, system calls, user memory, and process tests.
//!
//! A user process is a scheduler thread with a private PML4 and a user PID.
//! Its static ELF image and user stack are mapped in the lower half; the
//! kernel's upper-half mappings are copied into every user PML4 but stay
//! supervisor-only. Ring-3 code enters the kernel through interrupt vector
//! 128 (`int 0x80`) for exit, write, yield, sleep, getpid, memory calls
//! (mmap, brk, unmap, mprotect), process creation (spawn, exec), and wait.
//! CPU faults from ring 3 kill only the current process and return a fault
//! exit code to its joiner.

use alloc::vec;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::elf;
use crate::fs;
use crate::heap;
use crate::interrupts::{self, TrapFrame};
use crate::memory::PAGE_SIZE;
use crate::paging;
use crate::rfs;
use crate::scheduler;
use crate::sync::SpinLock;
use crate::timer;

/// System call numbers shared with the user programs.
const SYS_EXIT: u64 = 0;
const SYS_WRITE: u64 = 1;
const SYS_YIELD: u64 = 2;
const SYS_SLEEP: u64 = 3;
const SYS_GETPID: u64 = 4;
const SYS_MMAP: u64 = 5;
const SYS_BRK: u64 = 6;
const SYS_UNMAP: u64 = 7;
const SYS_MPROTECT: u64 = 8;
const SYS_SPAWN: u64 = 9;
const SYS_EXEC: u64 = 10;
const SYS_WAIT: u64 = 11;
const SYS_FS_CREATE: u64 = 12;
const SYS_FS_READ: u64 = 13;
const SYS_FS_WRITE: u64 = 14;
const SYS_FS_REMOVE: u64 = 15;
const SYS_FS_STAT: u64 = 16;
const SYS_FS_LIST: u64 = 17;
const SYS_FS_SYNC: u64 = 18;

const ERR_FAULT: i64 = -1;
const ERR_BAD_FD: i64 = -2;
const ERR_TOO_LONG: i64 = -3;
const ERR_NO_SYSCALL: i64 = -4;
const ERR_INVALID: i64 = -5;
const ERR_NOMEM: i64 = -6;
const ERR_NOT_FOUND: i64 = -7;
const ERR_BAD_RANGE: i64 = -8;
const ERR_PERM: i64 = -9;
const ERR_EXISTS: i64 = -10;
const ERR_NO_SPACE: i64 = -11;
const ERR_IO: i64 = -12;

const PROT_READ: u64 = 1;
const PROT_WRITE: u64 = 2;
const PROT_EXEC: u64 = 4;
const MAX_USER_PAGES: u64 = 1024;
pub const MAX_BRK_PAGES: u64 = 1024;
pub const MAX_MMAP_PAGES: u64 = 1024;
const MAX_NAME_BYTES: usize = 32;
const MAX_WRITE_BYTES: usize = 256;
const OUTPUT_CAPACITY: usize = 256;
const HELLO_MESSAGE: [u8; 18] = *b"hello from ring 3\n";
const HELLO_EXIT_CODE: usize = 0x700d;
const MEM_EXIT_CODE: usize = 0x800d;
const EXEC_EXIT_CODE: usize = 0x810d;
const FS_EXIT_CODE: usize = 0x900d;
const FS_MAX_IO: usize = 64 * 1024;
const SPAWN_EXIT_CODE: usize = 0x8a5e;
const SPAWN_EXEC_EXIT_CODE: usize = 0x8b0e;
const EXEC_MESSAGE: [u8; 8] = *b"exec ok\n";
const SPAWN_MESSAGE: [u8; 14] = *b"spawn wait ok\n";
const SPAWN_EXEC_MESSAGE: [u8; 14] = *b"spawn exec ok\n";
const MAX_SLEEP_TICKS: u64 = 250;
/// Exit code base for a ring-3 process killed by CPU exception `vector`.
pub const USER_FAULT_CODE_BASE: usize = 0xfa00_0000;

fn elf_file(name: &[u8]) -> &'static [u8] {
    fs::lookup(name).unwrap_or(&[])
}

static NEXT_PID: AtomicU64 = AtomicU64::new(1);
static OUTPUT_BYTES: AtomicU64 = AtomicU64::new(0);
static WRITE_CALLS: AtomicU64 = AtomicU64::new(0);
static ZERO_WRITES: AtomicU64 = AtomicU64::new(0);
static BAD_POINTERS: AtomicU64 = AtomicU64::new(0);
static BAD_FDS: AtomicU64 = AtomicU64::new(0);
static BAD_LENGTHS: AtomicU64 = AtomicU64::new(0);
static BAD_NUMBERS: AtomicU64 = AtomicU64::new(0);
static YIELD_CALLS: AtomicU64 = AtomicU64::new(0);
static SLEEP_CALLS: AtomicU64 = AtomicU64::new(0);
static GETPID_CALLS: AtomicU64 = AtomicU64::new(0);
static EXIT_CALLS: AtomicU64 = AtomicU64::new(0);
static RING3_CALLS: AtomicU64 = AtomicU64::new(0);
static CR3_MATCHES: AtomicU64 = AtomicU64::new(0);
static CR3_MISMATCHES: AtomicU64 = AtomicU64::new(0);
static PID_MASK: AtomicU64 = AtomicU64::new(0);

static BRK_CALLS: AtomicU64 = AtomicU64::new(0);
static BRK_OK: AtomicU64 = AtomicU64::new(0);
static BRK_ERRORS: AtomicU64 = AtomicU64::new(0);
static MMAP_CALLS: AtomicU64 = AtomicU64::new(0);
static MMAP_OK: AtomicU64 = AtomicU64::new(0);
static MMAP_ERRORS: AtomicU64 = AtomicU64::new(0);
static UNMAP_CALLS: AtomicU64 = AtomicU64::new(0);
static UNMAP_OK: AtomicU64 = AtomicU64::new(0);
static UNMAP_ERRORS: AtomicU64 = AtomicU64::new(0);
static MPROTECT_CALLS: AtomicU64 = AtomicU64::new(0);
static MPROTECT_OK: AtomicU64 = AtomicU64::new(0);
static MPROTECT_ERRORS: AtomicU64 = AtomicU64::new(0);
static WX_REJECTED: AtomicU64 = AtomicU64::new(0);
static BAD_RANGE_REJECTED: AtomicU64 = AtomicU64::new(0);
static INVALID_PROT_REJECTED: AtomicU64 = AtomicU64::new(0);
static SPAWN_CALLS: AtomicU64 = AtomicU64::new(0);
static SPAWN_OK: AtomicU64 = AtomicU64::new(0);
static SPAWN_ERRORS: AtomicU64 = AtomicU64::new(0);
static EXEC_CALLS: AtomicU64 = AtomicU64::new(0);
static EXEC_OK: AtomicU64 = AtomicU64::new(0);
static EXEC_ERRORS: AtomicU64 = AtomicU64::new(0);
static EXEC_FREED_FRAMES: AtomicU64 = AtomicU64::new(0);
static CHILD_EXEC_CALLS: AtomicU64 = AtomicU64::new(0);
static CHILD_EXEC_OK: AtomicU64 = AtomicU64::new(0);
static CHILD_EXEC_FREED_FRAMES: AtomicU64 = AtomicU64::new(0);
static WAIT_CALLS: AtomicU64 = AtomicU64::new(0);
static WAIT_REAPED: AtomicU64 = AtomicU64::new(0);
static WAIT_ERRORS: AtomicU64 = AtomicU64::new(0);
static WAIT_BLOCKS: AtomicU64 = AtomicU64::new(0);
static FS_CREATE_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_CREATE_OK: AtomicU64 = AtomicU64::new(0);
static FS_CREATE_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_READ_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_READ_OK: AtomicU64 = AtomicU64::new(0);
static FS_READ_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_WRITE_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_WRITE_OK: AtomicU64 = AtomicU64::new(0);
static FS_WRITE_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_REMOVE_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_REMOVE_OK: AtomicU64 = AtomicU64::new(0);
static FS_REMOVE_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_STAT_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_STAT_OK: AtomicU64 = AtomicU64::new(0);
static FS_STAT_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_LIST_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_LIST_OK: AtomicU64 = AtomicU64::new(0);
static FS_LIST_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_SYNC_CALLS: AtomicU64 = AtomicU64::new(0);
static FS_SYNC_OK: AtomicU64 = AtomicU64::new(0);
static FS_SYNC_ERRORS: AtomicU64 = AtomicU64::new(0);
static FS_BYTES_READ: AtomicU64 = AtomicU64::new(0);
static FS_BYTES_WRITTEN: AtomicU64 = AtomicU64::new(0);
static FS_FAULT_ERRORS: AtomicU64 = AtomicU64::new(0);

struct OutputLog {
    bytes: [u8; OUTPUT_CAPACITY],
    len: usize,
}

impl OutputLog {
    const fn new() -> Self {
        Self {
            bytes: [0; OUTPUT_CAPACITY],
            len: 0,
        }
    }
}

static OUTPUT_LOG: SpinLock<OutputLog> = SpinLock::new(OutputLog::new());

/// Most recent ring-3 fault details, recorded by the user fault handler.
#[derive(Clone, Copy)]
pub struct UserFaultRecord {
    pub count: u64,
    pub pid: u64,
    pub vector: u64,
    pub name: &'static str,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub cr2: u64,
    pub code: usize,
}

impl UserFaultRecord {
    const fn new() -> Self {
        Self {
            count: 0,
            pid: 0,
            vector: 0,
            name: "none",
            error: 0,
            rip: 0,
            cs: 0,
            rflags: 0,
            rsp: 0,
            cr2: 0,
            code: 0,
        }
    }
}

static FAULT_RECORD: SpinLock<UserFaultRecord> = SpinLock::new(UserFaultRecord::new());

/// Geometry of the user-mode setup reported before tests.
pub struct UserInitInfo {
    pub max_processes: usize,
    pub user_code: u16,
    pub user_data: u16,
    pub syscall_vector: usize,
    pub stack_pages: u64,
    pub stack_top: u64,
    pub stack_guard: u64,
}

pub fn init_info() -> UserInitInfo {
    UserInitInfo {
        max_processes: scheduler::MAX_THREADS - 2,
        user_code: interrupts::USER_CODE_SELECTOR,
        user_data: interrupts::USER_DATA_SELECTOR,
        syscall_vector: interrupts::SYSCALL_VECTOR,
        stack_pages: paging::USER_STACK_PAGES,
        stack_top: paging::USER_STACK_TOP,
        stack_guard: paging::USER_STACK_GUARD,
    }
}

fn reset_stats() {
    for counter in [
        &OUTPUT_BYTES,
        &WRITE_CALLS,
        &ZERO_WRITES,
        &BAD_POINTERS,
        &BAD_FDS,
        &BAD_LENGTHS,
        &BAD_NUMBERS,
        &YIELD_CALLS,
        &SLEEP_CALLS,
        &GETPID_CALLS,
        &EXIT_CALLS,
        &RING3_CALLS,
        &CR3_MATCHES,
        &CR3_MISMATCHES,
        &PID_MASK,
    ] {
        counter.store(0, Ordering::SeqCst);
    }
    NEXT_PID.store(1, Ordering::SeqCst);
    {
        let mut log = OUTPUT_LOG.lock();
        log.bytes = [0; OUTPUT_CAPACITY];
        log.len = 0;
    }
    *FAULT_RECORD.lock() = UserFaultRecord::new();
}

fn reset_phase8_stats() {
    for counter in [
        &BRK_CALLS,
        &BRK_OK,
        &BRK_ERRORS,
        &MMAP_CALLS,
        &MMAP_OK,
        &MMAP_ERRORS,
        &UNMAP_CALLS,
        &UNMAP_OK,
        &UNMAP_ERRORS,
        &MPROTECT_CALLS,
        &MPROTECT_OK,
        &MPROTECT_ERRORS,
        &WX_REJECTED,
        &BAD_RANGE_REJECTED,
        &INVALID_PROT_REJECTED,
        &SPAWN_CALLS,
        &SPAWN_OK,
        &SPAWN_ERRORS,
        &EXEC_CALLS,
        &EXEC_OK,
        &EXEC_ERRORS,
        &EXEC_FREED_FRAMES,
        &CHILD_EXEC_CALLS,
        &CHILD_EXEC_OK,
        &CHILD_EXEC_FREED_FRAMES,
        &WAIT_CALLS,
        &WAIT_REAPED,
        &WAIT_ERRORS,
        &WAIT_BLOCKS,
    ] {
        counter.store(0, Ordering::SeqCst);
    }
}

fn reset_user_fs_stats() {
    for counter in [
        &FS_CREATE_CALLS,
        &FS_CREATE_OK,
        &FS_CREATE_ERRORS,
        &FS_READ_CALLS,
        &FS_READ_OK,
        &FS_READ_ERRORS,
        &FS_WRITE_CALLS,
        &FS_WRITE_OK,
        &FS_WRITE_ERRORS,
        &FS_REMOVE_CALLS,
        &FS_REMOVE_OK,
        &FS_REMOVE_ERRORS,
        &FS_STAT_CALLS,
        &FS_STAT_OK,
        &FS_STAT_ERRORS,
        &FS_LIST_CALLS,
        &FS_LIST_OK,
        &FS_LIST_ERRORS,
        &FS_SYNC_CALLS,
        &FS_SYNC_OK,
        &FS_SYNC_ERRORS,
        &FS_BYTES_READ,
        &FS_BYTES_WRITTEN,
        &FS_FAULT_ERRORS,
    ] {
        counter.store(0, Ordering::SeqCst);
    }
}

fn copy_output(bytes: &[u8]) {
    let mut log = OUTPUT_LOG.lock();
    let start = log.len;
    let remaining = log.bytes.len().saturating_sub(start);
    let count = bytes.len().min(remaining);
    log.bytes[start..start + count].copy_from_slice(&bytes[..count]);
    log.len = start + count;
}

struct PreparedImage {
    root: u64,
    entry: u64,
    user_stack: u64,
    memory: scheduler::UserMemory,
}

/// Load one ELF image, map its stack, and compute its fresh memory layout.
/// On failure every frame allocated for the address space is released.
fn prepare_image(image: &[u8]) -> Result<PreparedImage, &'static str> {
    let loaded = elf::load_static_elf(image)?;
    let root = loaded.pml4;
    for page_index in 0..paging::USER_STACK_PAGES {
        let address = paging::USER_STACK_BASE + page_index * PAGE_SIZE;
        if let Err(reason) = paging::map_user_page(root, address, paging::FLAGS_USER_RW_NX) {
            let _ = paging::destroy_user_tables(root);
            return Err(reason);
        }
    }
    Ok(PreparedImage {
        root,
        entry: loaded.entry,
        user_stack: paging::USER_STACK_TOP - 16,
        memory: scheduler::UserMemory {
            brk_base: loaded.image_end,
            brk_current: loaded.image_end,
            mmap_next: paging::USER_MMAP_BASE,
            mmap_pages: 0,
        },
    })
}

/// Load a static ELF image, map its user stack, and create a ready ring-3
/// kernel-owned process. On failure every frame allocated for the process is
/// released.
pub fn spawn(image: &[u8]) -> Result<crate::scheduler::ThreadId, &'static str> {
    let prepared = prepare_image(image)?;
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    match scheduler::spawn_user(
        prepared.entry,
        prepared.user_stack,
        prepared.root,
        pid,
        0,
        prepared.memory,
    ) {
        Ok(id) => Ok(id),
        Err(reason) => {
            let _ = paging::destroy_user_tables(prepared.root);
            Err(reason)
        }
    }
}

fn range_reject(code: i64) -> i64 {
    BAD_RANGE_REJECTED.fetch_add(1, Ordering::Relaxed);
    code
}

fn prot_reject(code: i64) -> i64 {
    if code == ERR_PERM {
        WX_REJECTED.fetch_add(1, Ordering::Relaxed);
    } else {
        INVALID_PROT_REJECTED.fetch_add(1, Ordering::Relaxed);
    }
    code
}

fn prot_to_flags(prot: u64) -> Result<u64, i64> {
    if prot & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0 || prot & PROT_READ == 0 {
        return Err(prot_reject(ERR_INVALID));
    }
    if prot & PROT_WRITE != 0 && prot & PROT_EXEC != 0 {
        return Err(prot_reject(ERR_PERM));
    }
    if prot & PROT_EXEC != 0 {
        Ok(paging::FLAGS_USER_RX)
    } else if prot & PROT_WRITE != 0 {
        Ok(paging::FLAGS_USER_RW_NX)
    } else {
        Ok(paging::FLAGS_USER_RO_NX)
    }
}

fn align_up(value: u64, align: u64) -> Option<u64> {
    value
        .checked_add(align - 1)
        .map(|rounded| rounded & !(align - 1))
}

fn brk_limit(memory: &scheduler::UserMemory) -> Option<u64> {
    let limit = memory
        .brk_base
        .checked_add(MAX_BRK_PAGES.checked_mul(PAGE_SIZE)?)?;
    Some(limit.min(paging::USER_HEAP_LIMIT))
}

fn sys_brk(root: u64, new_break: u64) -> i64 {
    BRK_CALLS.fetch_add(1, Ordering::Relaxed);
    let Some(memory) = scheduler::current_user_memory() else {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_INVALID;
    };
    let current = memory.brk_current;
    if new_break == 0 {
        return current as i64;
    }
    let Some(limit) = brk_limit(&memory) else {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return current as i64;
    };
    if new_break < memory.brk_base || new_break > limit {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return current as i64;
    }
    let Some(old_end) = align_up(current, PAGE_SIZE) else {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return current as i64;
    };
    let Some(new_end) = align_up(new_break, PAGE_SIZE) else {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return current as i64;
    };
    if new_end > old_end {
        let mut page = old_end;
        while page < new_end {
            if paging::map_user_page(root, page, paging::FLAGS_USER_RW_NX).is_err() {
                let _ = paging::unmap_user_range(root, old_end, page - old_end);
                BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
                return current as i64;
            }
            page += PAGE_SIZE;
        }
    } else if new_end < old_end
        && paging::unmap_user_range(root, new_end, old_end - new_end).is_err()
    {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return current as i64;
    }
    let mut updated = memory;
    updated.brk_current = new_break;
    if scheduler::update_current_memory(updated).is_err() {
        BRK_ERRORS.fetch_add(1, Ordering::Relaxed);
        return current as i64;
    }
    BRK_OK.fetch_add(1, Ordering::Relaxed);
    new_break as i64
}

fn mmap_range_free(root: u64, start: u64, pages: u64) -> bool {
    let mut page = start;
    let mut remaining = pages;
    while remaining > 0 {
        if paging::user_leaf_info(root, page).is_some() {
            return false;
        }
        page += PAGE_SIZE;
        remaining -= 1;
    }
    true
}

fn find_mmap_range(root: u64, from: u64, pages: u64) -> Option<u64> {
    let span = pages.checked_mul(PAGE_SIZE)?;
    let limit = paging::USER_MMAP_LIMIT;
    let mut start = from;
    while start.checked_add(span)? <= limit {
        if mmap_range_free(root, start, pages) {
            return Some(start);
        }
        start += PAGE_SIZE;
    }
    None
}

fn sys_mmap(root: u64, hint: u64, length: u64, prot: u64) -> i64 {
    MMAP_CALLS.fetch_add(1, Ordering::Relaxed);
    let flags = match prot_to_flags(prot) {
        Ok(flags) => flags,
        Err(code) => {
            MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
            return code;
        }
    };
    let Some(memory) = scheduler::current_user_memory() else {
        MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_INVALID;
    };
    if length == 0 {
        MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return range_reject(ERR_BAD_RANGE);
    }
    let Some(span) = align_up(length, PAGE_SIZE) else {
        MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return range_reject(ERR_BAD_RANGE);
    };
    let pages = span / PAGE_SIZE;
    if pages == 0 || pages > MAX_USER_PAGES {
        MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_NOMEM;
    }
    if memory.mmap_pages.saturating_add(pages) > MAX_MMAP_PAGES {
        MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_NOMEM;
    }
    let chosen = if hint != 0 {
        let Some(end) = hint.checked_add(span) else {
            MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
            return range_reject(ERR_BAD_RANGE);
        };
        if !(paging::USER_MMAP_BASE..paging::USER_MMAP_LIMIT).contains(&hint)
            || end > paging::USER_MMAP_LIMIT
            || !hint.is_multiple_of(PAGE_SIZE)
            || !mmap_range_free(root, hint, pages)
        {
            MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
            return range_reject(ERR_BAD_RANGE);
        }
        hint
    } else {
        let base = paging::USER_MMAP_BASE;
        let start = if memory.mmap_next >= base && memory.mmap_next <= paging::USER_MMAP_LIMIT {
            memory.mmap_next
        } else {
            base
        };
        let found = find_mmap_range(root, start, pages).or_else(|| {
            if start > base {
                find_mmap_range(root, base, pages)
            } else {
                None
            }
        });
        let Some(address) = found else {
            MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
            return ERR_NOMEM;
        };
        address
    };
    let mut page = chosen;
    let mut mapped = 0u64;
    while mapped < pages {
        if paging::map_user_page(root, page, flags).is_err() {
            let _ = paging::unmap_user_range(root, chosen, mapped * PAGE_SIZE);
            MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
            return ERR_NOMEM;
        }
        page += PAGE_SIZE;
        mapped += 1;
    }
    let mut updated = memory;
    updated.mmap_pages += pages;
    let next = chosen + span;
    updated.mmap_next = if next < paging::USER_MMAP_LIMIT {
        next
    } else {
        paging::USER_MMAP_BASE
    };
    if scheduler::update_current_memory(updated).is_err() {
        let _ = paging::unmap_user_range(root, chosen, span);
        MMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_INVALID;
    }
    MMAP_OK.fetch_add(1, Ordering::Relaxed);
    chosen as i64
}

fn sys_unmap(root: u64, start: u64, length: u64) -> i64 {
    UNMAP_CALLS.fetch_add(1, Ordering::Relaxed);
    let Some(memory) = scheduler::current_user_memory() else {
        UNMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_INVALID;
    };
    if !start.is_multiple_of(PAGE_SIZE) || length == 0 || !length.is_multiple_of(PAGE_SIZE) {
        UNMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return range_reject(ERR_BAD_RANGE);
    }
    let pages = length / PAGE_SIZE;
    if pages > MAX_USER_PAGES {
        UNMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return range_reject(ERR_BAD_RANGE);
    }
    let Some(_end) = start.checked_add(length) else {
        UNMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
        return range_reject(ERR_BAD_RANGE);
    };
    let mut arena_pages = 0u64;
    let mut page = start;
    while page < start + length {
        if (paging::USER_MMAP_BASE..paging::USER_MMAP_LIMIT).contains(&page)
            && paging::user_leaf_info(root, page).is_some()
        {
            arena_pages += 1;
        }
        page += PAGE_SIZE;
    }
    match paging::unmap_user_range(root, start, length) {
        Ok(_) => {
            if arena_pages > 0 {
                let mut updated = memory;
                updated.mmap_pages = updated.mmap_pages.saturating_sub(arena_pages);
                let _ = scheduler::update_current_memory(updated);
            }
            UNMAP_OK.fetch_add(1, Ordering::Relaxed);
            0
        }
        Err(_) => {
            UNMAP_ERRORS.fetch_add(1, Ordering::Relaxed);
            range_reject(ERR_BAD_RANGE)
        }
    }
}

fn sys_mprotect(root: u64, start: u64, length: u64, prot: u64) -> i64 {
    MPROTECT_CALLS.fetch_add(1, Ordering::Relaxed);
    let flags = match prot_to_flags(prot) {
        Ok(flags) => flags,
        Err(code) => {
            MPROTECT_ERRORS.fetch_add(1, Ordering::Relaxed);
            return code;
        }
    };
    if !start.is_multiple_of(PAGE_SIZE)
        || length == 0
        || !length.is_multiple_of(PAGE_SIZE)
        || length / PAGE_SIZE > MAX_USER_PAGES
    {
        MPROTECT_ERRORS.fetch_add(1, Ordering::Relaxed);
        return range_reject(ERR_BAD_RANGE);
    }
    match paging::protect_user_range(root, start, length, flags) {
        Ok(()) => {
            MPROTECT_OK.fetch_add(1, Ordering::Relaxed);
            0
        }
        Err(_) => {
            MPROTECT_ERRORS.fetch_add(1, Ordering::Relaxed);
            range_reject(ERR_BAD_RANGE)
        }
    }
}

fn read_program_name(
    root: u64,
    pointer: u64,
    length: u64,
) -> Result<([u8; MAX_NAME_BYTES], usize), i64> {
    if length == 0 || length > MAX_NAME_BYTES as u64 {
        return Err(ERR_INVALID);
    }
    let length = length as usize;
    let mut name = [0u8; MAX_NAME_BYTES];
    if paging::copy_from_user(root, pointer, &mut name[..length]).is_err() {
        return Err(ERR_FAULT);
    }
    Ok((name, length))
}

fn sys_spawn(root: u64, parent_pid: u64, pointer: u64, length: u64) -> i64 {
    SPAWN_CALLS.fetch_add(1, Ordering::Relaxed);
    let (name, name_len) = match read_program_name(root, pointer, length) {
        Ok(value) => value,
        Err(code) => {
            SPAWN_ERRORS.fetch_add(1, Ordering::Relaxed);
            return code;
        }
    };
    let Some(image) = fs::lookup(&name[..name_len]) else {
        SPAWN_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_NOT_FOUND;
    };
    let prepared = match prepare_image(image) {
        Ok(prepared) => prepared,
        Err(_) => {
            SPAWN_ERRORS.fetch_add(1, Ordering::Relaxed);
            return ERR_NOMEM;
        }
    };
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    match scheduler::spawn_user(
        prepared.entry,
        prepared.user_stack,
        prepared.root,
        pid,
        parent_pid,
        prepared.memory,
    ) {
        Ok(_) => {
            SPAWN_OK.fetch_add(1, Ordering::Relaxed);
            pid as i64
        }
        Err(reason) => {
            let _ = paging::destroy_user_tables(prepared.root);
            SPAWN_ERRORS.fetch_add(1, Ordering::Relaxed);
            if reason == "thread-table-full" {
                ERR_NOMEM
            } else {
                ERR_INVALID
            }
        }
    }
}

fn sys_exec(frame: *mut TrapFrame, root: u64, pointer: u64, length: u64) -> *mut TrapFrame {
    EXEC_CALLS.fetch_add(1, Ordering::Relaxed);
    let child_exec = scheduler::current_user_parent_pid().is_some_and(|parent| parent != 0);
    if child_exec {
        CHILD_EXEC_CALLS.fetch_add(1, Ordering::Relaxed);
    }
    let fail = |code: i64, frame: *mut TrapFrame| -> *mut TrapFrame {
        EXEC_ERRORS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: The interrupt dispatcher passes a valid TrapFrame pointer.
        unsafe {
            (*frame).rax = code as u64;
        }
        frame
    };
    let (name, name_len) = match read_program_name(root, pointer, length) {
        Ok(value) => value,
        Err(code) => return fail(code, frame),
    };
    let Some(image) = fs::lookup(&name[..name_len]) else {
        return fail(ERR_NOT_FOUND, frame);
    };
    let prepared = match prepare_image(image) {
        Ok(prepared) => prepared,
        Err(_) => return fail(ERR_NOMEM, frame),
    };
    match scheduler::replace_current_user(prepared.root, prepared.memory) {
        Ok(old_root) => {
            // SAFETY: The new root is active, the entry and stack are mapped in
            // it, and `frame` is the current system call TrapFrame.
            unsafe {
                interrupts::reset_user_frame(frame, prepared.entry, prepared.user_stack);
            }
            match paging::destroy_user_tables(old_root) {
                Ok(freed) => {
                    EXEC_FREED_FRAMES.fetch_add(freed, Ordering::Relaxed);
                    if child_exec {
                        CHILD_EXEC_FREED_FRAMES.fetch_add(freed, Ordering::Relaxed);
                        CHILD_EXEC_OK.fetch_add(1, Ordering::Relaxed);
                    }
                    EXEC_OK.fetch_add(1, Ordering::Relaxed);
                }
                Err(_) => {
                    EXEC_ERRORS.fetch_add(1, Ordering::Relaxed);
                }
            }
            frame
        }
        Err(_) => {
            let _ = paging::destroy_user_tables(prepared.root);
            fail(ERR_NOMEM, frame)
        }
    }
}

fn sys_wait(root: u64, parent_pid: u64, pid: u64, status_pointer: u64) -> i64 {
    WAIT_CALLS.fetch_add(1, Ordering::Relaxed);
    if pid == 0 {
        WAIT_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_INVALID;
    }
    if status_pointer != 0 && paging::validate_user_write(root, status_pointer, 8).is_err() {
        WAIT_ERRORS.fetch_add(1, Ordering::Relaxed);
        return ERR_FAULT;
    }
    let child = match scheduler::find_user_child(parent_pid, pid) {
        Ok(id) => id,
        Err(_) => {
            WAIT_ERRORS.fetch_add(1, Ordering::Relaxed);
            return ERR_NOT_FOUND;
        }
    };
    if !scheduler::thread_exited(child) {
        WAIT_BLOCKS.fetch_add(1, Ordering::Relaxed);
    }
    match scheduler::join(child) {
        Ok(code) => {
            if status_pointer != 0 {
                let bytes = (code as u64).to_le_bytes();
                if paging::copy_to_user(root, status_pointer, &bytes).is_err() {
                    WAIT_ERRORS.fetch_add(1, Ordering::Relaxed);
                    return ERR_FAULT;
                }
            }
            WAIT_REAPED.fetch_add(1, Ordering::Relaxed);
            pid as i64
        }
        Err(_) => {
            WAIT_ERRORS.fetch_add(1, Ordering::Relaxed);
            ERR_NOT_FOUND
        }
    }
}

fn sys_write(root: u64, fd: u64, pointer: u64, length: u64) -> i64 {
    WRITE_CALLS.fetch_add(1, Ordering::Relaxed);
    if fd != 1 && fd != 2 {
        BAD_FDS.fetch_add(1, Ordering::Relaxed);
        return ERR_BAD_FD;
    }
    if length == 0 {
        ZERO_WRITES.fetch_add(1, Ordering::Relaxed);
        return 0;
    }
    if length > MAX_WRITE_BYTES as u64 {
        BAD_LENGTHS.fetch_add(1, Ordering::Relaxed);
        return ERR_TOO_LONG;
    }
    let length = length as usize;
    let mut buffer = [0u8; MAX_WRITE_BYTES];
    if paging::copy_from_user(root, pointer, &mut buffer[..length]).is_err() {
        BAD_POINTERS.fetch_add(1, Ordering::Relaxed);
        return ERR_FAULT;
    }
    let Ok(text) = core::str::from_utf8(&buffer[..length]) else {
        return ERR_INVALID;
    };
    OUTPUT_BYTES.fetch_add(length as u64, Ordering::Relaxed);
    copy_output(&buffer[..length]);
    crate::serial::print_fmt(core::format_args!("{}", text));
    crate::console::write_str(text);
    length as i64
}

fn fs_fault() -> i64 {
    FS_FAULT_ERRORS.fetch_add(1, Ordering::Relaxed);
    ERR_FAULT
}

fn fs_error(reason: &'static str) -> i64 {
    match reason {
        "not-found" => ERR_NOT_FOUND,
        "exists" => ERR_EXISTS,
        "no-space" | "too-many-files" => ERR_NO_SPACE,
        "bad-name" => ERR_INVALID,
        "bad-offset" => ERR_BAD_RANGE,
        "too-large" | "too-many-blocks" => ERR_TOO_LONG,
        "not-mounted" => ERR_IO,
        _ => ERR_IO,
    }
}

fn fs_read_name(
    root: u64,
    pointer: u64,
    length: u64,
) -> Result<([u8; MAX_NAME_BYTES], usize), i64> {
    if length == 0 || length >= MAX_NAME_BYTES as u64 {
        return Err(ERR_INVALID);
    }
    let length = length as usize;
    let mut name = [0u8; MAX_NAME_BYTES];
    if paging::copy_from_user(root, pointer, &mut name[..length]).is_err() {
        return Err(fs_fault());
    }
    Ok((name, length))
}

fn record_fs_call(calls: &AtomicU64, oks: &AtomicU64, errors: &AtomicU64, result: i64) -> i64 {
    calls.fetch_add(1, Ordering::Relaxed);
    if result >= 0 {
        oks.fetch_add(1, Ordering::Relaxed);
    } else {
        errors.fetch_add(1, Ordering::Relaxed);
    }
    result
}

fn sys_fs_create(root: u64, pointer: u64, length: u64) -> i64 {
    let result = match fs_read_name(root, pointer, length) {
        Ok((name, name_len)) => match rfs::create(&name[..name_len]) {
            Ok(()) => 0,
            Err(reason) => fs_error(reason),
        },
        Err(code) => code,
    };
    record_fs_call(&FS_CREATE_CALLS, &FS_CREATE_OK, &FS_CREATE_ERRORS, result)
}

fn sys_fs_read(
    root: u64,
    name_pointer: u64,
    name_length: u64,
    offset: u64,
    buffer_pointer: u64,
    buffer_length: u64,
) -> i64 {
    let result = (|| -> i64 {
        if buffer_length > FS_MAX_IO as u64 {
            return ERR_TOO_LONG;
        }
        let (name, name_len) = match fs_read_name(root, name_pointer, name_length) {
            Ok(value) => value,
            Err(code) => return code,
        };
        if buffer_length > 0
            && paging::validate_user_write(root, buffer_pointer, buffer_length).is_err()
        {
            return fs_fault();
        }
        let mut buffer = vec![0u8; buffer_length as usize];
        match rfs::read_at(&name[..name_len], offset, &mut buffer) {
            Ok(read) => {
                if read > 0 && paging::copy_to_user(root, buffer_pointer, &buffer[..read]).is_err()
                {
                    return fs_fault();
                }
                FS_BYTES_READ.fetch_add(read as u64, Ordering::Relaxed);
                read as i64
            }
            Err(reason) => fs_error(reason),
        }
    })();
    record_fs_call(&FS_READ_CALLS, &FS_READ_OK, &FS_READ_ERRORS, result)
}

fn sys_fs_write(
    root: u64,
    name_pointer: u64,
    name_length: u64,
    offset: u64,
    data_pointer: u64,
    data_length: u64,
) -> i64 {
    let result = (|| -> i64 {
        if data_length > FS_MAX_IO as u64 {
            return ERR_TOO_LONG;
        }
        let (name, name_len) = match fs_read_name(root, name_pointer, name_length) {
            Ok(value) => value,
            Err(code) => return code,
        };
        let mut data = vec![0u8; data_length as usize];
        if data_length > 0 && paging::copy_from_user(root, data_pointer, &mut data).is_err() {
            return fs_fault();
        }
        match rfs::write_at(&name[..name_len], offset, &data) {
            Ok(written) => {
                FS_BYTES_WRITTEN.fetch_add(written as u64, Ordering::Relaxed);
                written as i64
            }
            Err(reason) => fs_error(reason),
        }
    })();
    record_fs_call(&FS_WRITE_CALLS, &FS_WRITE_OK, &FS_WRITE_ERRORS, result)
}

fn sys_fs_remove(root: u64, pointer: u64, length: u64) -> i64 {
    let result = match fs_read_name(root, pointer, length) {
        Ok((name, name_len)) => match rfs::remove(&name[..name_len]) {
            Ok(()) => 0,
            Err(reason) => fs_error(reason),
        },
        Err(code) => code,
    };
    record_fs_call(&FS_REMOVE_CALLS, &FS_REMOVE_OK, &FS_REMOVE_ERRORS, result)
}

fn sys_fs_stat(root: u64, pointer: u64, length: u64, output_pointer: u64) -> i64 {
    let result = (|| -> i64 {
        let (name, name_len) = match fs_read_name(root, pointer, length) {
            Ok(value) => value,
            Err(code) => return code,
        };
        if paging::validate_user_write(root, output_pointer, 16).is_err() {
            return fs_fault();
        }
        match rfs::stat(&name[..name_len]) {
            Ok(stat) => {
                let mut bytes = [0u8; 16];
                bytes[..8].copy_from_slice(&stat.size.to_le_bytes());
                bytes[8..].copy_from_slice(&stat.blocks.to_le_bytes());
                if paging::copy_to_user(root, output_pointer, &bytes).is_err() {
                    return fs_fault();
                }
                0
            }
            Err(reason) => fs_error(reason),
        }
    })();
    record_fs_call(&FS_STAT_CALLS, &FS_STAT_OK, &FS_STAT_ERRORS, result)
}

fn sys_fs_list(root: u64, index: u64, name_pointer: u64, size_pointer: u64) -> i64 {
    let result = (|| -> i64 {
        if paging::validate_user_write(root, name_pointer, 32).is_err() {
            return fs_fault();
        }
        if paging::validate_user_write(root, size_pointer, 8).is_err() {
            return fs_fault();
        }
        match rfs::list(index) {
            Ok(Some(info)) => {
                let size = info.size.to_le_bytes();
                if paging::copy_to_user(root, name_pointer, &info.name).is_err()
                    || paging::copy_to_user(root, size_pointer, &size).is_err()
                {
                    return fs_fault();
                }
                1
            }
            Ok(None) => 0,
            Err(reason) => fs_error(reason),
        }
    })();
    record_fs_call(&FS_LIST_CALLS, &FS_LIST_OK, &FS_LIST_ERRORS, result)
}

fn sys_fs_sync() -> i64 {
    let result = match rfs::sync() {
        Ok(()) => 0,
        Err(reason) => fs_error(reason),
    };
    record_fs_call(&FS_SYNC_CALLS, &FS_SYNC_OK, &FS_SYNC_ERRORS, result)
}

/// System call gate handler (vector 128). Reads the call number and arguments
/// from the saved user frame, runs the call, and writes the result to RAX.
/// Yield, sleep, and exit return a new frame from the scheduler.
pub fn handle_syscall(frame: *mut TrapFrame) -> *mut TrapFrame {
    // SAFETY: The interrupt dispatcher passes a valid TrapFrame pointer.
    let cs = unsafe { (*frame).cs };
    if cs & 3 != 3 {
        // SAFETY: Same valid frame; a ring-0 caller is not a user process.
        unsafe {
            (*frame).rax = ERR_INVALID as u64;
        }
        return frame;
    }
    RING3_CALLS.fetch_add(1, Ordering::Relaxed);
    let Some((root, pid)) = scheduler::current_user() else {
        // SAFETY: Same valid frame.
        unsafe {
            (*frame).rax = ERR_INVALID as u64;
        }
        return frame;
    };
    if paging::PageTables::current_cr3() == root {
        CR3_MATCHES.fetch_add(1, Ordering::Relaxed);
    } else {
        CR3_MISMATCHES.fetch_add(1, Ordering::Relaxed);
    }
    // SAFETY: Same valid frame; these fields were saved by the ISR stub.
    let (number, first, second, third, fourth, fifth) = unsafe {
        (
            (*frame).rax,
            (*frame).rdi,
            (*frame).rsi,
            (*frame).rdx,
            (*frame).r10,
            (*frame).r8,
        )
    };
    match number {
        SYS_EXIT => {
            EXIT_CALLS.fetch_add(1, Ordering::Relaxed);
            scheduler::exit_from_handler(frame, first as usize)
        }
        SYS_YIELD => {
            YIELD_CALLS.fetch_add(1, Ordering::Relaxed);
            // SAFETY: Same valid frame; set the return value before switching.
            unsafe {
                (*frame).rax = 0;
            }
            scheduler::on_yield(frame)
        }
        SYS_SLEEP => {
            if first == 0 {
                // SAFETY: Same valid frame.
                unsafe {
                    (*frame).rax = ERR_INVALID as u64;
                }
                return frame;
            }
            // SAFETY: Same valid frame; the saved frame resumes with RAX = 0.
            unsafe {
                (*frame).rax = 0;
            }
            match scheduler::user_sleep(frame, first) {
                Ok(next) => {
                    SLEEP_CALLS.fetch_add(1, Ordering::Relaxed);
                    next
                }
                Err(_) => {
                    // SAFETY: `frame` is still the current frame because
                    // `user_sleep` returns a frame only on success.
                    unsafe {
                        (*frame).rax = ERR_INVALID as u64;
                    }
                    frame
                }
            }
        }
        SYS_WRITE => {
            let result = sys_write(root, first, second, third);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_GETPID => {
            GETPID_CALLS.fetch_add(1, Ordering::Relaxed);
            PID_MASK.fetch_or(1u64 << (pid & 63), Ordering::SeqCst);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = pid;
            }
            frame
        }
        SYS_MMAP => {
            let result = sys_mmap(root, first, second, third);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_BRK => {
            let result = sys_brk(root, first);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_UNMAP => {
            let result = sys_unmap(root, first, second);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_MPROTECT => {
            let result = sys_mprotect(root, first, second, third);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_SPAWN => {
            let result = sys_spawn(root, pid, first, second);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_EXEC => sys_exec(frame, root, first, second),
        SYS_WAIT => {
            let result = sys_wait(root, pid, first, second);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_CREATE => {
            let result = sys_fs_create(root, first, second);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_READ => {
            let result = sys_fs_read(root, first, second, third, fourth, fifth);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_WRITE => {
            let result = sys_fs_write(root, first, second, third, fourth, fifth);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_REMOVE => {
            let result = sys_fs_remove(root, first, second);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_STAT => {
            let result = sys_fs_stat(root, first, second, third);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_LIST => {
            let result = sys_fs_list(root, first, second, third);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        SYS_FS_SYNC => {
            let result = sys_fs_sync();
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = result as u64;
            }
            frame
        }
        _ => {
            BAD_NUMBERS.fetch_add(1, Ordering::Relaxed);
            // SAFETY: Same valid frame.
            unsafe {
                (*frame).rax = ERR_NO_SYSCALL as u64;
            }
            frame
        }
    }
}

/// Saved CPU frame fields for a ring-3 fault.
pub struct UserFault {
    pub vector: u64,
    pub name: &'static str,
    pub error_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub cr2: u64,
}

/// Handle a CPU exception raised while executing ring-3 code. The process is
/// ended with a fault exit code; the kernel and other processes continue.
pub fn handle_user_fault(frame: *mut TrapFrame, fault: UserFault) -> *mut TrapFrame {
    let pid = scheduler::current_user().map(|(_, pid)| pid).unwrap_or(0);
    let code = USER_FAULT_CODE_BASE | (fault.vector as usize & 0xff);
    {
        let mut record = FAULT_RECORD.lock();
        record.count += 1;
        record.pid = pid;
        record.vector = fault.vector;
        record.name = fault.name;
        record.error = fault.error_code;
        record.rip = fault.rip;
        record.cs = fault.cs;
        record.rflags = fault.rflags;
        record.rsp = fault.rsp;
        record.cr2 = fault.cr2;
        record.code = code;
    }
    kprintln!(
        "RUSTYOS_KERNEL_USER_FAULT ok=true pid={} vector={} name={} error=0x{:x} rip=0x{:x} cs=0x{:x} rflags=0x{:x} cr2=0x{:x} rsp=0x{:x} code=0x{:x}",
        pid,
        fault.vector,
        fault.name,
        fault.error_code,
        fault.rip,
        fault.cs,
        fault.rflags,
        fault.cr2,
        fault.rsp,
        code
    );
    scheduler::exit_from_handler(frame, code)
}

fn fault_record() -> UserFaultRecord {
    *FAULT_RECORD.lock()
}

fn frame_count() -> u64 {
    paging::frame_stats().map(|(free, _)| free).unwrap_or(0)
}

fn read_u16(image: &[u8], offset: usize) -> u16 {
    let mut bytes = [0u8; 2];
    bytes.copy_from_slice(&image[offset..offset + 2]);
    u16::from_le_bytes(bytes)
}

fn read_u32(image: &[u8], offset: usize) -> u32 {
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&image[offset..offset + 4]);
    u32::from_le_bytes(bytes)
}

fn read_u64(image: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&image[offset..offset + 8]);
    u64::from_le_bytes(bytes)
}

fn write_u16(image: &mut [u8], offset: usize, value: u16) {
    image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn write_u32(image: &mut [u8], offset: usize, value: u32) {
    image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(image: &mut [u8], offset: usize, value: u64) {
    image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn load_headers(image: &[u8]) -> ([usize; 8], usize) {
    let mut headers = [0usize; 8];
    let mut count = 0usize;
    let table = read_u64(image, 32) as usize;
    let entries = read_u16(image, 56) as usize;
    for index in 0..entries {
        let header = table + index * 56;
        if read_u32(image, header) == 1 && count < headers.len() {
            headers[count] = header;
            count += 1;
        }
    }
    (headers, count)
}

/// Results of the static ELF loader validation and isolation tests.
pub struct ElfTestResult {
    pub ok: bool,
    pub entry: u64,
    pub segments: u64,
    pub rx_pages: u64,
    pub ro_pages: u64,
    pub rw_pages: u64,
    pub bss_bytes: u64,
    pub file_bytes: u64,
    pub permissions: bool,
    pub stack_mapping: bool,
    pub validation_cases: u64,
    pub validation_rejected: u64,
    pub header_ok: bool,
    pub isolation: bool,
    pub tables_freed: bool,
    pub frames_before: u64,
    pub frames_after: u64,
}

fn expect_error(image: &[u8], expected: &'static str) -> bool {
    match elf::load_static_elf(image) {
        Err(reason) if reason == expected => true,
        Ok(loaded) => {
            let _ = paging::destroy_user_tables(loaded.pml4);
            false
        }
        Err(_) => false,
    }
}

/// Validate the ELF loader, user permissions, address-space isolation, and
/// complete frame cleanup.
pub fn run_elf_tests() -> ElfTestResult {
    let frames_before = frame_count();
    let mut result = ElfTestResult {
        ok: false,
        entry: 0,
        segments: 0,
        rx_pages: 0,
        ro_pages: 0,
        rw_pages: 0,
        bss_bytes: 0,
        file_bytes: 0,
        permissions: false,
        stack_mapping: false,
        validation_cases: 0,
        validation_rejected: 0,
        header_ok: false,
        isolation: false,
        tables_freed: false,
        frames_before,
        frames_after: frames_before,
    };

    let mut permissions = false;
    let hello_elf = elf_file(b"hello");
    if let Ok(loaded) = elf::load_static_elf(hello_elf) {
        result.entry = loaded.entry;
        result.segments = loaded.segments as u64;
        result.rx_pages = loaded.rx_pages;
        result.ro_pages = loaded.ro_pages;
        result.rw_pages = loaded.rw_pages;
        result.bss_bytes = loaded.bss_bytes;
        result.file_bytes = loaded.file_bytes;
        let rx_ok = paging::user_leaf_info(loaded.pml4, loaded.rx_start)
            .is_some_and(|leaf| leaf.executable && !leaf.writable);
        let ro_ok = paging::user_leaf_info(loaded.pml4, loaded.ro_start)
            .is_some_and(|leaf| !leaf.executable && !leaf.writable);
        let rw_ok = paging::user_leaf_info(loaded.pml4, loaded.rw_start)
            .is_some_and(|leaf| leaf.writable && !leaf.executable);
        let low_unmapped = paging::user_leaf_info(loaded.pml4, 0x1000).is_none();
        let kernel_hidden = paging::user_leaf_info(loaded.pml4, 0xffff_ffff_8000_0000).is_none();
        let kernel_has_no_user =
            paging::user_leaf_info(paging::kernel_root(), loaded.entry).is_none();
        permissions =
            rx_ok && ro_ok && rw_ok && low_unmapped && kernel_hidden && kernel_has_no_user;
        let _ = paging::destroy_user_tables(loaded.pml4);
    }
    result.permissions = permissions;

    let mut stack_mapping = false;
    if let Ok(root) = paging::create_user_tables() {
        let mut mapped = true;
        for index in 0..paging::USER_STACK_PAGES {
            let address = paging::USER_STACK_BASE + index * 4096;
            if paging::map_user_page(root, address, paging::FLAGS_USER_RW_NX).is_err() {
                mapped = false;
            }
        }
        let guard_unmapped = paging::user_leaf_info(root, paging::USER_STACK_GUARD).is_none();
        let pages_ok = (0..paging::USER_STACK_PAGES).all(|index| {
            let address = paging::USER_STACK_BASE + index * 4096;
            paging::user_leaf_info(root, address)
                .is_some_and(|leaf| leaf.writable && !leaf.executable)
        });
        let writable_exec_flags = paging::FLAGS_USER_RW_NX & !(1u64 << 63);
        let wx_rejected = paging::map_user_page(root, 0x300000, writable_exec_flags)
            == Err("wx-user-page")
            && paging::user_leaf_info(root, 0x300000).is_none();
        let cleanup = paging::destroy_user_tables(root).is_ok();
        stack_mapping = mapped
            && guard_unmapped
            && pages_ok
            && wx_rejected
            && cleanup
            && paging::USER_STACK_GUARD + 4096 == paging::USER_STACK_BASE;
    }
    result.stack_mapping = stack_mapping;

    let mut header_ok = false;
    let mut extra_header = hello_elf.to_vec();
    let extra_header_offset = 64 + 3 * 56;
    write_u16(&mut extra_header, 56, 4);
    extra_header[extra_header_offset..extra_header_offset + 56].fill(0);
    write_u32(&mut extra_header, extra_header_offset, 4);
    if let Ok(loaded) = elf::load_static_elf(&extra_header) {
        header_ok = loaded.segments == 3 && paging::destroy_user_tables(loaded.pml4).is_ok();
    }
    result.header_ok = header_ok;

    let mut isolation = false;
    match (
        elf::load_static_elf(hello_elf),
        elf::load_static_elf(hello_elf),
    ) {
        (Ok(first), Ok(second)) => {
            let first_entry = paging::user_leaf_info(first.pml4, first.entry);
            let second_entry = paging::user_leaf_info(second.pml4, second.entry);
            isolation = first.pml4 != second.pml4
                && first_entry.is_some_and(|leaf| leaf.executable && !leaf.writable)
                && second_entry.is_some_and(|leaf| leaf.executable && !leaf.writable)
                && first_entry.map(|leaf| leaf.physical) != second_entry.map(|leaf| leaf.physical)
                && paging::user_leaf_info(first.pml4, 0x300000).is_none()
                && paging::user_leaf_info(second.pml4, 0x300000).is_none();
            let _ = paging::destroy_user_tables(first.pml4);
            let _ = paging::destroy_user_tables(second.pml4);
        }
        (Ok(first), Err(_)) => {
            let _ = paging::destroy_user_tables(first.pml4);
        }
        (Err(_), Ok(second)) => {
            let _ = paging::destroy_user_tables(second.pml4);
        }
        (Err(_), Err(_)) => {}
    }
    result.isolation = isolation;

    let (headers, header_count) = load_headers(hello_elf);
    let mut cases = 0u64;
    let mut rejected = 0u64;
    if header_count >= 3 {
        let first = headers[0];
        let second = headers[1];
        let text_memsz = read_u64(hello_elf, first + 40);
        let mut check = |image: &[u8], expected: &'static str| {
            cases += 1;
            if expect_error(image, expected) {
                rejected += 1;
            }
        };
        let base = hello_elf.to_vec();
        let mut image = base.clone();
        image[0] = 0;
        check(&image, "bad-magic");
        let mut image = base.clone();
        image[4] = 1;
        check(&image, "not-64-bit");
        let mut image = base.clone();
        image[5] = 2;
        check(&image, "not-little-endian");
        let mut image = base.clone();
        image[6] = 0;
        check(&image, "bad-ident-version");
        let mut image = base.clone();
        write_u16(&mut image, 16, 1);
        check(&image, "bad-type");
        let mut image = base.clone();
        write_u16(&mut image, 18, 0x3d);
        check(&image, "bad-machine");
        let mut image = base.clone();
        write_u32(&mut image, 20, 0);
        check(&image, "bad-version");
        let mut image = base.clone();
        write_u16(&mut image, 52, 63);
        check(&image, "bad-header-size");
        let mut image = base.clone();
        write_u16(&mut image, 54, 32);
        check(&image, "bad-phentsize");
        let mut image = base.clone();
        write_u16(&mut image, 56, 0);
        check(&image, "no-program-headers");
        let mut image = base.clone();
        write_u16(&mut image, 56, 9);
        for index in 3..9 {
            let start = 64 + index * 56;
            image[start..start + 56].copy_from_slice(&hello_elf[first..first + 56]);
        }
        check(&image, "too-many-segments");
        let mut image = base.clone();
        write_u64(&mut image, first + 40, 300 * 4096);
        check(&image, "image-too-large");
        check(&hello_elf[..64], "bad-program-table");
        let mut image = base.clone();
        write_u32(&mut image, first, 3);
        check(&image, "dynamic");
        let mut image = base.clone();
        write_u64(&mut image, first + 8, hello_elf.len() as u64);
        check(&image, "segment-file-range");
        let mut image = base.clone();
        write_u32(&mut image, first + 4, 7);
        check(&image, "wx-segment");
        let mut image = base.clone();
        write_u64(&mut image, first + 40, text_memsz - 1);
        check(&image, "segment-file-larger-than-memory");
        let mut image = base.clone();
        write_u64(&mut image, first + 40, 0);
        check(&image, "empty-segment");
        let mut image = base.clone();
        write_u32(&mut image, first + 4, 0);
        check(&image, "bad-segment-flags");
        let mut image = base.clone();
        write_u64(&mut image, first + 16, 0xffff_ffff_8000_0000);
        check(&image, "bad-segment-address");
        let mut image = base.clone();
        write_u64(&mut image, first + 16, paging::USER_STACK_TOP - 4096);
        check(&image, "segment-overlaps-stack");
        let mut image = base.clone();
        write_u64(&mut image, first + 16, paging::USER_IMAGE_LIMIT);
        check(&image, "segment-outside-image-area");
        let mut image = base.clone();
        let first_address = read_u64(hello_elf, first + 16);
        write_u64(&mut image, second + 16, first_address);
        check(&image, "overlapping-segments");
        let mut image = base.clone();
        write_u64(&mut image, 24, 0x1000);
        check(&image, "bad-entry");
        let mut image = base.clone();
        for header in headers.iter().take(header_count) {
            write_u32(&mut image, *header, 4);
        }
        check(&image, "no-load-segments");
        drop(base);
    }
    result.validation_cases = cases;
    result.validation_rejected = rejected;
    result.frames_after = frame_count();
    result.tables_freed = result.frames_after == result.frames_before;
    result.ok = result.permissions
        && result.stack_mapping
        && result.header_ok
        && result.isolation
        && result.validation_cases >= 20
        && result.validation_rejected == result.validation_cases
        && result.tables_freed
        && result.segments >= 3
        && result.rx_pages > 0
        && result.ro_pages > 0
        && result.rw_pages > 0
        && result.bss_bytes > 0
        && result.file_bytes > 0
        && result.entry >= 0x400000
        && result.entry < paging::USER_STACK_GUARD;
    result
}

/// Results of the user-mode lifecycle, system call, and fault tests.
pub struct UserTestResult {
    pub ok: bool,
    pub hello_code: usize,
    pub concurrent_a: usize,
    pub concurrent_b: usize,
    pub output_match: bool,
    pub output_bytes: u64,
    pub write_calls: u64,
    pub write_bytes: u64,
    pub zero_writes: u64,
    pub bad_pointer: u64,
    pub bad_fd: u64,
    pub bad_length: u64,
    pub bad_number: u64,
    pub yields: u64,
    pub sleeps: u64,
    pub getpids: u64,
    pub exits: u64,
    pub pids: u64,
    pub ring3_calls: u64,
    pub cr3_matches: u64,
    pub cr3_mismatches: u64,
    pub sleep_ticks: u64,
    pub faults: u64,
    pub read_vec: u64,
    pub read_error: u64,
    pub read_cr2: u64,
    pub write_vec: u64,
    pub write_error: u64,
    pub write_cr2_ok: bool,
    pub priv_vec: u64,
    pub priv_error: u64,
    pub kernel_vec: u64,
    pub kernel_error: u64,
    pub kernel_cr2: u64,
    pub user_fault_cs: bool,
    pub fault_names: bool,
    pub fault_codes: bool,
    pub frames_before: u64,
    pub frames_after: u64,
    pub frame_leak: u64,
    pub heap_before: u64,
    pub heap_after: u64,
    pub heap_leak: u64,
    pub alive: u32,
    pub cr3_restored: bool,
    pub invariants: bool,
}

fn run_fault(image: &[u8]) -> (usize, UserFaultRecord) {
    match spawn(image) {
        Ok(id) => {
            let code = scheduler::join(id).unwrap_or(0);
            (code, fault_record())
        }
        Err(_) => (0, fault_record()),
    }
}

/// Run ring-3 programs through the scheduler: a single hello program, two
/// concurrent hello programs, and four faulting programs. Checks system call
/// results, output bytes, process IDs, CR3 selection, fault isolation, and
/// full frame and heap cleanup.
pub fn run_user_tests() -> UserTestResult {
    reset_stats();
    let frames_before = frame_count();
    let heap_before = heap::stats().live_bytes;
    let mut result = UserTestResult {
        ok: false,
        hello_code: 0,
        concurrent_a: 0,
        concurrent_b: 0,
        output_match: false,
        output_bytes: 0,
        write_calls: 0,
        write_bytes: 0,
        zero_writes: 0,
        bad_pointer: 0,
        bad_fd: 0,
        bad_length: 0,
        bad_number: 0,
        yields: 0,
        sleeps: 0,
        getpids: 0,
        exits: 0,
        pids: 0,
        ring3_calls: 0,
        cr3_matches: 0,
        cr3_mismatches: 0,
        sleep_ticks: 0,
        faults: 0,
        read_vec: 0,
        read_error: 0,
        read_cr2: 0,
        write_vec: 0,
        write_error: 0,
        write_cr2_ok: false,
        priv_vec: 0,
        priv_error: 0,
        kernel_vec: 0,
        kernel_error: 0,
        kernel_cr2: 0,
        user_fault_cs: false,
        fault_names: false,
        fault_codes: false,
        frames_before,
        frames_after: frames_before,
        frame_leak: 0,
        heap_before,
        heap_after: heap_before,
        heap_leak: 0,
        alive: 0,
        cr3_restored: false,
        invariants: false,
    };

    let ticks_before = timer::ticks();
    let hello_code = match spawn(elf_file(b"hello")) {
        Ok(id) => scheduler::join(id).unwrap_or(0),
        Err(_) => 0,
    };
    let ticks_after = timer::ticks();
    result.hello_code = hello_code;
    result.sleep_ticks = ticks_after.saturating_sub(ticks_before);

    let (concurrent_a, concurrent_b) = match (spawn(elf_file(b"hello")), spawn(elf_file(b"hello")))
    {
        (Ok(first), Ok(second)) => (
            scheduler::join(first).unwrap_or(0),
            scheduler::join(second).unwrap_or(0),
        ),
        (Ok(first), Err(_)) => {
            let _ = scheduler::join(first);
            (0, 0)
        }
        (Err(_), Ok(second)) => {
            let _ = scheduler::join(second);
            (0, 0)
        }
        (Err(_), Err(_)) => (0, 0),
    };
    result.concurrent_a = concurrent_a;
    result.concurrent_b = concurrent_b;

    {
        let log = OUTPUT_LOG.lock();
        result.output_match = log.len == HELLO_MESSAGE.len() * 3
            && (0..3).all(|index| {
                let start = index * HELLO_MESSAGE.len();
                log.bytes[start..start + HELLO_MESSAGE.len()] == HELLO_MESSAGE
            });
    }
    result.output_bytes = OUTPUT_BYTES.load(Ordering::SeqCst);
    result.write_calls = WRITE_CALLS.load(Ordering::SeqCst);
    result.write_bytes = result.output_bytes;
    result.zero_writes = ZERO_WRITES.load(Ordering::SeqCst);
    result.bad_pointer = BAD_POINTERS.load(Ordering::SeqCst);
    result.bad_fd = BAD_FDS.load(Ordering::SeqCst);
    result.bad_length = BAD_LENGTHS.load(Ordering::SeqCst);
    result.bad_number = BAD_NUMBERS.load(Ordering::SeqCst);
    result.yields = YIELD_CALLS.load(Ordering::SeqCst);
    result.sleeps = SLEEP_CALLS.load(Ordering::SeqCst);
    result.getpids = GETPID_CALLS.load(Ordering::SeqCst);
    result.exits = EXIT_CALLS.load(Ordering::SeqCst);
    result.pids = PID_MASK.load(Ordering::SeqCst).count_ones() as u64;
    result.ring3_calls = RING3_CALLS.load(Ordering::SeqCst);
    result.cr3_matches = CR3_MATCHES.load(Ordering::SeqCst);
    result.cr3_mismatches = CR3_MISMATCHES.load(Ordering::SeqCst);

    let (read_code, read) = run_fault(elf_file(b"fault_read"));
    result.read_vec = read.vector;
    result.read_error = read.error;
    result.read_cr2 = read.cr2;
    let (write_code, write) = run_fault(elf_file(b"fault_write"));
    result.write_vec = write.vector;
    result.write_error = write.error;
    result.write_cr2_ok = write.cr2 >= 0x400000 && write.cr2 < paging::USER_STACK_GUARD;
    let (priv_code, privileged) = run_fault(elf_file(b"fault_priv"));
    result.priv_vec = privileged.vector;
    result.priv_error = privileged.error;
    let (kernel_code, kernel) = run_fault(elf_file(b"fault_kernel"));
    result.kernel_vec = kernel.vector;
    result.kernel_error = kernel.error;
    result.kernel_cr2 = kernel.cr2;

    result.faults = kernel.count;
    result.user_fault_cs = [read, write, privileged, kernel].iter().all(|record| {
        record.cs == u64::from(interrupts::USER_CODE_SELECTOR)
            && record.cs & 3 == 3
            && record.rip >= 0x400000
            && record.rip < paging::USER_STACK_GUARD
    });
    result.fault_names = read.name == "page-fault"
        && write.name == "page-fault"
        && privileged.name == "general-protection"
        && kernel.name == "page-fault";
    let read_code_ok = read_code == (USER_FAULT_CODE_BASE | 14);
    let write_code_ok = write_code == (USER_FAULT_CODE_BASE | 14);
    let priv_code_ok = priv_code == (USER_FAULT_CODE_BASE | 13);
    let kernel_code_ok = kernel_code == (USER_FAULT_CODE_BASE | 14);
    result.fault_codes = read_code_ok
        && write_code_ok
        && priv_code_ok
        && kernel_code_ok
        && read.code == read_code
        && write.code == write_code
        && privileged.code == priv_code
        && kernel.code == kernel_code;

    result.frames_after = frame_count();
    result.heap_after = heap::stats().live_bytes;
    result.frame_leak = result.frames_before.abs_diff(result.frames_after);
    result.heap_leak = result.heap_before.abs_diff(result.heap_after);
    result.alive = scheduler::alive_threads();
    result.cr3_restored =
        paging::PageTables::current_cr3() == paging::kernel_root() && paging::kernel_root() != 0;
    result.invariants = scheduler::check_invariants();

    result.ok = result.hello_code == HELLO_EXIT_CODE
        && result.concurrent_a == HELLO_EXIT_CODE
        && result.concurrent_b == HELLO_EXIT_CODE
        && result.output_match
        && result.output_bytes == (HELLO_MESSAGE.len() * 3) as u64
        && result.write_calls == 15
        && result.zero_writes == 3
        && result.bad_pointer == 3
        && result.bad_fd == 3
        && result.bad_length == 3
        && result.bad_number == 3
        && result.yields == 3
        && result.sleeps == 3
        && result.getpids == 3
        && result.exits == 3
        && result.pids == 3
        && result.ring3_calls == 30
        && result.cr3_matches == result.ring3_calls
        && result.cr3_mismatches == 0
        && result.sleep_ticks >= 2
        && result.sleep_ticks <= MAX_SLEEP_TICKS
        && result.faults == 4
        && result.read_vec == 14
        && result.read_error == 4
        && result.read_cr2 == 0x1000
        && result.write_vec == 14
        && result.write_error == 7
        && result.write_cr2_ok
        && result.priv_vec == 13
        && result.priv_error == 0
        && result.kernel_vec == 14
        && result.kernel_error == 5
        && result.kernel_cr2 == 0xffff_ffff_8000_0000
        && result.user_fault_cs
        && result.fault_names
        && result.fault_codes
        && result.frame_leak == 0
        && result.heap_leak == 0
        && result.alive == 2
        && result.cr3_restored
        && result.invariants;
    result
}

/// Results of the phase 8 memory, file-backed spawn, exec, and wait tests.
pub struct Phase8Result {
    pub ok: bool,
    pub mem_ok: bool,
    pub proc_ok: bool,
    pub files: u64,
    pub files_ok: bool,
    pub fs_lookups: u64,
    pub fs_hits: u64,
    pub fs_misses: u64,
    pub fs_bytes: u64,
    pub mem_code: usize,
    pub brk_calls: u64,
    pub brk_ok: u64,
    pub brk_errors: u64,
    pub mmap_calls: u64,
    pub mmap_ok: u64,
    pub mmap_errors: u64,
    pub unmap_calls: u64,
    pub unmap_ok: u64,
    pub unmap_errors: u64,
    pub mprotect_calls: u64,
    pub mprotect_ok: u64,
    pub mprotect_errors: u64,
    pub wx_rejected: u64,
    pub bad_range_rejected: u64,
    pub invalid_prot_rejected: u64,
    pub faults: u64,
    pub unmap_fault_pid: u64,
    pub unmap_fault_vec: u64,
    pub unmap_fault_error: u64,
    pub unmap_cr2_ok: bool,
    pub unmap_code_ok: bool,
    pub mprotect_fault_pid: u64,
    pub mprotect_fault_vec: u64,
    pub mprotect_fault_error: u64,
    pub mprotect_cr2_ok: bool,
    pub mprotect_code_ok: bool,
    pub user_fault_cs: bool,
    pub exec_code: usize,
    pub spawn_code: usize,
    pub spawn_exec_code: usize,
    pub exec_calls: u64,
    pub exec_ok: u64,
    pub exec_errors: u64,
    pub exec_freed_frames: u64,
    pub child_exec_calls: u64,
    pub child_exec_ok: u64,
    pub child_exec_freed_frames: u64,
    pub spawn_calls: u64,
    pub spawn_ok: u64,
    pub spawn_errors: u64,
    pub wait_calls: u64,
    pub wait_reaped: u64,
    pub wait_errors: u64,
    pub wait_blocks: u64,
    pub orphans_reaped: u64,
    pub output_match: bool,
    pub output_bytes: u64,
    pub frames_before: u64,
    pub frames_after: u64,
    pub frame_leak: u64,
    pub heap_before: u64,
    pub heap_after: u64,
    pub heap_leak: u64,
    pub alive: u32,
    pub cr3_restored: bool,
    pub invariants: bool,
}

fn run_program(image: &[u8]) -> usize {
    match spawn(image) {
        Ok(id) => scheduler::join(id).unwrap_or(0),
        Err(_) => 0,
    }
}

/// Exercise user brk, mmap, unmap, and mprotect through ring-3 programs;
/// validate permission changes with two faulting programs; then exercise
/// named ELF spawn, exec, and blocking wait/reap. Checks that every process
/// is reaped and that frames and heap return to their starting values.
pub fn run_phase8_tests() -> Phase8Result {
    reset_phase8_stats();
    let frames_before = frame_count();
    let heap_before = heap::stats().live_bytes;
    let output_offset = OUTPUT_BYTES.load(Ordering::SeqCst);
    let log_offset = OUTPUT_LOG.lock().len;
    let faults_before = fault_record().count;
    let orphans_before = scheduler::orphan_reaps();
    let files_ok = fs::self_check();
    let fs_before = fs::stats();

    let (unmap_fault_code, unmap_fault) = run_fault(elf_file(b"fault_unmap"));
    let (mprotect_fault_code, mprotect_fault) = run_fault(elf_file(b"fault_mprotect"));
    let mem_code = run_program(elf_file(b"memtest"));
    let exec_code = run_program(elf_file(b"exec_start"));
    let spawn_code = run_program(elf_file(b"spawn_parent"));
    let spawn_exec_code = run_program(elf_file(b"spawn_exec_parent"));
    let orphans_reaped = scheduler::orphan_reaps().saturating_sub(orphans_before);
    let fs_after = fs::stats();
    let fs_lookups = fs_after.lookups.saturating_sub(fs_before.lookups);
    let fs_hits = fs_after.lookup_hits.saturating_sub(fs_before.lookup_hits);
    let fs_misses = fs_after
        .lookup_misses
        .saturating_sub(fs_before.lookup_misses);
    let fs_bytes = fs_after.bytes_served.saturating_sub(fs_before.bytes_served);

    let output_bytes = OUTPUT_BYTES
        .load(Ordering::SeqCst)
        .saturating_sub(output_offset);
    let output_match = {
        let log = OUTPUT_LOG.lock();
        let expected_messages: [&[u8]; 4] = [
            &EXEC_MESSAGE,
            &SPAWN_MESSAGE,
            &EXEC_MESSAGE,
            &SPAWN_EXEC_MESSAGE,
        ];
        let expected: usize = expected_messages.iter().map(|message| message.len()).sum();
        let end = log_offset + expected;
        let mut offset = log_offset;
        let mut messages_match = true;
        for message in expected_messages {
            let next = offset + message.len();
            if next > log.len || &log.bytes[offset..next] != message {
                messages_match = false;
                break;
            }
            offset = next;
        }
        log.len >= end && log_offset + output_bytes as usize == end && messages_match
    };

    let faults = fault_record().count.saturating_sub(faults_before);
    let unmap_cr2_ok = unmap_fault.cr2 >= paging::USER_MMAP_BASE
        && unmap_fault.cr2 < paging::USER_MMAP_LIMIT
        && unmap_fault.cr2.is_multiple_of(PAGE_SIZE);
    let mprotect_cr2_ok = mprotect_fault.cr2 >= paging::USER_MMAP_BASE
        && mprotect_fault.cr2 < paging::USER_MMAP_LIMIT
        && mprotect_fault.cr2.is_multiple_of(PAGE_SIZE);
    let unmap_code_ok =
        unmap_fault_code == (USER_FAULT_CODE_BASE | 14) && unmap_fault.code == unmap_fault_code;
    let mprotect_code_ok = mprotect_fault_code == (USER_FAULT_CODE_BASE | 14)
        && mprotect_fault.code == mprotect_fault_code;
    let user_fault_cs = [unmap_fault, mprotect_fault].iter().all(|record| {
        record.cs == u64::from(interrupts::USER_CODE_SELECTOR)
            && record.cs & 3 == 3
            && record.rip >= 0x400000
            && record.rip < paging::USER_IMAGE_LIMIT
    });

    let frames_after = frame_count();
    let heap_after = heap::stats().live_bytes;
    let frame_leak = frames_before.abs_diff(frames_after);
    let heap_leak = heap_before.abs_diff(heap_after);
    let alive = scheduler::alive_threads();
    let cr3_restored =
        paging::PageTables::current_cr3() == paging::kernel_root() && paging::kernel_root() != 0;
    let invariants = scheduler::check_invariants();

    let mut result = Phase8Result {
        ok: false,
        mem_ok: false,
        proc_ok: false,
        files: fs::file_count(),
        files_ok,
        fs_lookups,
        fs_hits,
        fs_misses,
        fs_bytes,
        mem_code,
        brk_calls: BRK_CALLS.load(Ordering::SeqCst),
        brk_ok: BRK_OK.load(Ordering::SeqCst),
        brk_errors: BRK_ERRORS.load(Ordering::SeqCst),
        mmap_calls: MMAP_CALLS.load(Ordering::SeqCst),
        mmap_ok: MMAP_OK.load(Ordering::SeqCst),
        mmap_errors: MMAP_ERRORS.load(Ordering::SeqCst),
        unmap_calls: UNMAP_CALLS.load(Ordering::SeqCst),
        unmap_ok: UNMAP_OK.load(Ordering::SeqCst),
        unmap_errors: UNMAP_ERRORS.load(Ordering::SeqCst),
        mprotect_calls: MPROTECT_CALLS.load(Ordering::SeqCst),
        mprotect_ok: MPROTECT_OK.load(Ordering::SeqCst),
        mprotect_errors: MPROTECT_ERRORS.load(Ordering::SeqCst),
        wx_rejected: WX_REJECTED.load(Ordering::SeqCst),
        bad_range_rejected: BAD_RANGE_REJECTED.load(Ordering::SeqCst),
        invalid_prot_rejected: INVALID_PROT_REJECTED.load(Ordering::SeqCst),
        faults,
        unmap_fault_pid: unmap_fault.pid,
        unmap_fault_vec: unmap_fault.vector,
        unmap_fault_error: unmap_fault.error,
        unmap_cr2_ok,
        unmap_code_ok,
        mprotect_fault_pid: mprotect_fault.pid,
        mprotect_fault_vec: mprotect_fault.vector,
        mprotect_fault_error: mprotect_fault.error,
        mprotect_cr2_ok,
        mprotect_code_ok,
        user_fault_cs,
        exec_code,
        spawn_code,
        spawn_exec_code,
        exec_calls: EXEC_CALLS.load(Ordering::SeqCst),
        exec_ok: EXEC_OK.load(Ordering::SeqCst),
        exec_errors: EXEC_ERRORS.load(Ordering::SeqCst),
        exec_freed_frames: EXEC_FREED_FRAMES.load(Ordering::SeqCst),
        child_exec_calls: CHILD_EXEC_CALLS.load(Ordering::SeqCst),
        child_exec_ok: CHILD_EXEC_OK.load(Ordering::SeqCst),
        child_exec_freed_frames: CHILD_EXEC_FREED_FRAMES.load(Ordering::SeqCst),
        spawn_calls: SPAWN_CALLS.load(Ordering::SeqCst),
        spawn_ok: SPAWN_OK.load(Ordering::SeqCst),
        spawn_errors: SPAWN_ERRORS.load(Ordering::SeqCst),
        wait_calls: WAIT_CALLS.load(Ordering::SeqCst),
        wait_reaped: WAIT_REAPED.load(Ordering::SeqCst),
        wait_errors: WAIT_ERRORS.load(Ordering::SeqCst),
        wait_blocks: WAIT_BLOCKS.load(Ordering::SeqCst),
        orphans_reaped,
        output_match,
        output_bytes,
        frames_before,
        frames_after,
        frame_leak,
        heap_before,
        heap_after,
        heap_leak,
        alive,
        cr3_restored,
        invariants,
    };

    let unmap_fault_ok = result.unmap_fault_vec == 14
        && result.unmap_fault_error == 4
        && result.unmap_cr2_ok
        && result.unmap_code_ok;
    let mprotect_fault_ok = result.mprotect_fault_vec == 14
        && result.mprotect_fault_error == 7
        && result.mprotect_cr2_ok
        && result.mprotect_code_ok;
    result.mem_ok = result.mem_code == MEM_EXIT_CODE
        && result.brk_calls > 0
        && result.brk_ok >= 4
        && result.brk_errors >= 2
        && result.mmap_calls > 0
        && result.mmap_ok >= 8
        && result.mmap_errors >= 4
        && result.unmap_calls > 0
        && result.unmap_ok >= 6
        && result.unmap_errors >= 2
        && result.mprotect_calls > 0
        && result.mprotect_ok >= 3
        && result.mprotect_errors >= 4
        && result.wx_rejected >= 2
        && result.bad_range_rejected >= 4
        && result.invalid_prot_rejected >= 2
        && result.faults == 2
        && unmap_fault_ok
        && mprotect_fault_ok
        && result.user_fault_cs;
    result.proc_ok = result.files_ok
        && result.files == fs::EXPECTED_FILES.len() as u64
        && result.fs_lookups == 15
        && result.fs_hits == 12
        && result.fs_misses == 3
        && result.fs_hits + result.fs_misses == result.fs_lookups
        && result.fs_bytes > 0
        && result.exec_code == EXEC_EXIT_CODE
        && result.spawn_code == SPAWN_EXIT_CODE
        && result.spawn_exec_code == SPAWN_EXEC_EXIT_CODE
        && result.exec_calls == 3
        && result.exec_ok == 2
        && result.exec_errors == 1
        && result.exec_freed_frames > 0
        && result.child_exec_calls == 1
        && result.child_exec_ok == 1
        && result.child_exec_freed_frames >= 14
        && result.spawn_calls == 7
        && result.spawn_ok == 4
        && result.spawn_errors == 3
        && result.wait_calls == 8
        && result.wait_reaped == 3
        && result.wait_errors == 5
        && result.wait_blocks == 2
        && result.orphans_reaped == 1
        && result.output_match
        && result.output_bytes
            == (EXEC_MESSAGE.len() * 2 + SPAWN_MESSAGE.len() + SPAWN_EXEC_MESSAGE.len()) as u64
        && result.frame_leak == 0
        && result.heap_leak == 0
        && result.alive == 2
        && result.cr3_restored
        && result.invariants;
    result.ok = result.mem_ok && result.proc_ok;
    result
}

/// Results of the phase 10 ring-3 file-system call test.
pub struct UserFsResult {
    pub ok: bool,
    pub reason: &'static str,
    pub code: usize,
    pub create_calls: u64,
    pub create_ok: u64,
    pub create_errors: u64,
    pub read_calls: u64,
    pub read_ok: u64,
    pub read_errors: u64,
    pub write_calls: u64,
    pub write_ok: u64,
    pub write_errors: u64,
    pub remove_calls: u64,
    pub remove_ok: u64,
    pub remove_errors: u64,
    pub stat_calls: u64,
    pub stat_ok: u64,
    pub stat_errors: u64,
    pub list_calls: u64,
    pub list_ok: u64,
    pub list_errors: u64,
    pub sync_calls: u64,
    pub sync_ok: u64,
    pub sync_errors: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub fault_errors: u64,
    pub file_ok: bool,
    pub frames_before: u64,
    pub frames_after: u64,
    pub frame_leak: u64,
    pub heap_before: u64,
    pub heap_after: u64,
    pub heap_leak: u64,
    pub alive: u32,
    pub cr3_restored: bool,
    pub invariants: bool,
}

/// Run the ring-3 file-system test program through the persistent volume
/// and check its call counts, bytes, file state, and resource cleanup.
pub fn run_user_fs_tests() -> UserFsResult {
    reset_user_fs_stats();
    let frames_before = frame_count();
    let heap_before = heap::stats().live_bytes;
    let mounted = rfs::is_mounted();
    let code = if mounted {
        let _ = rfs::remove(b"syscall_note");
        let _ = rfs::remove(b"syscall_temp");
        run_program(elf_file(b"fstest"))
    } else {
        0
    };
    let frames_after = frame_count();
    let heap_after = heap::stats().live_bytes;
    let frame_leak = frames_before.abs_diff(frames_after);
    let heap_leak = heap_before.abs_diff(heap_after);
    let alive = scheduler::alive_threads();
    let cr3_restored =
        paging::PageTables::current_cr3() == paging::kernel_root() && paging::kernel_root() != 0;
    let invariants = scheduler::check_invariants();
    let note_ok = match rfs::read_file(b"syscall_note") {
        Ok(data) => data.as_slice() == b"written by ring 3\n".as_slice(),
        Err(_) => false,
    };
    let temp_gone = matches!(rfs::stat(b"syscall_temp"), Err("not-found"));
    let file_ok = mounted && rfs::file_count() == 2 && note_ok && temp_gone;
    let stats_ok = FS_CREATE_CALLS.load(Ordering::SeqCst) == 3
        && FS_CREATE_OK.load(Ordering::SeqCst) == 2
        && FS_CREATE_ERRORS.load(Ordering::SeqCst) == 1
        && FS_READ_CALLS.load(Ordering::SeqCst) == 7
        && FS_READ_OK.load(Ordering::SeqCst) == 5
        && FS_READ_ERRORS.load(Ordering::SeqCst) == 2
        && FS_WRITE_CALLS.load(Ordering::SeqCst) == 6
        && FS_WRITE_OK.load(Ordering::SeqCst) == 3
        && FS_WRITE_ERRORS.load(Ordering::SeqCst) == 3
        && FS_REMOVE_CALLS.load(Ordering::SeqCst) == 2
        && FS_REMOVE_OK.load(Ordering::SeqCst) == 1
        && FS_REMOVE_ERRORS.load(Ordering::SeqCst) == 1
        && FS_STAT_CALLS.load(Ordering::SeqCst) == 2
        && FS_STAT_OK.load(Ordering::SeqCst) == 1
        && FS_STAT_ERRORS.load(Ordering::SeqCst) == 1
        && FS_LIST_CALLS.load(Ordering::SeqCst) == 4
        && FS_LIST_OK.load(Ordering::SeqCst) == 3
        && FS_LIST_ERRORS.load(Ordering::SeqCst) == 1
        && FS_SYNC_CALLS.load(Ordering::SeqCst) == 1
        && FS_SYNC_OK.load(Ordering::SeqCst) == 1
        && FS_SYNC_ERRORS.load(Ordering::SeqCst) == 0
        && FS_BYTES_READ.load(Ordering::SeqCst) == 60
        && FS_BYTES_WRITTEN.load(Ordering::SeqCst) == 37
        && FS_FAULT_ERRORS.load(Ordering::SeqCst) == 2;
    let ok = mounted
        && code == FS_EXIT_CODE
        && stats_ok
        && file_ok
        && frame_leak == 0
        && heap_leak == 0
        && alive == 2
        && cr3_restored
        && invariants;
    let reason = if ok {
        "none"
    } else if !mounted {
        "fs"
    } else if code != FS_EXIT_CODE {
        "test"
    } else if !stats_ok {
        "stats"
    } else if !file_ok {
        "file"
    } else if frame_leak != 0 || heap_leak != 0 {
        "leak"
    } else if alive != 2 || !cr3_restored {
        "state"
    } else {
        "invariants"
    };
    UserFsResult {
        ok,
        reason,
        code,
        create_calls: FS_CREATE_CALLS.load(Ordering::SeqCst),
        create_ok: FS_CREATE_OK.load(Ordering::SeqCst),
        create_errors: FS_CREATE_ERRORS.load(Ordering::SeqCst),
        read_calls: FS_READ_CALLS.load(Ordering::SeqCst),
        read_ok: FS_READ_OK.load(Ordering::SeqCst),
        read_errors: FS_READ_ERRORS.load(Ordering::SeqCst),
        write_calls: FS_WRITE_CALLS.load(Ordering::SeqCst),
        write_ok: FS_WRITE_OK.load(Ordering::SeqCst),
        write_errors: FS_WRITE_ERRORS.load(Ordering::SeqCst),
        remove_calls: FS_REMOVE_CALLS.load(Ordering::SeqCst),
        remove_ok: FS_REMOVE_OK.load(Ordering::SeqCst),
        remove_errors: FS_REMOVE_ERRORS.load(Ordering::SeqCst),
        stat_calls: FS_STAT_CALLS.load(Ordering::SeqCst),
        stat_ok: FS_STAT_OK.load(Ordering::SeqCst),
        stat_errors: FS_STAT_ERRORS.load(Ordering::SeqCst),
        list_calls: FS_LIST_CALLS.load(Ordering::SeqCst),
        list_ok: FS_LIST_OK.load(Ordering::SeqCst),
        list_errors: FS_LIST_ERRORS.load(Ordering::SeqCst),
        sync_calls: FS_SYNC_CALLS.load(Ordering::SeqCst),
        sync_ok: FS_SYNC_OK.load(Ordering::SeqCst),
        sync_errors: FS_SYNC_ERRORS.load(Ordering::SeqCst),
        bytes_read: FS_BYTES_READ.load(Ordering::SeqCst),
        bytes_written: FS_BYTES_WRITTEN.load(Ordering::SeqCst),
        fault_errors: FS_FAULT_ERRORS.load(Ordering::SeqCst),
        file_ok,
        frames_before,
        frames_after,
        frame_leak,
        heap_before,
        heap_after,
        heap_leak,
        alive,
        cr3_restored,
        invariants,
    }
}
