//! Block-device trait shared by the virtio-blk driver and file-system tests.
//!
//! Devices move fixed 4096-byte blocks. Reads and writes are synchronous and
//! cover exactly one block. `flush` orders all earlier writes before it.

/// Writable file-system block size in bytes.
pub const BLOCK_SIZE: usize = 4096;

/// A synchronous block device.
pub trait BlockDevice {
    /// Number of 4096-byte blocks on the device.
    fn block_count(&self) -> u64;

    /// Read one block into `buffer`. `buffer.len()` must equal `BLOCK_SIZE`.
    fn read_block(&mut self, block: u64, buffer: &mut [u8]) -> Result<(), &'static str>;

    /// Write one block from `data`. `data.len()` must equal `BLOCK_SIZE`.
    fn write_block(&mut self, block: u64, data: &[u8]) -> Result<(), &'static str>;

    /// Wait until all earlier writes are on stable storage.
    fn flush(&mut self) -> Result<(), &'static str>;
}
