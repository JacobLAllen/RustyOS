//! Legacy 8259 PIC remap and 8254 PIT periodic timer.
//!
//! IRQ 0 is remapped to vector 32 and the PIT is programmed for 100 Hz.
//! The timer interrupt handler counts ticks and sends an end-of-interrupt
//! command to the master PIC.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::interrupts;
use crate::port::{inb, io_wait, outb};

/// Vector used for the PIT timer interrupt (IRQ 0).
pub const TIMER_VECTOR: u8 = 32;
/// First vector used for slave PIC IRQs (IRQ 8).
const SLAVE_VECTOR_BASE: u8 = 40;
const MASTER_VECTOR_BASE: u8 = 32;
const IRQ_COUNT: u8 = 16;

const PIC1_COMMAND: u16 = 0x20;
const PIC1_DATA: u16 = 0x21;
const PIC2_COMMAND: u16 = 0xa0;
const PIC2_DATA: u16 = 0xa1;
const PIC_EOI: u8 = 0x20;

const PIT_CHANNEL0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;
/// PIT timer frequency requested by the kernel.
pub const TIMER_HZ: u64 = 100;
const PIT_INPUT_HZ: u64 = 1_193_182;
/// PIT channel 0 divisor for `TIMER_HZ`.
pub const TIMER_DIVISOR: u16 = (PIT_INPUT_HZ / TIMER_HZ) as u16;

const MASTER_MASK: u8 = 0xfe; // Unmask IRQ 0 only.
const SLAVE_MASK: u8 = 0xff;

const MAX_WAIT_SPINS: u64 = 50_000_000;

static TICKS: AtomicU64 = AtomicU64::new(0);

/// PIC state read back after remapping.
pub struct PicInfo {
    pub master_vector: u8,
    pub slave_vector: u8,
    pub master_mask: u8,
    pub slave_mask: u8,
}

/// PIT configuration reported by the timer setup.
pub struct TimerInfo {
    pub frequency_hz: u64,
    pub divisor: u16,
    pub vector: u8,
    pub irq: u8,
}

/// Result of waiting for timer interrupts.
pub struct TimerTestResult {
    pub ticks: u64,
    pub target: u64,
    pub interrupts_enabled: bool,
    pub monotonic: bool,
}

/// Remap the legacy PICs to vectors 32..47 and unmask only IRQ 0.
///
/// The caller must keep interrupts disabled until the IDT and PIT are ready.
pub fn init_pic() -> Result<PicInfo, &'static str> {
    // SAFETY: These are the fixed x86 8259 PIC command and data ports.
    // Interrupts are masked before the remap begins.
    unsafe {
        outb(PIC1_DATA, 0xff);
        io_wait();
        outb(PIC2_DATA, 0xff);
        io_wait();

        outb(PIC1_COMMAND, 0x11); // ICW1: cascade, ICW4 needed.
        io_wait();
        outb(PIC2_COMMAND, 0x11);
        io_wait();

        outb(PIC1_DATA, MASTER_VECTOR_BASE); // ICW2: master vector base.
        io_wait();
        outb(PIC2_DATA, SLAVE_VECTOR_BASE); // ICW2: slave vector base.
        io_wait();

        outb(PIC1_DATA, 0x04); // ICW3: slave on IRQ 2.
        io_wait();
        outb(PIC2_DATA, 0x02); // ICW3: cascade identity.
        io_wait();

        outb(PIC1_DATA, 0x01); // ICW4: 8086 mode.
        io_wait();
        outb(PIC2_DATA, 0x01);
        io_wait();

        outb(PIC1_DATA, MASTER_MASK);
        io_wait();
        outb(PIC2_DATA, SLAVE_MASK);
        io_wait();

        let master_mask = inb(PIC1_DATA);
        let slave_mask = inb(PIC2_DATA);
        let info = PicInfo {
            master_vector: MASTER_VECTOR_BASE,
            slave_vector: SLAVE_VECTOR_BASE,
            master_mask,
            slave_mask,
        };
        if master_mask != MASTER_MASK || slave_mask != SLAVE_MASK {
            return Err("pic-readback");
        }
        Ok(info)
    }
}

/// Program PIT channel 0 in mode 3 with the configured divisor.
pub fn init_pit() -> Result<TimerInfo, &'static str> {
    if TIMER_DIVISOR == 0 {
        return Err("bad-divisor");
    }
    // SAFETY: Ports 0x43 and 0x40 are the PIT command and channel 0 data
    // ports on x86 PCs and QEMU.
    unsafe {
        outb(PIT_COMMAND, 0x36); // Channel 0, lobyte/hibyte, mode 3, binary.
        outb(PIT_CHANNEL0, (TIMER_DIVISOR & 0xff) as u8);
        outb(PIT_CHANNEL0, (TIMER_DIVISOR >> 8) as u8);
    }
    Ok(TimerInfo {
        frequency_hz: TIMER_HZ,
        divisor: TIMER_DIVISOR,
        vector: TIMER_VECTOR,
        irq: 0,
    })
}

/// Number of timer interrupts received so far.
pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Handle IRQ 0. Called from the interrupt dispatcher with IF cleared.
pub fn handle_timer_irq() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: Port 0x20 is the master PIC command port. IRQ 0 is a
    // master-only interrupt, so a non-specific EOI ends it.
    unsafe {
        outb(PIC1_COMMAND, PIC_EOI);
    }
}

fn read_isr(command_port: u16) -> u8 {
    // SAFETY: Fixed PIC command port. OCW3 0x0B selects the in-service
    // register for the next read from the same port.
    unsafe {
        outb(command_port, 0x0b);
        inb(command_port)
    }
}

/// Handle unmasked or spurious IRQs other than IRQ 0.
pub fn handle_other_irq(vector: u8) {
    let master_spurious = vector == MASTER_VECTOR_BASE + 7;
    let slave_spurious = vector == SLAVE_VECTOR_BASE + 7;
    if master_spurious && read_isr(PIC1_COMMAND) & 0x80 == 0 {
        return;
    }
    if slave_spurious && read_isr(PIC2_COMMAND) & 0x80 == 0 {
        // A spurious IRQ 15 still needs a master EOI, but not a slave EOI.
        // SAFETY: Port 0x20 is the master PIC command port.
        unsafe {
            outb(PIC1_COMMAND, PIC_EOI);
        }
        return;
    }
    // SAFETY: Fixed PIC command ports. Send an EOI to the slave first when
    // the vector belongs to the slave PIC, then to the master.
    unsafe {
        if (SLAVE_VECTOR_BASE..SLAVE_VECTOR_BASE + 8).contains(&vector) {
            outb(PIC2_COMMAND, PIC_EOI);
        }
        outb(PIC1_COMMAND, PIC_EOI);
    }
}

/// Wait for `target` timer ticks while interrupts stay enabled.
pub fn run_tick_test(target: u64) -> Result<TimerTestResult, &'static str> {
    if target == 0 {
        return Err("zero-target");
    }
    if !interrupts::interrupts_enabled() {
        return Err("interrupts-disabled");
    }
    let start = ticks();
    let mut spins = 0u64;
    let mut now = start;
    while now.wrapping_sub(start) < target {
        if spins >= MAX_WAIT_SPINS {
            return Err("timer-timeout");
        }
        core::hint::spin_loop();
        spins += 1;
        now = ticks();
    }
    let interrupted_enabled = interrupts::interrupts_enabled();
    let later = ticks();
    let monotonic = later >= now && now >= start;
    Ok(TimerTestResult {
        ticks: later,
        target,
        interrupts_enabled: interrupted_enabled,
        monotonic,
    })
}

/// True when `vector` is one of the remapped PIC IRQ vectors.
pub fn is_irq_vector(vector: u64) -> bool {
    let start = u64::from(TIMER_VECTOR);
    vector >= start && vector < start + u64::from(IRQ_COUNT)
}
