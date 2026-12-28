//! Kernel synchronization primitives: an interrupt-safe spin lock, an
//! init-once cell, and a fixed-capacity ring buffer.
//!
//! `SpinLock` saves RFLAGS and clears IF before it acquires the lock, then
//! restores the previous interrupt state on unlock. That stops a timer
//! interrupt from deadlocking the kernel if the handler or a nested path
//! tries to take the same lock on the same CPU.

use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::mem::MaybeUninit;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::interrupts;
use crate::timer;

const INTERRUPT_FLAG: u64 = 1 << 9;

fn save_and_disable_interrupts() -> u64 {
    let flags: u64;
    // SAFETY: PUSHFQ captures RFLAGS, POP moves it into a register, and CLI
    // masks maskable interrupts. The stack stays balanced; the saved IF bit
    // is restored by `restore_interrupts`.
    unsafe {
        core::arch::asm!(
            "pushfq",
            "pop {}",
            "cli",
            out(reg) flags,
            options(nostack, preserves_flags)
        );
    }
    flags
}

fn restore_interrupts(flags: u64) {
    if flags & INTERRUPT_FLAG != 0 {
        // SAFETY: The saved RFLAGS had IF set, so STI restores the interrupt
        // state that existed before the lock was taken.
        unsafe {
            core::arch::asm!("sti", options(nomem, nostack, preserves_flags));
        }
    }
}

/// Test-and-set spin lock with interrupt masking.
pub struct SpinLock<T> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: The lock gives exclusive access to `value`; `T: Send` is enough to
// move the protected value between contexts through the lock.
unsafe impl<T: Send> Send for SpinLock<T> {}
// SAFETY: Access to `value` is serialized by the lock and released with
// Release ordering, so shared references are safe for `T: Send`.
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    /// Create a new unlocked spin lock holding `value`.
    pub const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    /// Acquire the lock, masking maskable interrupts until the guard drops.
    pub fn lock(&self) -> SpinLockGuard<'_, T> {
        let flags = save_and_disable_interrupts();
        loop {
            if self
                .locked
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return SpinLockGuard { lock: self, flags };
            }
            while self.locked.load(Ordering::Relaxed) {
                spin_loop();
            }
        }
    }

    /// Try to acquire the lock without spinning. On failure the previous
    /// interrupt state is restored and `None` is returned.
    pub fn try_lock(&self) -> Option<SpinLockGuard<'_, T>> {
        let flags = save_and_disable_interrupts();
        if self
            .locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            Some(SpinLockGuard { lock: self, flags })
        } else {
            restore_interrupts(flags);
            None
        }
    }

    /// True while the lock is held.
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }
}

/// RAII guard returned by `SpinLock::lock` and `SpinLock::try_lock`.
pub struct SpinLockGuard<'a, T> {
    lock: &'a SpinLock<T>,
    flags: u64,
}

impl<T> Deref for SpinLockGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: The guard proves this context holds the lock, so no other
        // context can access the value mutably.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for SpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: The guard proves exclusive access; `&mut self` prevents
        // other guards to the same lock from coexisting in this context.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for SpinLockGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
        restore_interrupts(self.flags);
    }
}

const INIT_UNINIT: u32 = 0;
const INIT_READY: u32 = 1;

/// Thread-safe cell that runs an initializer at most once.
///
/// The initializer runs while the internal lock is held. It must not call
/// back into the same cell, or that path deadlocks.
pub struct InitOnce<T> {
    state: AtomicU32,
    lock: SpinLock<()>,
    value: UnsafeCell<MaybeUninit<T>>,
}

// SAFETY: The state flag is set with Release ordering after the value is
// written under the lock, and readers accept the value with Acquire ordering.
unsafe impl<T: Send + Sync> Sync for InitOnce<T> {}
// SAFETY: Moving the cell moves the contained value; `T: Send` covers that.
unsafe impl<T: Send> Send for InitOnce<T> {}

impl<T> InitOnce<T> {
    /// Create an uninitialized cell.
    pub const fn new() -> Self {
        Self {
            state: AtomicU32::new(INIT_UNINIT),
            lock: SpinLock::new(()),
            value: UnsafeCell::new(MaybeUninit::uninit()),
        }
    }

    /// Return the value, running `init` first if it has not run yet.
    pub fn get_or_init<F: FnOnce() -> T>(&self, init: F) -> &T {
        if self.state.load(Ordering::Acquire) != INIT_READY {
            let _guard = self.lock.lock();
            if self.state.load(Ordering::Relaxed) != INIT_READY {
                // SAFETY: The lock is held and the state is not READY, so no
                // other context is writing or reading the value.
                unsafe {
                    (*self.value.get()).write(init());
                }
                self.state.store(INIT_READY, Ordering::Release);
            }
        }
        // SAFETY: The Acquire load or the lock observed READY after the
        // Release store, so the value is initialized. Mutable access is never
        // handed out, so shared references stay valid.
        unsafe { (*self.value.get()).assume_init_ref() }
    }

    /// True once the initializer has run.
    pub fn is_initialized(&self) -> bool {
        self.state.load(Ordering::Acquire) == INIT_READY
    }

    /// Return the value if it has been initialized.
    pub fn try_get(&self) -> Option<&T> {
        if self.is_initialized() {
            // SAFETY: READY means the value was written before the Release
            // store observed by `is_initialized`.
            Some(unsafe { (*self.value.get()).assume_init_ref() })
        } else {
            None
        }
    }
}

impl<T> Default for InitOnce<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Fixed-capacity first-in-first-out ring buffer.
pub struct RingBuffer<T, const N: usize> {
    slots: [MaybeUninit<T>; N],
    head: usize,
    len: usize,
}

impl<T, const N: usize> RingBuffer<T, N> {
    /// Create an empty ring buffer.
    pub const fn new() -> Self {
        Self {
            slots: [const { MaybeUninit::uninit() }; N],
            head: 0,
            len: 0,
        }
    }

    /// Maximum number of items the buffer can hold.
    pub const fn capacity(&self) -> usize {
        N
    }

    /// Number of items currently stored.
    pub fn len(&self) -> usize {
        self.len
    }

    /// True when no items are stored.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// True when the buffer is at capacity.
    pub fn is_full(&self) -> bool {
        self.len == N
    }

    /// Push one item at the tail. Returns the item back when the buffer is
    /// full or has no capacity.
    pub fn push(&mut self, value: T) -> Result<(), T> {
        if N == 0 || self.len == N {
            return Err(value);
        }
        let tail = (self.head + self.len) % N;
        self.slots[tail].write(value);
        self.len += 1;
        Ok(())
    }

    /// Remove and return the oldest item.
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        // SAFETY: `head` addresses an initialized slot while `len > 0`; the
        // item is removed from the buffer and never read again.
        let value = unsafe { self.slots[self.head].assume_init_read() };
        self.head = if N > 1 { (self.head + 1) % N } else { 0 };
        self.len -= 1;
        Some(value)
    }

    /// Borrow the oldest item without removing it.
    pub fn peek(&self) -> Option<&T> {
        if self.len == 0 {
            None
        } else {
            // SAFETY: `head` addresses an initialized slot while `len > 0`.
            Some(unsafe { self.slots[self.head].assume_init_ref() })
        }
    }

    /// Drop all stored items and leave the buffer empty.
    pub fn clear(&mut self) {
        while self.pop().is_some() {}
    }
}

impl<T, const N: usize> Default for RingBuffer<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const N: usize> Drop for RingBuffer<T, N> {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Result of the lock, init-once, and ring buffer self-test.
pub struct SyncTestResult {
    pub ok: bool,
    pub spin: bool,
    pub spin_masked: bool,
    pub spin_restore: bool,
    pub init_once: bool,
    pub init_calls: u32,
    pub ring_fifo: bool,
    pub ring_wrap: bool,
    pub ring_full: bool,
    pub ring_drop: bool,
    pub ring_capacity: u32,
}

static RING_DROPS: AtomicU32 = AtomicU32::new(0);

struct DropItem(u32);

impl Drop for DropItem {
    fn drop(&mut self) {
        RING_DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Exercise the spin lock, init-once cell, and ring buffer. Runs before
/// interrupts are enabled, so the interrupt checks cover the masked state;
/// `run_irq_lock_test` covers restoring an enabled state.
pub fn run_sync_test() -> SyncTestResult {
    let mut result = SyncTestResult {
        ok: false,
        spin: false,
        spin_masked: false,
        spin_restore: false,
        init_once: false,
        init_calls: 0,
        ring_fifo: false,
        ring_wrap: false,
        ring_full: false,
        ring_drop: false,
        ring_capacity: 0,
    };

    static SPIN_TEST: SpinLock<u32> = SpinLock::new(0);
    let enabled_before = interrupts::interrupts_enabled();
    let (spin, spin_masked, spin_restore) = {
        let mut guard = SPIN_TEST.lock();
        let spin_masked = !interrupts::interrupts_enabled();
        *guard = 41;
        *guard += 1;
        let locked = SPIN_TEST.is_locked();
        let try_failed = SPIN_TEST.try_lock().is_none();
        drop(guard);
        let unlocked = !SPIN_TEST.is_locked();
        let value_ok = match SPIN_TEST.try_lock() {
            Some(guard) => *guard == 42,
            None => false,
        };
        let spin_restore = interrupts::interrupts_enabled() == enabled_before;
        (
            locked && try_failed && unlocked && value_ok,
            spin_masked,
            spin_restore,
        )
    };
    result.spin = spin;
    result.spin_masked = spin_masked;
    result.spin_restore = spin_restore;

    static INIT_CELL: InitOnce<u32> = InitOnce::new();
    static INIT_CALLS: AtomicU32 = AtomicU32::new(0);
    let first = INIT_CELL.get_or_init(|| {
        INIT_CALLS.fetch_add(1, Ordering::Relaxed);
        0x1234
    });
    let second = INIT_CELL.get_or_init(|| {
        INIT_CALLS.fetch_add(1, Ordering::Relaxed);
        0x9999
    });
    let init_calls = INIT_CALLS.load(Ordering::Relaxed);
    result.init_calls = init_calls;
    result.init_once = *first == 0x1234
        && *second == 0x1234
        && init_calls == 1
        && INIT_CELL.is_initialized()
        && INIT_CELL.try_get() == Some(&0x1234);

    let mut ring: RingBuffer<u32, 4> = RingBuffer::new();
    result.ring_capacity = ring.capacity() as u32;
    let mut ring_ok = ring.capacity() == 4
        && ring.is_empty()
        && !ring.is_full()
        && ring.pop().is_none()
        && ring.peek().is_none();
    for value in 1..=3u32 {
        ring_ok &= ring.push(value).is_ok();
    }
    ring_ok &= ring.len() == 3 && ring.peek() == Some(&1) && !ring.is_full();
    ring_ok &= ring.pop() == Some(1) && ring.pop() == Some(2);
    ring_ok &= ring.push(4).is_ok() && ring.push(5).is_ok() && ring.push(6).is_ok();
    let full_ok =
        ring.is_full() && ring.len() == 4 && ring.push(7) == Err(7) && ring.peek() == Some(&3);
    let drain_ok = ring.pop() == Some(3)
        && ring.pop() == Some(4)
        && ring.pop() == Some(5)
        && ring.pop() == Some(6)
        && ring.is_empty()
        && ring.pop().is_none();
    let mut wrap_ok = true;
    for round in 0..5u32 {
        for value in 0..3u32 {
            wrap_ok &= ring.push(round * 10 + value).is_ok();
        }
        for value in 0..3u32 {
            wrap_ok &= ring.pop() == Some(round * 10 + value);
        }
        wrap_ok &= ring.is_empty();
    }
    result.ring_fifo = ring_ok && drain_ok;
    result.ring_full = full_ok;
    result.ring_wrap = wrap_ok;

    RING_DROPS.store(0, Ordering::Relaxed);
    let drop_setup = {
        let mut items: RingBuffer<DropItem, 4> = RingBuffer::new();
        let pushed = items.push(DropItem(1)).is_ok()
            && items.push(DropItem(2)).is_ok()
            && items.push(DropItem(3)).is_ok();
        let peek_ok = items.peek().map(|item| item.0) == Some(1);
        items.clear();
        let cleared = RING_DROPS.load(Ordering::Relaxed) == 3 && items.is_empty();
        let pushed_again = items.push(DropItem(4)).is_ok();
        let before_drop = RING_DROPS.load(Ordering::Relaxed) == 3;
        pushed && peek_ok && cleared && pushed_again && before_drop
    };
    result.ring_drop = drop_setup && RING_DROPS.load(Ordering::Relaxed) == 4;

    result.ok = result.spin
        && result.spin_masked
        && result.spin_restore
        && result.init_once
        && result.init_calls == 1
        && result.ring_fifo
        && result.ring_wrap
        && result.ring_full
        && result.ring_drop
        && result.ring_capacity == 4;
    result
}

/// Result of the interrupt-masking spin lock test.
pub struct IrqLockTestResult {
    pub ok: bool,
    pub masked: bool,
    pub restored: bool,
    pub quiet: bool,
    pub try_lock: bool,
    pub ticks_advanced: bool,
    pub ticks_before: u64,
    pub ticks_during: u64,
    pub ticks_after: u64,
}

/// Exercise the spin lock with interrupts enabled: the guard must mask
/// interrupts, the timer must not tick while held, and the previous enabled
/// state must return after unlock so ticks resume.
pub fn run_irq_lock_test() -> IrqLockTestResult {
    static IRQ_LOCK: SpinLock<u32> = SpinLock::new(0);
    let enabled_before = interrupts::interrupts_enabled();
    let (masked, restored, quiet, try_lock, ticks_before, ticks_during) = {
        let mut guard = IRQ_LOCK.lock();
        let masked = !interrupts::interrupts_enabled();
        let ticks_before = timer::ticks();
        for _ in 0..2_000_000u32 {
            spin_loop();
        }
        let ticks_during = timer::ticks();
        let quiet = ticks_during == ticks_before;
        let try_lock =
            IRQ_LOCK.try_lock().is_none() && !interrupts::interrupts_enabled() && *guard == 0;
        *guard = 1;
        drop(guard);
        let restored = interrupts::interrupts_enabled() && enabled_before;
        (
            masked,
            restored,
            quiet,
            try_lock,
            ticks_before,
            ticks_during,
        )
    };
    let (ticks_after, ticks_advanced) = match timer::run_tick_test(1) {
        Ok(test) => (
            test.ticks,
            test.ticks > ticks_during && test.interrupts_enabled,
        ),
        Err(_) => (timer::ticks(), false),
    };
    IrqLockTestResult {
        ok: masked && restored && quiet && try_lock && ticks_advanced,
        masked,
        restored,
        quiet,
        try_lock,
        ticks_advanced,
        ticks_before,
        ticks_during,
        ticks_after,
    }
}
