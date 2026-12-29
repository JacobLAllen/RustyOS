//! Minimal PCI configuration-space access for the legacy virtio driver.
//!
//! Configuration mechanism #1 uses I/O ports 0xCF8 and 0xCFC. The scanner
//! checks buses 0..=7, every slot, and every function for the requested
//! vendor and device ID.

use crate::port::{inl, outl};

const CONFIG_ADDRESS: u16 = 0xcf8;
const CONFIG_DATA: u16 = 0xcfc;
const MAX_SCAN_BUS: u8 = 7;
const VENDOR_NONE: u16 = 0xffff;
const COMMAND_IO_SPACE: u32 = 1 << 0;
const COMMAND_BUS_MASTER: u32 = 1 << 2;

/// One PCI function found by the scanner.
#[derive(Clone, Copy)]
pub struct PciDevice {
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    /// I/O base address from BAR0, if BAR0 is an I/O BAR.
    pub io_bar0: u32,
}

impl PciDevice {
    fn address(&self, offset: u8) -> u32 {
        0x8000_0000
            | (u32::from(self.bus) << 16)
            | (u32::from(self.slot) << 11)
            | (u32::from(self.function) << 8)
            | u32::from(offset & 0xfc)
    }

    /// Read one 32-bit PCI configuration register.
    pub fn read_u32(&self, offset: u8) -> u32 {
        // SAFETY: Ports 0xCF8 and 0xCFC are the standard PCI configuration
        // mechanism #1 ports on x86-64.
        unsafe {
            outl(CONFIG_ADDRESS, self.address(offset));
            inl(CONFIG_DATA)
        }
    }

    /// Write one 32-bit PCI configuration register.
    pub fn write_u32(&self, offset: u8, value: u32) {
        // SAFETY: Ports 0xCF8 and 0xCFC are the standard PCI configuration
        // mechanism #1 ports on x86-64.
        unsafe {
            outl(CONFIG_ADDRESS, self.address(offset));
            outl(CONFIG_DATA, value);
        }
    }

    /// Enable I/O space decoding and bus-master DMA for this function.
    pub fn enable_io_and_bus_master(&self) {
        let command = self.read_u32(4);
        self.write_u32(4, command | COMMAND_IO_SPACE | COMMAND_BUS_MASTER);
    }

    /// Human-readable bus/slot/function value for boot markers.
    pub fn location(&self) -> (u8, u8, u8) {
        (self.bus, self.slot, self.function)
    }
}

fn read_u32_raw(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
    let address = 0x8000_0000
        | (u32::from(bus) << 16)
        | (u32::from(slot) << 11)
        | (u32::from(function) << 8)
        | u32::from(offset & 0xfc);
    // SAFETY: Ports 0xCF8 and 0xCFC are the standard PCI configuration
    // mechanism #1 ports on x86-64.
    unsafe {
        outl(CONFIG_ADDRESS, address);
        inl(CONFIG_DATA)
    }
}

/// Find the first PCI function with the requested vendor and device ID.
pub fn find_device(vendor: u16, device: u16) -> Option<PciDevice> {
    for bus in 0..=MAX_SCAN_BUS {
        for slot in 0..32u8 {
            for function in 0..8u8 {
                let identity = read_u32_raw(bus, slot, function, 0);
                let found_vendor = (identity & 0xffff) as u16;
                if found_vendor == VENDOR_NONE {
                    if function == 0 {
                        // A missing function 0 means no functions on this slot.
                        break;
                    }
                    continue;
                }
                let found_device = (identity >> 16) as u16;
                if found_vendor == vendor && found_device == device {
                    let raw_bar0 = read_u32_raw(bus, slot, function, 0x10);
                    let io_bar0 = if raw_bar0 & 1 != 0 {
                        raw_bar0 & !0x3
                    } else {
                        0
                    };
                    return Some(PciDevice {
                        bus,
                        slot,
                        function,
                        io_bar0,
                    });
                }
                if function == 0 {
                    let header = read_u32_raw(bus, slot, 0, 0x0c);
                    if header & (1 << 23) == 0 {
                        break;
                    }
                }
            }
        }
    }
    None
}
