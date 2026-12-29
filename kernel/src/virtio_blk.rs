//! Legacy virtio-blk PCI block driver (queue 0, polling completion).
//!
//! The driver finds a transitional virtio block device (PCI ID 1af4:1001),
//! enables I/O and bus-master access, negotiates the flush feature, and sets
//! up one legacy virtqueue at the device queue size (256 entries on QEMU) in
//! statically allocated, page-aligned kernel memory. Legacy QEMU keeps the
//! device's maximum queue size even if the driver writes QueueNum, so the
//! ring layout is derived from the size read back. Requests are synchronous:
//! one request is queued at a time
//! and completion is observed by polling the used ring. Device interrupts are
//! not used, so the legacy PIC mask stays unchanged.
//!
//! All requests use three descriptors: a 16-byte request header, one 4096-byte
//! data block (for reads and writes), and a one-byte status result. Flush
//! requests use only a header and status byte.

use core::ptr::addr_of_mut;
use core::sync::atomic::{fence, Ordering};

use crate::block::{BlockDevice, BLOCK_SIZE};
use crate::limine;
use crate::pci;
use crate::port::{inb, inl, inw, io_wait, outb, outl, outw};

const VIRTIO_VENDOR: u16 = 0x1af4;
const VIRTIO_BLK_LEGACY: u16 = 0x1001;
const VIRTIO_BLK_MODERN: u16 = 0x1042;

const REG_DEVICE_FEATURES: u16 = 0x00;
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_QUEUE_PFN: u16 = 0x08;
const REG_QUEUE_SIZE: u16 = 0x0c;
const REG_QUEUE_SELECT: u16 = 0x0e;
const REG_QUEUE_NOTIFY: u16 = 0x10;
const REG_DEVICE_STATUS: u16 = 0x12;
const REG_CONFIG: u16 = 0x14;

const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;

const FEATURE_FLUSH: u32 = 1 << 9;
const FEATURE_RO: u32 = 1 << 5;

const REQ_IN: u32 = 0;
const REQ_OUT: u32 = 1;
const REQ_FLUSH: u32 = 4;

const VRING_DESC_F_NEXT: u16 = 1;
const VRING_DESC_F_WRITE: u16 = 2;

const MAX_QUEUE_SIZE: u16 = 256;
const QUEUE_BYTES: usize = 4 * BLOCK_SIZE;
const NOTE_DESC: usize = 0;

const IO_HEADER_OFFSET: usize = 0;
const IO_DATA_OFFSET: usize = 64;
const IO_STATUS_OFFSET: usize = 64 + BLOCK_SIZE;
const IO_BYTES: usize = 2 * BLOCK_SIZE;
const SECTORS_PER_BLOCK: u64 = (BLOCK_SIZE / 512) as u64;

#[repr(C, align(4096))]
struct AlignedPages<const N: usize>([u8; N]);

static mut VIRTQUEUE: AlignedPages<QUEUE_BYTES> = AlignedPages([0; QUEUE_BYTES]);
static mut IO_BUFFER: AlignedPages<IO_BYTES> = AlignedPages([0; IO_BYTES]);

fn queue_ptr() -> *mut u8 {
    // SAFETY: The pointer only names the static DMA buffer; callers access it
    // under the single global volume lock or during single-threaded probe.
    unsafe { addr_of_mut!(VIRTQUEUE.0).cast::<u8>() }
}

fn io_ptr() -> *mut u8 {
    // SAFETY: The pointer only names the static DMA buffer; callers access it
    // under the single global volume lock or during single-threaded probe.
    unsafe { addr_of_mut!(IO_BUFFER.0).cast::<u8>() }
}

fn kernel_physical(virtual_address: u64) -> Result<u64, &'static str> {
    let executable = limine::executable_address()?;
    if virtual_address < executable.virtual_base {
        return Err("bad-dma-address");
    }
    let physical = executable
        .physical_base
        .checked_add(virtual_address - executable.virtual_base)
        .ok_or("bad-dma-address")?;
    if physical >= (1u64 << 44) {
        return Err("dma-too-high");
    }
    Ok(physical)
}

// SAFETY: The legacy virtqueue lives in page-aligned kernel memory cleared
// before queue setup. Offsets are inside the four allocated queue pages and
// aligned for each field width.
unsafe fn write_u16(base: *mut u8, offset: usize, value: u16) {
    // SAFETY: The caller guarantees a valid, aligned offset in the buffer.
    unsafe {
        core::ptr::write_volatile(base.add(offset).cast::<u16>(), value);
    }
}

unsafe fn write_u32(base: *mut u8, offset: usize, value: u32) {
    // SAFETY: The caller guarantees a valid, aligned offset in the buffer.
    unsafe {
        core::ptr::write_volatile(base.add(offset).cast::<u32>(), value);
    }
}

unsafe fn write_u64(base: *mut u8, offset: usize, value: u64) {
    // SAFETY: The caller guarantees a valid, aligned offset in the buffer.
    unsafe {
        core::ptr::write_volatile(base.add(offset).cast::<u64>(), value);
    }
}

unsafe fn read_u16(base: *mut u8, offset: usize) -> u16 {
    // SAFETY: The caller guarantees a valid, aligned offset in the buffer.
    unsafe { core::ptr::read_volatile(base.add(offset).cast::<u16>()) }
}

unsafe fn read_u32(base: *mut u8, offset: usize) -> u32 {
    // SAFETY: The caller guarantees a valid, aligned offset in the buffer.
    unsafe { core::ptr::read_volatile(base.add(offset).cast::<u32>()) }
}

unsafe fn write_desc(
    queue: *mut u8,
    index: usize,
    address: u64,
    length: u32,
    flags: u16,
    next: u16,
) {
    let base = index * 16;
    // SAFETY: `index < MAX_QUEUE_SIZE` and the descriptor table is 16-byte
    // aligned at the start of the queue pages.
    unsafe {
        write_u64(queue, base, address);
        write_u32(queue, base + 8, length);
        write_u16(queue, base + 12, flags);
        write_u16(queue, base + 14, next);
    }
}

/// A probed and initialized legacy virtio-blk device.
pub struct VirtioBlk {
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub io_base: u16,
    pub device_features: u32,
    pub queue_size: u16,
    pub flush: bool,
    pub capacity_sectors: u64,
    pub total_blocks: u64,
    io_phys: u64,
    avail_offset: usize,
    used_offset: usize,
    avail_idx: u16,
    last_used: u16,
}

impl VirtioBlk {
    fn io(
        &mut self,
        request_type: u32,
        block: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), &'static str> {
        let valid_buffer = match request_type {
            REQ_IN => input.is_empty() && output.len() == BLOCK_SIZE,
            REQ_OUT => input.len() == BLOCK_SIZE && output.is_empty(),
            REQ_FLUSH => input.is_empty() && output.is_empty(),
            _ => false,
        };
        if !valid_buffer {
            return Err("bad-block-buffer");
        }
        let sector = block.checked_mul(SECTORS_PER_BLOCK).ok_or("bad-block")?;
        let io = io_ptr();
        // SAFETY: The IO buffer is a static aligned page range owned by this
        // driver, and all offsets stay inside it.
        unsafe {
            write_u32(io, IO_HEADER_OFFSET, request_type);
            write_u32(io, IO_HEADER_OFFSET + 4, 0);
            write_u64(io, IO_HEADER_OFFSET + 8, sector);
            core::ptr::write_volatile(io.add(IO_STATUS_OFFSET), 0xff);
            if request_type == REQ_OUT {
                core::ptr::copy_nonoverlapping(input.as_ptr(), io.add(IO_DATA_OFFSET), BLOCK_SIZE);
            }
            let queue = queue_ptr();
            let header_phys = self.io_phys;
            let data_phys = self.io_phys + IO_DATA_OFFSET as u64;
            let status_phys = self.io_phys + IO_STATUS_OFFSET as u64;
            write_desc(queue, NOTE_DESC, header_phys, 16, VRING_DESC_F_NEXT, 1);
            if request_type == REQ_FLUSH {
                write_desc(queue, 1, status_phys, 1, VRING_DESC_F_WRITE, 0);
            } else {
                let data_flags = VRING_DESC_F_NEXT
                    | if request_type == REQ_IN {
                        VRING_DESC_F_WRITE
                    } else {
                        0
                    };
                write_desc(queue, 1, data_phys, BLOCK_SIZE as u32, data_flags, 2);
                write_desc(queue, 2, status_phys, 1, VRING_DESC_F_WRITE, 0);
            }
            let queue_size = self.queue_size as usize;
            let ring_slot = self.avail_offset + 4 + (self.avail_idx as usize % queue_size) * 2;
            write_u16(queue, ring_slot, NOTE_DESC as u16);
            self.avail_idx = self.avail_idx.wrapping_add(1);
            write_u16(queue, self.avail_offset + 2, self.avail_idx);
        }
        fence(Ordering::SeqCst);
        // SAFETY: `io_base` is the probed legacy virtio BAR with a 16-bit
        // queue-notify register.
        unsafe {
            outw(self.io_base + REG_QUEUE_NOTIFY, 0);
        }

        let expected = self.last_used.wrapping_add(1);
        let mut spins = 0u64;
        loop {
            // SAFETY: The used ring lives in the static queue pages.
            let current = unsafe { read_u16(queue_ptr(), self.used_offset + 2) };
            if current == expected {
                break;
            }
            spins += 1;
            if spins > 50_000_000 {
                return Err("io-timeout");
            }
            core::hint::spin_loop();
        }
        // SAFETY: The completion entry at this slot was written by the device
        // before it advanced the used index.
        let (used_id, used_len) = unsafe {
            let queue = queue_ptr();
            let entry =
                self.used_offset + 4 + (self.last_used as usize % self.queue_size as usize) * 8;
            (read_u32(queue, entry), read_u32(queue, entry + 4))
        };
        self.last_used = expected;
        if used_id != NOTE_DESC as u32 {
            return Err("bad-used-id");
        }
        let expected_len = if request_type == REQ_IN {
            (BLOCK_SIZE + 1) as u32
        } else {
            1
        };
        if used_len != expected_len {
            return Err("bad-used-len");
        }
        // SAFETY: The status byte is in the static IO buffer and is written by
        // the device for every request.
        let status = unsafe { core::ptr::read_volatile(io_ptr().add(IO_STATUS_OFFSET)) };
        if status != 0 {
            return Err(if status == 1 {
                "io-error"
            } else {
                "io-unsupported"
            });
        }
        if request_type == REQ_IN {
            // SAFETY: The device wrote BLOCK_SIZE bytes at IO_DATA_OFFSET and
            // the caller supplied a matching buffer.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    io_ptr().add(IO_DATA_OFFSET).cast_const(),
                    output.as_mut_ptr(),
                    BLOCK_SIZE,
                );
            }
        }
        Ok(())
    }
}

/// Probe PCI for a legacy virtio-blk device and initialize queue 0.
pub fn probe() -> Result<VirtioBlk, &'static str> {
    let device = match pci::find_device(VIRTIO_VENDOR, VIRTIO_BLK_LEGACY) {
        Some(device) => device,
        None => {
            if pci::find_device(VIRTIO_VENDOR, VIRTIO_BLK_MODERN).is_some() {
                return Err("unsupported-modern-device");
            }
            return Err("no-virtio-blk");
        }
    };
    if device.io_bar0 == 0 || device.io_bar0 > 0xffff {
        return Err("bad-io-bar");
    }
    let io_base = device.io_bar0 as u16;
    let (bus, slot, function) = device.location();
    device.enable_io_and_bus_master();

    // Reset the device and wait for it to acknowledge the reset state.
    // SAFETY: The probed virtio BAR provides the legacy register layout.
    unsafe {
        outb(io_base + REG_DEVICE_STATUS, 0);
        io_wait();
    }
    let mut reset_wait = 0u32;
    // SAFETY: Same legacy device registers.
    while unsafe { inb(io_base + REG_DEVICE_STATUS) } != 0 {
        reset_wait += 1;
        if reset_wait > 100_000 {
            return Err("reset-failed");
        }
        core::hint::spin_loop();
    }

    // SAFETY: The legacy virtio register file starts at BAR0.
    unsafe {
        outb(
            io_base + REG_DEVICE_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER,
        );
        let host_features = inl(io_base + REG_DEVICE_FEATURES);
        if host_features & FEATURE_RO != 0 {
            return Err("read-only-device");
        }
        if host_features & FEATURE_FLUSH == 0 {
            return Err("no-flush");
        }
        outl(io_base + REG_GUEST_FEATURES, FEATURE_FLUSH);

        outw(io_base + REG_QUEUE_SELECT, 0);
        let max_queue = inw(io_base + REG_QUEUE_SIZE);
        // Legacy QEMU keeps the queue at the device maximum even after a write
        // to QueueNum, so size the ring from the value read back.
        outw(io_base + REG_QUEUE_SIZE, max_queue);
        let queue_size = inw(io_base + REG_QUEUE_SIZE);
        if !(2..=MAX_QUEUE_SIZE).contains(&queue_size) || !queue_size.is_power_of_two() {
            return Err("queue-size-unsupported");
        }
        let queue_size_usize = queue_size as usize;
        let desc_bytes = queue_size_usize * 16;
        let avail_offset = desc_bytes;
        let used_offset =
            (avail_offset + 4 + queue_size_usize * 2 + 2).next_multiple_of(BLOCK_SIZE);
        if used_offset + 4 + queue_size_usize * 8 + 2 > QUEUE_BYTES {
            return Err("queue-too-large");
        }
        let queue_virt = queue_ptr() as u64;
        let io_virt = io_ptr() as u64;
        let queue_phys = kernel_physical(queue_virt)?;
        let io_phys = kernel_physical(io_virt)?;
        if !queue_phys.is_multiple_of(BLOCK_SIZE as u64)
            || !io_phys.is_multiple_of(BLOCK_SIZE as u64)
        {
            return Err("bad-dma-alignment");
        }
        let pfn = queue_phys >> 12;
        if pfn > u64::from(u32::MAX) {
            return Err("dma-too-high");
        }
        core::ptr::write_bytes(queue_ptr(), 0, QUEUE_BYTES);
        core::ptr::write_bytes(io_ptr(), 0, IO_BYTES);
        outl(io_base + REG_QUEUE_PFN, pfn as u32);
        outb(
            io_base + REG_DEVICE_STATUS,
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK,
        );

        let capacity_low = u64::from(inl(io_base + REG_CONFIG));
        let capacity_high = u64::from(inl(io_base + REG_CONFIG + 4));
        let capacity_sectors = capacity_low | (capacity_high << 32);
        if capacity_sectors < SECTORS_PER_BLOCK {
            return Err("disk-too-small");
        }
        let total_blocks = capacity_sectors / SECTORS_PER_BLOCK;
        Ok(VirtioBlk {
            bus,
            slot,
            function,
            io_base,
            device_features: host_features,
            queue_size,
            flush: true,
            capacity_sectors,
            total_blocks,
            io_phys,
            avail_offset,
            used_offset,
            avail_idx: 0,
            last_used: 0,
        })
    }
}

impl BlockDevice for VirtioBlk {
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
        self.io(REQ_IN, block, &[], buffer)
    }

    fn write_block(&mut self, block: u64, data: &[u8]) -> Result<(), &'static str> {
        if data.len() != BLOCK_SIZE {
            return Err("bad-block-buffer");
        }
        if block >= self.total_blocks {
            return Err("bad-block");
        }
        self.io(REQ_OUT, block, data, &mut [])
    }

    fn flush(&mut self) -> Result<(), &'static str> {
        self.io(REQ_FLUSH, 0, &[], &mut [])
    }
}
