//! Built-in read-only ELF files for phase 8 process creation.
//!
//! There is no disk driver or general file system yet. This table gives
//! `spawn` and `exec` a small set of named program images built into the
//! kernel. A later phase can replace the lookup with a real file system.

pub struct ElfFile {
    pub name: &'static str,
    pub image: &'static [u8],
}

static HELLO_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hello.elf"));
static MEMTEST_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/memtest.elf"));
static EXEC_START_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/exec_start.elf"));
static EXEC_TARGET_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/exec_target.elf"));
static SPAWN_PARENT_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/spawn_parent.elf"));
static SPAWN_EXEC_PARENT_ELF: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/spawn_exec_parent.elf"));
static SPAWN_EXEC_CHILD_ELF: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/spawn_exec_child.elf"));
static WAIT_CHILD_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/wait_child.elf"));
static WAIT_SLOW_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/wait_slow.elf"));
static FAULT_READ_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_read.elf"));
static FAULT_PRIV_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_priv.elf"));
static FAULT_WRITE_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_write.elf"));
static FAULT_KERNEL_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_kernel.elf"));
static FAULT_UNMAP_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_unmap.elf"));
static FAULT_MPROTECT_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fault_mprotect.elf"));

/// Number of named ELF files available to `spawn` and `exec`.
pub const FILE_COUNT: usize = 15;

static FILES: [ElfFile; FILE_COUNT] = [
    ElfFile {
        name: "hello",
        image: HELLO_ELF,
    },
    ElfFile {
        name: "memtest",
        image: MEMTEST_ELF,
    },
    ElfFile {
        name: "exec_start",
        image: EXEC_START_ELF,
    },
    ElfFile {
        name: "exec_target",
        image: EXEC_TARGET_ELF,
    },
    ElfFile {
        name: "spawn_parent",
        image: SPAWN_PARENT_ELF,
    },
    ElfFile {
        name: "spawn_exec_parent",
        image: SPAWN_EXEC_PARENT_ELF,
    },
    ElfFile {
        name: "spawn_exec_child",
        image: SPAWN_EXEC_CHILD_ELF,
    },
    ElfFile {
        name: "wait_child",
        image: WAIT_CHILD_ELF,
    },
    ElfFile {
        name: "wait_slow",
        image: WAIT_SLOW_ELF,
    },
    ElfFile {
        name: "fault_read",
        image: FAULT_READ_ELF,
    },
    ElfFile {
        name: "fault_priv",
        image: FAULT_PRIV_ELF,
    },
    ElfFile {
        name: "fault_write",
        image: FAULT_WRITE_ELF,
    },
    ElfFile {
        name: "fault_kernel",
        image: FAULT_KERNEL_ELF,
    },
    ElfFile {
        name: "fault_unmap",
        image: FAULT_UNMAP_ELF,
    },
    ElfFile {
        name: "fault_mprotect",
        image: FAULT_MPROTECT_ELF,
    },
];

/// Find a built-in ELF file by its exact name.
pub fn lookup(name: &[u8]) -> Option<&'static [u8]> {
    FILES
        .iter()
        .find(|file| file.name.as_bytes() == name)
        .map(|file| file.image)
}

/// Check the built-in file table: every entry has a distinct name and starts
/// with an ELF64 little-endian header, and unknown names are not found.
pub fn self_check() -> bool {
    if FILES.len() != FILE_COUNT || FILE_COUNT == 0 {
        return false;
    }
    for (index, file) in FILES.iter().enumerate() {
        if file.name.is_empty()
            || file.image.len() < 64
            || file.image[0..4] != [0x7f, b'E', b'L', b'F']
            || file.image[4] != 2
            || file.image[5] != 1
        {
            return false;
        }
        for other in FILES.iter().skip(index + 1) {
            if other.name == file.name {
                return false;
            }
        }
    }
    lookup(b"hello").is_some()
        && lookup(b"memtest").is_some()
        && lookup(b"exec_target").is_some()
        && lookup(b"spawn_parent").is_some()
        && lookup(b"spawn_exec_parent").is_some()
        && lookup(b"spawn_exec_child").is_some()
        && lookup(b"wait_child").is_some()
        && lookup(b"wait_slow").is_some()
        && lookup(b"fault_unmap").is_some()
        && lookup(b"fault_mprotect").is_some()
        && lookup(b"missing").is_none()
        && lookup(b"").is_none()
        && lookup(b"hello\x00").is_none()
}
