//! Safe archive extraction and launcher-entry discovery for App Installer.
//!
//! Extraction never trusts archive paths: absolute paths, `..`, backslashes,
//! device nodes, and escaping symlinks are rejected. Total extracted bytes,
//! file count, and package size are bounded.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::bufread::GzDecoder as BufGzDecoder;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use ruzstd::decoding::StreamingDecoder;

/// Largest total uncompressed payload written to an app directory.
pub(super) const MAX_EXTRACTED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const MAX_ENTRIES: usize = 8192;
const MAX_SYMLINK_TARGET: usize = 1024;

#[derive(Debug, Default)]
pub(super) struct ExtractStats {
    pub files: usize,
    pub entries: usize,
    pub bytes: u64,
    pub skipped: usize,
}

fn count_entry(stats: &mut ExtractStats) -> Result<(), String> {
    stats.entries += 1;
    if stats.entries > MAX_ENTRIES {
        return Err("archive has too many entries".to_string());
    }
    Ok(())
}

/// Convert an archive path to a safe relative path. Returns `None` for
/// absolute paths, parent traversal, backslashes, NUL bytes, and empty paths.
pub(super) fn safe_rel_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn normalize_symlink_target(rel: &Path, target: &str) -> Option<String> {
    if target.is_empty()
        || target.len() > MAX_SYMLINK_TARGET
        || target.starts_with('/')
        || target.contains('\\')
        || target.contains('\0')
    {
        return None;
    }
    let mut stack: Vec<String> = Vec::new();
    if let Some(parent) = rel.parent() {
        for component in parent.components() {
            if let Component::Normal(part) = component {
                stack.push(part.to_str()?.to_string());
            }
        }
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => stack.push(other.to_string()),
        }
    }
    if stack.is_empty() {
        None
    } else {
        Some(stack.join("/"))
    }
}

fn create_symlink(
    dest: &Path,
    rel: &Path,
    target: &Path,
    stats: &mut ExtractStats,
) -> Result<(), String> {
    let target_text = target
        .to_str()
        .ok_or_else(|| "symlink target is not UTF-8".to_string())?;
    if target_text.starts_with('/') {
        // Absolute links in system packages point at host paths. Never create
        // them inside the app payload; skip them instead.
        stats.skipped += 1;
        return Ok(());
    }
    let Some(root_target) = normalize_symlink_target(rel, target_text) else {
        return Err(format!(
            "unsafe symlink in archive: {} -> {}",
            rel.display(),
            target.display()
        ));
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let path = dest.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("mkdir: {error}"))?;
        }
        let depth = rel.parent().map(|p| p.components().count()).unwrap_or(0);
        let mut link_target = String::new();
        for _ in 0..depth {
            link_target.push_str("../");
        }
        link_target.push_str(&root_target);
        let _ = fs::remove_file(&path);
        symlink(&link_target, &path)
            .map_err(|error| format!("create symlink {}: {error}", rel.display()))?;
        let _ = stats;
    }
    #[cfg(not(unix))]
    {
        let _ = (dest, root_target);
        stats.skipped += 1;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_file(
    dest: &Path,
    rel: &Path,
    data: &[u8],
    executable: bool,
    stats: &mut ExtractStats,
) -> Result<(), String> {
    stats.files += 1;
    stats.bytes = stats
        .bytes
        .checked_add(data.len() as u64)
        .ok_or("extracted size overflow")?;
    if stats.files > MAX_FILES {
        return Err("archive has too many files".to_string());
    }
    if stats.bytes > MAX_EXTRACTED_BYTES {
        return Err("archive expands beyond the 128 MiB limit".to_string());
    }
    let path = dest.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("mkdir: {error}"))?;
    }
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() || meta.is_file() {
            let _ = fs::remove_file(&path);
        }
    }
    fs::write(&path, data).map_err(|error| format!("write {}: {error}", rel.display()))?;
    set_executable(&path, executable);
    Ok(())
}

pub(super) fn set_executable(path: &Path, executable: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let _ = (path, executable);
    }
}

fn entry_is_apk_metadata(rel: &Path) -> bool {
    let Some(first) = rel.iter().next().and_then(|part| part.to_str()) else {
        return false;
    };
    first.starts_with('.')
}

/// Extract a tar stream into `dest` with path traversal and size protection.
pub(super) fn extract_tar<R: Read>(
    reader: R,
    dest: &Path,
    skip_apk_metadata: bool,
) -> Result<ExtractStats, String> {
    let mut archive = tar::Archive::new(reader);
    let mut stats = ExtractStats::default();
    let entries = archive
        .entries()
        .map_err(|error| format!("read tar archive: {error}"))?;
    for entry_result in entries {
        let mut entry = entry_result.map_err(|error| format!("read tar entry: {error}"))?;
        let raw_path = entry
            .path()
            .map_err(|error| format!("read tar path: {error}"))?
            .to_string_lossy()
            .to_string();
        if raw_path == "." || raw_path == "./" {
            continue;
        }
        let Some(rel) = safe_rel_path(&raw_path) else {
            return Err(format!("unsafe path in archive: {raw_path}"));
        };
        if skip_apk_metadata && entry_is_apk_metadata(&rel) {
            stats.skipped += 1;
            continue;
        }
        count_entry(&mut stats)?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            let path = dest.join(&rel);
            fs::create_dir_all(&path)
                .map_err(|error| format!("mkdir {}: {error}", rel.display()))?;
            continue;
        }
        if entry_type.is_symlink() {
            let Some(target) = entry
                .link_name()
                .map_err(|error| format!("read tar symlink: {error}"))?
            else {
                return Err(format!("symlink without target: {raw_path}"));
            };
            create_symlink(dest, &rel, &target, &mut stats)?;
            continue;
        }
        if entry_type.is_hard_link() {
            let target = entry
                .link_name()
                .map_err(|error| format!("read tar hard link: {error}"))?;
            let Some(target_rel) = target
                .as_deref()
                .and_then(|path| path.to_str())
                .and_then(safe_rel_path)
            else {
                return Err(format!("unsafe hard link in archive: {raw_path}"));
            };
            let source = dest.join(&target_rel);
            if source.is_file() {
                let remaining = MAX_EXTRACTED_BYTES.saturating_sub(stats.bytes);
                let data = read_bounded(&source, remaining)?;
                write_file(dest, &rel, &data, true, &mut stats)?;
            } else {
                stats.skipped += 1;
            }
            continue;
        }
        if !entry_type.is_file() {
            // Devices, FIFOs, and unrecognized tar entry types are never created.
            stats.skipped += 1;
            continue;
        }
        let size = entry.header().size().unwrap_or(0);
        if size > MAX_EXTRACTED_BYTES.saturating_sub(stats.bytes) {
            return Err("archive expands beyond the 128 MiB limit".to_string());
        }
        let mode = entry.header().mode().unwrap_or(0o644);
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(size.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|error| format!("read tar data for {}: {error}", rel.display()))?;
        if data.len() as u64 > size {
            return Err(format!("tar entry larger than declared: {raw_path}"));
        }
        write_file(dest, &rel, &data, mode & 0o111 != 0, &mut stats)?;
    }
    Ok(stats)
}

fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut data = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    if data.len() as u64 > max {
        return Err("archive expands beyond the 128 MiB limit".to_string());
    }
    Ok(data)
}

pub(super) fn gunzip_bounded(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    GzDecoder::new(Cursor::new(data))
        .take(MAX_EXTRACTED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|error| format!("gzip decompression failed: {error}"))?;
    if out.len() as u64 > MAX_EXTRACTED_BYTES {
        return Err("gzip payload expands beyond the 128 MiB limit".to_string());
    }
    Ok(out)
}

/// Decompress xz data with the bundled `xz` tool (or BusyBox xz / host xz as
/// fallbacks).
pub(super) fn xz_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    let candidates: [(&str, &[&str]); 4] = [
        ("/usr/bin/xz", &["-dc"]),
        ("/bin/xz", &["-dc"]),
        ("/bin/busybox", &["xz", "-dc"]),
        ("xz", &["-dc"]),
    ];
    let mut child = None;
    let mut last_error = String::new();
    for (program, args) in candidates {
        match Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(spawned) => {
                child = Some(spawned);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                last_error = format!("{program}: {error}");
            }
            Err(error) => return Err(format!("start xz: {error}")),
        }
    }
    let Some(mut child) = child else {
        return Err(format!(
            "xz-compressed payloads need the xz tool inside RustyOS ({last_error})"
        ));
    };
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut out = Vec::new();
    let mut read_error = None;
    let (stderr_text, status) = std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            if let Some(mut stdin) = stdin.take() {
                let _ = stdin.write_all(data);
            }
        });
        let err_reader = scope.spawn(move || {
            let mut text = String::new();
            if let Some(stderr) = stderr {
                let _ = stderr.take(64 * 1024).read_to_string(&mut text);
            }
            text
        });
        if let Some(stdout) = stdout {
            if let Err(error) = stdout.take(MAX_EXTRACTED_BYTES + 1).read_to_end(&mut out) {
                read_error = Some(error);
            }
        }
        // Kill xz as soon as the output is over the limit (or reading fails)
        // so it cannot keep reading stdin while the writer is still pushing
        // data into the pipe.
        if read_error.is_some() || out.len() as u64 > MAX_EXTRACTED_BYTES {
            let _ = child.kill();
        }
        let stderr_text = err_reader.join().unwrap_or_default();
        let _ = writer.join();
        let status = child.wait();
        (stderr_text, status)
    });
    if let Some(error) = read_error {
        return Err(format!("read xz output: {error}"));
    }
    if out.len() as u64 > MAX_EXTRACTED_BYTES {
        return Err("xz payload expands beyond the 128 MiB limit".to_string());
    }
    let status = status.map_err(|error| format!("wait xz: {error}"))?;
    if !status.success() {
        let detail = stderr_text.trim();
        return Err(if detail.is_empty() {
            format!("xz failed ({status})")
        } else {
            format!("xz failed: {detail}")
        });
    }
    Ok(out)
}

/// Decompress zstd data with the pure-Rust `ruzstd` decoder.
pub(super) fn zstd_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    let decoder = StreamingDecoder::new(Cursor::new(data))
        .map_err(|error| format!("zstd decompression failed: {error}"))?;
    let mut out = Vec::new();
    decoder
        .take(MAX_EXTRACTED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|error| format!("zstd decompression failed: {error}"))?;
    if out.len() as u64 > MAX_EXTRACTED_BYTES {
        return Err("zstd payload expands beyond the 128 MiB limit".to_string());
    }
    Ok(out)
}

/// Decompress a `.deb` payload member by its suffix.
pub(super) fn decompress_deb_payload(member: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let lower = member.to_ascii_lowercase();
    if lower.ends_with(".gz") {
        gunzip_bounded(data)
    } else if lower.ends_with(".xz") {
        xz_decompress(data)
    } else if lower.ends_with(".zst") || lower.ends_with(".zstd") {
        zstd_decompress(data)
    } else if lower.ends_with(".bz2") || lower.ends_with(".lzma") {
        Err("bzip2/lzma-compressed Debian payloads are not supported".to_string())
    } else if lower.ends_with(".tar") {
        Ok(data.to_vec())
    } else {
        Err(format!("unsupported Debian payload compression: {member}"))
    }
}

/// Decompress an RPM or generic payload by compressor name.
pub(super) fn decompress_by_compressor(compressor: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    match compressor.to_ascii_lowercase().as_str() {
        "" | "none" | "uncompressed" => Ok(data.to_vec()),
        "gzip" | "gz" => gunzip_bounded(data),
        "xz" => xz_decompress(data),
        "zstd" | "zst" => zstd_decompress(data),
        other => Err(format!(
            "payload compression '{other}' is not supported (gzip/xz/zstd/none only)"
        )),
    }
}

/// Read the `control` file from a Debian control tar archive.
pub(super) fn read_tar_control_file(data: &[u8]) -> Result<String, String> {
    let mut archive = tar::Archive::new(Cursor::new(data));
    let entries = archive
        .entries()
        .map_err(|error| format!("read control archive: {error}"))?;
    for entry_result in entries {
        let entry = entry_result.map_err(|error| format!("read control entry: {error}"))?;
        let raw = entry
            .path()
            .map_err(|error| format!("read control path: {error}"))?
            .to_string_lossy()
            .to_string();
        let Some(rel) = safe_rel_path(&raw) else {
            continue;
        };
        if rel != Path::new("control") {
            continue;
        }
        let mut text = String::new();
        entry
            .take(128 * 1024)
            .read_to_string(&mut text)
            .map_err(|error| format!("read control file: {error}"))?;
        return Ok(text);
    }
    Err("Debian control archive has no control file".to_string())
}

// ---------- RPM cpio payload ----------

fn cpio_hex(field: &[u8]) -> Result<usize, String> {
    let text = std::str::from_utf8(field).map_err(|_| "invalid cpio header".to_string())?;
    usize::from_str_radix(text, 16).map_err(|_| "invalid cpio hex field".to_string())
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

/// Extract a newc/crc cpio payload (RPM) with the same safety limits as tar.
pub(super) fn extract_cpio(data: &[u8], dest: &Path) -> Result<ExtractStats, String> {
    let mut stats = ExtractStats::default();
    let mut pos = 0usize;
    let mut saw_trailer = false;
    while pos + 110 <= data.len() {
        let magic = &data[pos..pos + 6];
        if magic != b"070701" && magic != b"070702" {
            return Err("invalid cpio header magic".to_string());
        }
        let mode = cpio_hex(&data[pos + 14..pos + 22])?;
        let file_size = cpio_hex(&data[pos + 54..pos + 62])?;
        let name_size = cpio_hex(&data[pos + 94..pos + 102])?;
        if name_size == 0 || name_size > 4096 {
            return Err("invalid cpio entry name size".to_string());
        }
        let name_start = pos + 110;
        let name_end = name_start
            .checked_add(name_size)
            .ok_or("cpio name overflow")?;
        let name_bytes = data
            .get(name_start..name_end)
            .ok_or("truncated cpio entry name")?;
        let raw_name = String::from_utf8_lossy(name_bytes)
            .trim_end_matches('\0')
            .to_string();
        let data_start = align4(name_end);
        let data_end = data_start
            .checked_add(file_size)
            .ok_or("cpio data overflow")?;
        if data_end > data.len() {
            return Err("truncated cpio entry data".to_string());
        }
        pos = align4(data_end);
        if raw_name == "TRAILER!!!" {
            saw_trailer = true;
            break;
        }
        let Some(rel) = safe_rel_path(&raw_name) else {
            return Err(format!("unsafe path in cpio archive: {raw_name}"));
        };
        count_entry(&mut stats)?;
        let kind = mode & 0o170000;
        match kind {
            0o040000 => {
                let path = dest.join(&rel);
                fs::create_dir_all(&path)
                    .map_err(|error| format!("mkdir {}: {error}", rel.display()))?;
            }
            0o100000 => {
                let payload = &data[data_start..data_end];
                write_file(dest, &rel, payload, mode & 0o111 != 0, &mut stats)?;
            }
            0o120000 => {
                let target = String::from_utf8_lossy(&data[data_start..data_end])
                    .trim_end_matches('\0')
                    .to_string();
                create_symlink(dest, &rel, Path::new(&target), &mut stats)?;
            }
            _ => stats.skipped += 1,
        }
    }
    if !saw_trailer {
        return Err("cpio payload has no trailer".to_string());
    }
    Ok(stats)
}

// ---------- Alpine .apk metadata ----------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct AlpineMeta {
    pub pkgname: String,
    pub pkgver: String,
    pub arch: String,
    pub description: String,
    pub depends: Vec<String>,
}

/// Split an Alpine `.apk` (concatenated gzip members) into uncompressed
/// members. Each member is a tar stream: signature, control, then data.
pub(super) fn apk_members(bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let mut rest = bytes;
    let mut members = Vec::new();
    let mut total: u64 = 0;
    while !rest.is_empty() {
        if rest.len() < 2 || rest[0] != 0x1f || rest[1] != 0x8b {
            return Err("Alpine package has trailing data that is not gzip".to_string());
        }
        let mut decoder = BufGzDecoder::new(rest);
        let remaining = MAX_EXTRACTED_BYTES.saturating_sub(total);
        let mut member = Vec::new();
        decoder
            .by_ref()
            .take(remaining.saturating_add(1))
            .read_to_end(&mut member)
            .map_err(|error| format!("decompress Alpine package: {error}"))?;
        total = total.saturating_add(member.len() as u64);
        if total > MAX_EXTRACTED_BYTES {
            return Err("Alpine package expands beyond the 128 MiB limit".to_string());
        }
        let before = rest.len();
        rest = decoder.into_inner();
        if rest.len() >= before {
            return Err("Alpine package member made no progress".to_string());
        }
        members.push(member);
        if members.len() > 16 {
            return Err("Alpine package has too many gzip members".to_string());
        }
    }
    if members.is_empty() {
        return Err("Alpine package is empty".to_string());
    }
    Ok(members)
}

pub(super) fn read_alpine_meta(bytes: &[u8]) -> Result<AlpineMeta, String> {
    for member in apk_members(bytes)?.iter() {
        // Only tar members with a .PKGINFO entry carry package metadata.
        let mut archive = tar::Archive::new(Cursor::new(member));
        let Ok(entries) = archive.entries() else {
            continue;
        };
        for entry_result in entries {
            let Ok(entry) = entry_result else {
                continue;
            };
            let Ok(path) = entry.path() else {
                continue;
            };
            let raw = path.to_string_lossy().to_string();
            if raw != ".PKGINFO" && raw != "./.PKGINFO" {
                continue;
            }
            let mut text = String::new();
            entry
                .take(64 * 1024)
                .read_to_string(&mut text)
                .map_err(|error| format!("read .PKGINFO: {error}"))?;
            let mut meta = AlpineMeta::default();
            for line in text.lines() {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let value = value.trim().to_string();
                match key.trim() {
                    "pkgname" => meta.pkgname = value,
                    "pkgver" => meta.pkgver = value,
                    "arch" => meta.arch = value,
                    "pkgdesc" => meta.description = value,
                    "depend" => meta.depends.push(value),
                    _ => {}
                }
            }
            if meta.pkgname.is_empty() {
                return Err("Alpine .PKGINFO has no pkgname".to_string());
            }
            return Ok(meta);
        }
    }
    Err("Alpine package has no .PKGINFO".to_string())
}

// ---------- Launcher entry discovery ----------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct AppEntry {
    pub exec: Option<String>,
    pub args: Vec<String>,
    pub display_name: Option<String>,
}

fn collect_files(root: &Path, rel: &Path, depth: usize, out: &mut Vec<String>) {
    if out.len() >= 4000 || depth > 6 {
        return;
    }
    let dir = if rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|entry| entry.file_name());
    for entry in items {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let child_rel = if rel.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            rel.join(&name)
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_files(root, &child_rel, depth + 1, out);
        } else if file_type.is_file() {
            out.push(child_rel.to_string_lossy().replace('\\', "/"));
            if out.len() >= 4000 {
                return;
            }
        }
    }
}

fn read_text_limited(path: &Path, limit: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut data = Vec::new();
    file.take(limit).read_to_end(&mut data).ok()?;
    Some(String::from_utf8_lossy(&data).to_string())
}

#[derive(Default)]
struct DesktopFields {
    name: String,
    exec: String,
    kind: String,
    no_display: bool,
    hidden: bool,
}

fn parse_desktop_file(path: &Path) -> Option<DesktopFields> {
    let text = read_text_limited(path, 64 * 1024)?;
    let mut in_entry = false;
    let mut fields = DesktopFields::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "Name" => fields.name = value.to_string(),
            "Exec" => fields.exec = value.to_string(),
            "Type" => fields.kind = value.to_string(),
            "NoDisplay" => fields.no_display = value.eq_ignore_ascii_case("true"),
            "Hidden" => fields.hidden = value.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }
    Some(fields)
}

fn split_exec_line(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == '\\' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else if ch.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn strip_field_codes(token: &str) -> String {
    let mut out = String::new();
    let mut chars = token.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.peek().copied() {
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some(code) if "fFuUdDnNickvm".contains(code) => {
                    chars.next();
                }
                _ => out.push('%'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn resolve_exec_program(files: &Path, program: &str, all_files: &[String]) -> Option<String> {
    if program.contains('/') {
        let trimmed = program.trim_start_matches("./").trim_start_matches('/');
        let rel = safe_rel_path(trimmed)?;
        if files.join(&rel).is_file() {
            return Some(rel.to_string_lossy().replace('\\', "/"));
        }
        return None;
    }
    for dir in [
        "usr/bin",
        "usr/local/bin",
        "bin",
        "usr/sbin",
        "sbin",
        "usr/games",
        "usr/libexec",
    ] {
        let candidate = format!("{dir}/{program}");
        if files.join(&candidate).is_file() {
            return Some(candidate);
        }
    }
    all_files.iter().find_map(|path| {
        let (dir, name) = path.rsplit_once('/')?;
        if name != program {
            return None;
        }
        let bin_like = dir
            .rsplit('/')
            .next()
            .is_some_and(|leaf| leaf == "bin" || leaf == "sbin" || leaf == "games");
        if bin_like {
            Some(path.clone())
        } else {
            None
        }
    })
}

fn entry_from_desktop(files: &Path, all_files: &[String], path: &Path) -> Option<AppEntry> {
    let fields = parse_desktop_file(path)?;
    if fields.no_display || fields.hidden || fields.exec.trim().is_empty() {
        return None;
    }
    if !fields.kind.is_empty() && fields.kind != "Application" {
        return None;
    }
    let mut tokens: Vec<String> = split_exec_line(&fields.exec)
        .into_iter()
        .map(|token| strip_field_codes(&token))
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    if tokens[0] == "env" || tokens[0].ends_with("/env") {
        tokens.remove(0);
        while tokens.first().is_some_and(|token| token.contains('=')) {
            tokens.remove(0);
        }
        if tokens.is_empty() {
            return None;
        }
    }
    let program = tokens.remove(0);
    let exec = resolve_exec_program(files, &program, all_files)?;
    Some(AppEntry {
        exec: Some(exec),
        args: tokens,
        display_name: if fields.name.trim().is_empty() {
            None
        } else {
            Some(fields.name.trim().to_string())
        },
    })
}

fn looks_runnable(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 4];
    let Ok(read) = file.take(4).read(&mut head) else {
        return false;
    };
    if read < 2 {
        return false;
    }
    &head[..4.min(read)] == b"\x7fELF" || &head[..2] == b"#!"
}

fn find_runnable(files: &Path, all_files: &[String]) -> Option<String> {
    let mut candidates: Vec<&String> = all_files
        .iter()
        .filter(|path| {
            let leaf = path.rsplit('/').next().unwrap_or(path);
            let lower = leaf.to_ascii_lowercase();
            !lower.ends_with(".desktop")
                && !lower.contains(".so")
                && !matches!(
                    lower.rsplit('.').next(),
                    Some(
                        "txt"
                            | "md"
                            | "png"
                            | "svg"
                            | "jpg"
                            | "json"
                            | "toml"
                            | "conf"
                            | "ini"
                            | "html"
                            | "css"
                            | "js"
                            | "xml"
                    )
                )
        })
        .collect();
    candidates.sort_by_key(|path| {
        let leaf = path.rsplit('/').next().unwrap_or(path);
        let bin_like = matches!(path.rsplit('/').nth(1), Some("bin" | "sbin" | "games"))
            || path.starts_with("usr/bin/")
            || path.starts_with("usr/local/bin/")
            || path.starts_with("bin/");
        let depth = path.matches('/').count();
        (!bin_like, depth, leaf.len(), path.len(), path.as_str())
    });
    for path in candidates.into_iter().take(600) {
        if looks_runnable(&files.join(path)) {
            return Some(path.clone());
        }
    }
    None
}

/// Choose a launcher entry: prefer a `.desktop` file under `applications/`,
/// then any `.desktop` file, then a runnable ELF/shebang file.
pub(super) fn choose_app_entry(files: &Path) -> AppEntry {
    let mut all_files = Vec::new();
    collect_files(files, Path::new(""), 0, &mut all_files);
    let mut desktops: Vec<&String> = all_files
        .iter()
        .filter(|path| path.to_ascii_lowercase().ends_with(".desktop"))
        .collect();
    desktops.sort_by_key(|path| {
        let is_apps =
            path.contains("/applications/") || path.starts_with("usr/share/applications/");
        (!is_apps, path.len(), path.as_str())
    });
    for desktop in desktops {
        if let Some(entry) = entry_from_desktop(files, &all_files, &files.join(desktop)) {
            return entry;
        }
    }
    AppEntry {
        exec: find_runnable(files, &all_files),
        args: Vec::new(),
        display_name: None,
    }
}

// ---------- Seeded sample package ----------

/// Small xz-compressed Debian sample seeded in `~/Downloads`.
pub fn welcome_xz_package() -> &'static [u8] {
    include_bytes!("../../assets/hello-rustyos-xz_1.0_amd64.deb")
}

/// Small zstd-compressed Debian sample seeded in `~/Downloads`.
pub fn welcome_zstd_package() -> &'static [u8] {
    include_bytes!("../../assets/Hello-RustyOS-ZSTD-1.0-linux.deb")
}

/// Small Alpine `.apk` sample seeded in `~/Downloads`.
pub fn welcome_alpine_package() -> &'static [u8] {
    include_bytes!("../../assets/Hello-RustyOS-Alpine-1.0-r0.apk")
}

/// Small zstd-payload RPM sample seeded in `~/Downloads`.
pub fn welcome_rpm_package() -> &'static [u8] {
    include_bytes!("../../assets/Hello-RustyOS-RPM-1.0-1.x86_64.rpm")
}

/// Small 64-bit Windows console executable seeded in `~/Downloads`.
pub fn welcome_windows_exe() -> &'static [u8] {
    include_bytes!("../../assets/Hello-Windows.exe")
}

/// AppImage marker for guest negative checks in `~/Documents/.rustyos-test`.
pub fn test_bad_appimage() -> &'static [u8] {
    include_bytes!("../../assets/bad-appimage.appimage")
}

/// 64-bit Windows console app that sleeps for 10 minutes; used to check the
/// Wine launch timeout in the guest.
pub fn test_sleep_windows_exe() -> &'static [u8] {
    include_bytes!("../../assets/Sleep-Windows.exe")
}

/// 64-bit Windows console probe for `SetFileTime`, `SetFileAttributesW`, and
/// `TerminateProcess` under the Wine sandbox filter.
pub fn test_wine_api_probe_exe() -> &'static [u8] {
    include_bytes!("../../assets/Wine-Api-Probe.exe")
}

/// Valid UDIF disk-image trailer for guest staging checks.
pub fn test_darwin_dmg() -> &'static [u8] {
    include_bytes!("../../assets/Test-Darwin.dmg")
}

/// Android `.apk` with a minimal binary manifest for guest staging checks.
pub fn test_android_apk() -> &'static [u8] {
    include_bytes!("../../assets/HelloDroid.apk")
}

/// Minimal MSI compound-file header for guest staging checks.
pub fn test_msi_package() -> &'static [u8] {
    include_bytes!("../../assets/Test-MSI.msi")
}

/// Build the small sandbox-probe app seeded under `~/Documents/.rustyos-test`.
/// It exits 0 only when the installed-app sandbox blocks other home reads,
/// writes, metadata changes, and `/tmp` access while allowing its own folder,
/// its private tmp folder, and any approved file (read-only).
pub fn sandbox_probe_package() -> Result<Vec<u8>, String> {
    let script = "#!/bin/sh\n\
echo \"Sandbox probe\"\n\
own=\"${0%/*}\"\n\
for tool in cat chmod rm; do\n\
  if ! command -v \"$tool\" >/dev/null 2>&1; then\n\
    echo \"tool=missing-$tool\"\n\
    exit 1\n\
  fi\n\
done\n\
if ! echo ok > \"$own/probe-own.txt\" 2>/dev/null || [ \"$(cat \"$own/probe-own.txt\" 2>/dev/null)\" != \"ok\" ]; then\n\
  echo \"own=blocked\"\n\
  exit 1\n\
fi\n\
rm -f \"$own/probe-own.txt\"\n\
if [ -z \"${TMPDIR:-}\" ] || ! echo ok > \"$TMPDIR/probe-tmp.txt\" 2>/dev/null || [ \"$(cat \"$TMPDIR/probe-tmp.txt\" 2>/dev/null)\" != \"ok\" ]; then\n\
  echo \"tmp=blocked\"\n\
  exit 1\n\
fi\n\
rm -f \"$TMPDIR/probe-tmp.txt\"\n\
if cat /tmp/rustyos-app-sandbox.status >/dev/null 2>&1; then\n\
  echo \"tmp=leaked\"\n\
  exit 1\n\
fi\n\
if echo hacked >> /home/rusty/Applications/sandbox-probe/rustyos-app.conf 2>/dev/null; then\n\
  echo \"manifest=writable\"\n\
  exit 1\n\
fi\n\
if cat /home/rusty/Documents/rustyos-sandbox-secret.txt >/dev/null 2>&1; then\n\
  echo \"secret=readable\"\n\
  exit 1\n\
fi\n\
if (echo leak > /home/rusty/Documents/rustyos-sandbox-write.txt) 2>/dev/null; then\n\
  echo \"secret=writable\"\n\
  exit 1\n\
fi\n\
if [ -e /home/rusty/Documents/rustyos-sandbox-write.txt ]; then\n\
  echo \"secret=created\"\n\
  exit 1\n\
fi\n\
if chmod 0777 /home/rusty/Documents/rustyos-sandbox-secret.txt 2>/dev/null; then\n\
  echo \"secret=chmod\"\n\
  exit 1\n\
fi\n\
if [ -e /home/rusty/Documents/rustyos-approved.txt ]; then\n\
  if [ \"$(cat /home/rusty/Documents/rustyos-approved.txt 2>/dev/null)\" != \"approved-ok\" ]; then\n\
    echo \"approved=blocked\"\n\
    exit 1\n\
  fi\n\
  if (echo bad >> /home/rusty/Documents/rustyos-approved.txt) 2>/dev/null; then\n\
    echo \"approved=writable\"\n\
    exit 1\n\
  fi\n\
  if chmod 0777 /home/rusty/Documents/rustyos-approved.txt 2>/dev/null; then\n\
    echo \"approved=chmod\"\n\
    exit 1\n\
  fi\n\
  echo \"approved=readable\"\n\
fi\n\
echo \"sandbox=ok\"\n";
    let desktop = "[Desktop Entry]\n\
Type=Application\n\
Name=Sandbox Probe\n\
Comment=Sandbox isolation probe for App Installer\n\
Exec=/usr/bin/sandbox-probe\n\
Terminal=true\n\
Categories=Utility;\n";
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(encoder);
    append_tar_file(
        &mut builder,
        "usr/bin/sandbox-probe",
        script.as_bytes(),
        0o755,
    )?;
    append_tar_file(
        &mut builder,
        "usr/share/applications/sandbox-probe.desktop",
        desktop.as_bytes(),
        0o644,
    )?;
    builder
        .finish()
        .map_err(|error| format!("finish sandbox probe package: {error}"))?;
    let encoder = builder
        .into_inner()
        .map_err(|error| format!("finish sandbox probe package: {error}"))?;
    encoder
        .finish()
        .map_err(|error| format!("finish sandbox probe package: {error}"))
}

/// Build the small sample Linux app archive seeded in `~/Downloads`.
pub fn welcome_package() -> Result<Vec<u8>, String> {
    let script = "#!/bin/sh\n\
echo \"Hello from RustyOS!\"\n\
echo \"This Linux app was installed by App Installer.\"\n\
echo \"User: $(id -un 2>/dev/null || echo rusty)\"\n\
echo \"Kernel: $(uname -srm)\"\n\
echo \"Working folder: $(pwd)\"\n";
    let desktop = "[Desktop Entry]\n\
Type=Application\n\
Name=Hello RustyOS\n\
Comment=Sample Linux app for App Installer\n\
Exec=/usr/bin/hello-rustyos\n\
Terminal=true\n\
Categories=Utility;\n";
    let readme = "Hello RustyOS\n\nThis archive is a sample Linux app package.\nOpen App Installer, select it under Available, and choose Install.\n";
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(encoder);
    append_tar_file(
        &mut builder,
        "usr/bin/hello-rustyos",
        script.as_bytes(),
        0o755,
    )?;
    append_tar_file(
        &mut builder,
        "usr/share/applications/hello-rustyos.desktop",
        desktop.as_bytes(),
        0o644,
    )?;
    append_tar_file(
        &mut builder,
        "usr/share/doc/hello-rustyos/README.txt",
        readme.as_bytes(),
        0o644,
    )?;
    builder
        .finish()
        .map_err(|error| format!("finish sample package: {error}"))?;
    let encoder = builder
        .into_inner()
        .map_err(|error| format!("finish sample package: {error}"))?;
    encoder
        .finish()
        .map_err(|error| format!("finish sample package: {error}"))
}

fn append_tar_file(
    builder: &mut tar::Builder<GzEncoder<Vec<u8>>>,
    path: &str,
    data: &[u8],
    mode: u32,
) -> Result<(), String> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    header.set_mtime(0);
    header.set_cksum();
    builder
        .append_data(&mut header, path, data)
        .map_err(|error| format!("write sample package: {error}"))
}
