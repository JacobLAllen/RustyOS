//! Phase 8 ring-3 memory test program.
//!
//! Exercises brk growth and shrink, anonymous mmap, fixed mmap, unmap,
//! mprotect, W^X rejection, invalid protection rejection, range errors, and
//! zero-filled pages. Exits with 0x800d on success and 0x80ff on failure.

#![no_std]
#![no_main]

#[path = "sys.rs"]
mod sys;

use core::panic::PanicInfo;

const EXIT_CODE: u64 = 0x800d;
const FAIL_CODE: u64 = 0x80ff;
const FIXED_ADDRESS: u64 = 0x4f00_0000;
const UNMAPPED_ADDRESS: u64 = 0x4e00_0000;

fn byte_at(address: u64) -> u8 {
    // SAFETY: The caller checks that the address belongs to a mapped page.
    unsafe { core::ptr::read_volatile(address as *const u8) }
}

fn write_byte(address: u64, value: u8) {
    // SAFETY: The caller checks that the address belongs to a writable page.
    unsafe { core::ptr::write_volatile(address as *mut u8, value) };
}

fn page_all_zero(page: u64) -> bool {
    let mut offset = 0u64;
    while offset < sys::PAGE_SIZE {
        if byte_at(page + offset) != 0 {
            return false;
        }
        offset += 1;
    }
    true
}

fn check_and_write(page: u64, seed: u8) -> bool {
    if !page_all_zero(page) {
        return false;
    }
    let mut offset = 0u64;
    while offset < sys::PAGE_SIZE {
        write_byte(page + offset, seed.wrapping_add(offset as u8));
        offset += 1;
    }
    offset = 0;
    while offset < sys::PAGE_SIZE {
        if byte_at(page + offset) != seed.wrapping_add(offset as u8) {
            return false;
        }
        offset += 1;
    }
    true
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut ok = true;

    // brk: query, grow, verify zero-filled pages, shrink, and reject bad sizes.
    let initial = sys::brk(0);
    if initial <= 0x400000 || initial as u64 & (sys::PAGE_SIZE - 1) != 0 {
        sys::exit(FAIL_CODE);
    }
    let base = initial as u64;
    if sys::brk(base - sys::PAGE_SIZE) != initial {
        ok = false;
    }
    let too_high = base + sys::MAX_BRK_PAGES * sys::PAGE_SIZE + 1;
    if sys::brk(too_high) != initial {
        ok = false;
    }
    let grown_two = base + 2 * sys::PAGE_SIZE;
    if sys::brk(grown_two) != grown_two as i64 {
        ok = false;
    }
    if !check_and_write(base, 0x11) || !check_and_write(base + sys::PAGE_SIZE, 0x22) {
        ok = false;
    }
    let grown_three = base + 3 * sys::PAGE_SIZE;
    if sys::brk(grown_three) != grown_three as i64 {
        ok = false;
    }
    if !check_and_write(base + 2 * sys::PAGE_SIZE, 0x33) {
        ok = false;
    }
    if sys::brk(grown_two) != grown_two as i64 {
        ok = false;
    }
    if sys::brk(base) != initial {
        ok = false;
    }

    // mmap: anonymous zeroed pages, parameter checks, fixed mapping, and reuse.
    if sys::mmap(0, 0, sys::PROT_READ | sys::PROT_WRITE) != sys::ERR_BAD_RANGE {
        ok = false;
    }
    if sys::mmap(
        0,
        sys::PAGE_SIZE,
        sys::PROT_READ | sys::PROT_WRITE | sys::PROT_EXEC,
    ) != sys::ERR_PERM
    {
        ok = false;
    }
    if sys::mmap(0, sys::PAGE_SIZE, 0) != sys::ERR_INVALID {
        ok = false;
    }
    let region = sys::mmap(0, 3 * sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE);
    if region < sys::USER_MMAP_BASE as i64 || region >= sys::USER_MMAP_LIMIT as i64 {
        ok = false;
    }
    let region = region as u64;
    if region & (sys::PAGE_SIZE - 1) != 0 {
        ok = false;
    }
    if !check_and_write(region, 0x44)
        || !check_and_write(region + sys::PAGE_SIZE, 0x55)
        || !check_and_write(region + 2 * sys::PAGE_SIZE, 0x66)
    {
        ok = false;
    }
    if sys::mmap(region, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE) != sys::ERR_BAD_RANGE {
        ok = false;
    }
    let fixed = sys::mmap(FIXED_ADDRESS, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE);
    if fixed != FIXED_ADDRESS as i64 {
        ok = false;
    }
    if !check_and_write(FIXED_ADDRESS, 0x77) {
        ok = false;
    }

    // mprotect: reject W+X and invalid protection, switch to read-only and
    // back without moving the frame, and reject unmapped or unaligned ranges.
    if sys::mprotect(
        FIXED_ADDRESS,
        sys::PAGE_SIZE,
        sys::PROT_READ | sys::PROT_WRITE | sys::PROT_EXEC,
    ) != sys::ERR_PERM
    {
        ok = false;
    }
    if sys::mprotect(FIXED_ADDRESS, sys::PAGE_SIZE, 0) != sys::ERR_INVALID {
        ok = false;
    }
    if sys::mprotect(FIXED_ADDRESS, sys::PAGE_SIZE, sys::PROT_READ) != 0 {
        ok = false;
    }
    if byte_at(FIXED_ADDRESS) != 0x77 {
        ok = false;
    }
    if sys::mprotect(FIXED_ADDRESS, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE) != 0 {
        ok = false;
    }
    write_byte(FIXED_ADDRESS, 0x88);
    if byte_at(FIXED_ADDRESS) != 0x88 {
        ok = false;
    }
    if sys::mprotect(FIXED_ADDRESS + 1, sys::PAGE_SIZE, sys::PROT_READ) != sys::ERR_BAD_RANGE {
        ok = false;
    }
    if sys::mprotect(UNMAPPED_ADDRESS, sys::PAGE_SIZE, sys::PROT_READ) != sys::ERR_BAD_RANGE {
        ok = false;
    }

    // unmap: reject bad arguments, unmap idempotently, and remap the address.
    if sys::unmap(FIXED_ADDRESS, 0) != sys::ERR_BAD_RANGE {
        ok = false;
    }
    if sys::unmap(FIXED_ADDRESS + 1, sys::PAGE_SIZE) != sys::ERR_BAD_RANGE {
        ok = false;
    }
    if sys::unmap(FIXED_ADDRESS, sys::PAGE_SIZE) != 0 {
        ok = false;
    }
    if sys::unmap(FIXED_ADDRESS, sys::PAGE_SIZE) != 0 {
        ok = false;
    }
    if sys::mmap(FIXED_ADDRESS, sys::PAGE_SIZE, sys::PROT_READ | sys::PROT_WRITE)
        != FIXED_ADDRESS as i64
    {
        ok = false;
    }
    if !check_and_write(FIXED_ADDRESS, 0x99) {
        ok = false;
    }
    if sys::unmap(region, 2 * sys::PAGE_SIZE) != 0 {
        ok = false;
    }
    if sys::unmap(region + 2 * sys::PAGE_SIZE, sys::PAGE_SIZE) != 0 {
        ok = false;
    }
    if sys::mmap(region, sys::PAGE_SIZE, sys::PROT_READ) != region as i64 {
        ok = false;
    }
    if !page_all_zero(region) {
        ok = false;
    }
    if sys::unmap(FIXED_ADDRESS, sys::PAGE_SIZE) != 0 {
        ok = false;
    }
    if sys::unmap(region, sys::PAGE_SIZE) != 0 {
        ok = false;
    }
    if sys::brk(0) != initial {
        ok = false;
    }

    if ok {
        sys::exit(EXIT_CODE)
    } else {
        sys::exit(FAIL_CODE)
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    sys::exit(FAIL_CODE)
}
