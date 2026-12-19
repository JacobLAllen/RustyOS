//! Minimal newc cpio reader/writer with deterministic gzip output.

use std::io::{Read, Write};

use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use flate2::{Compression, GzBuilder};

const S_IFMT: u32 = 0o170000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;

/// One cpio archive entry. `mode` includes the file type bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpioEntry {
    pub name: String,
    pub mode: u32,
    pub data: Vec<u8>,
}

impl CpioEntry {
    pub fn dir(name: &str) -> Self {
        Self {
            name: name.to_string(),
            mode: S_IFDIR | 0o755,
            data: Vec::new(),
        }
    }

    pub fn file(name: &str, mode: u32, data: Vec<u8>) -> Self {
        Self {
            name: name.to_string(),
            mode: S_IFREG | (mode & 0o777),
            data,
        }
    }

    pub fn executable(name: &str, data: Vec<u8>) -> Self {
        Self::file(name, 0o755, data)
    }

    pub fn symlink(name: &str, target: &str) -> Self {
        Self {
            name: name.to_string(),
            mode: S_IFLNK | 0o777,
            data: target.as_bytes().to_vec(),
        }
    }

    pub fn is_dir(&self) -> bool {
        self.mode & S_IFMT == S_IFDIR
    }

    pub fn is_file(&self) -> bool {
        self.mode & S_IFMT == S_IFREG
    }

    pub fn is_symlink(&self) -> bool {
        self.mode & S_IFMT == S_IFLNK
    }
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn parse_hex(field: &[u8]) -> Result<u32, String> {
    let text = std::str::from_utf8(field).map_err(|_| "non-ASCII hex field in cpio".to_string())?;
    u32::from_str_radix(text, 16).map_err(|_| format!("bad hex field '{text}' in cpio"))
}

/// Parse an uncompressed newc cpio archive.
pub fn parse_newc(data: &[u8]) -> Result<Vec<CpioEntry>, String> {
    let mut entries = Vec::new();
    let mut offset = 0usize;
    loop {
        if offset + 110 > data.len() {
            return Err("truncated cpio header".to_string());
        }
        let magic = &data[offset..offset + 6];
        if magic != b"070701" && magic != b"070702" {
            return Err(format!(
                "unsupported cpio magic at offset {offset}: {:?}",
                String::from_utf8_lossy(magic)
            ));
        }
        let field = |index: usize| -> Result<usize, String> {
            let start = offset + 6 + index * 8;
            Ok(parse_hex(&data[start..start + 8])? as usize)
        };
        let mode = field(1)? as u32;
        let filesize = field(6)?;
        let namesize = field(11)?;
        if namesize == 0 {
            return Err("cpio entry has zero namesize".to_string());
        }
        let name_start = offset + 110;
        let name_end = name_start + namesize;
        if name_end > data.len() {
            return Err("cpio name extends past end of archive".to_string());
        }
        let name_bytes = &data[name_start..name_end];
        let name_bytes = name_bytes
            .strip_suffix(&[0])
            .ok_or_else(|| "cpio name is not NUL-terminated".to_string())?;
        let name = String::from_utf8_lossy(name_bytes).to_string();
        let data_start = align4(name_end);
        let data_end = data_start
            .checked_add(filesize)
            .ok_or_else(|| "cpio filesize overflow".to_string())?;
        if data_end > data.len() {
            return Err(format!(
                "cpio entry '{name}' data extends past end of archive"
            ));
        }
        let data_vec = data[data_start..data_end].to_vec();
        if name == "TRAILER!!!" {
            break;
        }
        entries.push(CpioEntry {
            name,
            mode,
            data: data_vec,
        });
        offset = align4(data_end);
    }
    Ok(entries)
}

/// Parse a gzip-compressed newc cpio archive.
pub fn parse_newc_gz(gz: &[u8]) -> Result<Vec<CpioEntry>, String> {
    let mut decoder = MultiGzDecoder::new(gz);
    let mut raw = Vec::new();
    decoder
        .read_to_end(&mut raw)
        .map_err(|e| format!("cannot gunzip cpio archive: {e}"))?;
    parse_newc(&raw)
}

fn write_hex_field(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(format!("{value:08x}").as_bytes());
}

/// Write entries as an uncompressed newc cpio archive. Timestamps and inode
/// numbers are deterministic (mtime 0, sequential inode numbers).
pub fn write_newc(entries: &[CpioEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let name = entry.name.trim_start_matches('/');
        let name_bytes = name.as_bytes();
        let namesize = name_bytes.len() + 1;
        let ino = (index + 1) as u32;
        let nlink = if entry.is_dir() { 2 } else { 1 };
        let data_len = entry.data.len() as u32;

        out.extend_from_slice(b"070701");
        write_hex_field(&mut out, ino); // ino
        write_hex_field(&mut out, entry.mode); // mode
        write_hex_field(&mut out, 0); // uid
        write_hex_field(&mut out, 0); // gid
        write_hex_field(&mut out, nlink); // nlink
        write_hex_field(&mut out, 0); // mtime, fixed for reproducibility
        write_hex_field(&mut out, data_len); // filesize
        write_hex_field(&mut out, 0); // devmajor
        write_hex_field(&mut out, 0); // devminor
        write_hex_field(&mut out, 0); // rdevmajor
        write_hex_field(&mut out, 0); // rdevminor
        write_hex_field(&mut out, namesize as u32); // namesize
        write_hex_field(&mut out, 0); // check
        out.extend_from_slice(name_bytes);
        out.push(0);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out.extend_from_slice(&entry.data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }

    // Trailer entry.
    out.extend_from_slice(b"070701");
    for index in 0..13 {
        if index == 11 {
            write_hex_field(&mut out, 11);
        } else if index == 4 {
            write_hex_field(&mut out, 1);
        } else {
            write_hex_field(&mut out, 0);
        }
    }
    out.extend_from_slice(b"TRAILER!!!\0");
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// Write entries and gzip them with a fixed header (mtime 0) for reproducible
/// image builds.
pub fn write_newc_gz(entries: &[CpioEntry]) -> Result<Vec<u8>, String> {
    let raw = write_newc(entries);
    let header = GzBuilder::new().mtime(0).operating_system(255);
    let mut encoder: GzEncoder<Vec<u8>> = header.write(Vec::new(), Compression::best());
    encoder
        .write_all(&raw)
        .map_err(|e| format!("cannot gzip cpio archive: {e}"))?;
    encoder
        .finish()
        .map_err(|e| format!("cannot finish gzip cpio archive: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<CpioEntry> {
        vec![
            CpioEntry::dir("dev"),
            CpioEntry::file("etc/hostname", 0o644, b"rustyos\n".to_vec()),
            CpioEntry::executable("init", b"\x7fELFfake".to_vec()),
            CpioEntry::symlink("bin/sh", "busybox"),
        ]
    }

    #[test]
    fn uncompressed_roundtrip_preserves_entries_and_modes() {
        let entries = sample();
        let archive = write_newc(&entries);
        let parsed = parse_newc(&archive).expect("parse");
        assert_eq!(parsed, entries);
        assert!(parsed[0].is_dir());
        assert!(parsed[1].is_file());
        assert!(parsed[3].is_symlink());
        assert_eq!(parsed[1].mode & 0o777, 0o644);
        assert_eq!(parsed[2].mode & 0o777, 0o755);
    }

    #[test]
    fn gzip_roundtrip_is_deterministic() {
        let entries = sample();
        let a = write_newc_gz(&entries).expect("a");
        let b = write_newc_gz(&entries).expect("b");
        assert_eq!(a, b, "gzip output must be deterministic");
        assert_eq!(a[0], 0x1f);
        assert_eq!(a[1], 0x8b);
        assert_eq!(parse_newc_gz(&a).expect("parse"), entries);
    }

    #[test]
    fn trailer_and_alignment_are_valid() {
        let archive = write_newc(&sample());
        assert_eq!(archive.len() % 4, 0);
        let text = String::from_utf8_lossy(&archive);
        assert!(text.contains("TRAILER!!!"));
    }

    #[test]
    fn rejects_truncated_archive() {
        let archive = write_newc(&sample());
        assert!(parse_newc(&archive[..archive.len() / 2]).is_err());
    }

    #[test]
    fn rejects_bad_magic() {
        assert!(parse_newc(b"not a cpio archive at all").is_err());
    }
}
