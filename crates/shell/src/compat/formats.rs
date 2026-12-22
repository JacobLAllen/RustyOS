//! Package format detection and binary metadata parsers for App Installer.
//!
//! Everything here is pure, bounds-checked parsing over byte slices so the
//! same code can run in host unit tests and inside the RustyOS guest.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Largest package file accepted for installation (96 MiB).
pub const MAX_PACKAGE_BYTES: u64 = 96 * 1024 * 1024;
const PROBE_HEAD_BYTES: usize = 64 * 1024;
const MAX_INTERP_BYTES: u64 = 512;

/// Runtime that launches a package after installation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Native,
    Wine,
    Darling,
    Android,
}

impl Backend {
    pub fn id(self) -> &'static str {
        match self {
            Backend::Native => "native",
            Backend::Wine => "wine",
            Backend::Darling => "darling",
            Backend::Android => "android",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Backend::Native => "Linux (built-in)",
            Backend::Wine => "Windows (Wine)",
            Backend::Darling => "macOS (Darling)",
            Backend::Android => "Android (Waydroid or ADB)",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "native" => Some(Backend::Native),
            "wine" => Some(Backend::Wine),
            "darling" => Some(Backend::Darling),
            "android" => Some(Backend::Android),
            _ => None,
        }
    }
}

/// Recognized package and app formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageFormat {
    LinuxElf,
    LinuxDeb,
    LinuxRpm,
    LinuxApk,
    LinuxTarGz,
    LinuxTar,
    AppImage,
    WindowsExe,
    WindowsMsi,
    MacDmg,
    AndroidApk,
    Unknown,
}

impl PackageFormat {
    pub fn id(self) -> &'static str {
        match self {
            PackageFormat::LinuxElf => "elf",
            PackageFormat::LinuxDeb => "deb",
            PackageFormat::LinuxRpm => "rpm",
            PackageFormat::LinuxApk => "apk-alpine",
            PackageFormat::LinuxTarGz => "tar.gz",
            PackageFormat::LinuxTar => "tar",
            PackageFormat::AppImage => "appimage",
            PackageFormat::WindowsExe => "exe",
            PackageFormat::WindowsMsi => "msi",
            PackageFormat::MacDmg => "dmg",
            PackageFormat::AndroidApk => "apk-android",
            PackageFormat::Unknown => "unknown",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "elf" => Some(PackageFormat::LinuxElf),
            "deb" => Some(PackageFormat::LinuxDeb),
            "rpm" => Some(PackageFormat::LinuxRpm),
            "apk-alpine" => Some(PackageFormat::LinuxApk),
            "tar.gz" => Some(PackageFormat::LinuxTarGz),
            "tar" => Some(PackageFormat::LinuxTar),
            "appimage" => Some(PackageFormat::AppImage),
            "exe" => Some(PackageFormat::WindowsExe),
            "msi" => Some(PackageFormat::WindowsMsi),
            "dmg" => Some(PackageFormat::MacDmg),
            "apk-android" => Some(PackageFormat::AndroidApk),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PackageFormat::LinuxElf => "Linux app (static ELF)",
            PackageFormat::LinuxDeb => "Debian package (.deb)",
            PackageFormat::LinuxRpm => "RPM package (.rpm)",
            PackageFormat::LinuxApk => "Alpine package (.apk)",
            PackageFormat::LinuxTarGz => "Linux app archive (.tar.gz)",
            PackageFormat::LinuxTar => "Linux app archive (.tar)",
            PackageFormat::AppImage => "AppImage",
            PackageFormat::WindowsExe => "Windows app (.exe)",
            PackageFormat::WindowsMsi => "Windows Installer (.msi)",
            PackageFormat::MacDmg => "macOS disk image (.dmg)",
            PackageFormat::AndroidApk => "Android package (.apk)",
            PackageFormat::Unknown => "Unrecognized file",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            PackageFormat::LinuxElf => "ELF",
            PackageFormat::LinuxDeb => "DEB",
            PackageFormat::LinuxRpm => "RPM",
            PackageFormat::LinuxApk => "APK (Alpine)",
            PackageFormat::LinuxTarGz => "TAR.GZ",
            PackageFormat::LinuxTar => "TAR",
            PackageFormat::AppImage => "AppImage",
            PackageFormat::WindowsExe => "EXE",
            PackageFormat::WindowsMsi => "MSI",
            PackageFormat::MacDmg => "DMG",
            PackageFormat::AndroidApk => "APK",
            PackageFormat::Unknown => "FILE",
        }
    }

    pub fn backend(self) -> Backend {
        match self {
            PackageFormat::WindowsExe | PackageFormat::WindowsMsi => Backend::Wine,
            PackageFormat::MacDmg => Backend::Darling,
            PackageFormat::AndroidApk => Backend::Android,
            _ => Backend::Native,
        }
    }

    /// True when App Installer can stage/install this format.
    pub fn installable(self) -> bool {
        !matches!(self, PackageFormat::Unknown | PackageFormat::AppImage)
    }

    pub fn needs_runtime(self) -> bool {
        self.backend() != Backend::Native
    }
}

/// Read up to `limit` bytes from the start of a file.
pub(super) fn read_prefix(path: &Path, limit: usize) -> Vec<u8> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut data = Vec::new();
    let _ = file.take(limit as u64).read_to_end(&mut data);
    data
}

/// Read the last `limit` bytes of a file (used for the UDIF `koly` trailer).
pub(super) fn read_tail(path: &Path, limit: u64) -> Vec<u8> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return Vec::new();
    };
    let start = len.saturating_sub(limit);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut data = Vec::new();
    let _ = file.take(limit).read_to_end(&mut data);
    data
}

/// Detect the package format of a file on disk from its magic bytes and name.
pub fn detect_file(path: &Path) -> PackageFormat {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let head = read_prefix(path, PROBE_HEAD_BYTES);
    if head.is_empty() {
        return PackageFormat::Unknown;
    }
    let tail = read_tail(path, 512);
    detect_parts(&name, &head, Some(&tail))
}

/// Detect the package format of an in-memory file.
pub fn detect_bytes(file_name: &str, bytes: &[u8]) -> PackageFormat {
    let head = &bytes[..bytes.len().min(PROBE_HEAD_BYTES)];
    let tail = if bytes.len() >= 512 {
        Some(&bytes[bytes.len() - 512..])
    } else {
        None
    };
    detect_parts(file_name, head, tail)
}

fn detect_parts(file_name: &str, head: &[u8], tail: Option<&[u8]>) -> PackageFormat {
    let lower = file_name.to_ascii_lowercase();
    let has_ext = |ext: &str| lower.ends_with(ext);

    if has_ext(".dmg") {
        return match tail {
            Some(tail) if valid_dmg_trailer(tail) => PackageFormat::MacDmg,
            _ => PackageFormat::Unknown,
        };
    }
    if head.starts_with(b"\x7fELF") {
        if head.len() >= 11 && &head[8..10] == b"AI" && (head[10] == 1 || head[10] == 2) {
            return PackageFormat::AppImage;
        }
        if has_ext(".appimage") {
            return PackageFormat::AppImage;
        }
        return PackageFormat::LinuxElf;
    }
    if head.starts_with(b"!<arch>\n") {
        return PackageFormat::LinuxDeb;
    }
    if head.len() >= 4 && head[..4] == [0xed, 0xab, 0xee, 0xdb] {
        return PackageFormat::LinuxRpm;
    }
    if head.starts_with(&[0x1f, 0x8b]) {
        if has_ext(".apk") {
            return PackageFormat::LinuxApk;
        }
        if has_ext(".tar.gz") || has_ext(".tgz") {
            return PackageFormat::LinuxTarGz;
        }
        return PackageFormat::Unknown;
    }
    if head.starts_with(b"PK\x03\x04") {
        if has_ext(".apk") {
            return PackageFormat::AndroidApk;
        }
        return PackageFormat::Unknown;
    }
    if head.starts_with(b"MZ") {
        return PackageFormat::WindowsExe;
    }
    if head.len() >= 8 && head[..8] == [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1] {
        return PackageFormat::WindowsMsi;
    }
    if has_ext(".tar") || (head.len() > 262 && &head[257..262] == b"ustar") {
        return PackageFormat::LinuxTar;
    }
    PackageFormat::Unknown
}

// ---------- Linux ELF ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ElfInfo {
    pub machine: u16,
    pub machine_name: &'static str,
    pub elf_type: u16,
    /// PT_INTERP path when present and inside the inspected bytes.
    pub interp: Option<String>,
    /// True when the program header table was fully inspected.
    pub interp_known: bool,
}

fn le_u16(data: &[u8], off: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn le_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn le_u64(data: &[u8], off: usize) -> Option<u64> {
    let bytes: [u8; 8] = data.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

pub(super) fn parse_elf_prefix(bytes: &[u8]) -> Result<ElfInfo, String> {
    if bytes.len() < 64 || !bytes.starts_with(b"\x7fELF") {
        return Err("not an ELF file".to_string());
    }
    if bytes[4] != 2 {
        return Err("not a 64-bit ELF file".to_string());
    }
    if bytes[5] != 1 {
        return Err("big-endian ELF files are not supported".to_string());
    }
    let elf_type = le_u16(bytes, 16).ok_or("truncated ELF header")?;
    let machine = le_u16(bytes, 18).ok_or("truncated ELF header")?;
    let machine_name = elf_machine_name(machine);
    let phoff = le_u64(bytes, 32).ok_or("truncated ELF header")? as usize;
    let phentsize = le_u16(bytes, 54).ok_or("truncated ELF header")? as usize;
    let phnum = le_u16(bytes, 56).ok_or("truncated ELF header")? as usize;
    let table_end = phoff
        .checked_add(phentsize.saturating_mul(phnum))
        .ok_or("ELF program header table overflow")?;
    if phentsize < 56 || phnum > 512 {
        return Err("unsupported ELF program header table".to_string());
    }
    if table_end > bytes.len() {
        return Ok(ElfInfo {
            machine,
            machine_name,
            elf_type,
            interp: None,
            interp_known: false,
        });
    }
    let mut interp = None;
    let mut interp_known = true;
    for index in 0..phnum {
        let entry = phoff + index * phentsize;
        let p_type = le_u32(bytes, entry).ok_or("truncated ELF program header")?;
        if p_type != 3 {
            continue;
        }
        let offset = le_u64(bytes, entry + 8).ok_or("truncated ELF program header")? as usize;
        let filesz = le_u64(bytes, entry + 32).ok_or("truncated ELF program header")? as usize;
        if filesz == 0 || filesz > 4096 {
            return Err("invalid ELF interpreter entry".to_string());
        }
        match bytes.get(offset..offset.saturating_add(filesz)) {
            Some(raw) => {
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                interp = Some(String::from_utf8_lossy(&raw[..end]).trim().to_string());
            }
            None => interp_known = false,
        }
    }
    Ok(ElfInfo {
        machine,
        machine_name,
        elf_type,
        interp,
        interp_known,
    })
}

/// Read the ELF interpreter program header from a file on disk so the launch
/// preflight can report a missing dynamic linker before spawning.
pub(super) fn elf_interp_from_file(path: &Path) -> Result<Option<String>, String> {
    let mut file = File::open(path).map_err(|error| format!("open ELF: {error}"))?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)
        .map_err(|_| "truncated ELF header".to_string())?;
    if !header.starts_with(b"\x7fELF") || header[4] != 2 || header[5] != 1 {
        return Err("not a 64-bit little-endian ELF file".to_string());
    }
    let phoff = le_u64(&header, 32).unwrap_or(0);
    let phentsize = le_u16(&header, 54).unwrap_or(0) as u64;
    let phnum = le_u16(&header, 56).unwrap_or(0) as u64;
    if phentsize < 56 || phnum > 512 {
        return Err("unsupported ELF program header table".to_string());
    }
    for index in 0..phnum {
        let offset = phoff + index * phentsize;
        if offset > file.metadata().map(|m| m.len()).unwrap_or(0) {
            break;
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| format!("seek ELF: {error}"))?;
        let mut ph = [0u8; 56];
        if file.read_exact(&mut ph).is_err() {
            break;
        }
        if le_u32(&ph, 0) != Some(3) {
            continue;
        }
        let interp_offset = le_u64(&ph, 8).unwrap_or(0);
        let interp_size = le_u64(&ph, 32).unwrap_or(0).min(MAX_INTERP_BYTES);
        if interp_size == 0 {
            continue;
        }
        file.seek(SeekFrom::Start(interp_offset))
            .map_err(|error| format!("seek ELF interpreter: {error}"))?;
        let mut raw = Vec::new();
        file.take(interp_size)
            .read_to_end(&mut raw)
            .map_err(|error| format!("read ELF interpreter: {error}"))?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        return Ok(Some(
            String::from_utf8_lossy(&raw[..end]).trim().to_string(),
        ));
    }
    Ok(None)
}

pub(super) fn elf_machine_name(machine: u16) -> &'static str {
    match machine {
        0x3e => "x86-64",
        0x03 => "x86",
        0xb7 => "AArch64",
        0x28 => "ARM",
        0xf3 => "RISC-V",
        _ => "unknown",
    }
}

// ---------- Windows PE ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PeInfo {
    pub machine: u16,
    pub machine_name: &'static str,
    pub subsystem: u16,
}

pub(super) fn parse_pe(bytes: &[u8]) -> Result<PeInfo, String> {
    if bytes.len() < 0x40 || !bytes.starts_with(b"MZ") {
        return Err("not a Windows executable (missing MZ header)".to_string());
    }
    let pe_offset = le_u32(bytes, 0x3c).ok_or("truncated DOS header")? as usize;
    let sig = bytes
        .get(pe_offset..pe_offset.saturating_add(4))
        .ok_or("PE header offset is outside the file")?;
    if sig != b"PE\0\0" {
        return Err("not a PE executable (missing PE signature)".to_string());
    }
    let machine = le_u16(bytes, pe_offset.saturating_add(4)).ok_or("truncated PE header")?;
    let machine_name = match machine {
        0x8664 => "x86-64",
        0x14c => "x86",
        0xaa64 => "ARM64",
        _ => "unknown",
    };
    let optional = pe_offset.saturating_add(24);
    let magic = le_u16(bytes, optional).ok_or("truncated PE optional header")?;
    if magic != 0x10b && magic != 0x20b {
        return Err("unrecognized PE optional header".to_string());
    }
    let subsystem = le_u16(bytes, optional.saturating_add(68)).unwrap_or(0);
    Ok(PeInfo {
        machine,
        machine_name,
        subsystem,
    })
}

// ---------- macOS UDIF DMG ----------

pub(super) fn valid_dmg_trailer(tail: &[u8]) -> bool {
    if tail.len() < 512 || &tail[..4] != b"koly" {
        return false;
    }
    let Some(version) = be_u32(tail, 4) else {
        return false;
    };
    let Some(header_size) = be_u32(tail, 8) else {
        return false;
    };
    let Some(data_offset) = be_u64(tail, 24) else {
        return false;
    };
    let Some(data_len) = be_u64(tail, 32) else {
        return false;
    };
    let Some(map_offset) = be_u64(tail, 40) else {
        return false;
    };
    let Some(map_len) = be_u64(tail, 48) else {
        return false;
    };
    // UDIF trailers are 512 bytes, versions 1..=4 are known, and the data fork
    // must finish before the block map. The XML/checksum fields follow.
    (1..=4).contains(&version)
        && header_size == 512
        && data_offset
            .checked_add(data_len)
            .is_some_and(|end| end <= map_offset)
        && map_offset.checked_add(map_len).is_some()
}

pub(super) fn dmg_summary(tail: &[u8]) -> Option<String> {
    if !valid_dmg_trailer(tail) {
        return None;
    }
    let version = be_u32(tail, 4)?;
    let data_len = be_u64(tail, 32)?;
    Some(format!("UDIF v{} image, {} data bytes", version, data_len))
}

fn be_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

fn be_u64(data: &[u8], off: usize) -> Option<u64> {
    let bytes: [u8; 8] = data.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_be_bytes(bytes))
}

// ---------- Debian ar archive ----------

pub(super) struct ArMember {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

pub(super) fn parse_ar(bytes: &[u8]) -> Result<Vec<ArMember>, String> {
    if !bytes.starts_with(b"!<arch>\n") {
        return Err("not an ar archive".to_string());
    }
    let mut members = Vec::new();
    let mut string_table: Option<&[u8]> = None;
    let mut pos = 8usize;
    while pos < bytes.len() {
        if pos % 2 == 1 {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let header = bytes
            .get(pos..pos + 60)
            .ok_or("truncated ar member header")?;
        if &header[58..60] != b"`\n" {
            return Err("invalid ar member header".to_string());
        }
        let raw_name = String::from_utf8_lossy(&header[..16]).trim().to_string();
        let size_text = String::from_utf8_lossy(&header[48..58]).trim().to_string();
        let size: usize = size_text
            .parse()
            .map_err(|_| "invalid ar member size".to_string())?;
        let start = pos + 60;
        let end = start
            .checked_add(size)
            .ok_or("ar member size overflow".to_string())?;
        if end > bytes.len() {
            return Err("truncated ar member data".to_string());
        }
        let data = &bytes[start..end];
        if raw_name == "//" {
            string_table = Some(data);
            pos = end;
            continue;
        }
        let name = if let Some(rest) = raw_name.strip_prefix("#1/") {
            // BSD extended name: name bytes precede member data.
            let name_len: usize = rest.parse().unwrap_or(0);
            if name_len == 0 || name_len > size {
                return Err("invalid BSD ar member name".to_string());
            }
            let raw = String::from_utf8_lossy(&data[..name_len])
                .trim_end_matches('\0')
                .trim()
                .to_string();
            // The extended name bytes are not part of the member payload.
            // No Debian producer uses this form, so reject instead of
            // guessing offsets.
            let _ = raw;
            return Err("BSD extended ar names are not supported".to_string());
        } else if let Some(offset_text) = raw_name.strip_prefix('/') {
            let offset: usize = offset_text
                .parse()
                .map_err(|_| "invalid ar string table reference".to_string())?;
            let table = string_table.ok_or("ar string table is missing")?;
            let tail = table
                .get(offset..)
                .ok_or("ar string table offset is invalid")?;
            let end_name = tail
                .iter()
                .position(|&b| b == b'/' || b == b'\n')
                .unwrap_or(tail.len());
            String::from_utf8_lossy(&tail[..end_name]).to_string()
        } else {
            raw_name.trim_end_matches('/').to_string()
        };
        if !name.starts_with("__.SYMDEF") {
            members.push(ArMember { name, start, end });
        }
        pos = end;
    }
    Ok(members)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DebControl {
    pub package: String,
    pub version: String,
    pub architecture: String,
    pub description: String,
}

pub(super) fn parse_deb_control(text: &str) -> DebControl {
    let mut control = DebControl::default();
    for line in text.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "package" => control.package = value.to_string(),
            "version" => control.version = value.to_string(),
            "architecture" => control.architecture = value.to_string(),
            "description" => control.description = value.to_string(),
            _ => {}
        }
    }
    control
}

// ---------- RPM header ----------

pub(super) struct RpmInfo {
    pub name: String,
    pub version: String,
    pub release: String,
    pub arch: String,
    pub payload_format: String,
    pub payload_compressor: String,
    pub payload_start: usize,
}

type RpmTag = (u32, u32, u32);

fn parse_rpm_header(
    bytes: &[u8],
    start: usize,
) -> Result<(BTreeMap<u32, RpmTag>, usize, usize), String> {
    let magic = bytes.get(start..start + 8).ok_or("truncated RPM header")?;
    if magic != [0x8e, 0xad, 0xe8, 0x01, 0, 0, 0, 0] {
        return Err("invalid RPM header magic".to_string());
    }
    let count = be_u32(bytes, start + 8).ok_or("truncated RPM header")? as usize;
    let data_len = be_u32(bytes, start + 12).ok_or("truncated RPM header")? as usize;
    if count > 4096 {
        return Err("RPM header has too many tags".to_string());
    }
    let index_start = start + 16;
    let data_start = index_start
        .checked_add(count.saturating_mul(16))
        .ok_or("RPM header size overflow")?;
    let next = data_start
        .checked_add(data_len)
        .ok_or("RPM header size overflow")?;
    if next > bytes.len() {
        return Err("truncated RPM header data".to_string());
    }
    let mut tags = BTreeMap::new();
    for index in 0..count {
        let entry = index_start + index * 16;
        let tag = be_u32(bytes, entry).ok_or("truncated RPM tag")?;
        let kind = be_u32(bytes, entry + 4).ok_or("truncated RPM tag")?;
        let offset = be_u32(bytes, entry + 8).ok_or("truncated RPM tag")?;
        let count = be_u32(bytes, entry + 12).ok_or("truncated RPM tag")?;
        tags.insert(tag, (kind, offset, count));
    }
    Ok((tags, data_start, next))
}

fn rpm_string(
    bytes: &[u8],
    tags: &BTreeMap<u32, RpmTag>,
    data_start: usize,
    tag: u32,
) -> Option<String> {
    let (kind, offset, _count) = *tags.get(&tag)?;
    if !matches!(kind, 6 | 8 | 9) {
        return None;
    }
    let start = data_start.checked_add(offset as usize)?;
    let slice = bytes.get(start..)?;
    let end = slice.iter().position(|&b| b == 0)?;
    Some(String::from_utf8_lossy(&slice[..end]).trim().to_string())
}

pub(super) fn parse_rpm(bytes: &[u8]) -> Result<RpmInfo, String> {
    if bytes.len() < 96 || bytes[..4] != [0xed, 0xab, 0xee, 0xdb] {
        return Err("not an RPM package".to_string());
    }
    let (sig_tags, _sig_data, sig_next) = parse_rpm_header(bytes, 96)?;
    let _ = sig_tags;
    let main_start = (sig_next + 7) & !7;
    let (tags, data_start, payload_start) = parse_rpm_header(bytes, main_start)?;
    let name = rpm_string(bytes, &tags, data_start, 1000).unwrap_or_default();
    if name.is_empty() {
        return Err("RPM package has no name".to_string());
    }
    let version = rpm_string(bytes, &tags, data_start, 1001).unwrap_or_default();
    let release = rpm_string(bytes, &tags, data_start, 1002).unwrap_or_default();
    let arch = rpm_string(bytes, &tags, data_start, 1022).unwrap_or_default();
    let payload_format = rpm_string(bytes, &tags, data_start, 1124)
        .unwrap_or_else(|| "cpio".to_string())
        .to_ascii_lowercase();
    let payload_compressor = rpm_string(bytes, &tags, data_start, 1125)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if payload_start >= bytes.len() {
        return Err("RPM package has no payload".to_string());
    }
    Ok(RpmInfo {
        name,
        version,
        release,
        arch,
        payload_format,
        payload_compressor,
        payload_start,
    })
}

// ---------- Android APK (ZIP + binary XML) ----------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApkManifestInfo {
    pub package: String,
    pub version_name: String,
    pub version_code: String,
    pub label: String,
    pub min_sdk: String,
    pub permissions: Vec<String>,
}

struct ZipEntry {
    name: String,
    method: u16,
    comp_size: usize,
    uncomp_size: usize,
    local_offset: usize,
}

fn find_zip_entry(bytes: &[u8], wanted: &str) -> Result<Option<ZipEntry>, String> {
    if bytes.len() < 22 || !bytes.starts_with(b"PK\x03\x04") {
        return Err("not a zip archive".to_string());
    }
    let search_start = bytes.len().saturating_sub(65557);
    let mut eocd = None;
    for pos in (search_start..=bytes.len() - 22).rev() {
        if &bytes[pos..pos + 4] == b"PK\x05\x06" {
            eocd = Some(pos);
            break;
        }
    }
    let eocd = eocd.ok_or("zip end-of-central-directory record is missing")?;
    let disk = le_u16(bytes, eocd + 4).unwrap_or(0);
    let cd_disk = le_u16(bytes, eocd + 6).unwrap_or(0);
    let total = le_u16(bytes, eocd + 10).unwrap_or(0) as usize;
    let cd_size = le_u32(bytes, eocd + 12).unwrap_or(0) as usize;
    let cd_offset = le_u32(bytes, eocd + 16).unwrap_or(0) as usize;
    if disk != 0 || cd_disk != 0 {
        return Err("multi-disk zip archives are not supported".to_string());
    }
    if total == 0xffff || cd_size == 0xffff_ffff || cd_offset == 0xffff_ffff {
        return Err("ZIP64 Android packages are not supported".to_string());
    }
    if total > 100_000 {
        return Err("zip archive has too many entries".to_string());
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or("zip central directory overflow")?;
    if cd_end > bytes.len() {
        return Err("truncated zip central directory".to_string());
    }
    let mut pos = cd_offset;
    for _ in 0..total {
        if bytes.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            return Err("invalid zip central directory entry".to_string());
        }
        let method = le_u16(bytes, pos + 10).unwrap_or(0);
        let comp_size = le_u32(bytes, pos + 20).unwrap_or(0) as usize;
        let uncomp_size = le_u32(bytes, pos + 24).unwrap_or(0) as usize;
        let name_len = le_u16(bytes, pos + 28).unwrap_or(0) as usize;
        let extra_len = le_u16(bytes, pos + 30).unwrap_or(0) as usize;
        let comment_len = le_u16(bytes, pos + 32).unwrap_or(0) as usize;
        let local_offset = le_u32(bytes, pos + 42).unwrap_or(0) as usize;
        let name_start = pos + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or("zip entry name overflow")?;
        let name_bytes = bytes
            .get(name_start..name_end)
            .ok_or("truncated zip entry name")?;
        let name = String::from_utf8_lossy(name_bytes).to_string();
        if name == wanted {
            return Ok(Some(ZipEntry {
                name,
                method,
                comp_size,
                uncomp_size,
                local_offset,
            }));
        }
        pos = name_end
            .checked_add(extra_len)
            .and_then(|p| p.checked_add(comment_len))
            .ok_or("zip central directory size overflow")?;
    }
    Ok(None)
}

fn read_zip_entry(bytes: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
    const MAX_MANIFEST: usize = 4 * 1024 * 1024;
    if entry.comp_size > MAX_MANIFEST || entry.uncomp_size > MAX_MANIFEST {
        return Err(format!("{} is too large", entry.name));
    }
    let off = entry.local_offset;
    if bytes.get(off..off + 4) != Some(b"PK\x03\x04") {
        return Err("invalid zip local header".to_string());
    }
    let name_len = le_u16(bytes, off + 26).ok_or("truncated zip local header")? as usize;
    let extra_len = le_u16(bytes, off + 28).ok_or("truncated zip local header")? as usize;
    let data_start = off
        .checked_add(30)
        .and_then(|p| p.checked_add(name_len))
        .and_then(|p| p.checked_add(extra_len))
        .ok_or("zip local header overflow")?;
    let data_end = data_start
        .checked_add(entry.comp_size)
        .ok_or("zip entry size overflow")?;
    let raw = bytes
        .get(data_start..data_end)
        .ok_or("truncated zip entry data")?;
    match entry.method {
        0 => {
            if raw.len() != entry.uncomp_size {
                return Err("stored zip entry size mismatch".to_string());
            }
            Ok(raw.to_vec())
        }
        8 => {
            use flate2::read::DeflateDecoder;
            let mut out = Vec::new();
            DeflateDecoder::new(raw)
                .take(entry.uncomp_size as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|error| format!("inflate {}: {error}", entry.name))?;
            if out.len() != entry.uncomp_size {
                return Err("deflated zip entry size mismatch".to_string());
            }
            Ok(out)
        }
        other => Err(format!("unsupported zip compression method {other}")),
    }
}

fn axml_string_pool(bytes: &[u8], chunk: usize, size: usize) -> Result<Vec<String>, String> {
    let count = le_u32(bytes, chunk + 8).ok_or("truncated string pool")? as usize;
    let flags = le_u32(bytes, chunk + 16).ok_or("truncated string pool")?;
    let strings_start = le_u32(bytes, chunk + 20).ok_or("truncated string pool")? as usize;
    let header_size = le_u16(bytes, chunk + 2).ok_or("truncated string pool")? as usize;
    if count > 50_000 || header_size < 28 {
        return Err("invalid string pool header".to_string());
    }
    let offsets_start = chunk + header_size;
    let base = chunk
        .checked_add(strings_start)
        .ok_or("string pool offset overflow")?;
    let end = chunk + size;
    if base > end || base > bytes.len() {
        return Err("string pool data offset is invalid".to_string());
    }
    let is_utf8 = flags & 0x100 != 0;
    let mut strings = Vec::with_capacity(count);
    for index in 0..count {
        let offset = le_u32(bytes, offsets_start + index * 4)
            .ok_or("truncated string pool offsets")? as usize;
        let pos = base
            .checked_add(offset)
            .ok_or("string pool string overflow")?;
        strings.push(if is_utf8 {
            decode_utf8_pool_string(bytes, pos, end)?
        } else {
            decode_utf16_pool_string(bytes, pos, end)?
        });
    }
    Ok(strings)
}

fn decode_length8(data: &[u8], pos: usize, end: usize) -> Result<(usize, usize), String> {
    let first = *data
        .get(pos)
        .filter(|_| pos < end)
        .ok_or("bad UTF-8 length")?;
    if first & 0x80 != 0 {
        let second = *data
            .get(pos + 1)
            .filter(|_| pos + 1 < end)
            .ok_or("bad UTF-8 length")?;
        Ok(((((first & 0x7f) as usize) << 8) | second as usize, 2))
    } else {
        Ok((first as usize, 1))
    }
}

fn decode_utf8_pool_string(data: &[u8], pos: usize, end: usize) -> Result<String, String> {
    // UTF-8 strings in a string pool carry a UTF-16 length, then a byte length.
    let (_, utf16_len_bytes) = decode_length8(data, pos, end)?;
    let (byte_len, byte_len_bytes) = decode_length8(data, pos + utf16_len_bytes, end)?;
    let start = pos + utf16_len_bytes + byte_len_bytes;
    let finish = start
        .checked_add(byte_len)
        .ok_or("string length overflow")?;
    if finish > end || finish > data.len() {
        return Err("string pool string is truncated".to_string());
    }
    Ok(String::from_utf8_lossy(&data[start..finish]).to_string())
}

fn decode_utf16_pool_string(data: &[u8], pos: usize, end: usize) -> Result<String, String> {
    let first = le_u16(data, pos).ok_or("bad UTF-16 length")?;
    let (len, used) = if first & 0x8000 != 0 {
        let low = le_u16(data, pos + 2).ok_or("bad UTF-16 length")?;
        ((((first & 0x7fff) as usize) << 16) | low as usize, 4)
    } else {
        (first as usize, 2)
    };
    if len > 100_000 {
        return Err("string pool string is too long".to_string());
    }
    let start = pos + used;
    let finish = start
        .checked_add(len.saturating_mul(2))
        .ok_or("string length overflow")?;
    if finish > end || finish > data.len() {
        return Err("string pool string is truncated".to_string());
    }
    let units: Vec<u16> = data[start..finish]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    Ok(String::from_utf16_lossy(&units))
}

fn axml_attr_value(strings: &[String], raw_index: u32, data_type: u8, data: u32) -> String {
    if raw_index != u32::MAX {
        if let Some(text) = strings.get(raw_index as usize) {
            return text.clone();
        }
    }
    match data_type {
        0x03 => strings.get(data as usize).cloned().unwrap_or_default(),
        0x10 => {
            if (data as i32) < 0 {
                (data as i32).to_string()
            } else {
                data.to_string()
            }
        }
        0x11 => format!("0x{data:x}"),
        0x12 => {
            if data == 0 {
                "false".to_string()
            } else {
                "true".to_string()
            }
        }
        _ => String::new(),
    }
}

fn parse_axml(bytes: &[u8]) -> Result<ApkManifestInfo, String> {
    if bytes.len() < 8 {
        return Err("truncated AndroidManifest.xml".to_string());
    }
    let file_type = le_u16(bytes, 0).unwrap_or(0);
    if file_type != 0x0003 {
        return Err("AndroidManifest.xml is not binary XML".to_string());
    }
    let mut strings: Vec<String> = Vec::new();
    let mut info = ApkManifestInfo::default();
    let mut pos = le_u16(bytes, 2).unwrap_or(8) as usize;
    if pos < 8 {
        pos = 8;
    }
    while pos + 8 <= bytes.len() {
        let chunk_type = le_u16(bytes, pos).unwrap_or(0);
        let chunk_header = le_u16(bytes, pos + 2).unwrap_or(0) as usize;
        let chunk_size = le_u32(bytes, pos + 4).unwrap_or(0) as usize;
        if chunk_size < 8 || pos.saturating_add(chunk_size) > bytes.len() {
            break;
        }
        match chunk_type {
            0x0001 => {
                strings = axml_string_pool(bytes, pos, chunk_size)?;
            }
            0x0102 => {
                if chunk_header < 16 {
                    return Err("invalid XML element header".to_string());
                }
                // ResXMLTree_attrExt starts right after the 16-byte node header:
                // ns (+16), name (+20), attributeStart (+24), attributeSize (+26),
                // attributeCount (+28).
                let name_index = le_u32(bytes, pos + 20).unwrap_or(u32::MAX) as usize;
                let element = strings.get(name_index).cloned().unwrap_or_default();
                let attr_start = le_u16(bytes, pos + 24).unwrap_or(0) as usize;
                let attr_size = le_u16(bytes, pos + 26).unwrap_or(0) as usize;
                let attr_count = le_u16(bytes, pos + 28).unwrap_or(0) as usize;
                if attr_size < 20 || attr_count > 512 {
                    return Err("invalid XML attribute table".to_string());
                }
                let attrs_base = pos
                    .checked_add(chunk_header)
                    .and_then(|p| p.checked_add(attr_start))
                    .ok_or("XML attribute overflow")?;
                for index in 0..attr_count {
                    let attr = attrs_base
                        .checked_add(index.saturating_mul(attr_size))
                        .ok_or("XML attribute overflow")?;
                    if attr + attr_size > pos + chunk_size || attr + attr_size > bytes.len() {
                        return Err("truncated XML attribute".to_string());
                    }
                    let attr_name_idx = le_u32(bytes, attr + 4).unwrap_or(u32::MAX) as usize;
                    let raw_index = le_u32(bytes, attr + 8).unwrap_or(u32::MAX);
                    let data_type = bytes.get(attr + 15).copied().unwrap_or(0);
                    let data = le_u32(bytes, attr + 16).unwrap_or(0);
                    let attr_name = strings.get(attr_name_idx).cloned().unwrap_or_default();
                    let value = axml_attr_value(&strings, raw_index, data_type, data);
                    match element.as_str() {
                        "manifest" => match attr_name.as_str() {
                            "package" => info.package = value,
                            "versionName" => info.version_name = value,
                            "versionCode" => info.version_code = value,
                            _ => {}
                        },
                        "uses-sdk" => {
                            if attr_name == "minSdkVersion" {
                                info.min_sdk = value;
                            }
                        }
                        "application" => {
                            if attr_name == "label" && info.label.is_empty() {
                                info.label = value;
                            }
                        }
                        "uses-permission" | "uses-permission-sdk-23"
                            if attr_name == "name" && !value.is_empty() =>
                        {
                            info.permissions.push(value);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        pos += chunk_size;
    }
    Ok(info)
}

pub(super) fn parse_apk_manifest(apk_bytes: &[u8]) -> Result<ApkManifestInfo, String> {
    let entry = find_zip_entry(apk_bytes, "AndroidManifest.xml")?
        .ok_or("AndroidManifest.xml is missing from the APK")?;
    let manifest = read_zip_entry(apk_bytes, &entry)?;
    parse_axml(&manifest)
}
