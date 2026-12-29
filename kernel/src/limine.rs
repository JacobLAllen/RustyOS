//! Limine boot protocol requests and response readers.
//!
//! Requests and the base revision tag live in `.limine_requests` between the
//! protocol request start and end markers so Limine 12 can find them in the
//! loaded ELF image.

use core::ptr::addr_of;

const COMMON_MAGIC_0: u64 = 0xc7b1dd30df4c8b88;
const COMMON_MAGIC_1: u64 = 0x0a82e883a194f07b;

const BASE_REVISION_MAGIC_0: u64 = 0xf9562b2d5c95a6c8;
const BASE_REVISION_MAGIC_1: u64 = 0x6a7b384944536bdc;

/// Limine base revision requested by this kernel.
pub const REQUESTED_BASE_REVISION: u64 = 3;

const BOOTLOADER_INFO_REQUEST_ID: [u64; 4] = [
    COMMON_MAGIC_0,
    COMMON_MAGIC_1,
    0xf55038d8e2a1202f,
    0x279426fcf5f59740,
];
const FRAMEBUFFER_REQUEST_ID: [u64; 4] = [
    COMMON_MAGIC_0,
    COMMON_MAGIC_1,
    0x9d5827dcd881dd75,
    0xa3148604f6fab11b,
];
const MEMMAP_REQUEST_ID: [u64; 4] = [
    COMMON_MAGIC_0,
    COMMON_MAGIC_1,
    0x67cf3d9d378a806f,
    0xe304acdfc50c3c62,
];
const HHDM_REQUEST_ID: [u64; 4] = [
    COMMON_MAGIC_0,
    COMMON_MAGIC_1,
    0x48dcf1cb8ad2b852,
    0x63984e959a98244b,
];
const EXECUTABLE_ADDRESS_REQUEST_ID: [u64; 4] = [
    COMMON_MAGIC_0,
    COMMON_MAGIC_1,
    0x71ba76863cc55f63,
    0xb2644a48c516a487,
];
const MODULE_REQUEST_ID: [u64; 4] = [
    COMMON_MAGIC_0,
    COMMON_MAGIC_1,
    0x3e7e279702be32af,
    0xca1c4f3bd1280cee,
];

/// Limine memory map entry type for usable RAM.
pub const MEMMAP_USABLE: u64 = 0;
/// Limine memory map entry type for bootloader-reclaimable memory.
pub const MEMMAP_BOOTLOADER_RECLAIMABLE: u64 = 5;
/// Limine memory map entry type for the executable and modules.
pub const MEMMAP_EXECUTABLE_AND_MODULES: u64 = 6;
/// Limine memory map entry type for framebuffer memory.
pub const MEMMAP_FRAMEBUFFER: u64 = 7;
const MAX_MEMMAP_ENTRIES: u64 = 4096;

#[repr(C)]
struct BootloaderInfoRequest {
    id: [u64; 4],
    revision: u64,
    response: *const BootloaderInfoResponse,
}

#[repr(C)]
struct BootloaderInfoResponse {
    revision: u64,
    name: *const u8,
    version: *const u8,
}

#[repr(C)]
struct FramebufferRequest {
    id: [u64; 4],
    revision: u64,
    response: *const FramebufferResponse,
}

#[repr(C)]
struct FramebufferResponse {
    revision: u64,
    framebuffer_count: u64,
    framebuffers: *const *const Framebuffer,
}

// Prefix of struct limine_framebuffer through unused[7]. The request uses
// revision 0; Limine fills the full structure and these leading fields have the
// same offsets in every protocol revision.
#[repr(C)]
struct Framebuffer {
    address: *const u8,
    width: u64,
    height: u64,
    pitch: u64,
    bpp: u16,
    memory_model: u8,
    red_mask_size: u8,
    red_mask_shift: u8,
    green_mask_size: u8,
    green_mask_shift: u8,
    blue_mask_size: u8,
    blue_mask_shift: u8,
    unused: [u8; 7],
}

#[repr(C)]
struct MemmapRequest {
    id: [u64; 4],
    revision: u64,
    response: *const MemmapResponse,
}

#[repr(C)]
struct MemmapResponse {
    revision: u64,
    entry_count: u64,
    entries: *const *const MemmapEntry,
}

#[repr(C)]
struct MemmapEntry {
    base: u64,
    length: u64,
    entry_type: u64,
}

#[repr(C)]
struct HhdmRequest {
    id: [u64; 4],
    revision: u64,
    response: *const HhdmResponse,
}

#[repr(C)]
struct HhdmResponse {
    revision: u64,
    offset: u64,
}

#[repr(C)]
struct ExecutableAddressRequest {
    id: [u64; 4],
    revision: u64,
    response: *const ExecutableAddressResponse,
}

#[repr(C)]
struct ExecutableAddressResponse {
    revision: u64,
    physical_base: u64,
    virtual_base: u64,
}

#[repr(C)]
struct ModuleRequest {
    id: [u64; 4],
    revision: u64,
    response: *const ModuleResponse,
}

#[repr(C)]
struct ModuleResponse {
    revision: u64,
    module_count: u64,
    modules: *const *const Module,
}

// Prefix of struct limine_file through the path pointer. The request uses
// revision 0; Limine fills the full structure and these leading fields have the
// same offsets in every protocol revision.
#[repr(C)]
struct Module {
    revision: u64,
    address: *const u8,
    size: u64,
    path: *const u8,
}

#[used]
#[link_section = ".limine_requests_start"]
static REQUESTS_START: [u64; 4] = [
    0xf6b8f4b39de7d1ae,
    0xfab91a6940fcb9cf,
    0x785c6ed015d3e316,
    0x181e920a7852b9d9,
];

#[used]
#[link_section = ".limine_requests"]
static mut BASE_REVISION: [u64; 3] = [
    BASE_REVISION_MAGIC_0,
    BASE_REVISION_MAGIC_1,
    REQUESTED_BASE_REVISION,
];

#[used]
#[link_section = ".limine_requests"]
static mut BOOTLOADER_INFO_REQUEST: BootloaderInfoRequest = BootloaderInfoRequest {
    id: BOOTLOADER_INFO_REQUEST_ID,
    revision: 0,
    response: core::ptr::null(),
};

#[used]
#[link_section = ".limine_requests"]
static mut FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest {
    id: FRAMEBUFFER_REQUEST_ID,
    revision: 0,
    response: core::ptr::null(),
};

#[used]
#[link_section = ".limine_requests"]
static mut MEMMAP_REQUEST: MemmapRequest = MemmapRequest {
    id: MEMMAP_REQUEST_ID,
    revision: 0,
    response: core::ptr::null(),
};

#[used]
#[link_section = ".limine_requests"]
static mut HHDM_REQUEST: HhdmRequest = HhdmRequest {
    id: HHDM_REQUEST_ID,
    revision: 0,
    response: core::ptr::null(),
};

#[used]
#[link_section = ".limine_requests"]
static mut EXECUTABLE_ADDRESS_REQUEST: ExecutableAddressRequest = ExecutableAddressRequest {
    id: EXECUTABLE_ADDRESS_REQUEST_ID,
    revision: 0,
    response: core::ptr::null(),
};

#[used]
#[link_section = ".limine_requests"]
static mut MODULE_REQUEST: ModuleRequest = ModuleRequest {
    id: MODULE_REQUEST_ID,
    revision: 0,
    response: core::ptr::null(),
};

#[used]
#[link_section = ".limine_requests_end"]
static REQUESTS_END: [u64; 2] = [0xadc0e0531bb10d03, 0x9572709f31764c62];

/// Read a request's response pointer and borrow the response for the kernel's
/// lifetime. Limine responses live in bootloader-reclaimable memory, which
/// this phase never reclaims.
fn response<T>(field: *const *const T) -> Option<&'static T> {
    // SAFETY: `field` points to the response field of a request static in our
    // loaded image. `read_volatile` prevents the compiler from assuming the
    // initial null value is unchanged.
    let pointer = unsafe { core::ptr::read_volatile(field) };
    if pointer.is_null() {
        return None;
    }
    // SAFETY: Limine sets non-null response pointers to valid response
    // structures in mapped memory before jumping to `_start`.
    Some(unsafe { &*pointer })
}

/// True when Limine supports the requested base revision (the third tag word
/// is set to zero by the bootloader on success).
pub fn base_revision_supported() -> bool {
    // SAFETY: BASE_REVISION is a valid static array in our loaded image.
    unsafe { core::ptr::read_volatile(addr_of!(BASE_REVISION[2])) == 0 }
}

/// Raw NUL-terminated bootloader name and version strings.
pub fn bootloader_strings() -> Result<(*const u8, *const u8), &'static str> {
    // SAFETY: Taking the address of a static mut field does not read or write
    // it; the response helper reads the pointer with read_volatile.
    let field = unsafe { addr_of!(BOOTLOADER_INFO_REQUEST.response) };
    let info = response(field).ok_or("no-response")?;
    if info.name.is_null() || info.version.is_null() {
        return Err("null-string");
    }
    Ok((info.name, info.version))
}

/// Framebuffer geometry and pixel format reported by Limine.
pub struct FramebufferInfo {
    pub count: u64,
    pub address: *const u8,
    pub width: u64,
    pub height: u64,
    pub pitch: u64,
    pub bpp: u16,
    pub memory_model: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

/// Read the first framebuffer's geometry.
pub fn framebuffer_info() -> Result<FramebufferInfo, &'static str> {
    // SAFETY: Taking the address of a static mut field does not read or write
    // it; the response helper reads the pointer with read_volatile.
    let field = unsafe { addr_of!(FRAMEBUFFER_REQUEST.response) };
    let response = response(field).ok_or("no-response")?;
    if response.framebuffer_count == 0 || response.framebuffers.is_null() {
        return Err("no-framebuffer");
    }
    // SAFETY: Limine guarantees `framebuffers` points to an array of
    // `framebuffer_count` non-null pointers in mapped memory.
    let framebuffer = unsafe { *response.framebuffers };
    if framebuffer.is_null() {
        return Err("null-framebuffer");
    }
    // SAFETY: The array entry points to a valid Limine framebuffer structure.
    let framebuffer = unsafe { &*framebuffer };
    Ok(FramebufferInfo {
        count: response.framebuffer_count,
        address: framebuffer.address,
        width: framebuffer.width,
        height: framebuffer.height,
        pitch: framebuffer.pitch,
        bpp: framebuffer.bpp,
        memory_model: framebuffer.memory_model,
        red_size: framebuffer.red_mask_size,
        red_shift: framebuffer.red_mask_shift,
        green_size: framebuffer.green_mask_size,
        green_shift: framebuffer.green_mask_shift,
        blue_size: framebuffer.blue_mask_size,
        blue_shift: framebuffer.blue_mask_shift,
    })
}

/// One memory map entry copied from Limine's response.
#[derive(Clone, Copy)]
pub struct MemmapEntryInfo {
    pub base: u64,
    pub length: u64,
    pub entry_type: u64,
}

/// Summed memory-map information reported by Limine.
pub struct MemmapSummary {
    pub entries: u64,
    pub usable_bytes: u64,
}

/// Validated Limine memory map response.
#[derive(Clone, Copy)]
pub struct MemoryMapTable {
    response: &'static MemmapResponse,
}

impl MemoryMapTable {
    /// Number of memory map entries.
    pub fn len(&self) -> usize {
        self.response.entry_count as usize
    }

    /// Copy one memory map entry.
    pub fn get(&self, index: usize) -> Result<MemmapEntryInfo, &'static str> {
        if index >= self.len() {
            return Err("out-of-range");
        }
        // SAFETY: The response holds `entry_count` pointers in mapped memory.
        let entry = unsafe { *self.response.entries.add(index) };
        if entry.is_null() {
            return Err("null-entry");
        }
        // SAFETY: The pointer array entry points to a valid memory-map entry.
        let entry = unsafe { &*entry };
        Ok(MemmapEntryInfo {
            base: entry.base,
            length: entry.length,
            entry_type: entry.entry_type,
        })
    }

    /// Total usable memory bytes across all usable entries.
    pub fn summary(&self) -> Result<MemmapSummary, &'static str> {
        let mut usable_bytes = 0u64;
        for index in 0..self.len() {
            let entry = self.get(index)?;
            if entry.entry_type == MEMMAP_USABLE {
                usable_bytes = usable_bytes.saturating_add(entry.length);
            }
        }
        Ok(MemmapSummary {
            entries: self.len() as u64,
            usable_bytes,
        })
    }
}

/// Read and validate the Limine memory map.
pub fn memory_map() -> Result<MemoryMapTable, &'static str> {
    // SAFETY: Taking the address of a static mut field does not read or write
    // it; the response helper reads the pointer with read_volatile.
    let field = unsafe { addr_of!(MEMMAP_REQUEST.response) };
    let response = response(field).ok_or("no-response")?;
    if response.entry_count == 0
        || response.entry_count > MAX_MEMMAP_ENTRIES
        || response.entries.is_null()
    {
        return Err("invalid-table");
    }
    Ok(MemoryMapTable { response })
}

/// Higher-half direct map offset reported by Limine.
pub fn hhdm_offset() -> Result<u64, &'static str> {
    // SAFETY: Taking the address of a static mut field does not read or write
    // it; the response helper reads the pointer with read_volatile.
    let field = unsafe { addr_of!(HHDM_REQUEST.response) };
    let response = response(field).ok_or("no-response")?;
    Ok(response.offset)
}

/// Physical and virtual load base of the kernel executable.
#[derive(Clone, Copy)]
pub struct ExecutableInfo {
    pub physical_base: u64,
    pub virtual_base: u64,
}

/// Read the kernel executable's physical and virtual base addresses.
pub fn executable_address() -> Result<ExecutableInfo, &'static str> {
    // SAFETY: Taking the address of a static mut field does not read or write
    // it; the response helper reads the pointer with read_volatile.
    let field = unsafe { addr_of!(EXECUTABLE_ADDRESS_REQUEST.response) };
    let response = response(field).ok_or("no-response")?;
    if response.physical_base == 0 || response.virtual_base == 0 {
        return Err("null-address");
    }
    Ok(ExecutableInfo {
        physical_base: response.physical_base,
        virtual_base: response.virtual_base,
    })
}

/// One boot module reported by Limine.
pub struct ModuleInfo {
    pub address: u64,
    pub size: u64,
}

fn cstr_ends_with_suffix(pointer: *const u8, suffix: &[u8]) -> bool {
    if pointer.is_null() || suffix.is_empty() {
        return false;
    }
    let mut len = 0usize;
    while len < 256 {
        // SAFETY: Limine path strings are NUL-terminated ASCII in mapped
        // memory; the loop stops at the NUL or at the 256-byte bound.
        if unsafe { core::ptr::read_volatile(pointer.add(len)) } == 0 {
            break;
        }
        len += 1;
    }
    if len >= 256 || len < suffix.len() {
        return false;
    }
    let start = len - suffix.len();
    if start > 0 {
        // SAFETY: `start - 1` is inside the NUL-terminated path.
        if unsafe { core::ptr::read_volatile(pointer.add(start - 1)) } != b'/' {
            return false;
        }
    }
    for (index, &want) in suffix.iter().enumerate() {
        // SAFETY: `start + index` is inside the NUL-terminated path.
        if unsafe { core::ptr::read_volatile(pointer.add(start + index)) } != want {
            return false;
        }
    }
    true
}

/// Find the first Limine boot module whose path ends with `suffix`.
pub fn module_file(suffix: &[u8]) -> Result<ModuleInfo, &'static str> {
    // SAFETY: Taking the address of a static mut field does not read or write
    // it; the response helper reads the pointer with read_volatile.
    let field = unsafe { addr_of!(MODULE_REQUEST.response) };
    let response = response(field).ok_or("no-module-response")?;
    if response.module_count == 0 || response.modules.is_null() {
        return Err("no-modules");
    }
    if response.module_count > 256 {
        return Err("too-many-modules");
    }
    for index in 0..response.module_count as usize {
        // SAFETY: The response holds `module_count` pointers in mapped memory.
        let pointer = unsafe { *response.modules.add(index) };
        if pointer.is_null() {
            continue;
        }
        // SAFETY: The array entry points to a valid Limine file structure.
        let module = unsafe { &*pointer };
        if module.address.is_null() || module.size == 0 {
            continue;
        }
        if cstr_ends_with_suffix(module.path, suffix) {
            return Ok(ModuleInfo {
                address: module.address as u64,
                size: module.size,
            });
        }
    }
    Err("module-not-found")
}
