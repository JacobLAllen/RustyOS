//! Kernel threads and a preemptive round-robin scheduler.
//!
//! Each thread has a thread control block, a heap-backed 16 KiB kernel stack
//! with guard words at its base, and a saved interrupt stack frame. Context
//! switches happen on interrupt return: the timer interrupt (vector 32)
//! preempts the running thread when preemption is enabled, and a software
//! interrupt (vector 48) handles yield, sleep, join, and exit. The interrupt
//! dispatcher returns the frame pointer that the assembly epilogue must
//! restore, so the CPU returns directly into the next thread through `iretq`.
//!
//! The scheduler is round-robin over a fixed thread table. The main thread
//! and an idle thread are created at initialization. New threads start with
//! interrupts enabled and run their entry function with one argument. They
//! return an exit code that a blocking `join` collects before it reuses the
//! thread slot and frees the stack. The idle thread halts the CPU until the
//! next timer tick and runs only when no other thread is ready.

use core::alloc::Layout;
use core::arch::asm;
use core::mem::size_of;
use core::ptr;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::heap;
use crate::interrupts::{self, TrapFrame};
use crate::paging;
use crate::sync::SpinLock;
use crate::timer;

/// Software interrupt vector used for yield, sleep, join, and exit.
pub const YIELD_VECTOR: u8 = 48;
/// Maximum number of thread slots, including the main and idle threads.
pub const MAX_THREADS: usize = 16;
/// Kernel stack size for each created thread (four 4 KiB pages).
pub const STACK_SIZE: usize = 16 * 1024;
/// Alignment of each kernel stack allocation.
pub const STACK_ALIGN: usize = 4096;

const MAIN_SLOT: usize = 0;
const IDLE_SLOT: usize = 1;
const STACK_GUARD_WORDS: usize = 4;
const STACK_GUARD_VALUE: u64 = 0x5354_4143_4b47_5541; // "STACKGUA"
const RETURN_SLOT_BYTES: u64 = 8;

const ROUND_ROBIN_WORKERS: usize = 3;
const ROUND_ROBIN_YIELDS: u32 = 2;
const ROUND_ROBIN_CODE_BASE: usize = 0x100;
const SLEEP_TEST_TICKS: u64 = 4;
const SLEEP_EXIT_CODE: usize = 0x51ee;
const MAX_SLEEP_DELTA: u64 = 25;
const CAPACITY_SLEEP_TICKS: u64 = 8;
const CAPACITY_CODE_BASE: usize = 0x2000;
const REUSE_CODE_FIRST: usize = 0x3001;
const REUSE_CODE_SECOND: usize = 0x3002;
const SELF_JOIN_CODE: usize = 0x4004;
const PREEMPT_TARGET_TICKS: u64 = 4;
const PREEMPT_EXIT_CODE: usize = 0x600d;
const MIN_PREEMPTIONS: u64 = 4;

/// Kernel thread entry point: takes one argument and returns an exit code.
pub type ThreadEntry = fn(usize) -> usize;

/// User memory layout stored with a user thread.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UserMemory {
    pub brk_base: u64,
    pub brk_current: u64,
    pub mmap_next: u64,
    pub mmap_pages: u64,
}

impl UserMemory {
    pub const EMPTY: Self = Self {
        brk_base: 0,
        brk_current: 0,
        mmap_next: 0,
        mmap_pages: 0,
    };

    fn valid(&self) -> bool {
        self.brk_base != 0
            && self.brk_base.is_multiple_of(crate::memory::PAGE_SIZE)
            && self.brk_current >= self.brk_base
            && self.brk_current <= paging::USER_HEAP_LIMIT
            && self.mmap_next >= paging::USER_MMAP_BASE
            && self.mmap_next <= paging::USER_MMAP_LIMIT
            && self.mmap_pages
                <= (paging::USER_MMAP_LIMIT - paging::USER_MMAP_BASE) / crate::memory::PAGE_SIZE
    }
}

/// Stable thread identifier: slot index plus generation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ThreadId(u32);

impl ThreadId {
    fn new(slot: usize, generation: u32) -> Self {
        Self((generation << 8) | (slot as u32 & 0xff))
    }

    /// Thread table slot occupied by this thread.
    pub fn slot(self) -> usize {
        (self.0 & 0xff) as usize
    }

    /// Generation counter for this slot, which changes on each reuse.
    pub fn generation(self) -> u32 {
        self.0 >> 8
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThreadState {
    Unused,
    Ready,
    Running,
    Blocked,
    Sleeping,
    Exited,
}

/// Operation that the software-interrupt handler applies before it switches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingOp {
    None,
    Sleep(u64),
    Join(ThreadId),
}

#[derive(Clone, Copy)]
struct Thread {
    state: ThreadState,
    generation: u32,
    entry: Option<ThreadEntry>,
    arg: usize,
    stack_base: u64,
    stack_owned: bool,
    frame: u64,
    wake_tick: u64,
    waiting_for: u32,
    exit_code: usize,
    pending: PendingOp,
    pml4: u64,
    pid: u64,
    parent_pid: u64,
    memory: UserMemory,
}

impl Thread {
    const fn unused() -> Self {
        Self {
            state: ThreadState::Unused,
            generation: 0,
            entry: None,
            arg: 0,
            stack_base: 0,
            stack_owned: false,
            frame: 0,
            wake_tick: 0,
            waiting_for: 0,
            exit_code: 0,
            pending: PendingOp::None,
            pml4: 0,
            pid: 0,
            parent_pid: 0,
            memory: UserMemory::EMPTY,
        }
    }
}

struct Scheduler {
    threads: [Thread; MAX_THREADS],
    current: usize,
    initialized: bool,
    preempt_enabled: bool,
    spawns: u64,
    exits: u64,
    joins: u64,
    sleeps: u64,
    wakes: u64,
    switches: u64,
    preempts: u64,
    yields: u64,
    blocks: u64,
    guard_checks: u64,
    guard_errors: u64,
    orphans_reaped: u64,
}

impl Scheduler {
    const fn new() -> Self {
        Self {
            threads: [Thread::unused(); MAX_THREADS],
            current: 0,
            initialized: false,
            preempt_enabled: false,
            spawns: 0,
            exits: 0,
            joins: 0,
            sleeps: 0,
            wakes: 0,
            switches: 0,
            preempts: 0,
            yields: 0,
            blocks: 0,
            guard_checks: 0,
            guard_errors: 0,
            orphans_reaped: 0,
        }
    }
}

static SCHED: SpinLock<Scheduler> = SpinLock::new(Scheduler::new());
static IDLE_ITERATIONS: AtomicU64 = AtomicU64::new(0);

/// Geometry and default settings reported by scheduler initialization.
pub struct SchedulerInfo {
    pub max_threads: usize,
    pub stack_bytes: usize,
    pub stack_align: usize,
    pub yield_vector: u8,
    pub main_slot: usize,
    pub idle_slot: usize,
    pub idle_stack: u64,
    pub preempt_enabled: bool,
}

#[derive(Clone, Copy)]
struct Counters {
    spawns: u64,
    exits: u64,
    joins: u64,
    sleeps: u64,
    wakes: u64,
    switches: u64,
    preempts: u64,
    yields: u64,
    blocks: u64,
    guard_checks: u64,
    guard_errors: u64,
}

fn snapshot() -> Counters {
    let sched = SCHED.lock();
    Counters {
        spawns: sched.spawns,
        exits: sched.exits,
        joins: sched.joins,
        sleeps: sched.sleeps,
        wakes: sched.wakes,
        switches: sched.switches,
        preempts: sched.preempts,
        yields: sched.yields,
        blocks: sched.blocks,
        guard_checks: sched.guard_checks,
        guard_errors: sched.guard_errors,
    }
}

fn alloc_stack() -> Result<u64, &'static str> {
    let layout =
        Layout::from_size_align(STACK_SIZE, STACK_ALIGN).map_err(|_| "bad-stack-layout")?;
    // SAFETY: The layout has non-zero size; the kernel global allocator
    // returns memory aligned to `STACK_ALIGN` or a null pointer on failure.
    let pointer = unsafe { alloc::alloc::alloc_zeroed(layout) };
    if pointer.is_null() {
        return Err("stack-alloc-failed");
    }
    Ok(pointer as u64)
}

fn free_stack(base: u64) {
    if base == 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(STACK_SIZE, STACK_ALIGN) {
        // SAFETY: `base` came from `alloc_stack` with the same layout, and
        // the thread that owned the stack has exited and been joined.
        unsafe {
            alloc::alloc::dealloc(base as *mut u8, layout);
        }
    }
}

extern "C" fn thread_start() -> ! {
    let (entry, arg) = {
        let sched = SCHED.lock();
        let current = sched.current;
        let thread = &sched.threads[current];
        (thread.entry, thread.arg)
    };
    let code = match entry {
        Some(entry) => entry(arg),
        None => usize::MAX,
    };
    exit(code)
}

fn idle_entry(_arg: usize) -> usize {
    loop {
        IDLE_ITERATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Idle runs in ring 0 on its kernel stack with interrupts
        // enabled; `hlt` waits for the next timer interrupt.
        unsafe {
            asm!("sti", "hlt", options(nomem, nostack));
        }
        yield_now();
    }
}

fn prepare_stack_frame(stack_base: u64, stack_top: u64) -> Result<u64, &'static str> {
    let frame_bytes = size_of::<TrapFrame>() as u64;
    let guard_bytes = (STACK_GUARD_WORDS * 8) as u64;
    let Some(minimum_top) = stack_base.checked_add(guard_bytes + frame_bytes + RETURN_SLOT_BYTES)
    else {
        return Err("stack-overflow");
    };
    if stack_top < minimum_top {
        return Err("stack-too-small");
    }
    if !stack_base.is_multiple_of(STACK_ALIGN as u64) || !stack_top.is_multiple_of(16) {
        return Err("stack-unaligned");
    }
    let frame_address = stack_top - frame_bytes - RETURN_SLOT_BYTES;
    if frame_address < stack_base + guard_bytes
        || !frame_address.is_multiple_of(core::mem::align_of::<TrapFrame>() as u64)
    {
        return Err("stack-too-small");
    }
    let guard = stack_base as *mut u64;
    for index in 0..STACK_GUARD_WORDS {
        // SAFETY: The stack allocation covers the guard words at its base.
        unsafe {
            ptr::write_volatile(guard.add(index), STACK_GUARD_VALUE);
        }
    }
    Ok(frame_address)
}

fn build_initial_frame(stack_base: u64, stack_top: u64, arg: usize) -> Result<u64, &'static str> {
    let frame_address = prepare_stack_frame(stack_base, stack_top)?;
    let start: extern "C" fn() -> ! = thread_start;
    // SAFETY: The frame sits inside the upper part of this stack allocation,
    // above the guard words and below the return-address slot.
    unsafe {
        interrupts::write_initial_thread_frame(
            frame_address,
            stack_top,
            start as usize as u64,
            arg as u64,
        )?;
    }
    Ok(frame_address)
}

fn build_initial_user_frame(
    stack_base: u64,
    stack_top: u64,
    entry: u64,
    user_stack: u64,
) -> Result<u64, &'static str> {
    let frame_address = prepare_stack_frame(stack_base, stack_top)?;
    // SAFETY: The frame sits inside the upper part of this stack allocation,
    // above the guard words and below the return-address slot; entry and
    // user_stack were validated as user addresses by `spawn_user`.
    unsafe {
        interrupts::write_initial_user_frame(frame_address, stack_top, entry, user_stack)?;
    }
    Ok(frame_address)
}

fn guard_words_intact(base: u64) -> bool {
    if base == 0 {
        return false;
    }
    let pointer = base as *const u64;
    for index in 0..STACK_GUARD_WORDS {
        // SAFETY: `base` is the start of a live kernel stack that has guard
        // words at its base.
        if unsafe { ptr::read_volatile(pointer.add(index)) } != STACK_GUARD_VALUE {
            return false;
        }
    }
    true
}

fn stack_guard_ok(thread: &Thread) -> bool {
    if !thread.stack_owned || thread.stack_base == 0 {
        return true;
    }
    guard_words_intact(thread.stack_base)
}

fn check_stack_guard(sched: &mut Scheduler, slot: usize) {
    let owned = sched.threads[slot].stack_owned;
    let base = sched.threads[slot].stack_base;
    if !owned || base == 0 {
        return;
    }
    sched.guard_checks += 1;
    if !guard_words_intact(base) {
        sched.guard_errors += 1;
    }
}

fn validate(sched: &Scheduler) -> bool {
    if !sched.initialized || sched.current >= MAX_THREADS {
        return false;
    }
    if sched.threads[sched.current].state != ThreadState::Running {
        return false;
    }
    let mut running = 0u32;
    for (index, thread) in sched.threads.iter().enumerate() {
        if thread.state == ThreadState::Running {
            running += 1;
            if index != sched.current {
                return false;
            }
        }
        if thread.state != ThreadState::Unused && thread.generation == 0 {
            return false;
        }
        if thread.stack_owned {
            if thread.stack_base == 0 || !thread.stack_base.is_multiple_of(STACK_ALIGN as u64) {
                return false;
            }
            if !stack_guard_ok(thread) {
                return false;
            }
            if thread.frame != 0 {
                let low = thread.stack_base + (STACK_GUARD_WORDS * 8) as u64;
                let high = thread.stack_base + STACK_SIZE as u64;
                if thread.frame < low
                    || thread.frame > high - size_of::<TrapFrame>() as u64
                    || !thread.frame.is_multiple_of(8)
                {
                    return false;
                }
            }
        }
        if thread.state == ThreadState::Sleeping && thread.wake_tick == 0 {
            return false;
        }
        if thread.state == ThreadState::Blocked && thread.waiting_for == 0 {
            return false;
        }
        if thread.state == ThreadState::Ready && thread.frame == 0 {
            return false;
        }
        if thread.pml4 != 0
            && (!thread.pml4.is_multiple_of(crate::memory::PAGE_SIZE)
                || thread.pid == 0
                || thread.pml4 == paging::kernel_root()
                || !thread.memory.valid())
        {
            return false;
        }
        if thread.pml4 == 0
            && (thread.pid != 0 || thread.parent_pid != 0 || thread.memory != UserMemory::EMPTY)
        {
            return false;
        }
    }
    running == 1
}

fn alive_count() -> u32 {
    let sched = SCHED.lock();
    let mut alive = 0u32;
    for thread in &sched.threads {
        if thread.state != ThreadState::Unused {
            alive += 1;
        }
    }
    alive
}

/// Number of live thread slots, including main, idle, and user processes.
pub fn alive_threads() -> u32 {
    alive_count()
}

/// Number of descendant processes reaped because their parent exited.
pub fn orphan_reaps() -> u64 {
    SCHED.lock().orphans_reaped
}

/// True when the scheduler invariants hold for the current state.
pub fn check_invariants() -> bool {
    let sched = SCHED.lock();
    validate(&sched)
}

/// Initialize the scheduler with the running boot context as the main thread
/// and one heap-backed idle thread.
pub fn init() -> Result<SchedulerInfo, &'static str> {
    {
        let sched = SCHED.lock();
        if sched.initialized {
            return Err("already-initialized");
        }
    }
    let stack_base = alloc_stack()?;
    let stack_top = stack_base
        .checked_add(STACK_SIZE as u64)
        .ok_or("stack-overflow")?;
    let frame = match build_initial_frame(stack_base, stack_top, 0) {
        Ok(frame) => frame,
        Err(reason) => {
            free_stack(stack_base);
            return Err(reason);
        }
    };
    let mut sched = SCHED.lock();
    if sched.initialized {
        drop(sched);
        free_stack(stack_base);
        return Err("already-initialized");
    }
    let mut main = Thread::unused();
    main.state = ThreadState::Running;
    main.generation = 1;
    let mut idle = Thread::unused();
    idle.state = ThreadState::Ready;
    idle.generation = 1;
    idle.entry = Some(idle_entry);
    idle.arg = 0;
    idle.stack_base = stack_base;
    idle.stack_owned = true;
    idle.frame = frame;
    sched.threads[MAIN_SLOT] = main;
    sched.threads[IDLE_SLOT] = idle;
    sched.current = MAIN_SLOT;
    sched.initialized = true;
    sched.preempt_enabled = true;
    Ok(SchedulerInfo {
        max_threads: MAX_THREADS,
        stack_bytes: STACK_SIZE,
        stack_align: STACK_ALIGN,
        yield_vector: YIELD_VECTOR,
        main_slot: MAIN_SLOT,
        idle_slot: IDLE_SLOT,
        idle_stack: stack_base,
        preempt_enabled: sched.preempt_enabled,
    })
}

fn scheduler_initialized() -> bool {
    SCHED.lock().initialized
}

/// Enable or disable timer-driven preemption of running threads.
pub fn set_preempt(enabled: bool) {
    SCHED.lock().preempt_enabled = enabled;
}

fn preemption_enabled() -> bool {
    SCHED.lock().preempt_enabled
}

/// Create a new kernel thread and mark it ready to run.
pub fn spawn(entry: ThreadEntry, arg: usize) -> Result<ThreadId, &'static str> {
    if !scheduler_initialized() {
        return Err("scheduler-not-initialized");
    }
    let stack_base = alloc_stack()?;
    let stack_top = stack_base
        .checked_add(STACK_SIZE as u64)
        .ok_or("stack-overflow")?;
    let frame = match build_initial_frame(stack_base, stack_top, arg) {
        Ok(frame) => frame,
        Err(reason) => {
            free_stack(stack_base);
            return Err(reason);
        }
    };
    let mut sched = SCHED.lock();
    if !sched.initialized {
        drop(sched);
        free_stack(stack_base);
        return Err("scheduler-not-initialized");
    }
    let Some(slot) = sched
        .threads
        .iter()
        .position(|thread| thread.state == ThreadState::Unused)
    else {
        drop(sched);
        free_stack(stack_base);
        return Err("thread-table-full");
    };
    let generation = sched.threads[slot].generation.wrapping_add(1).max(1);
    sched.threads[slot] = Thread {
        state: ThreadState::Ready,
        generation,
        entry: Some(entry),
        arg,
        stack_base,
        stack_owned: true,
        frame,
        wake_tick: 0,
        waiting_for: 0,
        exit_code: 0,
        pending: PendingOp::None,
        pml4: 0,
        pid: 0,
        parent_pid: 0,
        memory: UserMemory::EMPTY,
    };
    sched.spawns += 1;
    Ok(ThreadId::new(slot, generation))
}

/// Create a new user process. It runs in ring 3 on `pml4` (a private user
/// page table hierarchy with the kernel mapped in the upper half) and enters
/// at `entry` with `user_stack` in RSP. One user process is one thread in
/// this phase.
pub fn spawn_user(
    entry: u64,
    user_stack: u64,
    pml4: u64,
    pid: u64,
    parent_pid: u64,
    memory: UserMemory,
) -> Result<ThreadId, &'static str> {
    if !scheduler_initialized() {
        return Err("scheduler-not-initialized");
    }
    if pml4 == 0 || !pml4.is_multiple_of(crate::memory::PAGE_SIZE) || pid == 0 {
        return Err("bad-user-process");
    }
    if !memory.valid() {
        return Err("bad-user-memory");
    }
    if parent_pid == pid {
        return Err("bad-parent-pid");
    }
    if entry == 0 || entry >= paging::USER_TOP || user_stack == 0 || user_stack >= paging::USER_TOP
    {
        return Err("bad-user-address");
    }
    if !user_stack.is_multiple_of(16) {
        return Err("bad-user-stack");
    }
    let stack_base = alloc_stack()?;
    let stack_top = stack_base
        .checked_add(STACK_SIZE as u64)
        .ok_or("stack-overflow")?;
    let frame = match build_initial_user_frame(stack_base, stack_top, entry, user_stack) {
        Ok(frame) => frame,
        Err(reason) => {
            free_stack(stack_base);
            return Err(reason);
        }
    };
    let mut sched = SCHED.lock();
    if !sched.initialized {
        drop(sched);
        free_stack(stack_base);
        return Err("scheduler-not-initialized");
    }
    let Some(slot) = sched
        .threads
        .iter()
        .position(|thread| thread.state == ThreadState::Unused)
    else {
        drop(sched);
        free_stack(stack_base);
        return Err("thread-table-full");
    };
    let generation = sched.threads[slot].generation.wrapping_add(1).max(1);
    sched.threads[slot] = Thread {
        state: ThreadState::Ready,
        generation,
        entry: None,
        arg: 0,
        stack_base,
        stack_owned: true,
        frame,
        wake_tick: 0,
        waiting_for: 0,
        exit_code: 0,
        pending: PendingOp::None,
        pml4,
        pid,
        parent_pid,
        memory,
    };
    sched.spawns += 1;
    Ok(ThreadId::new(slot, generation))
}

fn free_slot_index(id: ThreadId) -> Result<usize, &'static str> {
    let slot = id.slot();
    if slot >= MAX_THREADS {
        return Err("bad-thread");
    }
    if slot == IDLE_SLOT {
        return Err("join-idle");
    }
    if slot == MAIN_SLOT {
        return Err("join-main");
    }
    Ok(slot)
}

fn wake_joiners(sched: &mut Scheduler, exited: usize) {
    let target = ThreadId::new(exited, sched.threads[exited].generation).0;
    for thread in &mut sched.threads {
        if thread.state == ThreadState::Blocked && thread.waiting_for == target {
            thread.state = ThreadState::Ready;
            thread.waiting_for = 0;
        }
    }
}

#[derive(Clone, Copy)]
struct OrphanResources {
    stack_base: u64,
    stack_owned: bool,
    pml4: u64,
}

const NO_ORPHAN: OrphanResources = OrphanResources {
    stack_base: 0,
    stack_owned: false,
    pml4: 0,
};

/// Detach all descendants of the exiting thread `current` while the scheduler
/// lock is held. The caller must release the returned resources after it drops
/// the lock. Orphaned children are reaped instead of being left with no
/// parent that can wait for them.
fn detach_orphans(
    sched: &mut Scheduler,
    current: usize,
) -> ([OrphanResources; MAX_THREADS], usize) {
    let mut resources = [NO_ORPHAN; MAX_THREADS];
    let mut count = 0usize;
    let parent_pid = sched.threads[current].pid;
    if parent_pid == 0 {
        return (resources, count);
    }
    let mut parents = [0u64; MAX_THREADS + 1];
    let mut parent_count = 1usize;
    parents[0] = parent_pid;
    let mut cursor = 0usize;
    while cursor < parent_count {
        let target = parents[cursor];
        cursor += 1;
        for slot in 0..MAX_THREADS {
            if slot == current {
                continue;
            }
            let thread = sched.threads[slot];
            if thread.state == ThreadState::Unused
                || thread.pml4 == 0
                || thread.parent_pid != target
            {
                continue;
            }
            if parent_count < MAX_THREADS + 1 {
                parents[parent_count] = thread.pid;
                parent_count += 1;
            }
            wake_joiners(sched, slot);
            sched.threads[slot] = Thread::unused();
            sched.threads[slot].generation = thread.generation;
            resources[count] = OrphanResources {
                stack_base: thread.stack_base,
                stack_owned: thread.stack_owned,
                pml4: thread.pml4,
            };
            count += 1;
            sched.orphans_reaped += 1;
        }
    }
    (resources, count)
}

fn release_orphans(resources: [OrphanResources; MAX_THREADS], count: usize) {
    for item in resources.iter().take(count) {
        if item.stack_owned {
            free_stack(item.stack_base);
        }
        if item.pml4 != 0 {
            // SAFETY: The orphaned user thread is not current and its slot is
            // already unused, so its page tables are not active.
            let _ = paging::destroy_user_tables(item.pml4);
        }
    }
}

/// Wait for `id` to exit, return its exit code, and release its slot and
/// stack. The caller blocks instead of spinning while the target runs.
pub fn join(id: ThreadId) -> Result<usize, &'static str> {
    let slot = free_slot_index(id)?;
    loop {
        let mut sched = SCHED.lock();
        let current = sched.current;
        if slot == current {
            return Err("join-self");
        }
        if sched.threads[slot].state == ThreadState::Unused
            || sched.threads[slot].generation != id.generation()
        {
            return Err("no-such-thread");
        }
        if sched.threads[slot].state == ThreadState::Exited {
            let code = sched.threads[slot].exit_code;
            let stack_base = sched.threads[slot].stack_base;
            let stack_owned = sched.threads[slot].stack_owned;
            let pml4 = sched.threads[slot].pml4;
            sched.threads[slot] = Thread::unused();
            sched.threads[slot].generation = id.generation();
            sched.joins += 1;
            drop(sched);
            if stack_owned {
                free_stack(stack_base);
            }
            if pml4 != 0 {
                // SAFETY: The exited user thread was switched away before
                // join reaped it, so its page tables are not active.
                let _ = paging::destroy_user_tables(pml4);
            }
            return Ok(code);
        }
        if sched.threads[current].state != ThreadState::Running {
            return Err("join-not-running");
        }
        sched.threads[current].pending = PendingOp::Join(id);
        drop(sched);
        yield_interrupt();
    }
}

/// Block the current thread for at least `ticks` timer ticks (100 Hz).
pub fn sleep(ticks: u64) -> Result<(), &'static str> {
    if ticks == 0 {
        return Err("zero-sleep");
    }
    {
        let mut sched = SCHED.lock();
        if !sched.initialized {
            return Err("scheduler-not-initialized");
        }
        let current = sched.current;
        if current == IDLE_SLOT {
            return Err("idle-sleep");
        }
        if sched.threads[current].state != ThreadState::Running {
            return Err("sleep-not-running");
        }
        sched.threads[current].pending = PendingOp::Sleep(ticks);
    }
    yield_interrupt();
    Ok(())
}

/// End the current thread with an exit code. Does not return.
pub fn exit(code: usize) -> ! {
    let (resources, orphans) = {
        let mut sched = SCHED.lock();
        let current = sched.current;
        sched.threads[current].state = ThreadState::Exited;
        sched.threads[current].exit_code = code;
        sched.threads[current].pending = PendingOp::None;
        sched.threads[current].wake_tick = 0;
        sched.exits += 1;
        wake_joiners(&mut sched, current);
        detach_orphans(&mut sched, current)
    };
    release_orphans(resources, orphans);
    yield_interrupt();
    loop {
        yield_interrupt();
    }
}

fn yield_interrupt() {
    // SAFETY: Vector 48 is installed in the IDT and points to a ring-0
    // interrupt gate that saves all general-purpose registers. The handler
    // may switch to another thread before the interrupt returns here. The
    // interrupt frame is removed by `iretq`, so the stack pointer is
    // unchanged when this thread runs again.
    unsafe {
        asm!("int 48");
    }
}

/// Give up the CPU to the next ready thread.
pub fn yield_now() {
    yield_interrupt();
}

fn current_id() -> ThreadId {
    let sched = SCHED.lock();
    let current = sched.current;
    ThreadId::new(current, sched.threads[current].generation)
}

/// Pick the next ready thread after `after` in round-robin order. Normal
/// threads are preferred over the idle thread, and the idle thread is only
/// returned when it is ready and the caller is not already the idle thread.
fn pick_next(sched: &Scheduler, after: usize) -> Option<usize> {
    let mut idle_ready = false;
    for offset in 1..=MAX_THREADS {
        let index = (after + offset) % MAX_THREADS;
        if sched.threads[index].state == ThreadState::Ready {
            if index == IDLE_SLOT {
                idle_ready = true;
            } else {
                return Some(index);
            }
        }
    }
    if idle_ready && after != IDLE_SLOT {
        Some(IDLE_SLOT)
    } else {
        None
    }
}

fn wake_sleepers(sched: &mut Scheduler, now: u64) {
    let mut woken = 0u64;
    for thread in &mut sched.threads {
        if thread.state == ThreadState::Sleeping && now >= thread.wake_tick {
            thread.state = ThreadState::Ready;
            thread.wake_tick = 0;
            woken += 1;
        }
    }
    sched.wakes += woken;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SwitchKind {
    Preempt,
    Yield,
    Block,
}

fn finish_switch(sched: &mut Scheduler, next: usize) -> *mut TrapFrame {
    sched.switches += 1;
    sched.threads[next].state = ThreadState::Running;
    sched.current = next;
    let thread = &sched.threads[next];
    let root = if thread.pml4 != 0 {
        thread.pml4
    } else {
        paging::kernel_root()
    };
    if root != 0 {
        let _ = paging::switch_cr3(root);
    }
    let stack_top = if thread.stack_owned {
        thread.stack_base + STACK_SIZE as u64
    } else {
        0
    };
    interrupts::set_kernel_stack(stack_top);
    thread.frame as *mut TrapFrame
}

/// Save `frame` for the current thread, switch to the next ready thread when
/// one exists, and return the frame to resume. A running thread marked for
/// preemption or yield keeps running when no other thread is ready.
fn switch_from(
    sched: &mut Scheduler,
    current: usize,
    frame: *mut TrapFrame,
    kind: SwitchKind,
) -> *mut TrapFrame {
    check_stack_guard(sched, current);
    let state = sched.threads[current].state;
    if kind == SwitchKind::Preempt || kind == SwitchKind::Yield {
        sched.threads[current].state = ThreadState::Ready;
        sched.threads[current].frame = frame as u64;
        match pick_next(sched, current) {
            Some(next) if next != current => {
                if kind == SwitchKind::Preempt {
                    sched.preempts += 1;
                } else {
                    sched.yields += 1;
                }
                finish_switch(sched, next)
            }
            _ => {
                sched.threads[current].state = ThreadState::Running;
                sched.threads[current].frame = 0;
                frame
            }
        }
    } else {
        sched.threads[current].frame = frame as u64;
        match pick_next(sched, current) {
            Some(next) if next != current => {
                if state == ThreadState::Sleeping || state == ThreadState::Blocked {
                    sched.blocks += 1;
                }
                finish_switch(sched, next)
            }
            _ => frame,
        }
    }
}

/// Timer interrupt hook. Wakes sleeping threads, then preempts the running
/// thread when preemption is enabled and another thread is ready. Returns the
/// stack frame to resume.
pub fn on_timer(frame: *mut TrapFrame) -> *mut TrapFrame {
    let now = timer::ticks();
    let mut sched = SCHED.lock();
    if !sched.initialized {
        return frame;
    }
    wake_sleepers(&mut sched, now);
    let current = sched.current;
    let state = sched.threads[current].state;
    if state == ThreadState::Running && !sched.preempt_enabled {
        return frame;
    }
    let kind = if state == ThreadState::Running {
        SwitchKind::Preempt
    } else {
        // The current thread is sleeping, blocked, or exiting: switch away.
        SwitchKind::Block
    };
    let next_frame = switch_from(&mut sched, current, frame, kind);
    drop(sched);
    next_frame
}

/// Exit the current thread from an interrupt or system call handler and
/// switch to the next ready thread. Returns the frame to resume. Used by the
/// ring-3 exit system call and by user fault handling.
pub fn exit_from_handler(frame: *mut TrapFrame, code: usize) -> *mut TrapFrame {
    let mut sched = SCHED.lock();
    if !sched.initialized || sched.current >= MAX_THREADS {
        return frame;
    }
    let current = sched.current;
    let mut resources = [NO_ORPHAN; MAX_THREADS];
    let mut orphans = 0usize;
    if sched.threads[current].state == ThreadState::Running {
        sched.threads[current].state = ThreadState::Exited;
        sched.threads[current].exit_code = code;
        sched.threads[current].pending = PendingOp::None;
        sched.threads[current].wake_tick = 0;
        sched.exits += 1;
        wake_joiners(&mut sched, current);
        (resources, orphans) = detach_orphans(&mut sched, current);
    }
    let next_frame = switch_from(&mut sched, current, frame, SwitchKind::Block);
    drop(sched);
    release_orphans(resources, orphans);
    next_frame
}

/// Block the current user thread from its system call handler until at
/// least `ticks` timer ticks pass, then return the frame to resume.
pub fn user_sleep(frame: *mut TrapFrame, ticks: u64) -> Result<*mut TrapFrame, &'static str> {
    if ticks == 0 {
        return Err("zero-sleep");
    }
    {
        let mut sched = SCHED.lock();
        if !sched.initialized {
            return Err("scheduler-not-initialized");
        }
        let current = sched.current;
        if sched.threads[current].pml4 == 0 {
            return Err("not-user-thread");
        }
        if sched.threads[current].state != ThreadState::Running {
            return Err("sleep-not-running");
        }
        sched.threads[current].pending = PendingOp::Sleep(ticks);
    }
    Ok(on_yield(frame))
}

/// Page table root and process ID of the current thread when it is a user
/// process.
pub fn current_user() -> Option<(u64, u64)> {
    let sched = SCHED.lock();
    if !sched.initialized || sched.current >= MAX_THREADS {
        return None;
    }
    let thread = &sched.threads[sched.current];
    if thread.pml4 == 0 {
        None
    } else {
        Some((thread.pml4, thread.pid))
    }
}

/// Parent process ID of the current ring-3 process, if it has one.
pub fn current_user_parent_pid() -> Option<u64> {
    let sched = SCHED.lock();
    if !sched.initialized || sched.current >= MAX_THREADS {
        return None;
    }
    let thread = &sched.threads[sched.current];
    if thread.pml4 == 0 {
        None
    } else {
        Some(thread.parent_pid)
    }
}

/// Memory layout of the current ring-3 process.
pub fn current_user_memory() -> Option<UserMemory> {
    let sched = SCHED.lock();
    if !sched.initialized || sched.current >= MAX_THREADS {
        return None;
    }
    let thread = &sched.threads[sched.current];
    if thread.pml4 == 0 {
        None
    } else {
        Some(thread.memory)
    }
}

/// Save a new memory layout for the running user process.
pub fn update_current_memory(memory: UserMemory) -> Result<(), &'static str> {
    if !memory.valid() {
        return Err("bad-user-memory");
    }
    let mut sched = SCHED.lock();
    if !sched.initialized || sched.current >= MAX_THREADS {
        return Err("scheduler-not-initialized");
    }
    let current = sched.current;
    if sched.threads[current].pml4 == 0 {
        return Err("not-user-thread");
    }
    sched.threads[current].memory = memory;
    Ok(())
}

/// Find a live or exited child process by PID and verify its parent.
pub fn find_user_child(parent_pid: u64, child_pid: u64) -> Result<ThreadId, &'static str> {
    if parent_pid == 0 || child_pid == 0 {
        return Err("no-such-child");
    }
    let sched = SCHED.lock();
    if !sched.initialized {
        return Err("scheduler-not-initialized");
    }
    for (slot, thread) in sched.threads.iter().enumerate() {
        if thread.state != ThreadState::Unused
            && thread.pml4 != 0
            && thread.pid == child_pid
            && thread.parent_pid == parent_pid
            && thread.generation != 0
            && slot != sched.current
        {
            return Ok(ThreadId::new(slot, thread.generation));
        }
    }
    Err("no-such-child")
}

/// True when the identified thread has exited and is waiting to be reaped.
pub fn thread_exited(id: ThreadId) -> bool {
    let slot = id.slot();
    if slot >= MAX_THREADS {
        return false;
    }
    let sched = SCHED.lock();
    let thread = &sched.threads[slot];
    thread.state == ThreadState::Exited && thread.generation == id.generation()
}

/// Replace the current user process image with a fresh address space and
/// memory layout. The caller owns the old root frame afterwards and must free
/// it after this function returns. Returns the old PML4 physical address.
pub fn replace_current_user(pml4: u64, memory: UserMemory) -> Result<u64, &'static str> {
    if pml4 == 0 || !pml4.is_multiple_of(crate::memory::PAGE_SIZE) || pml4 == paging::kernel_root()
    {
        return Err("bad-user-process");
    }
    if !memory.valid() {
        return Err("bad-user-memory");
    }
    let mut sched = SCHED.lock();
    if !sched.initialized || sched.current >= MAX_THREADS {
        return Err("scheduler-not-initialized");
    }
    let current = sched.current;
    let old_root = sched.threads[current].pml4;
    if old_root == 0 {
        return Err("not-user-thread");
    }
    if old_root == pml4 {
        return Err("same-user-root");
    }
    paging::switch_cr3(pml4)?;
    sched.threads[current].pml4 = pml4;
    sched.threads[current].memory = memory;
    Ok(old_root)
}

/// Software interrupt hook (vector 48). Applies a pending sleep or join
/// request, or yields a running thread, then returns the frame to resume.
pub fn on_yield(frame: *mut TrapFrame) -> *mut TrapFrame {
    let mut sched = SCHED.lock();
    if !sched.initialized {
        return frame;
    }
    let current = sched.current;
    let pending = sched.threads[current].pending;
    sched.threads[current].pending = PendingOp::None;
    if sched.threads[current].state == ThreadState::Running {
        match pending {
            PendingOp::Sleep(ticks) => {
                let now = timer::ticks();
                sched.threads[current].state = ThreadState::Sleeping;
                sched.threads[current].wake_tick = now.saturating_add(ticks.max(1));
                sched.sleeps += 1;
            }
            PendingOp::Join(id) => {
                let slot = id.slot();
                let slot_valid = slot < MAX_THREADS && slot != IDLE_SLOT && slot != MAIN_SLOT;
                let target_live = slot_valid
                    && sched.threads[slot].state != ThreadState::Unused
                    && sched.threads[slot].state != ThreadState::Exited
                    && sched.threads[slot].generation == id.generation();
                if target_live && slot != current {
                    sched.threads[current].state = ThreadState::Blocked;
                    sched.threads[current].waiting_for = id.0;
                } else {
                    // The target exited before the join interrupt ran. Do not
                    // block; the join loop reaps it or reports the error.
                    return frame;
                }
            }
            PendingOp::None => {}
        }
    }
    let kind = if sched.threads[current].state == ThreadState::Running {
        SwitchKind::Yield
    } else {
        SwitchKind::Block
    };
    let next_frame = switch_from(&mut sched, current, frame, kind);
    drop(sched);
    next_frame
}

// ---------------------------------------------------------------------------
// Self-tests
// ---------------------------------------------------------------------------

/// Results of the thread lifecycle, sleep, capacity, and reuse tests.
pub struct SchedulerTestResult {
    pub ok: bool,
    pub initialized: bool,
    pub max_threads: usize,
    pub stack_bytes: usize,
    pub created: u64,
    pub exited: u64,
    pub joined: u64,
    pub yields: u64,
    pub blocks: u64,
    pub switches: u64,
    pub sleeps: u64,
    pub wakes: u64,
    pub round_robin: bool,
    pub args: bool,
    pub exit_codes: bool,
    pub join_blocked: bool,
    pub join_errors: bool,
    pub sleep_delta: u64,
    pub sleep_wake: bool,
    pub idle_ran: bool,
    pub capacity: u32,
    pub capacity_full: bool,
    pub slots_reused: bool,
    pub stacks_aligned: bool,
    pub guards: bool,
    pub guard_probe: bool,
    pub guard_checks: u64,
    pub reap: bool,
    pub heap_live_before: u64,
    pub heap_live_after: u64,
    pub alive: u32,
    pub preempts: u64,
    pub invariants: bool,
}

struct SequenceLog {
    bytes: [u8; 32],
    len: usize,
}

static RR_LOG: SpinLock<SequenceLog> = SpinLock::new(SequenceLog {
    bytes: [0; 32],
    len: 0,
});

static SLEEP_START: AtomicU64 = AtomicU64::new(0);
static SLEEP_END: AtomicU64 = AtomicU64::new(0);

static PREEMPT_P_TICKS: AtomicU64 = AtomicU64::new(0);
static PREEMPT_Q_TICKS: AtomicU64 = AtomicU64::new(0);
static PREEMPT_P_SPINS: AtomicU64 = AtomicU64::new(0);
static PREEMPT_Q_SPINS: AtomicU64 = AtomicU64::new(0);
static SELF_JOIN_ID: AtomicU32 = AtomicU32::new(0);

fn round_robin_worker(arg: usize) -> usize {
    let tag = b'A' + (arg & 0xff) as u8;
    for round in 0..=ROUND_ROBIN_YIELDS {
        {
            let mut log = RR_LOG.lock();
            let len = log.len;
            if len < log.bytes.len() {
                log.bytes[len] = tag;
                log.len = len + 1;
            }
        }
        if round < ROUND_ROBIN_YIELDS {
            yield_now();
        }
    }
    ROUND_ROBIN_CODE_BASE + arg
}

fn sleep_worker(arg: usize) -> usize {
    let start = timer::ticks();
    SLEEP_START.store(start, Ordering::SeqCst);
    let slept = sleep(SLEEP_TEST_TICKS + arg as u64);
    let end = timer::ticks();
    SLEEP_END.store(end, Ordering::SeqCst);
    if slept.is_ok() {
        SLEEP_EXIT_CODE
    } else {
        0
    }
}

fn capacity_worker(arg: usize) -> usize {
    if sleep(CAPACITY_SLEEP_TICKS).is_ok() {
        CAPACITY_CODE_BASE + arg
    } else {
        0
    }
}

fn reuse_worker(arg: usize) -> usize {
    arg
}

fn self_join_worker(arg: usize) -> usize {
    let id = ThreadId(SELF_JOIN_ID.load(Ordering::SeqCst));
    if join(id).err() == Some("join-self") {
        arg
    } else {
        0
    }
}

fn preempt_worker(arg: usize) -> usize {
    let start = timer::ticks();
    loop {
        if arg == 0 {
            PREEMPT_P_SPINS.fetch_add(1, Ordering::Relaxed);
        } else {
            PREEMPT_Q_SPINS.fetch_add(1, Ordering::Relaxed);
        }
        if timer::ticks().wrapping_sub(start) >= PREEMPT_TARGET_TICKS {
            break;
        }
        core::hint::spin_loop();
    }
    let elapsed = timer::ticks().wrapping_sub(start);
    if arg == 0 {
        PREEMPT_P_TICKS.store(elapsed, Ordering::SeqCst);
    } else {
        PREEMPT_Q_TICKS.store(elapsed, Ordering::SeqCst);
    }
    PREEMPT_EXIT_CODE
}

fn round_robin_test(result: &mut SchedulerTestResult) -> bool {
    {
        let mut log = RR_LOG.lock();
        log.bytes = [0; 32];
        log.len = 0;
    }
    let mut ids = [ThreadId::new(0, 0); ROUND_ROBIN_WORKERS];
    for (index, slot) in ids.iter_mut().enumerate() {
        match spawn(round_robin_worker, index) {
            Ok(id) => *slot = id,
            Err(_) => return false,
        }
    }
    let mut stacks_ok = true;
    let mut bases = [0u64; ROUND_ROBIN_WORKERS];
    for (index, id) in ids.iter().enumerate() {
        let sched = SCHED.lock();
        let slot = id.slot();
        if slot >= MAX_THREADS || slot == MAIN_SLOT || slot == IDLE_SLOT {
            stacks_ok = false;
            continue;
        }
        let thread = &sched.threads[slot];
        if thread.generation != id.generation()
            || !thread.stack_owned
            || thread.state != ThreadState::Ready
        {
            stacks_ok = false;
        }
        let base = thread.stack_base;
        if base == 0 || !base.is_multiple_of(STACK_ALIGN as u64) {
            stacks_ok = false;
        }
        let frame = thread.frame;
        if frame == 0
            || frame < base + (STACK_GUARD_WORDS * 8) as u64
            || frame > base + STACK_SIZE as u64 - size_of::<TrapFrame>() as u64
            || !frame.is_multiple_of(8)
        {
            stacks_ok = false;
        }
        bases[index] = base;
    }
    for index in 0..ROUND_ROBIN_WORKERS {
        for other in (index + 1)..ROUND_ROBIN_WORKERS {
            if bases[index] == 0 || bases[index] == bases[other] {
                stacks_ok = false;
            }
        }
    }
    result.stacks_aligned = stacks_ok;
    let blocks_before = snapshot().blocks;
    let mut codes_ok = true;
    for (index, id) in ids.iter().enumerate() {
        match join(*id) {
            Ok(code) => {
                if code != ROUND_ROBIN_CODE_BASE + index {
                    codes_ok = false;
                }
            }
            Err(_) => codes_ok = false,
        }
    }
    let blocks_after = snapshot().blocks;
    result.join_blocked = blocks_after > blocks_before;
    result.exit_codes = codes_ok;
    let log = RR_LOG.lock();
    result.round_robin = log.len == ROUND_ROBIN_WORKERS * (ROUND_ROBIN_YIELDS as usize + 1)
        && &log.bytes[..9] == b"ABCABCABC";
    result.args = codes_ok && result.round_robin;
    codes_ok && result.round_robin && result.stacks_aligned
}

fn sleep_test(result: &mut SchedulerTestResult) -> bool {
    let idle_before = IDLE_ITERATIONS.load(Ordering::Relaxed);
    let stats_before = snapshot();
    SLEEP_START.store(0, Ordering::SeqCst);
    SLEEP_END.store(0, Ordering::SeqCst);
    let Ok(id) = spawn(sleep_worker, 0) else {
        return false;
    };
    let blocks_before = snapshot().blocks;
    let joined = join(id);
    let blocks_after = snapshot().blocks;
    let stats_after = snapshot();
    let idle_after = IDLE_ITERATIONS.load(Ordering::Relaxed);
    let start = SLEEP_START.load(Ordering::SeqCst);
    let end = SLEEP_END.load(Ordering::SeqCst);
    let delta = end.saturating_sub(start);
    result.sleep_delta = delta;
    let code_ok = matches!(joined, Ok(SLEEP_EXIT_CODE));
    let timing_ok = start > 0 && (SLEEP_TEST_TICKS..=MAX_SLEEP_DELTA).contains(&delta);
    let counters_ok = stats_after.sleeps - stats_before.sleeps == 1
        && stats_after.wakes - stats_before.wakes >= 1;
    result.sleep_wake = code_ok && timing_ok && counters_ok;
    result.idle_ran = idle_after > idle_before;
    result.sleep_wake && result.idle_ran && blocks_after > blocks_before
}

fn guard_probe_test() -> bool {
    let Ok(base) = alloc_stack() else {
        return false;
    };
    let Some(top) = base.checked_add(STACK_SIZE as u64) else {
        free_stack(base);
        return false;
    };
    let built = build_initial_frame(base, top, 0).is_ok();
    let intact_before = guard_words_intact(base);
    let pointer = base as *mut u64;
    // SAFETY: The test stack is live and its guard words are inside it.
    unsafe {
        ptr::write_volatile(pointer.add(STACK_GUARD_WORDS - 1), STACK_GUARD_VALUE ^ 1);
    }
    let detected = !guard_words_intact(base);
    // SAFETY: Same live test stack; restore the guard word before freeing.
    unsafe {
        ptr::write_volatile(pointer.add(STACK_GUARD_WORDS - 1), STACK_GUARD_VALUE);
    }
    let restored = guard_words_intact(base);
    free_stack(base);
    built && intact_before && detected && restored
}

fn reuse_test() -> (bool, bool) {
    let Ok(first) = spawn(reuse_worker, REUSE_CODE_FIRST) else {
        return (false, false);
    };
    let first_slot = first.slot();
    let Ok(first_code) = join(first) else {
        return (false, false);
    };
    let Ok(second) = spawn(reuse_worker, REUSE_CODE_SECOND) else {
        return (false, false);
    };
    let second_slot = second.slot();
    let stale_rejected = join(first).err() == Some("no-such-thread");
    let Ok(second_code) = join(second) else {
        return (false, false);
    };
    let double_rejected = join(second).err() == Some("no-such-thread");
    let reuse_ok = first_code == REUSE_CODE_FIRST
        && second_code == REUSE_CODE_SECOND
        && first_slot == second_slot
        && first_slot != MAIN_SLOT
        && first_slot != IDLE_SLOT
        && first != second;
    (reuse_ok, stale_rejected && double_rejected)
}

fn self_join_test() -> bool {
    SELF_JOIN_ID.store(0, Ordering::SeqCst);
    let Ok(id) = spawn(self_join_worker, SELF_JOIN_CODE) else {
        return false;
    };
    SELF_JOIN_ID.store(id.0, Ordering::SeqCst);
    matches!(join(id), Ok(SELF_JOIN_CODE))
}

fn join_error_test() -> bool {
    let current = current_id();
    sleep(0).err() == Some("zero-sleep")
        && join(current).err() == Some("join-main")
        && join(ThreadId::new(IDLE_SLOT, 1)).err() == Some("join-idle")
        && join(ThreadId::new(15, 99)).err() == Some("no-such-thread")
        && join(ThreadId::new(MAX_THREADS, 1)).err() == Some("bad-thread")
}

fn capacity_test(result: &mut SchedulerTestResult) -> bool {
    let mut ids = [ThreadId::new(0, 0); MAX_THREADS];
    let mut count = 0usize;
    let mut full_error = false;
    for index in 0..MAX_THREADS {
        match spawn(capacity_worker, index) {
            Ok(id) => {
                ids[count] = id;
                count += 1;
            }
            Err("thread-table-full") => {
                full_error = true;
                break;
            }
            Err(_) => return false,
        }
    }
    result.capacity = count as u32;
    result.capacity_full = full_error && count == MAX_THREADS - 2;
    let mut codes_ok = true;
    for (index, id) in ids.iter().take(count).enumerate() {
        match join(*id) {
            Ok(code) => {
                if code != CAPACITY_CODE_BASE + index {
                    codes_ok = false;
                }
            }
            Err(_) => codes_ok = false,
        }
    }
    let (reuse_ok, reuse_errors_ok) = reuse_test();
    result.slots_reused = reuse_ok;
    result.join_errors = join_error_test() && reuse_errors_ok && self_join_test();
    codes_ok && result.capacity_full && reuse_ok && result.join_errors
}

/// Exercise thread creation, yield round-robin order, arguments, exit codes,
/// blocking join, error rejection, sleep and wake, the idle thread, the full
/// thread table, guard words, slot reuse, and stack reclamation. Timer
/// preemption is disabled so the round-robin log is deterministic.
pub fn run_scheduler_tests() -> SchedulerTestResult {
    set_preempt(false);
    let before = snapshot();
    let heap_before = heap::stats().live_bytes;
    let initialized = scheduler_initialized();
    let mut result = SchedulerTestResult {
        ok: false,
        initialized,
        max_threads: MAX_THREADS,
        stack_bytes: STACK_SIZE,
        created: 0,
        exited: 0,
        joined: 0,
        yields: 0,
        blocks: 0,
        switches: 0,
        sleeps: 0,
        wakes: 0,
        round_robin: false,
        args: false,
        exit_codes: false,
        join_blocked: false,
        join_errors: false,
        sleep_delta: 0,
        sleep_wake: false,
        idle_ran: false,
        capacity: 0,
        capacity_full: false,
        slots_reused: false,
        stacks_aligned: false,
        guards: false,
        guard_probe: false,
        guard_checks: 0,
        reap: false,
        heap_live_before: heap_before,
        heap_live_after: heap_before,
        alive: 0,
        preempts: 0,
        invariants: false,
    };
    if !initialized {
        return result;
    }
    result.guard_probe = guard_probe_test();
    let round_robin_ok = round_robin_test(&mut result);
    let sleep_ok = sleep_test(&mut result);
    let capacity_ok = capacity_test(&mut result);
    let after = snapshot();
    let heap_after = heap::stats().live_bytes;
    result.created = after.spawns - before.spawns;
    result.exited = after.exits - before.exits;
    result.joined = after.joins - before.joins;
    result.yields = after.yields - before.yields;
    result.blocks = after.blocks - before.blocks;
    result.switches = after.switches - before.switches;
    result.sleeps = after.sleeps - before.sleeps;
    result.wakes = after.wakes - before.wakes;
    result.preempts = after.preempts - before.preempts;
    result.guard_checks = after.guard_checks - before.guard_checks;
    result.heap_live_after = heap_after;
    result.reap = heap_after == heap_before;
    result.alive = alive_count();
    result.invariants = {
        let sched = SCHED.lock();
        validate(&sched)
    };
    result.guards =
        result.invariants && result.guard_checks > 0 && after.guard_errors == before.guard_errors;
    result.ok = round_robin_ok
        && sleep_ok
        && capacity_ok
        && result.round_robin
        && result.args
        && result.exit_codes
        && result.join_blocked
        && result.join_errors
        && result.sleep_delta >= SLEEP_TEST_TICKS
        && result.sleep_delta <= MAX_SLEEP_DELTA
        && result.sleep_wake
        && result.idle_ran
        && result.capacity == (MAX_THREADS - 2) as u32
        && result.capacity_full
        && result.slots_reused
        && result.stacks_aligned
        && result.guards
        && result.guard_probe
        && result.reap
        && result.alive == 2
        && result.preempts == 0
        && result.invariants
        && result.created == 21
        && result.exited == 21
        && result.joined == 21
        && result.sleeps == 15
        && result.wakes >= result.sleeps;
    result
}

/// Results of the timer preemption test.
pub struct PreemptTestResult {
    pub ok: bool,
    pub workers: u32,
    pub target_ticks: u64,
    pub p_code: usize,
    pub q_code: usize,
    pub p_ticks: u64,
    pub q_ticks: u64,
    pub both_ran: bool,
    pub preempts: u64,
    pub yields: u64,
    pub switches: u64,
    pub ticks_before: u64,
    pub ticks_after: u64,
    pub idle_before: u64,
    pub idle_after: u64,
    pub idle_quiet: bool,
    pub preempt_enabled: bool,
}

/// Run two CPU-bound workers with timer preemption enabled. Neither worker
/// yields, so time slices must come from the timer interrupt. The idle thread
/// must not run while a worker is ready.
pub fn run_preempt_test() -> PreemptTestResult {
    set_preempt(true);
    PREEMPT_P_TICKS.store(0, Ordering::SeqCst);
    PREEMPT_Q_TICKS.store(0, Ordering::SeqCst);
    PREEMPT_P_SPINS.store(0, Ordering::Relaxed);
    PREEMPT_Q_SPINS.store(0, Ordering::Relaxed);
    let before = snapshot();
    let ticks_before = timer::ticks();
    let idle_before = IDLE_ITERATIONS.load(Ordering::Relaxed);
    let mut result = PreemptTestResult {
        ok: false,
        workers: 2,
        target_ticks: PREEMPT_TARGET_TICKS,
        p_code: 0,
        q_code: 0,
        p_ticks: 0,
        q_ticks: 0,
        both_ran: false,
        preempts: 0,
        yields: 0,
        switches: 0,
        ticks_before,
        ticks_after: ticks_before,
        idle_before,
        idle_after: idle_before,
        idle_quiet: false,
        preempt_enabled: false,
    };
    let Ok(p) = spawn(preempt_worker, 0) else {
        return result;
    };
    let Ok(q) = spawn(preempt_worker, 1) else {
        let _ = join(p);
        return result;
    };
    let p_code = join(p).unwrap_or(0);
    let q_code = join(q).unwrap_or(0);
    let after = snapshot();
    let ticks_after = timer::ticks();
    let idle_after = IDLE_ITERATIONS.load(Ordering::Relaxed);
    let p_ticks = PREEMPT_P_TICKS.load(Ordering::SeqCst);
    let q_ticks = PREEMPT_Q_TICKS.load(Ordering::SeqCst);
    let p_spins = PREEMPT_P_SPINS.load(Ordering::Relaxed);
    let q_spins = PREEMPT_Q_SPINS.load(Ordering::Relaxed);
    result.p_code = p_code;
    result.q_code = q_code;
    result.p_ticks = p_ticks;
    result.q_ticks = q_ticks;
    result.both_ran = p_spins > 0
        && q_spins > 0
        && p_ticks >= PREEMPT_TARGET_TICKS
        && q_ticks >= PREEMPT_TARGET_TICKS;
    result.preempts = after.preempts - before.preempts;
    result.yields = after.yields - before.yields;
    result.switches = after.switches - before.switches;
    result.ticks_after = ticks_after;
    result.idle_after = idle_after;
    result.idle_quiet = idle_after == idle_before;
    result.preempt_enabled = preemption_enabled();
    result.ok = p_code == PREEMPT_EXIT_CODE
        && q_code == PREEMPT_EXIT_CODE
        && result.both_ran
        && result.preempts >= MIN_PREEMPTIONS
        && result.yields == 0
        && result.switches >= result.preempts
        && ticks_after > ticks_before
        && result.idle_quiet
        && result.preempt_enabled;
    result
}
