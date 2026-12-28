//! IDT setup, interrupt stubs, and CPU exception diagnostics.
//!
//! Limine enters the kernel with CS = 0x28 and an undefined IDT. This module
//! installs a 256-entry IDT with interrupt gates for vectors 0..47 (32 CPU
//! exceptions and 16 remapped PIC IRQs) plus vector 48, a ring-0 software
//! interrupt used by the scheduler for yield, sleep, join, and exit. Stubs
//! normalize the CPU error-code frame, save all general-purpose registers,
//! and call the Rust dispatcher. The dispatcher returns the stack frame to
//! resume, so a context switch returns directly into the next thread through
//! `iretq`. Fatal exceptions print a diagnostic marker and halt; a controlled
//! page fault test arms a one-shot recovery address so the boot check can
//! verify real fault diagnostics and return through `iretq`.

use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::timer;

/// Number of CPU exception vectors with stubs.
pub const EXCEPTION_COUNT: usize = 32;
/// Number of remapped PIC IRQ vectors with stubs.
pub const IRQ_COUNT: usize = 16;
/// Vector used by kernel threads for yield, sleep, join, and exit.
const YIELD_GATE_VECTOR: usize = 48;
/// Vector used by ring-3 programs for system calls.
pub const SYSCALL_VECTOR: usize = 128;
/// Handlers for exceptions, IRQs, and the kernel yield gate.
const CORE_HANDLER_COUNT: usize = EXCEPTION_COUNT + IRQ_COUNT + 1;
/// Total vectors installed in the IDT, including the user system call gate.
pub const HANDLER_COUNT: usize = CORE_HANDLER_COUNT + 1;
const IDT_ENTRIES: usize = 256;
const IDT_LIMIT: u16 = (IDT_ENTRIES * 16 - 1) as u16;

const DOUBLE_FAULT_VECTOR: u64 = 8;
const PAGE_FAULT_VECTOR: u64 = 14;
const FAULT_PROBE_ADDRESS: u64 = 0x1000;

/// Selector for the 64-bit kernel code segment.
pub const GDT_CODE_SELECTOR: u16 = 0x08;
/// Selector for the 64-bit kernel data segment.
pub const GDT_DATA_SELECTOR: u16 = 0x10;
/// Selector for the 64-bit user code segment (GDT entry 5, ring 3).
pub const USER_CODE_SELECTOR: u16 = 0x2b;
/// Selector for the 64-bit user data segment (GDT entry 6, ring 3).
pub const USER_DATA_SELECTOR: u16 = 0x33;
const GDT_TSS_SELECTOR: u16 = 0x18;
const INITIAL_THREAD_RFLAGS: u64 = 0x202;
const GDT_ENTRIES: usize = 7;
const DOUBLE_FAULT_IST: u8 = 1;
const DOUBLE_FAULT_STACK_SIZE: usize = 16 * 1024;

const IDT_INTERRUPT_GATE: u8 = 0x8e; // Present, DPL 0, 64-bit interrupt gate.
const IDT_USER_INTERRUPT_GATE: u8 = 0xee; // Present, DPL 3, 64-bit interrupt gate.

const _: () = assert!(HANDLER_COUNT == 50);
const _: () = assert!(CORE_HANDLER_COUNT == 49);
const _: () = assert!(YIELD_GATE_VECTOR == 48);
const _: () = assert!(USER_CODE_SELECTOR == 0x2b && USER_DATA_SELECTOR == 0x33);

global_asm!(
    r#"
.section .text,"ax",@progbits

.macro RUSTYOS_ISR_NOERR num
.p2align 4
.global rustyos_isr_stub_\num
rustyos_isr_stub_\num:
    push 0
    push \num
    jmp rustyos_isr_common
.endm

.macro RUSTYOS_ISR_ERR num
.p2align 4
.global rustyos_isr_stub_\num
rustyos_isr_stub_\num:
    push \num
    jmp rustyos_isr_common
.endm

RUSTYOS_ISR_NOERR 0
RUSTYOS_ISR_NOERR 1
RUSTYOS_ISR_NOERR 2
RUSTYOS_ISR_NOERR 3
RUSTYOS_ISR_NOERR 4
RUSTYOS_ISR_NOERR 5
RUSTYOS_ISR_NOERR 6
RUSTYOS_ISR_NOERR 7
RUSTYOS_ISR_ERR 8
RUSTYOS_ISR_NOERR 9
RUSTYOS_ISR_ERR 10
RUSTYOS_ISR_ERR 11
RUSTYOS_ISR_ERR 12
RUSTYOS_ISR_ERR 13
RUSTYOS_ISR_ERR 14
RUSTYOS_ISR_NOERR 15
RUSTYOS_ISR_NOERR 16
RUSTYOS_ISR_ERR 17
RUSTYOS_ISR_NOERR 18
RUSTYOS_ISR_NOERR 19
RUSTYOS_ISR_NOERR 20
RUSTYOS_ISR_ERR 21
RUSTYOS_ISR_NOERR 22
RUSTYOS_ISR_NOERR 23
RUSTYOS_ISR_NOERR 24
RUSTYOS_ISR_NOERR 25
RUSTYOS_ISR_NOERR 26
RUSTYOS_ISR_NOERR 27
RUSTYOS_ISR_NOERR 28
RUSTYOS_ISR_ERR 29
RUSTYOS_ISR_ERR 30
RUSTYOS_ISR_NOERR 31

RUSTYOS_ISR_NOERR 32
RUSTYOS_ISR_NOERR 33
RUSTYOS_ISR_NOERR 34
RUSTYOS_ISR_NOERR 35
RUSTYOS_ISR_NOERR 36
RUSTYOS_ISR_NOERR 37
RUSTYOS_ISR_NOERR 38
RUSTYOS_ISR_NOERR 39
RUSTYOS_ISR_NOERR 40
RUSTYOS_ISR_NOERR 41
RUSTYOS_ISR_NOERR 42
RUSTYOS_ISR_NOERR 43
RUSTYOS_ISR_NOERR 44
RUSTYOS_ISR_NOERR 45
RUSTYOS_ISR_NOERR 46
RUSTYOS_ISR_NOERR 47
RUSTYOS_ISR_NOERR 48
RUSTYOS_ISR_NOERR 128

.p2align 4
.global rustyos_isr_common
rustyos_isr_common:
    push rax
    push rcx
    push rdx
    push rbx
    push rbp
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15

    mov rdi, rsp
    mov rbp, rsp
    and rsp, -16
    call rustyos_isr_dispatch
    // The dispatcher returns the frame pointer to resume in RAX. It is the
    // same frame for a plain interrupt, or the next thread's saved frame for
    // a scheduler context switch.
    mov rsp, rax

    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rbp
    pop rbx
    pop rdx
    pop rcx
    pop rax
    add rsp, 16
    iretq

// Load the kernel GDT from [rdi], reload data segments and CS, then load TR
// with the TSS selector. Interrupts are disabled and the stack is valid.
.p2align 4
.global rustyos_load_gdt_tss
rustyos_load_gdt_tss:
    lgdt [rdi]
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov ss, ax
    push 0x08
    lea rax, [rip + 2f]
    push rax
    retfq
2:
    mov ax, 0x18
    ltr ax
    ret

// Controlled fault-test probe: read an unmapped low address. The page-fault
// handler redirects RIP to rustyos_fault_recovery, whose `ret` returns to the
// Rust caller with the original stack restored.
.p2align 4
.global rustyos_fault_probe
rustyos_fault_probe:
    mov rax, {probe}
    mov rax, qword ptr [rax]

.global rustyos_fault_recovery
rustyos_fault_recovery:
    ret

.section .rodata,"a",@progbits
.p2align 3
.global rustyos_isr_stub_table
rustyos_isr_stub_table:
    .quad rustyos_isr_stub_0
    .quad rustyos_isr_stub_1
    .quad rustyos_isr_stub_2
    .quad rustyos_isr_stub_3
    .quad rustyos_isr_stub_4
    .quad rustyos_isr_stub_5
    .quad rustyos_isr_stub_6
    .quad rustyos_isr_stub_7
    .quad rustyos_isr_stub_8
    .quad rustyos_isr_stub_9
    .quad rustyos_isr_stub_10
    .quad rustyos_isr_stub_11
    .quad rustyos_isr_stub_12
    .quad rustyos_isr_stub_13
    .quad rustyos_isr_stub_14
    .quad rustyos_isr_stub_15
    .quad rustyos_isr_stub_16
    .quad rustyos_isr_stub_17
    .quad rustyos_isr_stub_18
    .quad rustyos_isr_stub_19
    .quad rustyos_isr_stub_20
    .quad rustyos_isr_stub_21
    .quad rustyos_isr_stub_22
    .quad rustyos_isr_stub_23
    .quad rustyos_isr_stub_24
    .quad rustyos_isr_stub_25
    .quad rustyos_isr_stub_26
    .quad rustyos_isr_stub_27
    .quad rustyos_isr_stub_28
    .quad rustyos_isr_stub_29
    .quad rustyos_isr_stub_30
    .quad rustyos_isr_stub_31
    .quad rustyos_isr_stub_32
    .quad rustyos_isr_stub_33
    .quad rustyos_isr_stub_34
    .quad rustyos_isr_stub_35
    .quad rustyos_isr_stub_36
    .quad rustyos_isr_stub_37
    .quad rustyos_isr_stub_38
    .quad rustyos_isr_stub_39
    .quad rustyos_isr_stub_40
    .quad rustyos_isr_stub_41
    .quad rustyos_isr_stub_42
    .quad rustyos_isr_stub_43
    .quad rustyos_isr_stub_44
    .quad rustyos_isr_stub_45
    .quad rustyos_isr_stub_46
    .quad rustyos_isr_stub_47
    .quad rustyos_isr_stub_48
"#,
    probe = const FAULT_PROBE_ADDRESS,
);

#[derive(Clone, Copy)]
#[repr(C, align(8))]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

impl IdtEntry {
    const ZERO: Self = Self {
        offset_low: 0,
        selector: 0,
        ist: 0,
        type_attr: 0,
        offset_mid: 0,
        offset_high: 0,
        zero: 0,
    };

    fn gate(handler: u64, selector: u16, ist: u8, type_attr: u8) -> Self {
        Self {
            offset_low: handler as u16,
            selector,
            ist: ist & 0x7,
            type_attr,
            offset_mid: (handler >> 16) as u16,
            offset_high: (handler >> 32) as u32,
            zero: 0,
        }
    }
}

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

#[repr(C, align(16))]
struct Gdt {
    entries: [u64; GDT_ENTRIES],
}

static mut GDT: Gdt = Gdt {
    entries: [0; GDT_ENTRIES],
};

// 64-bit x86 TSS layout: 104 bytes. IST1 is index 0 of the ist array.
#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

const _: () = assert!(core::mem::offset_of!(Tss, rsp0) == 4);

impl Tss {
    const ZERO: Self = Self {
        reserved0: 0,
        rsp0: 0,
        rsp1: 0,
        rsp2: 0,
        reserved1: 0,
        ist: [0; 7],
        reserved2: 0,
        reserved3: 0,
        iomap_base: 0,
    };
}

#[repr(C, align(16))]
struct AlignedTss(Tss);

static mut TSS: AlignedTss = AlignedTss(Tss::ZERO);

#[repr(C, align(16))]
struct DoubleFaultStack([u8; DOUBLE_FAULT_STACK_SIZE]);

static mut DOUBLE_FAULT_STACK: DoubleFaultStack = DoubleFaultStack([0; DOUBLE_FAULT_STACK_SIZE]);

static mut IDT: [IdtEntry; IDT_ENTRIES] = [IdtEntry::ZERO; IDT_ENTRIES];

/// Interrupt stack frame saved by the ISR stubs. In 64-bit mode the CPU
/// pushes SS:RSP unconditionally, so the frame always has the same layout.
/// The ISR assembly and the scheduler both depend on this field order.
#[repr(C)]
pub struct TrapFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    /// Stack segment pushed by the CPU and popped by `iretq`. It completes
    /// the hardware frame layout.
    #[allow(dead_code)]
    pub ss: u64,
}

const _: () = assert!(core::mem::size_of::<TrapFrame>() == 22 * 8);
const _: () = assert!(core::mem::align_of::<TrapFrame>() == 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, vector) == 15 * 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, error_code) == 16 * 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, rip) == 17 * 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, cs) == 18 * 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, rflags) == 19 * 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, rsp) == 20 * 8);
const _: () = assert!(core::mem::offset_of!(TrapFrame, ss) == 21 * 8);
const _: () = assert!(GDT_CODE_SELECTOR == 0x08 && GDT_DATA_SELECTOR == 0x10);

extern "C" {
    #[link_name = "rustyos_isr_stub_table"]
    static ISR_STUB_TABLE: [u64; CORE_HANDLER_COUNT];
    fn rustyos_isr_stub_128();
    fn rustyos_load_gdt_tss(pointer: *const DescriptorTablePointer);
    fn rustyos_fault_probe();
    fn rustyos_fault_recovery();
}

static FAULT_TEST_ARMED: AtomicBool = AtomicBool::new(false);
static FAULT_HIT: AtomicBool = AtomicBool::new(false);
static FAULT_RECOVERY_RIP: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_VECTOR: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_ERROR: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_RIP: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_CS: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_RFLAGS: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_RSP: AtomicU64 = AtomicU64::new(0);
static FAULT_LAST_CR2: AtomicU64 = AtomicU64::new(0);

/// Loaded GDT and TSS details reported during interrupt setup.
pub struct GdtTssInfo {
    pub gdt_limit: u16,
    pub gdt_base: u64,
    pub tss_base: u64,
    pub ist1_top: u64,
    pub cs: u16,
    pub tr: u16,
    pub user_cs: u16,
    pub user_data: u16,
}

/// Installed IDT details reported after table load.
pub struct IdtInfo {
    pub entries: usize,
    pub handlers: usize,
    pub limit: u16,
    pub base: u64,
    pub cs: u16,
    pub syscall_vector: usize,
    pub syscall_dpl: u8,
}

/// Verified diagnostics captured from the controlled page fault.
pub struct FaultTestResult {
    pub vector: u64,
    pub name: &'static str,
    pub cr2: u64,
    pub error: u64,
    pub recovered: bool,
    pub cs: u64,
    pub rip: u64,
    pub rflags: u64,
    pub rsp: u64,
}

impl FaultTestResult {
    /// True when the controlled page fault was diagnosed and recovered.
    pub fn ok(&self) -> bool {
        self.vector == PAGE_FAULT_VECTOR
            && self.name == "page-fault"
            && self.cr2 == FAULT_PROBE_ADDRESS
            && self.error == 0
            && self.recovered
            && self.cs != 0
            && self.rip != 0
            && self.rsp != 0
    }
}

fn read_cs() -> u16 {
    let cs: u16;
    // SAFETY: Reading CS is allowed in ring 0 and does not touch memory.
    unsafe {
        asm!(
            "mov {0:x}, cs",
            out(reg) cs,
            options(nomem, nostack, preserves_flags)
        );
    }
    cs
}

fn read_cr2() -> u64 {
    let value: u64;
    // SAFETY: Reading CR2 is allowed in ring 0 and does not touch memory.
    unsafe {
        asm!("mov {}, cr2", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}

fn unpack_descriptor(pointer: DescriptorTablePointer) -> (u16, u64) {
    let raw = core::ptr::addr_of!(pointer) as *const u8;
    // SAFETY: `pointer` is a packed 10-byte descriptor: u16 limit at offset 0
    // and u64 base at offset 2. Read unaligned copies without taking references.
    unsafe {
        let limit = core::ptr::read_unaligned(raw as *const u16);
        let base = core::ptr::read_unaligned(raw.add(2) as *const u64);
        (limit, base)
    }
}

fn read_idtr() -> (u16, u64) {
    let mut pointer = DescriptorTablePointer { limit: 0, base: 0 };
    // SAFETY: SIDT writes the 10-byte IDT pseudo-descriptor to the stack.
    unsafe {
        asm!("sidt [{}]", in(reg) &mut pointer, options(nostack, preserves_flags));
    }
    unpack_descriptor(pointer)
}

fn read_gdtr() -> (u16, u64) {
    let mut pointer = DescriptorTablePointer { limit: 0, base: 0 };
    // SAFETY: SGDT writes the 10-byte GDT pseudo-descriptor to the stack.
    unsafe {
        asm!("sgdt [{}]", in(reg) &mut pointer, options(nostack, preserves_flags));
    }
    unpack_descriptor(pointer)
}

fn read_tr() -> u16 {
    let tr: u16;
    // SAFETY: Reading TR is allowed in ring 0 and does not touch memory.
    unsafe {
        asm!(
            "str {0:x}",
            out(reg) tr,
            options(nomem, nostack, preserves_flags)
        );
    }
    tr
}

fn gdt_descriptor(base: u64, limit: u32, access: u8, flags: u8) -> u64 {
    let limit = u64::from(limit);
    (limit & 0xffff)
        | ((base & 0x00ff_ffff) << 16)
        | (u64::from(access) << 40)
        | (((limit >> 16) & 0xf) << 48)
        | ((u64::from(flags) & 0xf) << 52)
        | (((base >> 24) & 0xff) << 56)
}

/// Install the kernel GDT, TSS, and IST1 double-fault stack, then load TR.
pub fn init_gdt_tss() -> Result<GdtTssInfo, &'static str> {
    let stack_base = core::ptr::addr_of!(DOUBLE_FAULT_STACK) as u64;
    let stack_top = stack_base
        .checked_add(DOUBLE_FAULT_STACK_SIZE as u64)
        .ok_or("ist-overflow")?;
    if !stack_top.is_multiple_of(16) {
        return Err("unaligned-ist");
    }
    let tss_base = core::ptr::addr_of!(TSS) as u64;
    if !tss_base.is_multiple_of(16) {
        return Err("unaligned-tss");
    }
    let tss = Tss {
        reserved0: 0,
        rsp0: 0,
        rsp1: 0,
        rsp2: 0,
        reserved1: 0,
        ist: [stack_top, 0, 0, 0, 0, 0, 0],
        reserved2: 0,
        reserved3: 0,
        iomap_base: size_of::<Tss>() as u16,
    };
    // SAFETY: TSS storage is 16-byte aligned kernel BSS, and no TSS is loaded
    // yet. The packed hardware layout is written as bytes with write_unaligned.
    unsafe {
        core::ptr::write_unaligned(core::ptr::addr_of_mut!(TSS) as *mut Tss, tss);
    }
    let tss_limit = (size_of::<Tss>() - 1) as u32;
    let entries = [
        0u64,
        gdt_descriptor(0, 0x000f_ffff, 0x9a, 0xa), // 64-bit kernel code.
        gdt_descriptor(0, 0x000f_ffff, 0x92, 0xc), // 64-bit kernel data.
        gdt_descriptor(tss_base, tss_limit, 0x89, 0x0), // Available 64-bit TSS.
        tss_base >> 32,
        gdt_descriptor(0, 0x000f_ffff, 0xfa, 0xa), // 64-bit user code, DPL 3.
        gdt_descriptor(0, 0x000f_ffff, 0xf2, 0xc), // 64-bit user data, DPL 3.
    ];
    let gdt = core::ptr::addr_of_mut!(GDT) as *mut u64;
    for (index, entry) in entries.iter().enumerate() {
        // SAFETY: `index` is within the static 7-entry GDT array.
        unsafe {
            core::ptr::write_volatile(gdt.add(index), *entry);
        }
    }
    let gdt_base = gdt as u64;
    let gdt_limit = (GDT_ENTRIES * 8 - 1) as u16;
    let pointer = DescriptorTablePointer {
        limit: gdt_limit,
        base: gdt_base,
    };
    // SAFETY: GDT and TSS are initialized in mapped kernel data/BSS memory and
    // interrupts are still disabled. The helper reloads segments and TR.
    unsafe {
        rustyos_load_gdt_tss(&pointer);
    }
    let (loaded_limit, loaded_base) = read_gdtr();
    if loaded_limit != gdt_limit || loaded_base != gdt_base {
        return Err("gdtr-mismatch");
    }
    let cs = read_cs();
    let tr = read_tr();
    if cs != GDT_CODE_SELECTOR {
        return Err("cs-reload-failed");
    }
    if tr != GDT_TSS_SELECTOR {
        return Err("ltr-failed");
    }
    Ok(GdtTssInfo {
        gdt_limit,
        gdt_base,
        tss_base,
        ist1_top: stack_top,
        cs,
        tr,
        user_cs: USER_CODE_SELECTOR,
        user_data: USER_DATA_SELECTOR,
    })
}

/// Set the kernel stack used by ring-3 to ring-0 interrupt and system call
/// entries (TSS.RSP0).
pub fn set_kernel_stack(top: u64) {
    let tss = core::ptr::addr_of_mut!(TSS) as *mut u8;
    // SAFETY: TSS is 16-byte aligned kernel BSS and RSP0 is at offset 4 in
    // the packed 64-bit TSS layout. Interrupts are disabled by the caller
    // while the scheduler switches stacks.
    unsafe {
        core::ptr::write_unaligned(tss.add(4) as *mut u64, top);
    }
}

/// Build and load the IDT with vector 8 on IST1, then confirm the IDTR.
pub fn init_idt() -> Result<IdtInfo, &'static str> {
    let cs = read_cs();
    if cs != GDT_CODE_SELECTOR {
        return Err("bad-cs");
    }
    let table = core::ptr::addr_of!(ISR_STUB_TABLE) as *const u64;
    let idt = core::ptr::addr_of_mut!(IDT) as *mut IdtEntry;
    for vector in 0..IDT_ENTRIES {
        let entry = if vector < CORE_HANDLER_COUNT {
            // SAFETY: The stub table has CORE_HANDLER_COUNT entries in rodata.
            let handler = unsafe { core::ptr::read_volatile(table.add(vector)) };
            if handler == 0 {
                return Err("null-handler");
            }
            let ist = if vector == DOUBLE_FAULT_VECTOR as usize {
                DOUBLE_FAULT_IST
            } else {
                0
            };
            IdtEntry::gate(handler, cs, ist, IDT_INTERRUPT_GATE)
        } else if vector == SYSCALL_VECTOR {
            let handler = rustyos_isr_stub_128 as *const () as usize as u64;
            IdtEntry::gate(handler, cs, 0, IDT_USER_INTERRUPT_GATE)
        } else {
            IdtEntry::ZERO
        };
        // SAFETY: `vector` is within the static 256-entry IDT array.
        unsafe {
            core::ptr::write_volatile(idt.add(vector), entry);
        }
    }
    let base = idt as u64;
    let limit = IDT_LIMIT;
    let pointer = DescriptorTablePointer { limit, base };
    // SAFETY: The IDT has 256 initialized entries and `pointer` is a valid
    // packed IDT pseudo-descriptor in mapped kernel data memory.
    unsafe {
        asm!("lidt [{}]", in(reg) &pointer, options(nostack, preserves_flags));
    }
    let (loaded_limit, loaded_base) = read_idtr();
    if loaded_limit != limit || loaded_base != base {
        return Err("idtr-mismatch");
    }
    Ok(IdtInfo {
        entries: IDT_ENTRIES,
        handlers: HANDLER_COUNT,
        limit,
        base,
        cs,
        syscall_vector: SYSCALL_VECTOR,
        syscall_dpl: IDT_USER_INTERRUPT_GATE >> 5 & 0x3,
    })
}

/// Enable maskable interrupts.
pub fn enable_interrupts() {
    // SAFETY: The IDT, PIC, and PIT are initialized before this call. STI is
    // available in ring 0 and enables recognition of maskable interrupts.
    unsafe {
        asm!("sti", options(nomem, nostack, preserves_flags));
    }
}

/// Fill an interrupt frame that starts a new kernel thread at `entry` with
/// `argument` in RDI and interrupts enabled.
///
/// # Safety
///
/// `frame_address` must point to writable memory for one `TrapFrame`, be
/// aligned for `TrapFrame`, and must not overlap the return-address slot at
/// `stack_top - 8`. `stack_top` must be 16-byte aligned and both the frame and
/// the slot must lie inside a valid kernel stack.
pub unsafe fn write_initial_thread_frame(
    frame_address: u64,
    stack_top: u64,
    entry: u64,
    argument: u64,
) -> Result<(), &'static str> {
    if !stack_top.is_multiple_of(16)
        || stack_top < 8
        || !frame_address.is_multiple_of(core::mem::align_of::<TrapFrame>() as u64)
    {
        return Err("frame-unaligned");
    }
    let Some(frame_end) = frame_address.checked_add(core::mem::size_of::<TrapFrame>() as u64)
    else {
        return Err("frame-overlap");
    };
    if frame_end > stack_top - 8 {
        return Err("frame-overlap");
    }
    let frame = TrapFrame {
        r15: 0,
        r14: 0,
        r13: 0,
        r12: 0,
        r11: 0,
        r10: 0,
        r9: 0,
        r8: 0,
        rdi: argument,
        rsi: 0,
        rbp: 0,
        rbx: 0,
        rdx: 0,
        rcx: 0,
        rax: 0,
        vector: u64::from(crate::scheduler::YIELD_VECTOR),
        error_code: 0,
        rip: entry,
        cs: u64::from(GDT_CODE_SELECTOR),
        rflags: INITIAL_THREAD_RFLAGS,
        rsp: stack_top - 8,
        ss: u64::from(GDT_DATA_SELECTOR),
    };
    // SAFETY: The caller guarantees both writes are inside a valid kernel
    // stack and do not overlap.
    unsafe {
        core::ptr::write(frame_address as *mut TrapFrame, frame);
        core::ptr::write((stack_top - 8) as *mut u64, 0);
    }
    Ok(())
}

/// Fill an interrupt frame that starts a ring-3 program at `entry` with
/// `user_stack` in RSP and interrupts enabled.
///
/// # Safety
///
/// `frame_address` must point to writable memory for one `TrapFrame`, be
/// aligned for `TrapFrame`, and must not overlap the return-address slot at
/// `stack_top - 8`. `stack_top` must be 16-byte aligned and both the frame and
/// the slot must lie inside a valid kernel stack. `entry` and `user_stack`
/// must be mapped user addresses in the process that will run.
pub unsafe fn write_initial_user_frame(
    frame_address: u64,
    stack_top: u64,
    entry: u64,
    user_stack: u64,
) -> Result<(), &'static str> {
    if user_stack == 0 || entry == 0 {
        return Err("zero-user-address");
    }
    if !stack_top.is_multiple_of(16)
        || stack_top < 8
        || !frame_address.is_multiple_of(core::mem::align_of::<TrapFrame>() as u64)
    {
        return Err("frame-unaligned");
    }
    let Some(frame_end) = frame_address.checked_add(core::mem::size_of::<TrapFrame>() as u64)
    else {
        return Err("frame-overlap");
    };
    if frame_end > stack_top - 8 {
        return Err("frame-overlap");
    }
    let frame = TrapFrame {
        r15: 0,
        r14: 0,
        r13: 0,
        r12: 0,
        r11: 0,
        r10: 0,
        r9: 0,
        r8: 0,
        rdi: 0,
        rsi: 0,
        rbp: 0,
        rbx: 0,
        rdx: 0,
        rcx: 0,
        rax: 0,
        vector: 0,
        error_code: 0,
        rip: entry,
        cs: u64::from(USER_CODE_SELECTOR),
        rflags: INITIAL_THREAD_RFLAGS,
        rsp: user_stack,
        ss: u64::from(USER_DATA_SELECTOR),
    };
    // SAFETY: The caller guarantees both writes are inside a valid kernel
    // stack and do not overlap.
    unsafe {
        core::ptr::write(frame_address as *mut TrapFrame, frame);
        core::ptr::write((stack_top - 8) as *mut u64, 0);
    }
    Ok(())
}

/// Replace an existing interrupt frame with a fresh ring-3 start frame.
/// Used by `exec` after the caller switches to the new address space.
///
/// # Safety
///
/// `frame` must point to the valid TrapFrame on the current kernel stack.
/// `entry` and `user_stack` must be mapped user addresses in the active
/// process address space.
pub unsafe fn reset_user_frame(frame: *mut TrapFrame, entry: u64, user_stack: u64) {
    let new_frame = TrapFrame {
        r15: 0,
        r14: 0,
        r13: 0,
        r12: 0,
        r11: 0,
        r10: 0,
        r9: 0,
        r8: 0,
        rdi: 0,
        rsi: 0,
        rbp: 0,
        rbx: 0,
        rdx: 0,
        rcx: 0,
        rax: 0,
        vector: 0,
        error_code: 0,
        rip: entry,
        cs: u64::from(USER_CODE_SELECTOR),
        rflags: INITIAL_THREAD_RFLAGS,
        rsp: user_stack,
        ss: u64::from(USER_DATA_SELECTOR),
    };
    // SAFETY: The caller guarantees `frame` points to the current writable
    // TrapFrame. Replacing it returns through the normal interrupt epilogue
    // directly to ring 3 at the new entry point.
    unsafe {
        core::ptr::write(frame, new_frame);
    }
}

/// True when the RFLAGS interrupt-enable flag is set.
pub fn interrupts_enabled() -> bool {
    let flags: u64;
    // SAFETY: PUSHFQ/POP restores the stack in one balanced pair and only
    // reads RFLAGS. The stack pointer is unchanged on return.
    unsafe {
        asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags));
    }
    flags & (1 << 9) != 0
}

fn exception_name(vector: u64) -> &'static str {
    match vector {
        0 => "divide-error",
        1 => "debug",
        2 => "nmi",
        3 => "breakpoint",
        4 => "overflow",
        5 => "bound-range",
        6 => "invalid-opcode",
        7 => "device-not-available",
        8 => "double-fault",
        9 => "coprocessor-segment",
        10 => "invalid-tss",
        11 => "segment-not-present",
        12 => "stack-segment-fault",
        13 => "general-protection",
        14 => "page-fault",
        15 => "reserved",
        16 => "x87-floating-point",
        17 => "alignment-check",
        18 => "machine-check",
        19 => "simd-floating-point",
        20 => "virtualization",
        21 => "control-protection",
        28 => "hypervisor-injection",
        29 => "vmm-communication",
        30 => "security-exception",
        _ => "reserved",
    }
}

fn halt_forever() -> ! {
    loop {
        // SAFETY: Stop the CPU after an unrecoverable exception or panic.
        unsafe {
            asm!("cli", "hlt", options(nomem, nostack, preserves_flags));
        }
    }
}

/// Rust-side interrupt dispatcher called from `rustyos_isr_common`. Returns
/// the trap frame that the assembly epilogue must restore.
///
/// # Safety
///
/// `frame` must point to the valid interrupt frame built by the assembly
/// stubs on the current kernel stack.
#[no_mangle]
pub unsafe extern "C" fn rustyos_isr_dispatch(frame: *mut TrapFrame) -> *mut TrapFrame {
    if frame.is_null() {
        halt_forever();
    }
    // SAFETY: The assembly stubs pass a valid non-null TrapFrame pointer.
    let vector = unsafe { (*frame).vector };
    if vector == u64::from(timer::TIMER_VECTOR) {
        timer::handle_timer_irq();
        return crate::scheduler::on_timer(frame);
    }
    if vector == u64::from(crate::scheduler::YIELD_VECTOR) {
        return crate::scheduler::on_yield(frame);
    }
    if vector == SYSCALL_VECTOR as u64 {
        return crate::user::handle_syscall(frame);
    }
    if vector > u64::from(timer::TIMER_VECTOR) && timer::is_irq_vector(vector) {
        timer::handle_other_irq(vector as u8);
        return frame;
    }
    handle_exception(frame)
}

fn handle_exception(frame: *mut TrapFrame) -> *mut TrapFrame {
    // SAFETY: Called only from the interrupt dispatcher with a valid frame.
    let vector = unsafe { (*frame).vector };
    // SAFETY: Same valid frame guarantee as above.
    let error_code = unsafe { (*frame).error_code };
    // SAFETY: Same valid frame guarantee as above.
    let rip = unsafe { (*frame).rip };
    // SAFETY: Same valid frame guarantee as above.
    let cs = unsafe { (*frame).cs };
    // SAFETY: Same valid frame guarantee as above.
    let rflags = unsafe { (*frame).rflags };
    // In 64-bit mode the CPU pushes SS:RSP unconditionally, so the frame
    // always records the interrupted RSP. For an IST double fault it is the
    // saved pre-fault stack pointer.
    // SAFETY: Same valid frame guarantee as above.
    let rsp = unsafe { (*frame).rsp };
    let cr2 = if vector == PAGE_FAULT_VECTOR {
        read_cr2()
    } else {
        0
    };
    let name = exception_name(vector);
    if cs & 3 == 3 {
        // A ring-3 fault must stop only the current user process. The kernel
        // stays alive and the user fault path prints its own marker.
        return crate::user::handle_user_fault(
            frame,
            crate::user::UserFault {
                vector,
                name,
                error_code,
                rip,
                cs,
                rflags,
                rsp,
                cr2,
            },
        );
    }
    // SAFETY: The dispatcher guarantees a valid non-null TrapFrame pointer;
    // these fields were saved by the assembly stub and restorer.
    let (rax, rbx, rcx, rdx) = unsafe { ((*frame).rax, (*frame).rbx, (*frame).rcx, (*frame).rdx) };
    // SAFETY: Same valid TrapFrame guarantee.
    let (rsi, rdi, rbp) = unsafe { ((*frame).rsi, (*frame).rdi, (*frame).rbp) };
    // SAFETY: Same valid TrapFrame guarantee.
    let (r8, r9, r10, r11) = unsafe { ((*frame).r8, (*frame).r9, (*frame).r10, (*frame).r11) };
    // SAFETY: Same valid TrapFrame guarantee.
    let (r12, r13, r14, r15) = unsafe { ((*frame).r12, (*frame).r13, (*frame).r14, (*frame).r15) };
    let armed = vector == PAGE_FAULT_VECTOR
        && cr2 == FAULT_PROBE_ADDRESS
        && error_code == 0
        && FAULT_TEST_ARMED.swap(false, Ordering::SeqCst);
    let recovery = if armed {
        FAULT_RECOVERY_RIP.load(Ordering::SeqCst)
    } else {
        0
    };
    let recovered = armed && recovery != 0;

    kprintln!(
        "RUSTYOS_KERNEL_EXCEPTION vector={} name={} error=0x{:x} rip=0x{:x} cs=0x{:x} rflags=0x{:x} cr2=0x{:x} rsp=0x{:x} recovered={}",
        vector,
        name,
        error_code,
        rip,
        cs,
        rflags,
        cr2,
        rsp,
        recovered
    );

    kprintln!(
        "RUSTYOS_KERNEL_REGISTERS rax=0x{:x} rbx=0x{:x} rcx=0x{:x} rdx=0x{:x} rsi=0x{:x} rdi=0x{:x} rbp=0x{:x} rsp=0x{:x} r8=0x{:x} r9=0x{:x} r10=0x{:x} r11=0x{:x} r12=0x{:x} r13=0x{:x} r14=0x{:x} r15=0x{:x}",
        rax,
        rbx,
        rcx,
        rdx,
        rsi,
        rdi,
        rbp,
        rsp,
        r8,
        r9,
        r10,
        r11,
        r12,
        r13,
        r14,
        r15
    );

    if recovered {
        FAULT_LAST_VECTOR.store(vector, Ordering::SeqCst);
        FAULT_LAST_ERROR.store(error_code, Ordering::SeqCst);
        FAULT_LAST_RIP.store(rip, Ordering::SeqCst);
        FAULT_LAST_CS.store(cs, Ordering::SeqCst);
        FAULT_LAST_RFLAGS.store(rflags, Ordering::SeqCst);
        FAULT_LAST_RSP.store(rsp, Ordering::SeqCst);
        FAULT_LAST_CR2.store(cr2, Ordering::SeqCst);
        FAULT_HIT.store(true, Ordering::SeqCst);
        // SAFETY: The frame belongs to the current interrupt and is writable.
        // Resuming at the recovery label skips the faulting load and returns
        // through `iretq` with the original stack and flags restored.
        unsafe {
            (*frame).rip = recovery;
        }
        return frame;
    }

    let details = crate::panic_screen::ExceptionDetails {
        vector,
        name,
        error: error_code,
        rip,
        cs,
        rflags,
        cr2,
        rsp,
        registers: [
            rax, rbx, rcx, rdx, rsi, rdi, rbp, rsp, r8, r9, r10, r11, r12, r13, r14, r15,
        ],
    };
    let screen = crate::panic_screen::show_exception(&details);
    kprintln!(
        "RUSTYOS_KERNEL_CRASH_SCREEN ok={} source=exception vector={} name={} width={} height={} title={} details={} registers={}",
        screen.ok,
        vector,
        name,
        screen.width,
        screen.height,
        screen.title,
        screen.details,
        screen.registers
    );
    kprintln!(
        "RUSTYOS_KERNEL_PANIC unhandled exception vector={} name={} error=0x{:x} rip=0x{:x} cr2=0x{:x}",
        vector,
        name,
        error_code,
        rip,
        cr2
    );
    halt_forever()
}

/// Trigger one controlled page fault and verify its diagnostics and recovery.
pub fn run_fault_test() -> Result<FaultTestResult, &'static str> {
    if FAULT_TEST_ARMED.load(Ordering::SeqCst) {
        return Err("already-armed");
    }
    let recovery_fn: unsafe extern "C" fn() = rustyos_fault_recovery;
    let recovery = recovery_fn as usize as u64;
    if recovery == 0 {
        return Err("no-recovery");
    }
    FAULT_RECOVERY_RIP.store(recovery, Ordering::SeqCst);
    FAULT_HIT.store(false, Ordering::SeqCst);
    FAULT_LAST_VECTOR.store(0, Ordering::SeqCst);
    FAULT_LAST_ERROR.store(0, Ordering::SeqCst);
    FAULT_LAST_RIP.store(0, Ordering::SeqCst);
    FAULT_LAST_CS.store(0, Ordering::SeqCst);
    FAULT_LAST_RFLAGS.store(0, Ordering::SeqCst);
    FAULT_LAST_RSP.store(0, Ordering::SeqCst);
    FAULT_LAST_CR2.store(0, Ordering::SeqCst);
    FAULT_TEST_ARMED.store(true, Ordering::SeqCst);

    // SAFETY: The probe reads an unmapped low virtual address (0x1000). The
    // armed page-fault handler records diagnostics and redirects RIP to the
    // recovery label, which returns here with the stack restored.
    unsafe {
        rustyos_fault_probe();
    }

    let hit = FAULT_HIT.swap(false, Ordering::SeqCst);
    let still_armed = FAULT_TEST_ARMED.swap(false, Ordering::SeqCst);
    if !hit || still_armed {
        return Err("no-fault");
    }
    let vector = FAULT_LAST_VECTOR.load(Ordering::SeqCst);
    let error = FAULT_LAST_ERROR.load(Ordering::SeqCst);
    let rip = FAULT_LAST_RIP.load(Ordering::SeqCst);
    let cs = FAULT_LAST_CS.load(Ordering::SeqCst);
    let rflags = FAULT_LAST_RFLAGS.load(Ordering::SeqCst);
    let rsp = FAULT_LAST_RSP.load(Ordering::SeqCst);
    let cr2 = FAULT_LAST_CR2.load(Ordering::SeqCst);
    let result = FaultTestResult {
        vector,
        name: exception_name(vector),
        cr2,
        error,
        recovered: true,
        cs,
        rip,
        rflags,
        rsp,
    };
    if !result.ok() {
        return Err("bad-fault-record");
    }
    Ok(result)
}
