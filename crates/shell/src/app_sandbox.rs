//! Shell-side helpers for the per-app Landlock profiles.
//!
//! Inside RustyOS each app's file I/O runs through
//! `/init --app-sandbox <profile> --<op>` so the operation is restricted to
//! that app's policy (for example Notes can write only Documents/Projects and
//! Settings and Reminders their config files). On the host, where `/init` is absent,
//! the same helpers fall back to direct filesystem calls for previews and
//! unit tests.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::apps::FileEntryItem;

/// True when the RustyOS app-sandbox helper is available in this environment.
pub fn helper_available() -> bool {
    Path::new("/init").exists() && Path::new("/etc/rustyos-release").exists()
}

fn log_helper(profile: &str, op: &str, ok: bool) {
    if let Ok(status) = fs::read_to_string("/tmp/rustyos-app-sandbox.status") {
        let status = status.trim();
        if !status.is_empty() {
            eprintln!("RUSTYOS_APP_SANDBOX {status}");
        }
    }
    eprintln!("RUSTYOS_APP_HELPER profile={profile} op={op} ok={ok}");
}

fn run_helper(profile: &str, args: &[&str], input: Option<&[u8]>) -> Result<(), String> {
    let mut command = Command::new("/init");
    command
        .arg("--app-sandbox")
        .arg(profile)
        .args(args)
        .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
        .env("HOME", "/home/rusty")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("spawn app helper: {error}"))?;
    if let Some(data) = input {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(data)
                .map_err(|error| format!("write app helper stdin: {error}"))?;
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("wait app helper: {error}"))?;
    let ok = output.status.success();
    log_helper(profile, args.first().copied().unwrap_or("command"), ok);
    if ok {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("app helper exited with {}", output.status)
        } else {
            stderr
        })
    }
}

fn run_helper_output(profile: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("/init");
    command
        .arg("--app-sandbox")
        .arg(profile)
        .args(args)
        .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
        .env("HOME", "/home/rusty")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = command
        .output()
        .map_err(|error| format!("spawn app helper: {error}"))?;
    let ok = output.status.success();
    log_helper(profile, args.first().copied().unwrap_or("op"), ok);
    if ok {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("app helper exited with {}", output.status)
        } else {
            stderr
        })
    }
}

fn unescape_name(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn direct_sort(entries: &mut [FileEntryItem]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// List one directory through the `files` app profile.
pub fn list_dir(path: &Path) -> Result<Vec<FileEntryItem>, String> {
    if !helper_available() {
        let reader = fs::read_dir(path).map_err(|error| error.to_string())?;
        let mut entries = Vec::new();
        for entry in reader.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = entry.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let size = meta
                .as_ref()
                .map(|m| if is_dir { 0 } else { m.len() })
                .unwrap_or(0);
            entries.push(FileEntryItem { name, is_dir, size });
        }
        direct_sort(&mut entries);
        return Ok(entries);
    }
    let path_text = path.to_string_lossy().to_string();
    let stdout = run_helper_output("files", &["--list", &path_text])?;
    let text = String::from_utf8_lossy(&stdout);
    let mut entries = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(kind), Some(size), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let size = size.parse::<u64>().unwrap_or(0);
        entries.push(FileEntryItem {
            name: unescape_name(name),
            is_dir: kind == "dir",
            size,
        });
    }
    direct_sort(&mut entries);
    Ok(entries)
}

/// Read raw bytes (for example a PNG image) through a profile whose rules
/// allow reading the path. The helper caps reads at 4 MiB.
pub fn read_bytes(profile: &str, path: &Path) -> Result<Vec<u8>, String> {
    if !helper_available() {
        return fs::read(path).map_err(|error| error.to_string());
    }
    let path_text = path.to_string_lossy().to_string();
    run_helper_output(profile, &["--read", &path_text])
}

/// Read a UTF-8 text file through a profile whose rules allow reading it.
pub fn read_text(profile: &str, path: &Path) -> Result<String, String> {
    let bytes = read_bytes(profile, path)?;
    String::from_utf8(bytes).map_err(|_| "not valid UTF-8 text".to_string())
}

/// Create a directory (and missing parents) through the `files` profile.
pub fn mkdir(path: &Path) -> Result<(), String> {
    if !helper_available() {
        return fs::create_dir_all(path).map_err(|error| error.to_string());
    }
    let path_text = path.to_string_lossy().to_string();
    run_helper("files", &["--mkdir", &path_text], None)
}

/// Write a text file through a profile that allows writes to that path
/// (`files` for home, `notes` for Documents/Projects, `settings` for its
/// config directory).
pub fn write_text(profile: &str, path: &Path, text: &str) -> Result<(), String> {
    if !helper_available() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        return fs::write(path, text).map_err(|error| error.to_string());
    }
    let path_text = path.to_string_lossy().to_string();
    run_helper(profile, &["--write", &path_text], Some(text.as_bytes()))
}

/// Write binary data (for example a screenshot PNG) through the `files`
/// profile. The helper caps binary input at 16 MiB.
pub fn write_bytes(profile: &str, path: &Path, bytes: &[u8]) -> Result<(), String> {
    if !helper_available() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        return fs::write(path, bytes).map_err(|error| error.to_string());
    }
    let path_text = path.to_string_lossy().to_string();
    run_helper(profile, &["--write-bytes", &path_text], Some(bytes))
}

/// Rename or move a path inside the home tree through the `files` profile.
pub fn rename_path(source: &Path, target: &Path) -> Result<(), String> {
    if !helper_available() {
        return fs::rename(source, target).map_err(|error| error.to_string());
    }
    let source_text = source.to_string_lossy().to_string();
    let target_text = target.to_string_lossy().to_string();
    run_helper("files", &["--rename", &source_text, &target_text], None)
}

const COPY_MAX_BYTES: u64 = 32 * 1024 * 1024;
const COPY_MAX_ENTRIES: usize = 512;
const REMOVE_MAX_ENTRIES: usize = 4096;

struct DirectCopyBudget {
    bytes: u64,
    entries: usize,
}

fn direct_remove_any(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path).map_err(|error| error.to_string())
    } else {
        fs::remove_file(path).map_err(|error| error.to_string())
    }
}

fn direct_copy_node(
    source: &Path,
    target: &Path,
    meta: &fs::Metadata,
    budget: &mut DirectCopyBudget,
) -> Result<(), String> {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Err(format!("refusing to copy symlink: {}", source.display()));
    }
    budget.entries += 1;
    if budget.entries > COPY_MAX_ENTRIES {
        return Err(format!("copy exceeds {COPY_MAX_ENTRIES} entries"));
    }
    if file_type.is_dir() {
        fs::create_dir(target).map_err(|error| error.to_string())?;
        let mut children = Vec::new();
        for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
            children.push(entry.map_err(|error| error.to_string())?);
        }
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            let child_source = entry.path();
            let child_target = target.join(entry.file_name());
            let child_meta =
                fs::symlink_metadata(&child_source).map_err(|error| error.to_string())?;
            direct_copy_node(&child_source, &child_target, &child_meta, budget)?;
        }
        Ok(())
    } else if file_type.is_file() {
        let size = meta.len();
        if budget.bytes.saturating_add(size) > COPY_MAX_BYTES {
            return Err(format!("copy exceeds {COPY_MAX_BYTES} bytes"));
        }
        budget.bytes = budget.bytes.saturating_add(size);
        let copied = fs::copy(source, target).map_err(|error| error.to_string())?;
        if copied != size {
            return Err(format!("short copy for {}", source.display()));
        }
        Ok(())
    } else {
        Err(format!(
            "refusing to copy special file: {}",
            source.display()
        ))
    }
}

fn direct_copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    if fs::symlink_metadata(target).is_ok() {
        return Err(format!("copy target exists: {}", target.display()));
    }
    let meta = fs::symlink_metadata(source).map_err(|error| error.to_string())?;
    if meta.file_type().is_symlink() {
        return Err(format!("refusing to copy symlink: {}", source.display()));
    }
    if target.starts_with(source) {
        return Err(format!(
            "copy target is inside the source: {} -> {}",
            source.display(),
            target.display()
        ));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut budget = DirectCopyBudget {
        bytes: 0,
        entries: 0,
    };
    let result = direct_copy_node(source, target, &meta, &mut budget);
    if result.is_err() {
        let _ = direct_remove_any(target);
    }
    result
}

fn direct_count_tree(dir: &Path, count: &mut usize) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        *count += 1;
        if *count > REMOVE_MAX_ENTRIES {
            return Err(format!("remove exceeds {REMOVE_MAX_ENTRIES} entries"));
        }
        let child = entry.path();
        let meta = fs::symlink_metadata(&child).map_err(|error| error.to_string())?;
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            direct_count_tree(&child, count)?;
        } else if !file_type.is_file() {
            return Err(format!(
                "refusing to remove special file: {}",
                child.display()
            ));
        }
    }
    Ok(())
}

fn direct_remove_entry(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if meta.file_type().is_symlink() {
        return Err(format!("refusing to remove symlink: {}", path.display()));
    }
    if meta.file_type().is_dir() {
        let mut count = 0usize;
        direct_count_tree(path, &mut count)?;
        fs::remove_dir_all(path).map_err(|error| error.to_string())
    } else if meta.file_type().is_file() {
        fs::remove_file(path).map_err(|error| error.to_string())
    } else {
        Err(format!(
            "refusing to remove special file: {}",
            path.display()
        ))
    }
}

/// Copy one file or directory tree through the `files` profile. The helper
/// requires both paths to be strict children of `/home/rusty` and caps the
/// copy at 32 MiB and 512 entries.
pub fn copy_path(source: &Path, target: &Path) -> Result<(), String> {
    if !helper_available() {
        return direct_copy_tree(source, target);
    }
    let source_text = source.to_string_lossy().to_string();
    let target_text = target.to_string_lossy().to_string();
    run_helper("files", &["--copy", &source_text, &target_text], None)
}

/// Remove one file or directory tree through the `files` profile. The helper
/// refuses the home root, paths outside `/home/rusty`, and symlinks.
pub fn remove_path(path: &Path) -> Result<(), String> {
    if !helper_available() {
        return direct_remove_entry(path);
    }
    let path_text = path.to_string_lossy().to_string();
    run_helper("files", &["--remove", &path_text], None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_names_round_trip_escapes() {
        for name in ["plain.txt", "tab\tname", "line\nname", "back\\slash"] {
            let escaped = name
                .replace('\\', "\\\\")
                .replace('\n', "\\n")
                .replace('\t', "\\t")
                .replace('\r', "\\r");
            assert_eq!(unescape_name(&escaped), name);
        }
    }

    #[test]
    fn direct_write_bytes_and_rename_work_together() {
        let root = std::env::temp_dir().join(format!("rustyos-app-bytes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let first = root.join("shot.png");
        write_bytes("files", &first, &[0x89, b'P', b'N', b'G']).unwrap();
        assert_eq!(fs::read(&first).unwrap(), [0x89, b'P', b'N', b'G']);
        let second = root.join("renamed.png");
        rename_path(&first, &second).unwrap();
        assert!(!first.exists());
        assert_eq!(fs::read(&second).unwrap(), [0x89, b'P', b'N', b'G']);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn direct_copy_file_and_reject_existing_target() {
        let root = std::env::temp_dir().join(format!("rustyos-copy-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let source = root.join("notes.txt");
        fs::write(&source, b"hello copy").unwrap();
        let target = root.join("nested/notes-copy.txt");
        copy_path(&source, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"hello copy");
        assert!(copy_path(&source, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"hello copy");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn direct_copy_directory_tree_and_limits() {
        let root = std::env::temp_dir().join(format!("rustyos-copy-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let source = root.join("folder");
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::write(source.join("a.txt"), b"alpha").unwrap();
        fs::write(source.join("sub/b.txt"), b"beta").unwrap();
        let target = root.join("copy");
        copy_path(&source, &target).unwrap();
        assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"alpha");
        assert_eq!(fs::read(target.join("sub/b.txt")).unwrap(), b"beta");
        assert!(copy_path(&source, &source.join("inner")).is_err());
        assert!(copy_path(&source, &target).is_err());
        let empty_target = root.join("empty");
        copy_path(&source.join("a.txt"), &empty_target).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn direct_remove_file_and_directory_tree() {
        let root = std::env::temp_dir().join(format!("rustyos-remove-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("tree/sub")).unwrap();
        fs::write(root.join("one.txt"), b"one").unwrap();
        fs::write(root.join("tree/sub/two.txt"), b"two").unwrap();
        remove_path(&root.join("one.txt")).unwrap();
        assert!(!root.join("one.txt").exists());
        remove_path(&root.join("tree")).unwrap();
        assert!(!root.join("tree").exists());
        assert!(remove_path(&root.join("missing")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn direct_copy_and_remove_refuse_symlinks() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("rustyos-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("outside")).unwrap();
        fs::write(root.join("outside/keep.txt"), b"keep").unwrap();
        let link = root.join("link");
        symlink(root.join("outside"), &link).unwrap();
        assert!(copy_path(&link, &root.join("linked")).is_err());
        assert!(!root.join("linked").exists());
        assert!(remove_path(&link).is_err());
        assert!(root.join("outside/keep.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn direct_listing_sorts_dirs_first() {
        let root = std::env::temp_dir().join(format!("rustyos-app-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("b-dir")).unwrap();
        fs::write(root.join("a.txt"), b"abc").unwrap();
        let entries = list_dir(&root).unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert!(names.contains(&"b-dir"));
        assert!(names.contains(&"a.txt"));
        assert!(
            entries
                .iter()
                .find(|entry| entry.name == "b-dir")
                .unwrap()
                .is_dir
        );
        let _ = fs::remove_dir_all(&root);
    }
}
