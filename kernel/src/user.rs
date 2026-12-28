//! Ring-3 user processes, system calls, and user-mode self-tests.
//!
//! A user process is a scheduler thread with a private PML4 and a user PID.
//! Its static ELF image and user stack are mapped in the lower half; the
//! kernel's upper-half mappings are copied into every user PML4 but stay
//! supervisor-only. Ring-3 code enters the kernel through interrupt vector
//! 128 (`int 0x80`) for a small system call set: exit, write, yield, sleep,
//! and getpid. CPU faults from ring 3 kill only the current process and
//! return a fault exit code to its joiner.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::elf;
use crate::heap;
use crate::interrupts::{self, TrapFrame};
use crate::paging;
use crate::scheduler;
use crate::sync::SpinLock;
use crate::timer;

/// System call numbers shared with the embedded user programs.
const SYS_EXIT: u64 = 0;
const SYS_WRITE: u64 = 1;
const SYS_YIELD: u64 = 2;
const SYS_SLEEP: u64 = 3;
const SYS_GETPID: u64 = 4;

const ERR_FAULT: i64 = -1;
const ERR_BAD_FD: i64 = -2;
const ERR_TOO_LONG: i64 = -3;
const ERR_NO_SYSCALL: i64 = -4;
const ERR_INVALID: i64 = -5;

const MAX_WRITE_BYTES: usize = 256;
const OUTPUT_CAPACITY: usize = 256;
const HELLO_MESSAGE: [u8; 18] = *b"hello from ring 3\n";
const HELLO_EXIT_CODE: usize = 0x700d;
const MAX_SLEEP_TICKS: u64 = 250;
/// Exit code base for a ring-3 process killed by CPU exception `vector`.
pub const USER_FAULT_CODE_BASE: usize = 0xfa00_0000;

static HELLO_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hello.elf"));
static FAULT_READ_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_read.elf"));
static FAULT_PRIV_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_priv.elf"));
static FAULT_WRITE_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_write.elf"));
static FAULT_KERNEL_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_kernel.elf"));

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

fn copy_output(bytes: &[u8]) {
    let mut log = OUTPUT_LOG.lock();
    let start = log.len;
    let remaining = log.bytes.len().saturating_sub(start);
    let count = bytes.len().min(remaining);
    log.bytes[start..start + count].copy_from_slice(&bytes[..count]);
    log.len = start + count;
}

/// Load a static ELF image, map its user stack, and create a ready ring-3
/// process. On failure every frame allocated for the process is released.
pub fn spawn(image: &[u8]) -> Result<crate::scheduler::ThreadId, &'static str> {
    let loaded = elf::load_static_elf(image)?;
    let root = loaded.pml4;
    for page_index in 0..paging::USER_STACK_PAGES {
        let address = paging::USER_STACK_BASE + page_index * 4096;
        if let Err(reason) = paging::map_user_page(root, address, paging::FLAGS_USER_RW_NX) {
            let _ = paging::destroy_user_tables(root);
            return Err(reason);
        }
    }
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    let user_stack = paging::USER_STACK_TOP - 16;
    match scheduler::spawn_user(loaded.entry, user_stack, root, pid) {
        Ok(id) => Ok(id),
        Err(reason) => {
            let _ = paging::destroy_user_tables(root);
            Err(reason)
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
    let (number, first, second, third) =
        unsafe { ((*frame).rax, (*frame).rdi, (*frame).rsi, (*frame).rdx) };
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
    if let Ok(loaded) = elf::load_static_elf(HELLO_ELF) {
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
    let mut extra_header = HELLO_ELF.to_vec();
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
        elf::load_static_elf(HELLO_ELF),
        elf::load_static_elf(HELLO_ELF),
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

    let (headers, header_count) = load_headers(HELLO_ELF);
    let mut cases = 0u64;
    let mut rejected = 0u64;
    if header_count >= 3 {
        let first = headers[0];
        let second = headers[1];
        let text_memsz = read_u64(HELLO_ELF, first + 40);
        let mut check = |image: &[u8], expected: &'static str| {
            cases += 1;
            if expect_error(image, expected) {
                rejected += 1;
            }
        };
        let base = HELLO_ELF.to_vec();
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
            image[start..start + 56].copy_from_slice(&HELLO_ELF[first..first + 56]);
        }
        check(&image, "too-many-segments");
        let mut image = base.clone();
        write_u64(&mut image, first + 40, 300 * 4096);
        check(&image, "image-too-large");
        check(&HELLO_ELF[..64], "bad-program-table");
        let mut image = base.clone();
        write_u32(&mut image, first, 3);
        check(&image, "dynamic");
        let mut image = base.clone();
        write_u64(&mut image, first + 8, HELLO_ELF.len() as u64);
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
        let first_address = read_u64(HELLO_ELF, first + 16);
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
    let hello_code = match spawn(HELLO_ELF) {
        Ok(id) => scheduler::join(id).unwrap_or(0),
        Err(_) => 0,
    };
    let ticks_after = timer::ticks();
    result.hello_code = hello_code;
    result.sleep_ticks = ticks_after.saturating_sub(ticks_before);

    let (concurrent_a, concurrent_b) = match (spawn(HELLO_ELF), spawn(HELLO_ELF)) {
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

    let (read_code, read) = run_fault(FAULT_READ_ELF);
    result.read_vec = read.vector;
    result.read_error = read.error;
    result.read_cr2 = read.cr2;
    let (write_code, write) = run_fault(FAULT_WRITE_ELF);
    result.write_vec = write.vector;
    result.write_error = write.error;
    result.write_cr2_ok = write.cr2 >= 0x400000 && write.cr2 < paging::USER_STACK_GUARD;
    let (priv_code, privileged) = run_fault(FAULT_PRIV_ELF);
    result.priv_vec = privileged.vector;
    result.priv_error = privileged.error;
    let (kernel_code, kernel) = run_fault(FAULT_KERNEL_ELF);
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
