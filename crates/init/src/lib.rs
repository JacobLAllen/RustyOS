//! RustyOS PID 1 init, boot splash, and interactive desktop orchestration.
//!
//! `#![forbid(unsafe_code)]`: kernel and hardware access goes through
//! `rustyos-sys`, `framebuffer`, and `rustyos-linux-input`; all other work
//! uses safe Rust and fixed BusyBox helpers from the initramfs.
//!
//! Owner: RustyOS platform team.

#![forbid(unsafe_code)]

#[cfg(unix)]
pub mod broker;
pub mod input;
pub mod test_mode;
pub use test_mode::TestMode;

/// Parsed `rustyos.*` kernel command-line options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootOptions {
    /// Interactive desktop. `rustyos.desktop=off` disables graphics and goes
    /// straight to a BusyBox shell (the compatibility escape hatch).
    pub desktop: bool,
    /// Self-test selection: `rustyos.test=1`, `restore`, `restore-offdisk`,
    /// `crash`, `timeout`, `broker-disconnect`, `present-fail`,
    /// `present-fail-after-first`, or `present-fail-after-first-clock`.
    pub test_mode: TestMode,
    /// How long the splash stays on screen before the desktop appears.
    pub splash_ms: u64,
    /// Try to mount the optional FAT16 data disk as `/home` (persistent
    /// files and settings). `rustyos.persistence=off` forces the RAM home.
    pub persistence: bool,
    /// Prefer the DRM/KMS display backend. `rustyos.display=fbdev` forces the
    /// `/dev/fb0` fallback (used to verify the fallback path in QEMU).
    pub display_drm: bool,
    /// Reset `/home/rusty` contents to seeded defaults before starting the
    /// session. `rustyos.reset=1` enables it.
    pub reset: bool,
    /// Power off when the compatibility shell exits instead of respawning it.
    pub poweroff_on_shell_exit: bool,
    /// Format the attached data disk as ext4 and install the default home
    /// (`rustyos.install=1`).
    pub install: bool,
    /// Mount `/home` and start the root rescue shell without graphics
    /// (`rustyos.recovery=1`).
    pub recovery: bool,
    /// Show the lock screen before the desktop (`rustyos.lock=0` disables it).
    pub lock: bool,
    /// Format the second disk (`/dev/vdb`) as an ext4 backup target before
    /// mounting it at `/mnt/backup` (`rustyos.backup_install=1`).
    pub backup_install: bool,
    /// Restore a backup into `/home/rusty` at boot (`rustyos.restore=latest`,
    /// `reset-<ms>`, or `offdisk:latest` / `offdisk:reset-<ms>`).
    pub restore: Option<String>,
    /// How many local and off-disk reset backups to keep after pruning.
    pub backup_keep: usize,
    /// Verbose logging enabled with the `debug` kernel parameter.
    pub debug: bool,
}

impl Default for BootOptions {
    fn default() -> Self {
        Self {
            desktop: true,
            test_mode: TestMode::Off,
            splash_ms: 800,
            persistence: true,
            display_drm: true,
            reset: false,
            poweroff_on_shell_exit: false,
            install: false,
            recovery: false,
            lock: true,
            backup_install: false,
            restore: None,
            backup_keep: 3,
            debug: false,
        }
    }
}

impl BootOptions {
    /// Parse a kernel command line. Unknown parameters are ignored.
    pub fn parse(cmdline: &str) -> Self {
        let mut opts = Self::default();
        for token in cmdline.split_whitespace() {
            if let Some(value) = token.strip_prefix("rustyos.desktop=") {
                opts.desktop = !matches!(value, "off" | "0" | "false" | "no");
            } else if let Some(value) = token.strip_prefix("rustyos.test=") {
                opts.test_mode = TestMode::parse(value);
            } else if let Some(value) = token.strip_prefix("rustyos.splash_ms=") {
                if let Ok(ms) = value.parse::<u64>() {
                    opts.splash_ms = ms.min(10_000);
                }
            } else if let Some(value) = token.strip_prefix("rustyos.persistence=") {
                opts.persistence = !matches!(value, "off" | "0" | "false" | "no");
            } else if let Some(value) = token.strip_prefix("rustyos.display=") {
                match value {
                    "fbdev" | "fb" => opts.display_drm = false,
                    "drm" | "kms" => opts.display_drm = true,
                    _ => {}
                }
            } else if let Some(value) = token.strip_prefix("rustyos.reset=") {
                opts.reset = matches!(value, "1" | "on" | "true" | "yes");
            } else if let Some(value) = token.strip_prefix("rustyos.poweroff_on_shell_exit=") {
                opts.poweroff_on_shell_exit = matches!(value, "1" | "on" | "true" | "yes");
            } else if let Some(value) = token.strip_prefix("rustyos.install=") {
                opts.install = matches!(value, "1" | "on" | "true" | "yes");
            } else if let Some(value) = token.strip_prefix("rustyos.recovery=") {
                opts.recovery = matches!(value, "1" | "on" | "true" | "yes");
            } else if let Some(value) = token.strip_prefix("rustyos.lock=") {
                opts.lock = !matches!(value, "off" | "0" | "false" | "no");
            } else if let Some(value) = token.strip_prefix("rustyos.backup_install=") {
                opts.backup_install = matches!(value, "1" | "on" | "true" | "yes");
            } else if let Some(value) = token.strip_prefix("rustyos.restore=") {
                opts.restore = if matches!(value, "" | "off" | "0" | "false" | "no" | "none") {
                    None
                } else {
                    Some(value.to_string())
                };
            } else if let Some(value) = token.strip_prefix("rustyos.backup_keep=") {
                if let Ok(keep) = value.parse::<usize>() {
                    if (1..=100).contains(&keep) {
                        opts.backup_keep = keep;
                    }
                }
            } else if token == "debug" {
                opts.debug = true;
            }
        }
        opts
    }
}

/// Lines printed to the boot console before graphics are ready.
pub const SPLASH_LINES: [&str; 4] = [
    "RustyOS 0.2.0 - Interactive Desktop Preview",
    "Linux kernel underneath - rustyos-init as PID 1",
    "CPU software renderer - evdev keyboard and tablet input",
    "Desktop starts after the splash (0.2 preview)",
];

/// Welcome file seeded into `/home/rusty` when it is first created.
pub const WELCOME_TEXT: &str = "\
Welcome to RustyOS 0.2 - Interactive Desktop Preview

This desktop is drawn by Rust with a CPU software renderer.
It presents through DRM/KMS (dumb buffer) with a /dev/fb0 fallback.
It is not Wayland, and there is no GTK or Qt. A bundled 64-bit Wine
runtime can start Windows console programs.

Try:
- Dock: Files, Terminal, Notes, Calculator, Settings, Gallery
- Files: click a text file to open it in Notes
- Terminal: real BusyBox sh commands as the non-root user rusty
- RustyOS menu: About, Settings, Gallery, Restart, Shut Down
- Control Center: live theme, accent, transparency, and wallpaper

The desktop session runs as the non-root user rusty; PID 1 keeps only the
small root supervisor role (mounts, modules, and power actions).

Files and settings live in /home/rusty. With the RustyOS data disk attached
they persist across reboots. Without a data disk (or with
rustyos.persistence=off) /home/rusty is RAM and resets on reboot. Boot with
rustyos.reset=1 to copy /home/rusty to /home/.rustyos-backups and restore
files and settings to defaults.

Reset backups live in /home/.rustyos-backups. In Terminal, run
`rustyos-restore list` to see them, and `rustyos-restore latest` (or
`rustyos-restore` with no argument) to put the newest backup back into
/home/rusty.
";

/// ASCII-art banner printed on the serial console. No Unicode box drawing so
/// every serial terminal can read it.
pub fn splash_text() -> String {
    let mut out = String::new();
    out.push_str("==============================================\n");
    out.push_str("                R U S T Y O S                 \n");
    out.push_str("==============================================\n");
    for line in SPLASH_LINES {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("==============================================\n");
    out
}

/// Convert the first field of `/proc/uptime` (seconds, fractional) to ms.
pub fn uptime_ms_from_proc(contents: &str) -> Option<u64> {
    let first = contents.split_whitespace().next()?;
    let seconds: f64 = first.parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((seconds * 1000.0).round() as u64)
}

/// Shell command used by the M0 compatibility smoke test. It runs only when
/// the framebuffer or desktop is unavailable.
pub const TEST_SHELL_SCRIPT: &str =
    "echo RUSTYOS_SHELL_OK; busybox uname -r; echo shell-alive > /tmp/rustyos-shell";

#[cfg(any(unix, test))]
const SESSION_EXIT_POWEROFF: i32 = 10;
#[cfg(any(unix, test))]
const SESSION_EXIT_REBOOT: i32 = 11;
#[cfg(any(unix, test))]
const SESSION_EXIT_NO_DISPLAY: i32 = 12;
#[cfg(any(unix, test))]
const SESSION_EXIT_TEST_FAILED: i32 = 13;
#[cfg(any(unix, test))]
const SESSION_EXIT_SANDBOX_FAILED: i32 = 14;

/// Test mode logs `RUSTYOS_TEST_DONE` only when the self-test actually
/// completed: `Some(true)` passed, `Some(false)` failed its checks. A crash,
/// timeout, or no-display fallback did not complete the self-test.
#[cfg(any(unix, test))]
fn test_completion(test_mode: bool, code: Option<i32>) -> Option<bool> {
    if !test_mode {
        return None;
    }
    match code {
        Some(SESSION_EXIT_POWEROFF) => Some(true),
        Some(SESSION_EXIT_TEST_FAILED) => Some(false),
        _ => None,
    }
}

/// Backup and reset helpers for `/home/rusty` (compiled on Unix and in tests).
#[cfg(any(unix, test))]
mod backup {
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Result of a reset attempt: backup details, removed entry count, and
    /// any non-fatal removal warnings. `backup_error` means the reset was
    /// skipped and nothing was removed.
    #[derive(Debug)]
    pub struct ResetOutcome {
        pub backup: Option<PathBuf>,
        pub files: u64,
        pub bytes: u64,
        pub removed: usize,
        pub backup_error: Option<String>,
        pub remove_warnings: Vec<String>,
    }

    /// Recursively copy a directory tree and return `(files, bytes)` copied.
    /// Unsupported entry types fail the backup instead of being skipped.
    pub fn copy_tree(
        src: &Path,
        dst: &Path,
        files: &mut u64,
        bytes: &mut u64,
    ) -> Result<(), String> {
        fs::create_dir_all(dst).map_err(|error| format!("create {}: {error}", dst.display()))?;
        let entries =
            fs::read_dir(src).map_err(|error| format!("read {}: {error}", src.display()))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("read entry in {}: {error}", src.display()))?;
            let from = entry.path();
            let to = dst.join(entry.file_name());
            let kind = entry
                .file_type()
                .map_err(|error| format!("type {}: {error}", from.display()))?;
            if kind.is_dir() {
                copy_tree(&from, &to, files, bytes)?;
            } else if kind.is_file() {
                let copied = fs::copy(&from, &to)
                    .map_err(|error| format!("copy {}: {error}", from.display()))?;
                *files += 1;
                *bytes += copied;
            } else if kind.is_symlink() {
                #[cfg(unix)]
                {
                    let target = fs::read_link(&from)
                        .map_err(|error| format!("read link {}: {error}", from.display()))?;
                    std::os::unix::fs::symlink(&target, &to)
                        .map_err(|error| format!("symlink {}: {error}", to.display()))?;
                    *files += 1;
                }
                #[cfg(not(unix))]
                {
                    return Err(format!(
                        "symlink {} is not supported for backup",
                        from.display()
                    ));
                }
            } else {
                return Err(format!("unsupported file type {}", from.display()));
            }
        }
        Ok(())
    }

    /// Copy `home` into `root/reset-<stamp>` (with a numeric suffix on
    /// collision). Returns `Ok(None)` only when `home` is readable and empty;
    /// a read error is an error so the caller never deletes without a backup.
    /// On success the backup is synced before returning.
    pub fn backup_home_at(
        home: &Path,
        root: &Path,
        stamp: u64,
    ) -> Result<Option<(PathBuf, u64, u64)>, String> {
        let mut entries =
            fs::read_dir(home).map_err(|error| format!("read {}: {error}", home.display()))?;
        if entries.next().is_none() {
            return Ok(None);
        }
        fs::create_dir_all(root).map_err(|error| format!("create {}: {error}", root.display()))?;
        let mut dest = root.join(format!("reset-{stamp}"));
        let mut suffix = 1u32;
        while dest.exists() {
            dest = root.join(format!("reset-{stamp}-{suffix}"));
            suffix += 1;
        }
        let mut files = 0u64;
        let mut bytes = 0u64;
        if let Err(error) = copy_tree(home, &dest, &mut files, &mut bytes) {
            let _ = fs::remove_dir_all(&dest);
            return Err(error);
        }
        // Backups are read by `rustyos-restore` as uid 1000. On ext4 root
        // copying a 0600 file would leave a root-owned 0600 backup that the
        // session cannot read, so give the backup tree to the session user.
        // Landlock still keeps backup roots read-only to the session.
        #[cfg(unix)]
        chown_backup_tree(&dest);
        #[cfg(unix)]
        rustyos_sys::sync_filesystems();
        Ok(Some((dest, files, bytes)))
    }

    /// Back up `home`, then remove its contents only if the backup succeeded.
    pub fn reset_home_at(home: &Path, root: &Path, stamp: u64) -> ResetOutcome {
        let (backup, files, bytes) = match backup_home_at(home, root, stamp) {
            Ok(Some((path, files, bytes))) => (Some(path), files, bytes),
            Ok(None) => (None, 0, 0),
            Err(error) => {
                return ResetOutcome {
                    backup: None,
                    files: 0,
                    bytes: 0,
                    removed: 0,
                    backup_error: Some(error),
                    remove_warnings: Vec::new(),
                };
            }
        };
        let mut removed = 0usize;
        let mut remove_warnings = Vec::new();
        match fs::read_dir(home) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) => {
                            let path = entry.path();
                            let is_dir =
                                entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
                            let result = if is_dir {
                                fs::remove_dir_all(&path)
                            } else {
                                fs::remove_file(&path)
                            };
                            match result {
                                Ok(()) => removed += 1,
                                Err(error) => remove_warnings.push(format!(
                                    "reset could not remove {}: {error}",
                                    path.display()
                                )),
                            }
                        }
                        Err(error) => remove_warnings.push(format!(
                            "reset could not read entry in {}: {error}",
                            home.display()
                        )),
                    }
                }
            }
            Err(error) => {
                remove_warnings.push(format!("reset could not read {}: {error}", home.display()))
            }
        }
        ResetOutcome {
            backup,
            files,
            bytes,
            removed,
            backup_error: None,
            remove_warnings,
        }
    }

    /// Parsed restore command arguments.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum RestoreCommand {
        List,
        Restore(Option<String>),
        Prune(usize),
        Delete(String),
    }

    /// Parsed restore command for `rustyos-restore` / `rustyos-init restore`.
    pub fn parse_restore_args(args: &[String]) -> Result<RestoreCommand, String> {
        let usage = "usage: rustyos-restore [--offdisk] [list | latest | reset-<ms> | prune [keep] | delete reset-<ms>]";
        match args {
            [] => Ok(RestoreCommand::Restore(None)),
            [arg] if arg == "list" => Ok(RestoreCommand::List),
            [arg] if arg == "latest" => Ok(RestoreCommand::Restore(None)),
            [arg] if arg == "prune" => Ok(RestoreCommand::Prune(3)),
            [cmd, keep] if cmd == "prune" => match keep.parse::<usize>() {
                Ok(keep) if (1..=100).contains(&keep) => Ok(RestoreCommand::Prune(keep)),
                _ => Err(usage.to_string()),
            },
            [cmd, name] if cmd == "delete" && is_backup_name(name) => {
                Ok(RestoreCommand::Delete(name.clone()))
            }
            [arg] if !arg.is_empty() && !arg.starts_with('-') => {
                Ok(RestoreCommand::Restore(Some(arg.clone())))
            }
            _ => Err(usage.to_string()),
        }
    }

    /// One reset backup directory under `/home/.rustyos-backups`.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BackupInfo {
        pub name: String,
        pub path: PathBuf,
        pub files: u64,
        pub bytes: u64,
    }

    /// Result of a completed restore.
    #[derive(Debug)]
    pub struct RestoreOutcome {
        pub backup: PathBuf,
        pub files: u64,
        pub bytes: u64,
        pub removed: usize,
        pub cleanup_warnings: Vec<String>,
    }

    /// Backup names created by `backup_home_at`: `reset-<digits>` or
    /// `reset-<digits>-<digits>` for a collision suffix.
    pub fn is_backup_name(name: &str) -> bool {
        let Some(rest) = name.strip_prefix("reset-") else {
            return false;
        };
        let mut parts = rest.split('-');
        let Some(stamp) = parts.next() else {
            return false;
        };
        if stamp.is_empty() || !stamp.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        match parts.next() {
            None => true,
            Some(suffix) => {
                !suffix.is_empty()
                    && suffix.bytes().all(|b| b.is_ascii_digit())
                    && parts.next().is_none()
            }
        }
    }

    /// Count files and bytes under a backup directory. Symlinks count as one
    /// file with zero bytes, matching `copy_tree`.
    fn count_tree(dir: &Path) -> Result<(u64, u64), String> {
        fn visit(dir: &Path, files: &mut u64, bytes: &mut u64) -> Result<(), String> {
            let entries =
                fs::read_dir(dir).map_err(|error| format!("read {}: {error}", dir.display()))?;
            for entry in entries {
                let entry =
                    entry.map_err(|error| format!("read entry in {}: {error}", dir.display()))?;
                let path = entry.path();
                let kind = entry
                    .file_type()
                    .map_err(|error| format!("type {}: {error}", path.display()))?;
                if kind.is_dir() {
                    visit(&path, files, bytes)?;
                } else if kind.is_file() {
                    let len = entry
                        .metadata()
                        .map_err(|error| format!("metadata {}: {error}", path.display()))?
                        .len();
                    *files += 1;
                    *bytes += len;
                } else if kind.is_symlink() {
                    *files += 1;
                } else {
                    return Err(format!("unsupported file type {}", path.display()));
                }
            }
            Ok(())
        }
        let mut files = 0u64;
        let mut bytes = 0u64;
        visit(dir, &mut files, &mut bytes)?;
        Ok((files, bytes))
    }

    /// Give a backup tree to the session user (uid/gid 1000) so a uid 1000
    /// restore can read private files on ext4. Errors are ignored on vfat or
    /// non-root host tests, where ownership is already synthetic or unchanged.
    #[cfg(unix)]
    fn chown_backup_tree(path: &Path) {
        use std::os::unix::fs::chown;
        let _ = chown(path, Some(1000), Some(1000));
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                chown_backup_tree(&entry.path());
            }
        }
    }

    fn dir_has_entries(dir: &Path) -> Result<bool, String> {
        let mut entries =
            fs::read_dir(dir).map_err(|error| format!("read {}: {error}", dir.display()))?;
        match entries.next() {
            None => Ok(false),
            Some(Ok(_)) => Ok(true),
            Some(Err(error)) => Err(format!("read entry in {}: {error}", dir.display())),
        }
    }

    /// List valid non-empty reset backup directories, oldest first by directory
    /// modification time (name breaks ties). Empty backup directories are
    /// skipped so `latest` never selects one.
    pub fn list_backups(root: &Path) -> Result<Vec<BackupInfo>, String> {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("read {}: {error}", root.display())),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("read entry in {}: {error}", root.display()))?;
            let name = entry.file_name().to_string_lossy().to_string();
            if !is_backup_name(&name) {
                continue;
            }
            let kind = entry
                .file_type()
                .map_err(|error| format!("type {}: {error}", entry.path().display()))?;
            if !kind.is_dir() {
                continue;
            }
            let path = entry.path();
            if !dir_has_entries(&path)? {
                continue;
            }
            let (files, bytes) = count_tree(&path)?;
            let modified = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            found.push((
                modified,
                BackupInfo {
                    name,
                    path,
                    files,
                    bytes,
                },
            ));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        Ok(found.into_iter().map(|(_, info)| info).collect())
    }

    /// Result of pruning old backups from one root.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct PruneOutcome {
        pub kept: usize,
        pub removed: Vec<String>,
    }

    /// Delete the oldest backups in `root`, keeping the newest `keep` valid
    /// reset backups. Only directories whose names match `reset-<ms>` are
    /// considered, so other files and symlinks are never removed.
    pub fn prune_backups(root: &Path, keep: usize) -> Result<PruneOutcome, String> {
        let list = list_backups(root)?;
        if list.len() <= keep {
            return Ok(PruneOutcome {
                kept: list.len(),
                removed: Vec::new(),
            });
        }
        let remove_count = list.len() - keep;
        let mut removed = Vec::new();
        for info in list.into_iter().take(remove_count) {
            fs::remove_dir_all(&info.path)
                .map_err(|error| format!("remove {}: {error}", info.path.display()))?;
            removed.push(info.name);
        }
        Ok(PruneOutcome {
            kept: keep,
            removed,
        })
    }

    /// Mirror one local backup directory to an off-disk backup root, replacing
    /// an older copy with the same name. The destination is removed on copy
    /// failure so a partial off-disk backup is not left behind.
    pub fn mirror_backup(
        source: &Path,
        dest_root: &Path,
        name: &str,
    ) -> Result<(PathBuf, u64, u64), String> {
        if !is_backup_name(name) {
            return Err(format!("invalid backup name {name}"));
        }
        fs::create_dir_all(dest_root)
            .map_err(|error| format!("create {}: {error}", dest_root.display()))?;
        let dest = dest_root.join(name);
        if dest.exists() {
            fs::remove_dir_all(&dest)
                .map_err(|error| format!("replace {}: {error}", dest.display()))?;
        }
        let mut files = 0u64;
        let mut bytes = 0u64;
        if let Err(error) = copy_tree(source, &dest, &mut files, &mut bytes) {
            let _ = fs::remove_dir_all(&dest);
            return Err(error);
        }
        #[cfg(unix)]
        chown_backup_tree(&dest);
        #[cfg(unix)]
        rustyos_sys::sync_filesystems();
        Ok((dest, files, bytes))
    }

    /// Delete one named reset backup inside `root` after validating the name
    /// and that the target is a real directory.
    pub fn delete_backup_at(root: &Path, name: &str) -> Result<PathBuf, String> {
        let path = resolve_backup(root, Some(name))?;
        fs::remove_dir_all(&path).map_err(|error| format!("remove {}: {error}", path.display()))?;
        #[cfg(unix)]
        rustyos_sys::sync_filesystems();
        Ok(path)
    }

    /// Resolve `None`/`latest` to the newest valid backup, or an explicit
    /// `reset-<ms>` name or full path inside `root`. Rejects traversal,
    /// non-reset names, symlinks, and non-directories.
    pub fn resolve_backup(root: &Path, requested: Option<&str>) -> Result<PathBuf, String> {
        let no_backups = || format!("no reset backups found in {}", root.display());
        let Some(requested) = requested else {
            return list_backups(root)?
                .pop()
                .map(|info| info.path)
                .ok_or_else(no_backups);
        };
        if requested == "latest" {
            return list_backups(root)?
                .pop()
                .map(|info| info.path)
                .ok_or_else(no_backups);
        }
        #[cfg(unix)]
        if requested.contains('\\') {
            return Err(format!(
                "invalid backup '{requested}'; use list to see reset-<ms> backups"
            ));
        }
        let path = Path::new(requested);
        let looks_like_path =
            requested.contains('/') || (cfg!(windows) && requested.contains('\\'));
        let (name, path) = if looks_like_path {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                return Err(format!(
                    "invalid backup '{requested}'; use list to see reset-<ms> backups"
                ));
            };
            if path.parent() != Some(root) {
                return Err(format!("backup path must be inside {}", root.display()));
            }
            (name, path.to_path_buf())
        } else {
            (requested, root.join(requested))
        };
        if !is_backup_name(name) {
            return Err(format!(
                "invalid backup '{requested}'; use list to see reset-<ms> backups"
            ));
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("backup '{name}' not found in {}", root.display()))
            }
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        if !meta.file_type().is_dir() {
            return Err(format!("backup '{name}' is not a directory"));
        }
        Ok(path)
    }

    fn clear_dir_contents(dir: &Path) -> Result<usize, String> {
        let mut removed = 0usize;
        let entries =
            fs::read_dir(dir).map_err(|error| format!("read {}: {error}", dir.display()))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("read entry in {}: {error}", dir.display()))?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|error| format!("type {}: {error}", path.display()))?;
            let result = if kind.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            result.map_err(|error| format!("remove {}: {error}", path.display()))?;
            removed += 1;
        }
        Ok(removed)
    }

    /// Create a fresh private staging directory. Directory creation fails
    /// atomically when the name exists, so a planted file or symlink in `/tmp`
    /// is never followed or reused. On Unix the `0700` mode is set at creation,
    /// so there is no window with a looser mode and no ignored chmod error.
    fn create_temp_dir(root: &Path, prefix: &str) -> Result<PathBuf, String> {
        for attempt in 0u32..1000 {
            let name = if attempt == 0 {
                prefix.to_string()
            } else {
                format!("{prefix}-{attempt}")
            };
            let path = root.join(name);
            let result = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    fs::DirBuilder::new().mode(0o700).create(&path)
                }
                #[cfg(not(unix))]
                {
                    fs::create_dir(&path)
                }
            };
            match result {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("create {}: {error}", path.display())),
            }
        }
        Err(format!(
            "could not create a staging directory in {}",
            root.display()
        ))
    }

    fn cleanup_dir(path: &Path, warnings: &mut Vec<String>) {
        if let Err(error) = fs::remove_dir_all(path) {
            warnings.push(format!("could not remove {}: {error}", path.display()));
        }
    }

    fn restore_rollback(home: &Path, rollback: &Path) -> Result<(), String> {
        let _ = clear_dir_contents(home);
        let mut files = 0u64;
        let mut bytes = 0u64;
        copy_tree(rollback, home, &mut files, &mut bytes)
    }

    /// Replace the contents of `home` with a reset backup. The backup is
    /// staged in `temp_root` first, and the current home is copied to a
    /// rollback directory before anything is removed. On remove or copy failure
    /// the previous home is put back. The backup directory is never modified.
    pub fn restore_backup_at(
        home: &Path,
        backups: &Path,
        requested: Option<&str>,
        temp_root: &Path,
    ) -> Result<RestoreOutcome, String> {
        restore_backup_with_hook(home, backups, requested, temp_root, || Ok(()))
    }

    /// Restore implementation with a hook called after home is cleared and
    /// before the staged tree is copied in. Tests inject a failure there to
    /// exercise rollback; production passes a closure that always succeeds.
    pub fn restore_backup_with_hook<F>(
        home: &Path,
        backups: &Path,
        requested: Option<&str>,
        temp_root: &Path,
        fail_before_copy: F,
    ) -> Result<RestoreOutcome, String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        if !home.is_dir() {
            return Err(format!("home directory {} does not exist", home.display()));
        }
        let backup = resolve_backup(backups, requested)?;
        if !dir_has_entries(&backup)? {
            return Err(format!(
                "backup {} is empty; not restoring",
                backup.display()
            ));
        }

        let prefix = format!("rustyos-restore-{}", std::process::id());
        let stage = create_temp_dir(temp_root, &format!("{prefix}-stage"))?;
        let mut files = 0u64;
        let mut bytes = 0u64;
        if let Err(error) = copy_tree(&backup, &stage, &mut files, &mut bytes) {
            let mut warnings = Vec::new();
            cleanup_dir(&stage, &mut warnings);
            return Err(error);
        }
        let rollback = match create_temp_dir(temp_root, &format!("{prefix}-rollback")) {
            Ok(path) => path,
            Err(error) => {
                let mut warnings = Vec::new();
                cleanup_dir(&stage, &mut warnings);
                return Err(error);
            }
        };
        let mut current_files = 0u64;
        let mut current_bytes = 0u64;
        if let Err(error) = copy_tree(home, &rollback, &mut current_files, &mut current_bytes) {
            let mut warnings = Vec::new();
            cleanup_dir(&stage, &mut warnings);
            cleanup_dir(&rollback, &mut warnings);
            return Err(error);
        }

        let mut cleanup_warnings = Vec::new();
        let removed = match clear_dir_contents(home) {
            Ok(removed) => removed,
            Err(error) => {
                let rollback_result = restore_rollback(home, &rollback);
                cleanup_dir(&stage, &mut cleanup_warnings);
                cleanup_dir(&rollback, &mut cleanup_warnings);
                return Err(match rollback_result {
                    Ok(()) => format!("{error}; home rolled back to its previous contents"),
                    Err(rollback) => format!("{error}; rollback failed: {rollback}"),
                });
            }
        };
        if let Err(error) = fail_before_copy() {
            let rollback_result = restore_rollback(home, &rollback);
            cleanup_dir(&stage, &mut cleanup_warnings);
            cleanup_dir(&rollback, &mut cleanup_warnings);
            return Err(match rollback_result {
                Ok(()) => format!("{error}; home rolled back to its previous contents"),
                Err(rollback) => format!("{error}; rollback failed: {rollback}"),
            });
        }
        let mut restored_files = 0u64;
        let mut restored_bytes = 0u64;
        if let Err(error) = copy_tree(&stage, home, &mut restored_files, &mut restored_bytes) {
            let rollback_result = restore_rollback(home, &rollback);
            cleanup_dir(&stage, &mut cleanup_warnings);
            cleanup_dir(&rollback, &mut cleanup_warnings);
            return Err(match rollback_result {
                Ok(()) => format!("{error}; home rolled back to its previous contents"),
                Err(rollback) => format!("{error}; rollback failed: {rollback}"),
            });
        }
        cleanup_dir(&stage, &mut cleanup_warnings);
        cleanup_dir(&rollback, &mut cleanup_warnings);
        #[cfg(unix)]
        rustyos_sys::sync_filesystems();
        Ok(RestoreOutcome {
            backup,
            files,
            bytes,
            removed,
            cleanup_warnings,
        })
    }
}

/// Bounded copy and remove helpers for the `files` app-sandbox profile.
/// Paths must be strict children of `/home/rusty`, and symlinks are refused so
/// neither operation can walk out of the home tree.
#[cfg(any(unix, test))]
mod app_files {
    use std::fs;
    use std::path::{Path, PathBuf};

    pub const HOME: &str = "/home/rusty";
    pub const MAX_COPY_BYTES: u64 = 32 * 1024 * 1024;
    pub const MAX_COPY_ENTRIES: usize = 512;
    pub const MAX_REMOVE_ENTRIES: usize = 4096;

    /// Validate a requested path and reject `..`, `.`, symlinked prefixes, and
    /// the home root itself.
    pub fn home_subpath(path: &str) -> Result<PathBuf, String> {
        if path.contains('\0') {
            return Err("path contains NUL".to_string());
        }
        let prefix = "/home/rusty/";
        let Some(rest) = path.strip_prefix(prefix) else {
            return Err(format!("refusing path outside {HOME}: {path}"));
        };
        let mut normalized = PathBuf::from(HOME);
        let mut segments = 0usize;
        for segment in rest.split('/') {
            if segment.is_empty() {
                continue;
            }
            if segment == "." || segment == ".." {
                return Err(format!("refusing path with . or ..: {path}"));
            }
            let candidate = normalized.join(segment);
            if let Ok(meta) = fs::symlink_metadata(&candidate) {
                if meta.file_type().is_symlink() {
                    return Err(format!("refusing symlink in path: {}", candidate.display()));
                }
            }
            normalized.push(segment);
            segments += 1;
        }
        if segments == 0 {
            return Err(format!("refusing to modify {HOME} itself"));
        }
        Ok(normalized)
    }

    struct CopyBudget {
        bytes: u64,
        entries: usize,
    }

    /// Copy one file or directory tree with a byte and entry budget. The target
    /// must not exist, and the operation is rejected if the target is inside
    /// the source. A failed copy removes any partial target.
    pub fn copy_tree_bounded(
        source: &Path,
        target: &Path,
        max_bytes: u64,
        max_entries: usize,
    ) -> Result<(), String> {
        if fs::symlink_metadata(target).is_ok() {
            return Err(format!("copy target exists: {}", target.display()));
        }
        let meta = fs::symlink_metadata(source)
            .map_err(|err| format!("stat {}: {err}", source.display()))?;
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
            fs::create_dir_all(parent)
                .map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
        }
        let mut budget = CopyBudget {
            bytes: 0,
            entries: 0,
        };
        let result = copy_node(source, target, &meta, &mut budget, max_bytes, max_entries);
        if result.is_err() {
            let _ = remove_any(target);
        }
        result
    }

    fn copy_node(
        source: &Path,
        target: &Path,
        meta: &fs::Metadata,
        budget: &mut CopyBudget,
        max_bytes: u64,
        max_entries: usize,
    ) -> Result<(), String> {
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            return Err(format!("refusing to copy symlink: {}", source.display()));
        }
        budget.entries += 1;
        if budget.entries > max_entries {
            return Err(format!("copy exceeds {max_entries} entries"));
        }
        if file_type.is_dir() {
            fs::create_dir(target).map_err(|err| format!("mkdir {}: {err}", target.display()))?;
            let mut children = Vec::new();
            for entry in
                fs::read_dir(source).map_err(|err| format!("read {}: {err}", source.display()))?
            {
                children.push(entry.map_err(|err| format!("read {}: {err}", source.display()))?);
            }
            children.sort_by_key(|entry| entry.file_name());
            for entry in children {
                let child_source = entry.path();
                let child_target = target.join(entry.file_name());
                let child_meta = fs::symlink_metadata(&child_source)
                    .map_err(|err| format!("stat {}: {err}", child_source.display()))?;
                copy_node(
                    &child_source,
                    &child_target,
                    &child_meta,
                    budget,
                    max_bytes,
                    max_entries,
                )?;
            }
            Ok(())
        } else if file_type.is_file() {
            let size = meta.len();
            if budget.bytes.saturating_add(size) > max_bytes {
                return Err(format!("copy exceeds {max_bytes} bytes"));
            }
            budget.bytes = budget.bytes.saturating_add(size);
            let copied = fs::copy(source, target).map_err(|err| {
                format!("copy {} -> {}: {err}", source.display(), target.display())
            })?;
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

    fn remove_any(path: &Path) -> Result<(), String> {
        let meta =
            fs::symlink_metadata(path).map_err(|err| format!("stat {}: {err}", path.display()))?;
        if meta.file_type().is_dir() && !meta.file_type().is_symlink() {
            fs::remove_dir_all(path).map_err(|err| format!("remove {}: {err}", path.display()))
        } else {
            fs::remove_file(path).map_err(|err| format!("remove {}: {err}", path.display()))
        }
    }

    /// Remove one file or directory tree with an entry cap. Symlinks are
    /// unlinked, never followed, when they are inside a removed directory.
    pub fn remove_entry(path: &Path, max_entries: usize) -> Result<(), String> {
        let meta =
            fs::symlink_metadata(path).map_err(|err| format!("stat {}: {err}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("refusing to remove symlink: {}", path.display()));
        }
        if meta.file_type().is_dir() {
            let mut count = 0usize;
            count_tree(path, &mut count, max_entries)?;
            fs::remove_dir_all(path).map_err(|err| format!("remove {}: {err}", path.display()))
        } else if meta.file_type().is_file() {
            fs::remove_file(path).map_err(|err| format!("remove {}: {err}", path.display()))
        } else {
            Err(format!(
                "refusing to remove special file: {}",
                path.display()
            ))
        }
    }

    fn count_tree(dir: &Path, count: &mut usize, max_entries: usize) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|err| format!("read {}: {err}", dir.display()))? {
            let entry = entry.map_err(|err| format!("read {}: {err}", dir.display()))?;
            *count += 1;
            if *count > max_entries {
                return Err(format!("remove exceeds {max_entries} entries"));
            }
            let child = entry.path();
            let meta = fs::symlink_metadata(&child)
                .map_err(|err| format!("stat {}: {err}", child.display()))?;
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                count_tree(&child, count, max_entries)?;
            } else if !file_type.is_file() {
                return Err(format!(
                    "refusing to remove special file: {}",
                    child.display()
                ));
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
mod platform {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::sync::mpsc::RecvTimeoutError;
    use std::thread;
    use std::time::{Duration, Instant};

    use framebuffer::Framebuffer;
    use glass_render::Renderer;
    use rustyos_shell::clock;
    use rustyos_shell::settings::SessionSettings;
    use rustyos_shell::{Desktop, DesktopAction};

    use crate::broker::{DisplayClient, InputClient, BROKER_UID};
    use crate::test_mode::SessionMode;
    use crate::{
        splash_text, test_completion, uptime_ms_from_proc, BootOptions, SESSION_EXIT_NO_DISPLAY,
        SESSION_EXIT_POWEROFF, SESSION_EXIT_REBOOT, SESSION_EXIT_SANDBOX_FAILED,
        SESSION_EXIT_TEST_FAILED, TEST_SHELL_SCRIPT, WELCOME_TEXT,
    };

    const BUSYBOX: &str = "/bin/busybox";
    const HOME: &str = "/home/rusty";
    const LOCAL_BACKUP_ROOT: &str = "/home/.rustyos-backups";
    const OFF_BACKUP_ROOT: &str = "/mnt/backup/rustyos-backups";
    const SCHEMA_FILE: &str = "/home/rusty/.rustyos-schema";
    const PRIVATE_SELFTEST_NAME: &str = ".restore-private-selftest";
    const PRIVATE_SELFTEST_TEXT: &str = "RustyOS ext4 private backup\n";
    const SCHEMA_VERSION: u32 = 2;
    const SESSION_READY_FILE: &str = "/tmp/rustyos-session.ready";
    const SESSION_GO_FILE: &str = "/tmp/rustyos-session.go";
    const SESSION_READY_TIMEOUT: Duration = Duration::from_secs(30);
    const APP_SANDBOX_STATUS: &str = "/tmp/rustyos-app-sandbox.status";

    fn log(message: &str) {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "[rustyos] {message}");
        let _ = out.flush();
    }

    fn uptime_ms() -> Option<u64> {
        let text = fs::read_to_string("/proc/uptime").ok()?;
        uptime_ms_from_proc(&text)
    }

    /// Effective UID from `/proc/self/status` (real, effective, saved, fs).
    fn effective_uid() -> Option<u32> {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                return rest.split_whitespace().nth(1)?.parse().ok();
            }
        }
        None
    }

    fn busybox(args: &[&str]) -> bool {
        // Keep stdin inherited: `/dev/null` does not exist until devtmpfs is
        // mounted, and `Stdio::null()` would make the spawn fail.
        match Command::new(BUSYBOX).args(args).status() {
            Ok(status) => status.success(),
            Err(_) => false,
        }
    }

    const HOME_ROOT: &str = "/home";
    const USER_UID: u32 = 1000;
    const USER_GID: u32 = 1000;
    const MODULE_ROOT_DIR: &str = "/lib/modules";

    // Load native virtual-GPU drivers first, then the generic simple-framebuffer
    // driver. Unmatched drivers only register with the kernel and create no
    // device; the matching one creates /dev/dri/card0 and /dev/fb0.
    const GPU_MODULES: [&str; 8] = [
        "kernel/drivers/gpu/drm/virtio/virtio-gpu.ko",
        "kernel/drivers/gpu/drm/tiny/bochs.ko",
        "kernel/drivers/gpu/drm/tiny/cirrus-qemu.ko",
        "kernel/drivers/gpu/drm/vboxvideo/vboxvideo.ko",
        "kernel/drivers/gpu/drm/vmwgfx/vmwgfx.ko",
        "kernel/drivers/gpu/drm/hyperv/hyperv_drm.ko",
        "kernel/drivers/gpu/drm/qxl/qxl.ko",
        "kernel/drivers/gpu/drm/sysfb/simpledrm.ko",
    ];
    const PERSISTENCE_MODULES: [&str; 6] = [
        "kernel/drivers/block/virtio_blk.ko",
        "kernel/fs/fat/vfat.ko",
        "kernel/fs/nls/nls_cp437.ko",
        "kernel/fs/nls/nls_iso8859-1.ko",
        "kernel/fs/nls/nls_utf8.ko",
        "kernel/fs/ext4/ext4.ko",
    ];
    const MUSL_LOADER: &str = "/lib/ld-musl-x86_64.so.1";
    const MKE2FS: &str = "/sbin/mke2fs";
    const E2FSCK: &str = "/sbin/e2fsck";
    const INPUT_MODULES: [&str; 9] = [
        "kernel/drivers/virtio/virtio_input.ko",
        "kernel/drivers/input/evdev.ko",
        "kernel/drivers/input/mouse/psmouse.ko",
        "kernel/drivers/hid/usbhid/usbhid.ko",
        "kernel/drivers/hid/hid-generic.ko",
        "kernel/drivers/usb/host/xhci-pci.ko",
        "kernel/drivers/usb/host/ehci-pci.ko",
        "kernel/drivers/usb/host/ohci-pci.ko",
        "kernel/drivers/usb/host/uhci-hcd.ko",
    ];

    fn log_kernel_fs_messages() {
        if let Ok(output) = Command::new(BUSYBOX).arg("dmesg").output() {
            let text = String::from_utf8_lossy(&output.stdout);
            let lines: Vec<&str> = text.lines().collect();
            for line in lines
                .iter()
                .rev()
                .take(60)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                let lower = line.to_ascii_lowercase();
                if lower.contains("vda") || lower.contains("fat") || lower.contains("vfat") {
                    log(&format!("dmesg: {line}"));
                }
            }
        }
    }

    fn mount_target(source: &str, target: &str, fstype: &str) -> bool {
        let _ = fs::create_dir_all(target);
        match rustyos_sys::mount(source, target, fstype, 0, None) {
            Ok(()) => {
                log(&format!("mounted {fstype} on {target}"));
                true
            }
            Err(error) if error.raw_os_error() == Some(16) => {
                log(&format!("{target} already mounted"));
                true
            }
            Err(error) => {
                log(&format!(
                    "WARN: could not mount {fstype} on {target}: {error}"
                ));
                false
            }
        }
    }

    /// Parsed `modules.dep` plus the module directory under `/lib/modules`.
    struct ModuleStore {
        root: PathBuf,
        deps: BTreeMap<String, Vec<String>>,
    }

    impl ModuleStore {
        fn open() -> Option<Self> {
            let mut roots: Vec<PathBuf> = fs::read_dir(MODULE_ROOT_DIR)
                .ok()?
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            roots.sort();
            for root in roots {
                let Ok(text) = fs::read_to_string(root.join("modules.dep")) else {
                    continue;
                };
                let mut deps = BTreeMap::new();
                for line in text.lines() {
                    let Some((module, rest)) = line.split_once(':') else {
                        continue;
                    };
                    deps.insert(
                        module.trim().to_string(),
                        rest.split_whitespace().map(String::from).collect(),
                    );
                }
                if !deps.is_empty() {
                    return Some(Self { root, deps });
                }
            }
            None
        }

        /// Dependency-first module order for `roots` (no duplicates).
        fn ordered(&self, roots: &[&str]) -> Result<Vec<String>, String> {
            fn visit(
                store: &ModuleStore,
                module: &str,
                visiting: &mut BTreeSet<String>,
                visited: &mut BTreeSet<String>,
                order: &mut Vec<String>,
            ) -> Result<(), String> {
                if visited.contains(module) {
                    return Ok(());
                }
                if !visiting.insert(module.to_string()) {
                    return Err(format!("module dependency cycle at {module}"));
                }
                let deps = store
                    .deps
                    .get(module)
                    .ok_or_else(|| format!("module {module} is not in modules.dep"))?;
                for dep in deps {
                    visit(store, dep, visiting, visited, order)?;
                }
                visiting.remove(module);
                visited.insert(module.to_string());
                order.push(module.to_string());
                Ok(())
            }

            let mut visiting = BTreeSet::new();
            let mut visited = BTreeSet::new();
            let mut order = Vec::new();
            for root in roots {
                visit(self, root, &mut visiting, &mut visited, &mut order)?;
            }
            Ok(order)
        }

        fn load(&self, roots: &[&str]) -> Result<usize, String> {
            let order = self.ordered(roots)?;
            let mut loaded = 0usize;
            for module in order {
                let path = self.root.join(&module);
                match rustyos_sys::load_module(&path, "") {
                    Ok(()) => loaded += 1,
                    // EEXIST: built in or already loaded by an earlier root.
                    Err(error) if error.raw_os_error() == Some(17) => {}
                    Err(error) => return Err(format!("finit_module {module}: {error}")),
                }
            }
            Ok(loaded)
        }

        /// Load a set of alternative display drivers. Drivers for hardware
        /// that is not present can refuse to load with ENODEV (for example
        /// hyperv_drm outside Hyper-V); keep going so a later driver can bind.
        fn load_optional(&self, roots: &[&str]) -> Result<(usize, Vec<String>), String> {
            let order = self.ordered(roots)?;
            let mut loaded = 0usize;
            let mut skipped = Vec::new();
            for module in order {
                let path = self.root.join(&module);
                match rustyos_sys::load_module(&path, "") {
                    Ok(()) => loaded += 1,
                    // EEXIST: built in or already loaded by an earlier root.
                    Err(error) if error.raw_os_error() == Some(17) => {}
                    // ENODEV: this driver has no matching virtual device here.
                    Err(error) if error.raw_os_error() == Some(19) => {
                        let name = module.rsplit('/').next().unwrap_or(&module).to_string();
                        skipped.push(name);
                    }
                    Err(error) => return Err(format!("finit_module {module}: {error}")),
                }
            }
            Ok((loaded, skipped))
        }
    }

    fn modprobe_roots(roots: &[&str]) -> bool {
        let mut any = false;
        for module in roots {
            let name = module
                .rsplit('/')
                .next()
                .unwrap_or(module)
                .trim_end_matches(".ko");
            if busybox(&["modprobe", name]) {
                any = true;
            }
        }
        any
    }

    fn load_roots(store: Option<&ModuleStore>, roots: &[&str], label: &str) {
        if let Some(store) = store {
            match store.load(roots) {
                Ok(count) => {
                    log(&format!("{label}: loaded {count} modules via finit_module"));
                    return;
                }
                Err(error) => log(&format!(
                    "WARN: direct module load failed ({error}); using BusyBox modprobe"
                )),
            }
        }
        let ok = modprobe_roots(roots);
        log(&format!(
            "{label}: BusyBox modprobe {}",
            if ok { "ok" } else { "failed" }
        ));
    }

    /// Load display drivers. Drivers for absent virtual hardware are skipped
    /// (ENODEV) so the generic or another matching driver can still bind.
    fn load_gpu_roots(store: Option<&ModuleStore>) {
        if let Some(store) = store {
            match store.load_optional(&GPU_MODULES) {
                Ok((count, skipped)) => {
                    if skipped.is_empty() {
                        log(&format!(
                            "gpu modules: loaded {count} modules via finit_module"
                        ));
                    } else {
                        log(&format!(
                            "gpu modules: loaded {count} modules via finit_module; not present: {}",
                            skipped.join(",")
                        ));
                    }
                    return;
                }
                Err(error) => log(&format!(
                    "WARN: direct gpu module load failed ({error}); using BusyBox modprobe"
                )),
            }
        }
        let ok = modprobe_roots(&GPU_MODULES);
        log(&format!(
            "gpu modules: BusyBox modprobe {}",
            if ok { "ok" } else { "failed" }
        ));
    }

    fn wait_for_framebuffer(prefer_drm: bool) -> Option<Framebuffer> {
        for _ in 0..40 {
            let opened = if prefer_drm {
                Framebuffer::open_default()
            } else {
                Framebuffer::open_path("/dev/fb0")
            };
            if let Ok(fb) = opened {
                return Some(fb);
            }
            thread::sleep(Duration::from_millis(20));
        }
        None
    }

    fn write_if_missing(path: &Path, text: &str) {
        if !path.exists() {
            if let Err(error) = fs::write(path, text) {
                log(&format!(
                    "WARN: could not write {}: {error}",
                    path.display()
                ));
            }
        }
    }

    fn write_bytes_if_missing(path: &Path, bytes: &[u8]) {
        if !path.exists() {
            if let Err(error) = fs::write(path, bytes) {
                log(&format!(
                    "WARN: could not write {}: {error}",
                    path.display()
                ));
            }
        }
    }

    fn seed_home() {
        let home = Path::new(HOME);
        for dir in [
            "Documents",
            "Projects",
            "Music",
            "Pictures",
            "Downloads",
            "Documents/.rustyos-test",
            ".config/rustyos",
            ".local/share/Trash/files",
        ] {
            let _ = fs::create_dir_all(home.join(dir));
        }
        write_if_missing(&home.join("README.txt"), WELCOME_TEXT);
        if let Ok(sample) = rustyos_shell::compat::welcome_package() {
            write_bytes_if_missing(
                &home.join("Downloads/Hello-RustyOS-1.0-linux.tar.gz"),
                &sample,
            );
        }
        if let Ok(probe) = rustyos_shell::compat::sandbox_probe_package() {
            write_bytes_if_missing(
                &home.join("Documents/.rustyos-test/SandboxProbe-1.0-linux.tar.gz"),
                &probe,
            );
        }
        write_bytes_if_missing(
            &home.join("Downloads/Hello-RustyOS-XZ-1.0-linux.deb"),
            rustyos_shell::compat::welcome_xz_package(),
        );
        write_bytes_if_missing(
            &home.join("Downloads/Hello-RustyOS-ZSTD-1.0-linux.deb"),
            rustyos_shell::compat::welcome_zstd_package(),
        );
        write_bytes_if_missing(
            &home.join("Downloads/Hello-RustyOS-RPM-1.0-1.x86_64.rpm"),
            rustyos_shell::compat::welcome_rpm_package(),
        );
        write_bytes_if_missing(
            &home.join("Downloads/Hello-RustyOS-Alpine-1.0-r0.apk"),
            rustyos_shell::compat::welcome_alpine_package(),
        );
        write_bytes_if_missing(
            &home.join("Downloads/Hello-Windows.exe"),
            rustyos_shell::compat::welcome_windows_exe(),
        );
        write_bytes_if_missing(
            &home.join("Documents/.rustyos-test/bad-appimage.appimage"),
            rustyos_shell::compat::test_bad_appimage(),
        );
        write_bytes_if_missing(
            &home.join("Documents/.rustyos-test/Sleep-Windows.exe"),
            rustyos_shell::compat::test_sleep_windows_exe(),
        );
        write_bytes_if_missing(
            &home.join("Documents/.rustyos-test/Wine-Api-Probe.exe"),
            rustyos_shell::compat::test_wine_api_probe_exe(),
        );
        write_bytes_if_missing(
            &home.join("Documents/.rustyos-test/Test-Darwin.dmg"),
            rustyos_shell::compat::test_darwin_dmg(),
        );
        write_bytes_if_missing(
            &home.join("Documents/.rustyos-test/HelloDroid.apk"),
            rustyos_shell::compat::test_android_apk(),
        );
        write_bytes_if_missing(
            &home.join("Documents/.rustyos-test/Test-MSI.msi"),
            rustyos_shell::compat::test_msi_package(),
        );
        write_if_missing(
            &home.join("Documents/Welcome.txt"),
            "RustyOS desktop notes\n\nClick a text file in Files to open it here.\nPress Ctrl+S to save.\n",
        );
        write_if_missing(
            &home.join("Documents/ideas.txt"),
            "RustyOS notes and ideas\n- Real input through evdev\n- DRM/KMS dumb-buffer presentation\n- Persistent FAT16 home disk\n- More apps and accessibility work\n",
        );
        let settings = home.join(".config/rustyos/settings.toml");
        if !settings.exists() {
            if let Err(error) = SessionSettings::default().save(&settings) {
                log(&format!("WARN: could not seed settings: {error}"));
            }
        }
    }

    fn chown_tree(path: &Path) {
        let _ = chown(path, Some(USER_UID), Some(USER_GID));
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                chown_tree(&entry.path());
            }
        }
    }

    fn prune_root(root: &Path, keep: usize) {
        match crate::backup::prune_backups(root, keep) {
            Ok(outcome) => log(&format!(
                "RUSTYOS_BACKUP_PRUNE root={} keep={} kept={} removed={} names={}",
                root.display(),
                keep,
                outcome.kept,
                outcome.removed.len(),
                if outcome.removed.is_empty() {
                    "none".to_string()
                } else {
                    outcome.removed.join(",")
                }
            )),
            Err(error) => log(&format!(
                "WARN: backup prune failed root={}: {error}",
                root.display()
            )),
        }
    }

    /// Mirror one local backup to the optional off-disk root, then apply the
    /// retention limit to both roots.
    fn finish_backup(backup: &Path, offdisk: Option<&Path>, keep: usize) {
        if let (Some(offdisk), Some(name)) = (offdisk, backup.file_name().and_then(|n| n.to_str()))
        {
            match crate::backup::mirror_backup(backup, offdisk, name) {
                Ok((dest, files, bytes)) => log(&format!(
                    "RUSTYOS_OFFDISK_BACKUP path={} files={} bytes={} uptime_ms={}",
                    dest.display(),
                    files,
                    bytes,
                    uptime_ms().unwrap_or(0)
                )),
                Err(error) => log(&format!(
                    "RUSTYOS_OFFDISK_BACKUP status=failed path={} error=\"{}\"",
                    offdisk.join(name).display(),
                    error.replace('"', "'")
                )),
            }
        }
        prune_root(Path::new(LOCAL_BACKUP_ROOT), keep);
        if let Some(offdisk) = offdisk {
            prune_root(offdisk, keep);
        }
    }

    /// Remove everything inside `/home/rusty` for `rustyos.reset=1` after
    /// copying it to `/home/.rustyos-backups/reset-<ms>` (mirrored off-disk
    /// when available). When the backup fails, the reset is skipped so files
    /// are not deleted without a copy.
    fn reset_home_contents(offdisk: Option<&Path>, keep: usize) -> Option<PathBuf> {
        let outcome = crate::backup::reset_home_at(
            Path::new(HOME),
            Path::new(LOCAL_BACKUP_ROOT),
            uptime_ms().unwrap_or(0),
        );
        if let Some(error) = &outcome.backup_error {
            log(&format!(
                "WARN: home backup before reset failed ({error}); keeping {HOME} contents"
            ));
            log(&format!(
                "RUSTYOS_HOME_RESET removed=0 backup=skipped path={HOME} uptime_ms={}",
                uptime_ms().unwrap_or(0)
            ));
            prune_root(Path::new(LOCAL_BACKUP_ROOT), keep);
            if let Some(offdisk) = offdisk {
                prune_root(offdisk, keep);
            }
            return None;
        }
        if let Some(path) = &outcome.backup {
            log(&format!(
                "RUSTYOS_HOME_BACKUP path={} files={} bytes={} uptime_ms={}",
                path.display(),
                outcome.files,
                outcome.bytes,
                uptime_ms().unwrap_or(0)
            ));
        }
        for warning in &outcome.remove_warnings {
            log(&format!("WARN: {warning}"));
        }
        let backup = outcome
            .backup
            .as_ref()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_else(|| "none".to_string());
        log(&format!(
            "RUSTYOS_HOME_RESET removed={} backup={backup} path={HOME} uptime_ms={}",
            outcome.removed,
            uptime_ms().unwrap_or(0)
        ));
        if let Some(path) = &outcome.backup {
            finish_backup(path, offdisk, keep);
        } else {
            prune_root(Path::new(LOCAL_BACKUP_ROOT), keep);
            if let Some(offdisk) = offdisk {
                prune_root(offdisk, keep);
            }
        }
        outcome.backup
    }

    /// Mount the optional second disk (`/dev/vdb1` or `/dev/vdb`, ext4) at
    /// `/mnt/backup` and return its backup root. With
    /// `rustyos.backup_install=1` a blank `/dev/vdb` is first partitioned and
    /// formatted as ext4 using the same safe installer path as the home disk.
    fn prepare_offdisk_backup(options: &BootOptions) -> Option<PathBuf> {
        if options.backup_install {
            if Path::new("/dev/vdb").exists() {
                let already_ext4 = Path::new("/dev/vdb1").exists() && device_has_ext4("/dev/vdb1");
                if install_ext4_target("/dev/vdb") {
                    log(&format!(
                        "RUSTYOS_BACKUP_INSTALL device=/dev/vdb partition=/dev/vdb1 fs=ext4 status={}",
                        if already_ext4 { "existing" } else { "ok" }
                    ));
                } else {
                    log("RUSTYOS_BACKUP_INSTALL device=/dev/vdb status=failed");
                }
            } else {
                log("RUSTYOS_BACKUP_INSTALL device=/dev/vdb status=failed error=\"no backup disk device\"");
            }
        }
        let device = if Path::new("/dev/vdb1").exists() {
            Some("/dev/vdb1")
        } else if Path::new("/dev/vdb").exists() {
            Some("/dev/vdb")
        } else {
            None
        };
        let Some(device) = device else {
            if options.backup_install {
                log("RUSTYOS_BACKUP_DISK status=failed error=\"no backup disk device\"");
            }
            return None;
        };
        if !device_has_ext4(device) {
            log(&format!(
                "RUSTYOS_BACKUP_DISK device={device} fs=unknown status=skipped reason=not-ext4"
            ));
            return None;
        }
        if !fsck_ext4(device) {
            log(&format!(
                "RUSTYOS_BACKUP_DISK device={device} fs=ext4 status=skipped reason=fsck-failed"
            ));
            return None;
        }
        let _ = fs::create_dir_all("/mnt/backup");
        match rustyos_sys::mount(device, "/mnt/backup", "ext4", (1 << 1) | (1 << 2), None) {
            Ok(()) => {
                let root = Path::new(OFF_BACKUP_ROOT);
                let _ = fs::create_dir_all(root);
                let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o755));
                log(&format!(
                    "RUSTYOS_BACKUP_DISK device={device} mount=/mnt/backup fs=ext4 status=mounted path={OFF_BACKUP_ROOT}"
                ));
                Some(root.to_path_buf())
            }
            Err(error) => {
                log(&format!(
                    "WARN: backup disk {device} mount failed ({error}); off-disk backup disabled"
                ));
                log(&format!(
                    "RUSTYOS_BACKUP_DISK device={device} fs=ext4 status=failed reason=mount"
                ));
                None
            }
        }
    }

    /// Restore a boot-selected backup into `home`. Prefixes `offdisk:` and
    /// `local:` force one root; without a prefix the local root is tried
    /// first and the off-disk root is used as a fallback when mounted.
    fn restore_boot_home(
        home: &Path,
        offdisk: Option<&Path>,
        spec: &str,
    ) -> Result<(PathBuf, u64, u64, usize), String> {
        let (force_offdisk, rest) = if let Some(rest) = spec.strip_prefix("offdisk:") {
            (Some(true), rest)
        } else if let Some(rest) = spec.strip_prefix("local:") {
            (Some(false), rest)
        } else {
            (None, spec)
        };
        let requested = match rest {
            "" | "latest" => None,
            other => Some(other),
        };
        let mut roots: Vec<&Path> = Vec::new();
        match force_offdisk {
            Some(true) => roots
                .push(offdisk.ok_or_else(|| "off-disk backup disk is not mounted".to_string())?),
            Some(false) => roots.push(Path::new(LOCAL_BACKUP_ROOT)),
            None => {
                roots.push(Path::new(LOCAL_BACKUP_ROOT));
                if let Some(offdisk) = offdisk {
                    roots.push(offdisk);
                }
            }
        }
        let mut errors = Vec::new();
        for root in roots {
            match crate::backup::resolve_backup(root, requested) {
                Ok(path) => {
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .ok_or_else(|| "backup path has no name".to_string())?;
                    let outcome = crate::backup::restore_backup_at(
                        home,
                        root,
                        Some(name),
                        Path::new("/tmp"),
                    )?;
                    return Ok((
                        outcome.backup,
                        outcome.files,
                        outcome.bytes,
                        outcome.removed,
                    ));
                }
                Err(error) => errors.push(error),
            }
        }
        Err(if errors.is_empty() {
            "no reset backups found".to_string()
        } else {
            errors.join("; ")
        })
    }

    /// First block device to try as the data disk: MBR partition `/dev/vda1`,
    /// or legacy superfloppy `/dev/vda`.
    fn data_disk_device() -> Option<&'static str> {
        if Path::new("/dev/vda1").exists() {
            Some("/dev/vda1")
        } else if Path::new("/dev/vda").exists() {
            Some("/dev/vda")
        } else {
            None
        }
    }

    /// Run a BusyBox-compatible e2fsprogs binary through the pinned musl
    /// loader. Returns combined stdout/stderr and the exit code.
    fn run_e2fs_tool(tool: &str, args: &[&str]) -> Result<(i32, String), String> {
        if !Path::new(MUSL_LOADER).exists() || !Path::new(tool).exists() {
            return Err(format!("missing {tool} or musl loader {MUSL_LOADER}"));
        }
        let output = Command::new(MUSL_LOADER)
            .arg(tool)
            .args(args)
            .env("PATH", "/sbin:/bin:/usr/sbin:/usr/bin")
            .output()
            .map_err(|error| format!("run {tool}: {error}"))?;
        let code = output.status.code().unwrap_or(-1);
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&stderr);
        }
        Ok((code, text.trim().to_string()))
    }

    /// True when a block device starts with an ext2/3/4 superblock magic.
    fn device_has_ext4(device: &str) -> bool {
        use std::io::Read;
        let Ok(mut file) = fs::File::open(device) else {
            return false;
        };
        let mut superblock = [0u8; 2048];
        if file.read_exact(&mut superblock).is_err() {
            return false;
        }
        superblock[1080] == 0x53 && superblock[1081] == 0xEF
    }

    fn block_device_sectors(device: &str) -> Option<u64> {
        let name = Path::new(device).file_name()?.to_string_lossy();
        let text = fs::read_to_string(format!("/sys/class/block/{name}/size")).ok()?;
        text.trim().parse::<u64>().ok()
    }

    /// Partition node for a whole disk (`/dev/vda` -> `/dev/vda1`,
    /// `/dev/nvme0n1` -> `/dev/nvme0n1p1`).
    fn partition_device(device: &str) -> String {
        if device
            .chars()
            .last()
            .map(|ch| ch.is_ascii_digit())
            .unwrap_or(false)
        {
            format!("{device}p1")
        } else {
            format!("{device}1")
        }
    }

    /// True when the 512-byte sector already holds RustyOS's single Linux
    /// partition layout (MBR signature, type 0x83 at LBA 2048, non-empty).
    fn has_rustyos_ext4_layout(sector: &[u8; 512]) -> bool {
        sector[510] == 0x55
            && sector[511] == 0xAA
            && sector[446 + 4] == 0x83
            && u32::from_le_bytes([sector[454], sector[455], sector[456], sector[457]]) == 2048
            && u32::from_le_bytes([sector[458], sector[459], sector[460], sector[461]]) > 0
    }

    /// Validate a blank target or an existing RustyOS layout, write an MBR
    /// only when the disk is blank, require `BLKRRPART` to succeed after
    /// writing, then format the Linux partition with mke2fs. A foreign
    /// partition table is never overwritten.
    fn install_ext4_target(device: &str) -> bool {
        use std::io::{Read, Seek, SeekFrom, Write};
        use std::os::unix::fs::FileTypeExt;
        let metadata = match fs::metadata(device) {
            Ok(metadata) => metadata,
            Err(error) => {
                log(&format!(
                    "RUSTYOS_INSTALL_FAILED device={device} error=\"stat device: {error}\""
                ));
                return false;
            }
        };
        if !metadata.file_type().is_block_device() {
            log(&format!(
                "RUSTYOS_INSTALL_FAILED device={device} error=\"not a block device\""
            ));
            return false;
        }
        let partition_start: u32 = 2048;
        let total_sectors = block_device_sectors(device).unwrap_or(131_072);
        if total_sectors <= u64::from(partition_start) + 16 {
            log(&format!(
                "RUSTYOS_INSTALL_FAILED device={device} error=\"disk too small\""
            ));
            return false;
        }
        let mut existing = [0u8; 512];
        if let Err(error) =
            fs::File::open(device).and_then(|mut file| file.read_exact(&mut existing))
        {
            log(&format!(
                "RUSTYOS_INSTALL_FAILED device={device} error=\"read first sector: {error}\""
            ));
            return false;
        }
        if !has_rustyos_ext4_layout(&existing) {
            if existing.iter().any(|&byte| byte != 0) {
                log(&format!(
                    "RUSTYOS_INSTALL_FAILED device={device} error=\"refusing to overwrite existing partition table; use a blank ext4 target\""
                ));
                return false;
            }
            let partition_sectors = total_sectors - u64::from(partition_start);
            let mut mbr = vec![0u8; 512];
            mbr[440..444].copy_from_slice(&0x5255_5354u32.to_le_bytes());
            mbr[446] = 0x00;
            mbr[447..450].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
            mbr[450] = 0x83;
            mbr[451..454].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
            mbr[454..458].copy_from_slice(&partition_start.to_le_bytes());
            mbr[458..462].copy_from_slice(&(partition_sectors as u32).to_le_bytes());
            mbr[510] = 0x55;
            mbr[511] = 0xAA;
            let write_result = (|| -> std::io::Result<()> {
                let mut file = fs::OpenOptions::new().read(true).write(true).open(device)?;
                file.seek(SeekFrom::Start(0))?;
                file.write_all(&mbr)?;
                file.sync_all()
            })();
            if let Err(error) = write_result {
                log(&format!(
                    "RUSTYOS_INSTALL_FAILED device={device} error=\"write MBR: {error}\""
                ));
                return false;
            }
            if let Err(error) = rustyos_sys::reread_partition_table(device) {
                log(&format!(
                    "RUSTYOS_INSTALL_FAILED device={device} error=\"BLKRRPART failed: {error}\""
                ));
                return false;
            }
        }
        let partition = partition_device(device);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !Path::new(&partition).exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        if !Path::new(&partition).exists() {
            log(&format!(
                "RUSTYOS_INSTALL_FAILED device={device} error=\"partition {partition} did not appear\""
            ));
            return false;
        }
        // Never reformat a partition that already holds ext4. Keeping
        // `rustyos.install=1` or `rustyos.backup_install=1` on the command
        // line must be idempotent, or every boot would erase user data.
        if device_has_ext4(&partition) {
            log(&format!(
                "RUSTYOS_INSTALL device={device} partition={partition} fs=ext4 status=existing"
            ));
            return true;
        }
        match run_e2fs_tool(
            MKE2FS,
            &["-t", "ext4", "-L", "RUSTYOS", "-F", "-q", &partition],
        ) {
            Ok((0, _)) => {
                log(&format!(
                    "RUSTYOS_INSTALL device={device} partition={partition} fs=ext4 status=ok"
                ));
                true
            }
            Ok((code, output)) => {
                log(&format!(
                    "RUSTYOS_INSTALL_FAILED device={device} partition={partition} code={code} output=\"{}\"",
                    output.replace('\n', " | ")
                ));
                false
            }
            Err(error) => {
                log(&format!(
                    "RUSTYOS_INSTALL_FAILED device={device} partition={partition} error=\"{error}\""
                ));
                false
            }
        }
    }

    /// Check and repair an ext4 device with e2fsck before mounting it.
    fn fsck_ext4(device: &str) -> bool {
        let (mut code, mut output) = match run_e2fs_tool(E2FSCK, &["-p", device]) {
            Ok((c, text)) => (c, text),
            Err(error) => (-1, error),
        };
        if !matches!(code, 0 | 1) {
            match run_e2fs_tool(E2FSCK, &["-y", device]) {
                Ok((c, text)) => {
                    code = c;
                    if !text.is_empty() {
                        output = text;
                    }
                }
                Err(error) => output = error,
            }
        }
        let ok = matches!(code, 0 | 1);
        log(&format!(
            "RUSTYOS_FSCK device={device} fs=ext4 status={} code={} detail=\"{}\"",
            if ok { "ok" } else { "failed" },
            code,
            output.replace('\n', " | ")
        ));
        ok
    }

    /// Mount `/home` from the optional data disk (ext4 installer target or
    /// legacy FAT16), or fall back to RAM, seed missing welcome files, and give
    /// user `rusty` ownership.
    fn prepare_home(options: &BootOptions) {
        let _ = fs::create_dir_all(HOME_ROOT);
        let mut disk = false;
        let mut disk_device = "tmpfs";
        let mut disk_fs = "tmpfs";
        if options.persistence {
            if options.install && Path::new("/dev/vda").exists() {
                let _ = install_ext4_target("/dev/vda");
            } else if options.install {
                log("RUSTYOS_INSTALL_FAILED device=/dev/vda error=\"no data disk device\"");
            }
            if let Some(device) = data_disk_device() {
                if device_has_ext4(device) {
                    if fsck_ext4(device) {
                        match rustyos_sys::mount(
                            device,
                            HOME_ROOT,
                            "ext4",
                            (1 << 1) | (1 << 2),
                            None,
                        ) {
                            Ok(()) => {
                                log(&format!("mounted ext4 data disk {device} on /home"));
                                disk = true;
                                disk_device = device;
                                disk_fs = "ext4";
                            }
                            Err(error) => {
                                log(&format!(
                                    "WARN: ext4 data disk {device} mount failed ({error}); using RAM home"
                                ));
                                log_kernel_fs_messages();
                            }
                        }
                    } else {
                        log(&format!(
                            "RUSTYOS_HOME_EXT4_SKIPPED device={device} fs=ext4 reason=fsck-failed action=no-rw-mount"
                        ));
                    }
                } else {
                    match rustyos_sys::mount(
                        device,
                        HOME_ROOT,
                        "vfat",
                        0,
                        Some("uid=1000,gid=1000,umask=022,shortname=mixed,iocharset=utf8"),
                    ) {
                        Ok(()) => {
                            log(&format!("mounted vfat data disk {device} on /home"));
                            disk = true;
                            disk_device = device;
                            disk_fs = "vfat";
                        }
                        Err(error) => {
                            log(&format!(
                                "WARN: data disk {device} mount failed ({error}); using RAM home"
                            ));
                            log_kernel_fs_messages();
                        }
                    }
                }
            } else {
                log("no data disk device /dev/vda1 or /dev/vda; using RAM home");
            }
        } else {
            log("persistence disabled by cmdline; using RAM home");
        }
        if !disk {
            let _ = fs::create_dir_all(HOME_ROOT);
            mount_target("tmpfs", HOME_ROOT, "tmpfs");
        }
        let _ = fs::create_dir_all(HOME);
        // Look for the off-disk backup partition before reset/upgrade so
        // backups can be mirrored and pruned in the same boot.
        let offdisk = prepare_offdisk_backup(options);
        let had_content = fs::read_dir(HOME)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
        let mut reset_done = false;
        if options.reset {
            reset_home_contents(offdisk.as_deref(), options.backup_keep);
            reset_done = true;
        }
        let mut restored = false;
        if let Some(spec) = &options.restore {
            match restore_boot_home(Path::new(HOME), offdisk.as_deref(), spec) {
                Ok((backup, files, bytes, removed)) => {
                    restored = true;
                    log(&format!(
                        "RUSTYOS_BOOT_RESTORE backup={} path={HOME} files={files} bytes={bytes} removed={removed} status=ok",
                        backup.display()
                    ));
                }
                Err(error) => log(&format!(
                    "RUSTYOS_BOOT_RESTORE status=failed error=\"{}\"",
                    error.replace('"', "'")
                )),
            }
        }
        let schema_text = format!("version={SCHEMA_VERSION}\n");
        let schema_current = fs::read_to_string(SCHEMA_FILE)
            .map(|text| text.trim() == format!("version={SCHEMA_VERSION}"))
            .unwrap_or(false);
        let mut upgrade_backup: Option<(PathBuf, u64, u64)> = None;
        if !schema_current && !reset_done && !restored && had_content {
            match crate::backup::backup_home_at(
                Path::new(HOME),
                Path::new(LOCAL_BACKUP_ROOT),
                uptime_ms().unwrap_or(0),
            ) {
                Ok(Some((path, files, bytes))) => upgrade_backup = Some((path, files, bytes)),
                Ok(None) => {}
                Err(error) => log(&format!("WARN: pre-upgrade home backup failed: {error}")),
            }
        }
        seed_home();
        if !schema_current {
            if let Err(error) = fs::write(SCHEMA_FILE, &schema_text) {
                log(&format!(
                    "WARN: could not write home schema marker: {error}"
                ));
            }
        }
        write_if_missing(
            Path::new("/home/.rustyos-auth"),
            &rustyos_shell::auth::default_auth_contents(),
        );
        // On vfat the mount options already present files as uid/gid 1000;
        // on ext4/tmpfs this gives the non-root session ownership of its home.
        chown_tree(Path::new(HOME));
        if let Some((backup, files, bytes)) = &upgrade_backup {
            log(&format!(
                "RUSTYOS_HOME_UPGRADE from=0 to={SCHEMA_VERSION} backup={} files={files} bytes={bytes}",
                backup.display()
            ));
            finish_backup(backup, offdisk.as_deref(), options.backup_keep);
        } else if !schema_current && !restored {
            log(&format!(
                "RUSTYOS_HOME_UPGRADE from=0 to={SCHEMA_VERSION} backup=none files=0 bytes=0"
            ));
        }
        log(&format!(
            "RUSTYOS_HOME_SCHEMA version={SCHEMA_VERSION} status={}",
            if schema_current {
                "current"
            } else {
                "upgraded"
            }
        ));
        log(&format!(
            "RUSTYOS_HOME mode={} device={} fs={}",
            if disk { "disk" } else { "ram" },
            disk_device,
            disk_fs
        ));
    }

    fn poweroff() {
        let _ = busybox(&["poweroff", "-f"]);
    }

    fn start_interactive_shell(options: &BootOptions) -> ! {
        loop {
            // A new session plus cttyhack attaches the real serial/virtual
            // console; this avoids ash's "can't access tty" warning and gives
            // the compatibility shell working job control.
            let child = Command::new(BUSYBOX)
                .args(["setsid", BUSYBOX, "cttyhack", BUSYBOX, "sh", "-i"])
                .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
                .env("HOME", "/root")
                .env("TERM", "linux")
                .spawn()
                .or_else(|_| {
                    Command::new(BUSYBOX)
                        .args(["sh", "-i"])
                        .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
                        .env("HOME", "/root")
                        .env("TERM", "linux")
                        .spawn()
                });
            match child {
                Ok(mut child) => {
                    log(&format!("RUSTYOS_SHELL_STARTED pid={}", child.id()));
                    let _ = child.wait();
                    log("RUSTYOS_SHELL_EXITED");
                }
                Err(error) => {
                    log(&format!("ERROR: shell spawn failed: {error}"));
                    thread::sleep(Duration::from_secs(1));
                }
            }
            if options.poweroff_on_shell_exit {
                log("powering off after shell exit");
                poweroff();
                loop {
                    thread::sleep(Duration::from_secs(60));
                }
            }
        }
    }

    fn run_test_shell() -> ! {
        let status = Command::new(BUSYBOX)
            .args(["sh", "-c", TEST_SHELL_SCRIPT])
            .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
            .env("HOME", "/root")
            .status();
        let ok = match status {
            Ok(s) => {
                log(&format!(
                    "RUSTYOS_TEST_SHELL_EXIT code={}",
                    s.code().unwrap_or(-1)
                ));
                s.success()
            }
            Err(error) => {
                log(&format!("ERROR: test shell failed: {error}"));
                false
            }
        };
        log(&format!(
            "RUSTYOS_TEST_DONE uptime_ms={} ok={ok}",
            uptime_ms().unwrap_or(0)
        ));
        poweroff();
        // QEMU usually exits on poweroff. Never exit PID 1: the kernel would
        // panic. Sleep without polling while the harness closes the VM.
        loop {
            thread::sleep(Duration::from_secs(60));
        }
    }

    fn finish(action: DesktopAction) -> ! {
        log(&format!(
            "RUSTYOS_SHUTDOWN_REQUESTED action={:?} uptime_ms={}",
            action,
            uptime_ms().unwrap_or(0)
        ));
        rustyos_sys::sync_filesystems();
        let ok = match action {
            DesktopAction::PowerOff => busybox(&["poweroff", "-f"]),
            DesktopAction::Reboot => busybox(&["reboot", "-f"]),
        };
        if ok {
            log("RUSTYOS_SHUTDOWN_COMMAND_SENT");
        } else {
            log("WARN: shutdown command failed; halting the loop");
        }
        loop {
            thread::sleep(Duration::from_secs(60));
        }
    }

    fn present(
        desktop: &mut Desktop,
        display: &mut DisplayClient,
        frames: &mut u64,
    ) -> Result<u64, String> {
        let started = Instant::now();
        let (canvas, damage) = desktop.frame_with_damage();
        let render_ms = started.elapsed().as_secs_f64() * 1000.0;
        let blit_start = Instant::now();
        let checksum = display.present_damage(canvas, damage)?;
        let present_ms = blit_start.elapsed().as_secs_f64() * 1000.0;
        *frames += 1;
        if *frames <= 2 || (*frames).is_multiple_of(60) {
            log(&format!(
                "RUSTYOS_FRAME_PRESENTED frames={} render_ms={:.2} present_ms={:.2} checksum={:016x}",
                *frames, render_ms, present_ms, checksum
            ));
        }
        Ok(checksum)
    }

    enum SessionEnd {
        Action(DesktopAction),
        TestFailed,
        NoDisplay,
    }

    fn action_exit_code(action: DesktopAction) -> i32 {
        match action {
            DesktopAction::PowerOff => SESSION_EXIT_POWEROFF,
            DesktopAction::Reboot => SESSION_EXIT_REBOOT,
        }
    }

    fn exit_code_action(code: Option<i32>) -> Option<DesktopAction> {
        match code {
            Some(SESSION_EXIT_POWEROFF) => Some(DesktopAction::PowerOff),
            Some(SESSION_EXIT_REBOOT) => Some(DesktopAction::Reboot),
            _ => None,
        }
    }

    fn grant_session_devices() {
        let mut paths = vec![
            PathBuf::from("/dev/dri/card0"),
            PathBuf::from("/dev/dri/renderD128"),
            PathBuf::from("/dev/fb0"),
        ];
        if let Ok(entries) = fs::read_dir("/dev/input") {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("event") {
                    paths.push(path);
                }
            }
        }
        for path in paths {
            if !path.exists() {
                continue;
            }
            if let Err(error) = chown(&path, Some(0), Some(USER_GID)) {
                log(&format!(
                    "WARN: could not set group on {}: {error}",
                    path.display()
                ));
            }
            if let Err(error) = fs::set_permissions(&path, fs::Permissions::from_mode(0o660)) {
                log(&format!(
                    "WARN: could not set mode on {}: {error}",
                    path.display()
                ));
            }
        }
    }

    /// Create the root:rust group-writable broker channel directory and clear
    /// stale channel files from an earlier run.
    fn setup_broker_channels() {
        let dir = Path::new(crate::broker::RUN_DIR);
        let _ = fs::create_dir_all(dir);
        for path in [
            crate::broker::FRAME_FILE,
            crate::broker::INPUT_SOCK,
            crate::broker::DISPLAY_SOCK,
            crate::broker::READY_FILE,
        ] {
            let _ = fs::remove_file(path);
        }
        let _ = chown(dir, Some(0), Some(USER_GID));
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o770));
    }

    fn cleanup_broker_channels() {
        for path in [
            crate::broker::FRAME_FILE,
            crate::broker::INPUT_SOCK,
            crate::broker::DISPLAY_SOCK,
            crate::broker::READY_FILE,
        ] {
            let _ = fs::remove_file(path);
        }
    }

    fn spawn_broker(width: u32, height: u32, options: &BootOptions) -> std::io::Result<Child> {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/init"));
        let _ = fs::remove_file(crate::broker::READY_FILE);
        let mut command = Command::new(exe);
        command
            .arg("--broker")
            .arg(width.to_string())
            .arg(height.to_string())
            .arg(if options.display_drm { "drm" } else { "fbdev" })
            .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
            .uid(BROKER_UID)
            .gid(USER_GID);
        if let Some(mode) = options.test_mode.broker_fail_mode() {
            command.arg(mode.as_str());
        }
        command.spawn()
    }

    fn wait_for_broker_ready(child: &mut Child) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if Path::new(crate::broker::READY_FILE).exists() {
                return true;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    log(&format!(
                        "WARN: display broker exited before ready: {status}"
                    ));
                    return false;
                }
                Ok(None) => {}
                Err(error) => {
                    log(&format!("WARN: could not poll display broker: {error}"));
                    return false;
                }
            }
            if Instant::now() >= deadline {
                log("WARN: timed out waiting for display broker ready");
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn reap_broker(broker: Option<Child>) {
        if let Some(mut child) = broker {
            let deadline = Instant::now() + Duration::from_millis(300);
            let status = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Ok(None) => {
                        let _ = child.kill();
                        break child.wait().ok();
                    }
                    Err(_) => break child.wait().ok(),
                }
            };
            log(&format!(
                "RUSTYOS_BROKER_REAPED code={:?}",
                status.and_then(|status| status.code())
            ));
        }
        cleanup_broker_channels();
    }

    fn spawn_session(width: u32, height: u32, options: &BootOptions) -> std::io::Result<Child> {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/init"));
        let _ = fs::remove_file(SESSION_READY_FILE);
        let _ = fs::remove_file(SESSION_GO_FILE);
        let mode = options.test_mode.session_mode();
        let mut command = Command::new(exe);
        command
            .arg("--session")
            .arg(width.to_string())
            .arg(height.to_string())
            .arg(if options.display_drm { "drm" } else { "fbdev" })
            .arg(mode.as_arg())
            .arg(if options.lock { "lock" } else { "unlock" })
            .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
            .env("HOME", HOME)
            .env("TERM", "linux")
            .uid(USER_UID)
            .gid(USER_GID);
        command.spawn()
    }

    fn wait_for_session_ready(child: &mut Child) -> bool {
        let deadline = Instant::now() + SESSION_READY_TIMEOUT;
        loop {
            if Path::new(SESSION_READY_FILE).exists() {
                return true;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    log(&format!(
                        "WARN: session exited before display handoff: {status}"
                    ));
                    return false;
                }
                Ok(None) => {}
                Err(error) => {
                    log(&format!("WARN: could not poll session: {error}"));
                    return false;
                }
            }
            if Instant::now() >= deadline {
                log("WARN: timed out waiting for desktop session display handoff");
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// App-sandbox self-test: run the helper for every app profile, check the
    /// `/dev/zero` and write probes, and confirm the wrapped command runs.
    fn app_sandbox_selftest() -> bool {
        const PROFILES: [(&str, &str); 7] = [
            ("terminal", "allowed"),
            ("files", "allowed"),
            ("notes", "blocked"),
            ("settings", "blocked"),
            ("reminders", "blocked"),
            ("calculator", "blocked"),
            ("gallery", "blocked"),
        ];
        let mut all_ok = true;
        for (profile, expected_write) in PROFILES {
            let _ = fs::remove_file(APP_SANDBOX_STATUS);
            let result = Command::new("/init")
                .args([
                    "--app-sandbox",
                    profile,
                    "/bin/busybox",
                    "sh",
                    "-c",
                    "echo app-sandbox-ok",
                ])
                .output();
            let status = fs::read_to_string(APP_SANDBOX_STATUS)
                .unwrap_or_default()
                .trim()
                .to_string();
            let ok = match result {
                Ok(output) => {
                    let stdout_raw = String::from_utf8_lossy(&output.stdout);
                    let stderr_raw = String::from_utf8_lossy(&output.stderr);
                    let stdout = stdout_raw.replace('\n', " | ");
                    let stderr = stderr_raw.replace('\n', " | ");
                    let ok = output.status.success()
                        && stdout_raw.trim() == "app-sandbox-ok"
                        && status.contains(&format!("app={profile}"))
                        && status.contains("probe=/dev/zero:blocked")
                        && status.contains(&format!("write={expected_write}"));
                    if !status.is_empty() {
                        log(&format!("RUSTYOS_APP_SANDBOX {status}"));
                    }
                    log(&format!(
                        "RUSTYOS_APP_SANDBOX_SELFTEST profile={profile} ok={ok} code={:?} status=\"{}\" stdout=\"{}\" stderr=\"{}\"",
                        output.status.code(),
                        status,
                        stdout.trim(),
                        stderr.trim()
                    ));
                    ok
                }
                Err(error) => {
                    log(&format!(
                        "RUSTYOS_APP_SANDBOX_SELFTEST profile={profile} ok=false code=none status=\"{}\" stdout=\"\" stderr=\"{error}\"",
                        status
                    ));
                    false
                }
            };
            all_ok &= ok;
        }
        log(&format!(
            "RUSTYOS_APP_SANDBOX_SELFTEST ok={all_ok} profiles={}",
            PROFILES.len()
        ));
        all_ok
    }

    /// Desktop session event loop. Runs in the non-root child process and
    /// returns the confirmed power action to PID 1 through the exit status.
    fn run_desktop(
        test_mode: bool,
        display: &mut DisplayClient,
        input: &InputClient,
        mut desktop: Desktop,
    ) -> SessionEnd {
        let mut frames = 0u64;

        if test_mode {
            let app_sandbox_ok = app_sandbox_selftest();
            let (action, ok) = desktop.run_self_test();
            log("RUSTYOS_DESKTOP_SELFTEST_COMPLETE");
            if let Err(error) = present(&mut desktop, display, &mut frames) {
                log(&format!("WARN: self-test frame present failed: {error}"));
            }
            return if ok && app_sandbox_ok {
                SessionEnd::Action(action)
            } else {
                SessionEnd::TestFailed
            };
        }

        desktop.enable_animations();
        match present(&mut desktop, display, &mut frames) {
            Ok(checksum) => log(&format!(
                "RUSTYOS_DESKTOP_READY width={} height={} uptime_ms={} checksum={:016x}",
                desktop.width(),
                desktop.height(),
                uptime_ms().unwrap_or(0),
                checksum
            )),
            Err(error) => {
                log(&format!("WARN: initial desktop present failed: {error}"));
                return SessionEnd::NoDisplay;
            }
        }

        let mut last_frame = Instant::now();
        loop {
            // Recompute every iteration so input cannot leave a stale timeout.
            // While a window, Dock, or popover is animating, wake on a short
            // frame timer; while the Clock stopwatch or timer is running, wake
            // on its live tick; an idle desktop still blocks until input or the
            // next clock minute.
            let seconds_to_next = clock::now().seconds_to_next.max(1);
            let timeout = if desktop.is_animating() {
                Duration::from_millis(16)
            } else if let Some(live_ms) = desktop.next_tick_ms() {
                Duration::from_millis(live_ms)
            } else {
                Duration::from_secs(seconds_to_next)
            };
            match input.recv_timeout(timeout) {
                Ok(input_event) => {
                    let was_animating = desktop.is_animating();
                    if let Some(action) = desktop.handle_input(input_event) {
                        return SessionEnd::Action(action);
                    }
                    // Drain a burst of queued events (mouse motion) and draw
                    // once. This is event-driven, not a polling loop.
                    while let Ok(next) = input.try_recv() {
                        if let Some(action) = desktop.handle_input(next) {
                            return SessionEnd::Action(action);
                        }
                    }
                    if was_animating && desktop.is_animating() {
                        let dt = last_frame.elapsed().as_secs_f32() * 1000.0;
                        desktop.tick_animations(dt);
                    }
                    desktop.tick_live();
                    last_frame = Instant::now();
                    if desktop.is_dirty() {
                        if let Err(error) = present(&mut desktop, display, &mut frames) {
                            log(&format!("WARN: present failed: {error}"));
                            return SessionEnd::NoDisplay;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    let info = clock::now();
                    desktop.set_clock_time(info.unix_secs);
                    desktop.tick_live();
                    if desktop.is_animating() {
                        let dt = last_frame.elapsed().as_secs_f32() * 1000.0;
                        desktop.tick_animations(dt);
                    }
                    last_frame = Instant::now();
                    if desktop.is_dirty() {
                        if let Err(error) = present(&mut desktop, display, &mut frames) {
                            log(&format!("WARN: clock present failed: {error}"));
                            return SessionEnd::NoDisplay;
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    log("WARN: broker input channel closed; exiting session");
                    return SessionEnd::NoDisplay;
                }
            }
        }
    }

    /// Read one colon-separated field from `/proc/self/status`.
    fn proc_status_field(name: &str) -> Option<String> {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some((key, value)) = line.split_once(':') {
                if key == name {
                    return Some(value.trim().to_string());
                }
            }
        }
        None
    }

    /// A write open of `/proc/self/comm` is allowed by DAC for the owning
    /// uid, but the Landlock root rule grants only read access. Opening it
    /// for write must therefore fail with EACCES (or EPERM).
    fn landlock_probe() -> &'static str {
        match fs::OpenOptions::new().write(true).open("/proc/self/comm") {
            Ok(_) => "allowed",
            Err(error) if matches!(error.raw_os_error(), Some(1 | 13)) => "blocked",
            Err(_) => "error",
        }
    }

    fn seccomp_probe() -> &'static str {
        match rustyos_sys::probe_seccomp_denied() {
            Err(error) if error.raw_os_error() == Some(1) => "blocked",
            Err(_) => "error",
            Ok(()) => "allowed",
        }
    }

    /// Apply and self-check the session sandbox. Returns `Err` when the
    /// kernel refuses Landlock or seccomp, or a probe shows the policy is not
    /// active, so the session fails closed instead of running unsandboxed.
    fn enable_session_sandbox() -> Result<(), ()> {
        let status = match rustyos_sys::harden_session() {
            Ok(status) => status,
            Err(error) => {
                log(&format!("RUSTYOS_SANDBOX_FAILED error=\"{error}\""));
                return Err(());
            }
        };
        let landlock = landlock_probe();
        let seccomp = seccomp_probe();
        let no_new_privs = proc_status_field("NoNewPrivs").unwrap_or_else(|| "unknown".to_string());
        let seccomp_mode = proc_status_field("Seccomp").unwrap_or_else(|| "unknown".to_string());
        log(&format!(
            "RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi={} no_new_privs={} seccomp_mode={} landlock_probe={} seccomp_probe={}",
            status.landlock_abi, no_new_privs, seccomp_mode, landlock, seccomp
        ));
        if landlock != "blocked"
            || seccomp != "blocked"
            || no_new_privs != "1"
            || seccomp_mode != "2"
        {
            log("RUSTYOS_SANDBOX_FAILED: policy probes did not confirm the sandbox");
            return Err(());
        }
        Ok(())
    }

    fn home_is_ext4() -> bool {
        fs::read_to_string("/proc/mounts")
            .map(|text| {
                text.lines().any(|line| {
                    let mut fields = line.split_whitespace();
                    fields.next();
                    fields.next() == Some("/home") && fields.next() == Some("ext4")
                })
            })
            .unwrap_or(false)
    }

    /// Test fixture for the ext4 0600 restore check: a uid 1000 session
    /// writes a private hidden file, so a later root-run reset backup must
    /// copy it as root-owned 0600 and chown the backup tree for uid 1000.
    fn seed_private_selftest_file() {
        let path = Path::new(HOME).join(PRIVATE_SELFTEST_NAME);
        let result = fs::write(&path, PRIVATE_SELFTEST_TEXT.as_bytes())
            .and_then(|_| fs::set_permissions(&path, fs::Permissions::from_mode(0o600)));
        match result {
            Ok(()) => log(&format!(
                "RUSTYOS_RESTORE_PRIVATE_SEED path={} mode=0600 uid={}",
                path.display(),
                effective_uid().unwrap_or(0)
            )),
            Err(error) => log(&format!(
                "WARN: could not seed private restore fixture {}: {error}",
                path.display()
            )),
        }
    }

    fn echo_command_output(output: &std::process::Output) {
        let mut stdout = std::io::stdout();
        let _ = stdout.write_all(&output.stdout);
        let _ = stdout.write_all(&output.stderr);
        let _ = stdout.flush();
    }

    /// Run `rustyos-restore` as the sandboxed session user and check that it
    /// lists, restores, and cleans up without leaving the current home behind.
    /// With `offdisk`, use `--offdisk` and require the backup under
    /// `/mnt/backup/rustyos-backups`.
    fn run_restore_self_test(offdisk: bool) -> i32 {
        let root = if offdisk {
            "/mnt/backup/rustyos-backups"
        } else {
            "/home/.rustyos-backups"
        };
        log(&format!(
            "RUSTYOS_RESTORE_SELFTEST_START mode={}",
            if offdisk { "offdisk" } else { "local" }
        ));
        let home = Path::new(HOME);
        let tool = "/bin/rustyos-restore";
        let run = |args: &[&str]| -> Result<std::process::Output, String> {
            let mut command = Command::new(tool);
            if offdisk {
                command.arg("--offdisk");
            }
            command
                .args(args)
                .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
                .env("HOME", HOME)
                .output()
                .map_err(|error| format!("run {tool}: {error}"))
        };
        let mut ok = true;
        let mut failures = Vec::new();

        match run(&["list"]) {
            Ok(output) => {
                echo_command_output(&output);
                let text = String::from_utf8_lossy(&output.stdout);
                if !output.status.success()
                    || !text.contains("reset-")
                    || !text.contains("files=")
                    || !text.contains("bytes=")
                {
                    ok = false;
                    failures.push(format!(
                        "list output unexpected: stdout={:?} stderr={:?} status={}",
                        text.trim(),
                        String::from_utf8_lossy(&output.stderr).trim(),
                        output.status
                    ));
                }
            }
            Err(error) => {
                ok = false;
                failures.push(error);
            }
        }

        let sentinel = home.join(".restore-selftest-current");
        let readme = home.join("README.txt");
        let private_path = home.join(PRIVATE_SELFTEST_NAME);
        let check_private = home_is_ext4();
        if let Err(error) = fs::write(&sentinel, b"current\n") {
            ok = false;
            failures.push(format!("write sentinel: {error}"));
        }
        if let Err(error) = fs::write(&readme, b"changed by restore self-test\n") {
            ok = false;
            failures.push(format!("write README: {error}"));
        }
        if check_private {
            if let Err(error) = fs::write(&private_path, b"changed by restore self-test\n") {
                ok = false;
                failures.push(format!("write private fixture: {error}"));
            }
        }
        match run(&["latest"]) {
            Ok(output) => {
                echo_command_output(&output);
                let text = String::from_utf8_lossy(&output.stdout);
                let marker = text.contains(&format!("Restored /home/rusty from {root}/reset-"))
                    && text.contains(&format!("RUSTYOS_HOME_RESTORE backup={root}/reset-"))
                    && text.contains("path=/home/rusty");
                if !output.status.success() || !marker {
                    ok = false;
                    failures.push(format!(
                        "restore output unexpected: stdout={:?} stderr={:?} status={}",
                        text.trim(),
                        String::from_utf8_lossy(&output.stderr).trim(),
                        output.status
                    ));
                }
            }
            Err(error) => {
                ok = false;
                failures.push(error);
            }
        }
        if sentinel.exists() {
            ok = false;
            failures.push("sentinel file still present after restore".to_string());
        }
        match fs::read_to_string(&readme) {
            Ok(text) if text.contains("Welcome to RustyOS") => {}
            Ok(_) => {
                ok = false;
                failures.push("README.txt was not restored".to_string());
            }
            Err(error) => {
                ok = false;
                failures.push(format!("read restored README.txt: {error}"));
            }
        }
        if check_private {
            let content_ok = fs::read(&private_path)
                .map(|content| content == PRIVATE_SELFTEST_TEXT.as_bytes())
                .unwrap_or(false);
            let metadata = fs::metadata(&private_path).ok();
            let mode = metadata
                .as_ref()
                .map(|meta| meta.permissions().mode() & 0o777)
                .unwrap_or(0);
            let owner = metadata.as_ref().map(|meta| meta.uid()).unwrap_or(0);
            if content_ok && mode == 0o600 && owner == USER_UID {
                log(&format!(
                    "RUSTYOS_RESTORE_PRIVATE_SELFTEST path={} mode=0600 uid={} content=ok",
                    private_path.display(),
                    USER_UID
                ));
            } else {
                ok = false;
                failures.push(format!(
                    "private 0600 fixture not restored for uid {USER_UID}: content_ok={content_ok} mode={mode:o} uid={owner}"
                ));
            }
        }
        let leftovers = fs::read_dir("/tmp")
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("rustyos-restore-")
                    })
                    .count()
            })
            .unwrap_or(0);
        if leftovers != 0 {
            ok = false;
            failures.push(format!("staging leftovers in /tmp: {leftovers}"));
        }
        let backups_intact = fs::read_dir(root)
            .map(|entries| {
                entries
                    .flatten()
                    .any(|entry| entry.file_name().to_string_lossy().starts_with("reset-"))
            })
            .unwrap_or(false);
        if !backups_intact {
            ok = false;
            failures.push("backup directory missing after restore".to_string());
        }

        if ok {
            log("RUSTYOS_RESTORE_SELFTEST ok=true");
            SESSION_EXIT_POWEROFF
        } else {
            for failure in &failures {
                log(&format!("RUSTYOS_RESTORE_SELFTEST_ERROR {failure}"));
            }
            log("RUSTYOS_RESTORE_SELFTEST ok=false");
            log("RUSTYOS_RESTORE_SELFTEST_FAILED");
            SESSION_EXIT_TEST_FAILED
        }
    }

    /// Guest install command (`rustyos-install` or `rustyos-init install`).
    /// Formats a data disk as an ext4 install target. Requires root.
    pub fn run_install_command(args: &[String]) -> i32 {
        if !Path::new("/etc/rustyos-release").exists() {
            eprintln!("rustyos-install: only available inside RustyOS");
            return 2;
        }
        if effective_uid() != Some(0) {
            eprintln!("rustyos-install: must run as root (use rustyos.install=1 at boot or the recovery shell)");
            return 1;
        }
        if args.len() > 1 || args.iter().any(|arg| arg.starts_with('-')) {
            eprintln!("usage: rustyos-install [block-device]");
            return 2;
        }
        let device = args.first().map(String::as_str).unwrap_or("/dev/vda");
        if !Path::new(device).exists() {
            eprintln!("rustyos-install: {device} does not exist");
            return 1;
        }
        if install_ext4_target(device) {
            println!("Installed ext4 filesystem on {device}1");
            0
        } else {
            1
        }
    }

    /// Guest restore command (`rustyos-restore` or `rustyos-init restore`).
    /// Lists, restores, prunes, or deletes reset backups. `--offdisk` selects
    /// `/mnt/backup/rustyos-backups` instead of `/home/.rustyos-backups`.
    pub fn run_restore_command(args: &[String]) -> i32 {
        if !Path::new("/etc/rustyos-release").exists() {
            eprintln!("rustyos-restore: only available inside RustyOS");
            return 2;
        }
        let mut offdisk = false;
        let mut rest = Vec::new();
        for arg in args {
            if arg == "--offdisk" {
                offdisk = true;
            } else {
                rest.push(arg.clone());
            }
        }
        let root = if offdisk {
            Path::new(OFF_BACKUP_ROOT)
        } else {
            Path::new(LOCAL_BACKUP_ROOT)
        };
        match crate::backup::parse_restore_args(&rest) {
            Ok(crate::backup::RestoreCommand::List) => match crate::backup::list_backups(root) {
                Ok(list) if list.is_empty() => {
                    println!("No reset backups in {}", root.display());
                    0
                }
                Ok(list) => {
                    for info in list {
                        println!(
                            "{} files={} bytes={} path={}",
                            info.name,
                            info.files,
                            info.bytes,
                            info.path.display()
                        );
                    }
                    0
                }
                Err(error) => {
                    log(&format!("RUSTYOS_HOME_RESTORE_FAILED error=\"{error}\""));
                    eprintln!("rustyos-restore: {error}");
                    1
                }
            },
            Ok(crate::backup::RestoreCommand::Prune(keep)) => {
                match crate::backup::prune_backups(root, keep) {
                    Ok(outcome) => {
                        println!(
                            "Pruned {} backups from {} (kept {})",
                            outcome.removed.len(),
                            root.display(),
                            outcome.kept
                        );
                        log(&format!(
                            "RUSTYOS_BACKUP_PRUNE root={} keep={keep} kept={} removed={} names={}",
                            root.display(),
                            outcome.kept,
                            outcome.removed.len(),
                            if outcome.removed.is_empty() {
                                "none".to_string()
                            } else {
                                outcome.removed.join(",")
                            }
                        ));
                        0
                    }
                    Err(error) => {
                        log(&format!(
                            "RUSTYOS_BACKUP_PRUNE root={} keep={keep} status=failed error=\"{}\"",
                            root.display(),
                            error.replace('"', "'")
                        ));
                        eprintln!("rustyos-restore: {error}");
                        1
                    }
                }
            }
            Ok(crate::backup::RestoreCommand::Delete(name)) => {
                match crate::backup::delete_backup_at(root, &name) {
                    Ok(path) => {
                        println!("Deleted {}", path.display());
                        log(&format!(
                            "RUSTYOS_BACKUP_DELETE path={} status=ok",
                            path.display()
                        ));
                        0
                    }
                    Err(error) => {
                        log(&format!(
                            "RUSTYOS_BACKUP_DELETE root={} name={name} status=failed error=\"{}\"",
                            root.display(),
                            error.replace('"', "'")
                        ));
                        eprintln!("rustyos-restore: {error}");
                        1
                    }
                }
            }
            Ok(crate::backup::RestoreCommand::Restore(requested)) => {
                match crate::backup::restore_backup_at(
                    Path::new(HOME),
                    root,
                    requested.as_deref(),
                    Path::new("/tmp"),
                ) {
                    Ok(outcome) => {
                        if effective_uid() == Some(0) {
                            chown_tree(Path::new(HOME));
                        }
                        println!(
                            "Restored {} from {} ({} files, {} bytes; removed {} entries)",
                            HOME,
                            outcome.backup.display(),
                            outcome.files,
                            outcome.bytes,
                            outcome.removed
                        );
                        log(&format!(
                            "RUSTYOS_HOME_RESTORE backup={} path={HOME} files={} bytes={} removed={} uptime_ms={}",
                            outcome.backup.display(),
                            outcome.files,
                            outcome.bytes,
                            outcome.removed,
                            uptime_ms().unwrap_or(0)
                        ));
                        for warning in &outcome.cleanup_warnings {
                            log(&format!("WARN: {warning}"));
                        }
                        0
                    }
                    Err(error) => {
                        log(&format!("RUSTYOS_HOME_RESTORE_FAILED error=\"{error}\""));
                        eprintln!("rustyos-restore: {error}");
                        1
                    }
                }
            }
            Err(usage) => {
                eprintln!("rustyos-restore: {usage}");
                2
            }
        }
    }

    /// Guest App Installer command (`rustyos-run` or `rustyos-init compat ...`).
    /// Installs, lists, launches, and removes apps in `~/Applications`.
    pub fn run_compat_cli(args: &[String]) -> i32 {
        let home = Path::new(HOME);
        let usage = "usage: rustyos-run <list | scan | info <file> | install <file> | run <app> | remove <app> | approve <app> <file> | revoke <app> <file> | runtimes>";
        let Some(command) = args.first().map(String::as_str) else {
            eprintln!("{usage}");
            return 2;
        };
        match command {
            "help" | "--help" | "-h" => {
                println!("rustyos-run — install and launch apps in ~/Applications");
                println!("{usage}");
                println!("Formats: static Linux ELF, .deb, .rpm, Alpine .apk, .tar/.tar.gz,");
                println!("         .exe/.msi (64-bit Wine), staged .dmg (Darling), Android .apk (Waydroid/ADB).");
                println!("Installed apps run in their own sandbox: only ~/Applications/<id> is");
                println!("writable, plus read-only files approved with 'approve <app> <file>'.");
                0
            }
            "list" => {
                let apps = rustyos_shell::compat::scan_installed(home);
                if apps.is_empty() {
                    println!("No installed apps in ~/Applications.");
                } else {
                    for app in apps {
                        let version = if app.version.is_empty() {
                            "-"
                        } else {
                            app.version.as_str()
                        };
                        println!(
                            "{:<24}  {:<28}  {:<8}  {:<12}  {}",
                            app.id,
                            app.name,
                            version,
                            app.format.id(),
                            app.backend.id()
                        );
                    }
                }
                0
            }
            "scan" => {
                let packages = rustyos_shell::compat::scan_packages(home);
                if packages.is_empty() {
                    println!("No packages found in ~/Downloads, ~/Desktop, or ~.");
                } else {
                    for probe in packages {
                        println!("{}", rustyos_shell::compat::describe_probe(&probe));
                        for note in &probe.notes {
                            println!("  note: {note}");
                        }
                    }
                }
                0
            }
            "info" | "detect" => {
                let Some(path) = args.get(1) else {
                    eprintln!("usage: rustyos-run info <file>");
                    return 2;
                };
                let probe = rustyos_shell::compat::probe_file(Path::new(path));
                println!("File: {}", probe.path.display());
                println!("Format: {} ({})", probe.format.label(), probe.format.id());
                println!("Runtime: {}", probe.backend.label());
                println!(
                    "Size: {}",
                    rustyos_shell::compat::format_size(probe.size_bytes)
                );
                println!("Details: {}", probe.summary);
                for note in &probe.notes {
                    println!("Note: {note}");
                }
                if probe.format == rustyos_shell::compat::PackageFormat::Unknown {
                    1
                } else {
                    0
                }
            }
            "install" => {
                let Some(path) = args.get(1) else {
                    eprintln!("usage: rustyos-run install <file>");
                    return 2;
                };
                match rustyos_shell::compat::install_package(home, Path::new(path)) {
                    Ok(app) => {
                        println!(
                            "Installed {} as '{}' in ~/Applications/{}",
                            app.name, app.id, app.id
                        );
                        if let Some(exec) = &app.exec {
                            println!("Entry: {exec}");
                        }
                        for note in &app.notes {
                            println!("Note: {note}");
                        }
                        println!("Run it with: rustyos-run run {}", app.id);
                        0
                    }
                    Err(error) => {
                        eprintln!("rustyos-run: install failed: {error}");
                        1
                    }
                }
            }
            "run" => {
                let Some(query) = args.get(1) else {
                    eprintln!("usage: rustyos-run run <app>");
                    return 2;
                };
                match rustyos_shell::compat::launch_installed(home, query) {
                    Ok(outcome) => {
                        if !outcome.output.is_empty() {
                            println!("{}", outcome.output);
                        }
                        let code = outcome
                            .exit_code
                            .map(|code| code.to_string())
                            .unwrap_or_else(|| "none".to_string());
                        if outcome.timed_out {
                            let limit = rustyos_shell::compat::timeout_secs(outcome.backend);
                            eprintln!(
                                "rustyos-run: {} is still running; stopped after {limit} s",
                                outcome.name
                            );
                        } else {
                            println!("{} exited with {code}", outcome.name);
                        }
                        if outcome.ok {
                            0
                        } else {
                            1
                        }
                    }
                    Err(error) => {
                        eprintln!("rustyos-run: run failed: {error}");
                        1
                    }
                }
            }
            "remove" | "uninstall" => {
                let Some(query) = args.get(1) else {
                    eprintln!("usage: rustyos-run remove <app>");
                    return 2;
                };
                match rustyos_shell::compat::remove_installed(home, query) {
                    Ok(app) => {
                        println!("Removed {} ({})", app.name, app.id);
                        0
                    }
                    Err(error) => {
                        eprintln!("rustyos-run: remove failed: {error}");
                        1
                    }
                }
            }
            "approve" | "allow" => {
                let (Some(app), Some(path)) = (args.get(1), args.get(2)) else {
                    eprintln!("usage: rustyos-run approve <app> <file>");
                    return 2;
                };
                match rustyos_shell::compat::approve_path(home, app, Path::new(path)) {
                    Ok(app) => {
                        println!("Approved read-only file for {}: {path}", app.name);
                        0
                    }
                    Err(error) => {
                        eprintln!("rustyos-run: approve failed: {error}");
                        1
                    }
                }
            }
            "revoke" | "deny" => {
                let (Some(app), Some(path)) = (args.get(1), args.get(2)) else {
                    eprintln!("usage: rustyos-run revoke <app> <file>");
                    return 2;
                };
                match rustyos_shell::compat::revoke_path(home, app, Path::new(path)) {
                    Ok(app) => {
                        println!("Revoked read-only file for {}: {path}", app.name);
                        0
                    }
                    Err(error) => {
                        eprintln!("rustyos-run: revoke failed: {error}");
                        1
                    }
                }
            }
            "runtimes" => {
                for status in rustyos_shell::compat::runtime_statuses(home) {
                    let label = status.backend.label();
                    if status.available {
                        match &status.executable {
                            Some(path) => println!("{label}: Ready ({})", path.display()),
                            None => println!("{label}: Ready (built-in)"),
                        }
                    } else {
                        println!("{label}: Missing — {}", status.hint);
                    }
                }
                0
            }
            other => {
                eprintln!("rustyos-run: unknown command '{other}'");
                eprintln!("{usage}");
                2
            }
        }
    }

    fn escape_entry_name(name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        for ch in name.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                other => out.push(other),
            }
        }
        out
    }

    const APP_OP_MAX_BYTES: u64 = 4 * 1024 * 1024;
    const APP_OP_MAX_BINARY_BYTES: u64 = 16 * 1024 * 1024;

    /// Bounded stdin write shared by `--write` and `--write-bytes`.
    fn app_op_write_stdin(path: &str, max_bytes: u64) -> Result<(), String> {
        use std::io::Read;
        let mut data = Vec::new();
        std::io::stdin()
            .take(max_bytes + 1)
            .read_to_end(&mut data)
            .map_err(|err| format!("read stdin: {err}"))?;
        if data.len() as u64 > max_bytes {
            return Err("input too large".to_string());
        }
        if let Some(parent) = Path::new(path).parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
        }
        fs::write(path, &data).map_err(|err| format!("write {path}: {err}"))
    }

    /// Native file operation run inside one per-app Landlock profile. Used by
    /// the shell helpers so Files/Notes/Settings never need the session's
    /// broader writable paths.
    fn run_app_op(profile: &str, op_args: &[String]) -> i32 {
        use std::io::Write;
        let error = |message: &str| -> i32 {
            eprintln!("rustyos-app-op: {message}");
            let _ = std::io::stdout().flush();
            1
        };
        let Some(op) = op_args.first().map(String::as_str) else {
            return error("missing op");
        };
        let Some(path) = op_args.get(1) else {
            return error("missing path");
        };
        match (profile, op) {
            ("files", "--list") => {
                let entries = match fs::read_dir(path) {
                    Ok(entries) => entries,
                    Err(err) => return error(&format!("list {path}: {err}")),
                };
                let mut rows = Vec::new();
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let metadata = entry.metadata().ok();
                    let is_dir = metadata.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                    let size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
                    rows.push((is_dir, size, name));
                }
                rows.sort_by(|a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| a.2.to_lowercase().cmp(&b.2.to_lowercase()))
                });
                let mut out = std::io::stdout().lock();
                for (is_dir, size, name) in rows {
                    let kind = if is_dir { "dir" } else { "file" };
                    if writeln!(out, "{kind}\t{size}\t{}", escape_entry_name(&name)).is_err() {
                        return 1;
                    }
                }
                out.flush().map(|_| 0).unwrap_or(1)
            }
            ("files" | "notes" | "settings" | "reminders", "--read") => {
                let metadata = match fs::metadata(path) {
                    Ok(metadata) => metadata,
                    Err(err) => return error(&format!("stat {path}: {err}")),
                };
                if metadata.len() > APP_OP_MAX_BYTES {
                    return error(&format!("file too large: {path}"));
                }
                match fs::read(path) {
                    Ok(data) => {
                        let mut out = std::io::stdout().lock();
                        match out.write_all(&data).and_then(|_| out.flush()) {
                            Ok(()) => 0,
                            Err(err) => error(&format!("write stdout: {err}")),
                        }
                    }
                    Err(err) => error(&format!("read {path}: {err}")),
                }
            }
            ("files", "--mkdir") => match fs::create_dir_all(path) {
                Ok(()) => 0,
                Err(err) => error(&format!("mkdir {path}: {err}")),
            },
            ("files", "--rename") => {
                let Some(target) = op_args.get(2) else {
                    return error("missing rename target");
                };
                if Path::new(target).exists() {
                    return error(&format!("rename target exists: {target}"));
                }
                match fs::rename(path, target) {
                    Ok(()) => 0,
                    Err(err) => error(&format!("rename {path} -> {target}: {err}")),
                }
            }
            ("files", "--copy") => {
                let Some(target) = op_args.get(2) else {
                    return error("missing copy target");
                };
                let source = match crate::app_files::home_subpath(path) {
                    Ok(path) => path,
                    Err(err) => return error(&err),
                };
                let target = match crate::app_files::home_subpath(target) {
                    Ok(path) => path,
                    Err(err) => return error(&err),
                };
                match crate::app_files::copy_tree_bounded(
                    &source,
                    &target,
                    crate::app_files::MAX_COPY_BYTES,
                    crate::app_files::MAX_COPY_ENTRIES,
                ) {
                    Ok(()) => 0,
                    Err(err) => error(&err),
                }
            }
            ("files", "--remove") => {
                let target = match crate::app_files::home_subpath(path) {
                    Ok(path) => path,
                    Err(err) => return error(&err),
                };
                match crate::app_files::remove_entry(&target, crate::app_files::MAX_REMOVE_ENTRIES)
                {
                    Ok(()) => 0,
                    Err(err) => error(&err),
                }
            }
            ("files" | "notes" | "settings" | "reminders", "--write") => {
                match app_op_write_stdin(path, APP_OP_MAX_BYTES) {
                    Ok(()) => 0,
                    Err(err) => error(&err),
                }
            }
            ("files", "--write-bytes") => match app_op_write_stdin(path, APP_OP_MAX_BINARY_BYTES) {
                Ok(()) => 0,
                Err(err) => error(&err),
            },
            _ => error(&format!("unsupported op profile={profile} op={op}")),
        }
    }

    fn write_app_status(slot: &mut Option<fs::File>, text: &str) -> bool {
        use std::io::{Seek, SeekFrom, Write};
        if let Some(file) = slot.as_mut() {
            let wrote = file
                .seek(SeekFrom::Start(0))
                .and_then(|_| file.set_len(0))
                .and_then(|_| file.write_all(text.as_bytes()))
                .and_then(|_| file.flush());
            if wrote.is_ok() {
                return true;
            }
        }
        fs::write(APP_SANDBOX_STATUS, text).is_ok()
    }

    fn app_sandbox_fail(slot: &mut Option<fs::File>, detail: &str) -> i32 {
        let _ = write_app_status(slot, &format!("error={detail}\n"));
        eprintln!("rustyos-app-sandbox: {detail}");
        1
    }

    /// Create the shared Wine server base and this prefix's server directory
    /// (`server-<dev>-<ino>`) with mode 0700 before Landlock locks the app in.
    /// Wine 11 hard-codes `/tmp/.wine-<uid>`; the helper needs both paths to
    /// exist so its per-app rules can cover them.
    fn prepare_wine_runtime_dir(prefix: &Path) -> Result<(String, String), String> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let base = format!("/tmp/.wine-{USER_UID}");
        fs::create_dir_all(&base).map_err(|err| format!("create {base}: {err}"))?;
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700))
            .map_err(|err| format!("chmod {base}: {err}"))?;
        let meta =
            fs::metadata(prefix).map_err(|err| format!("stat {}: {err}", prefix.display()))?;
        let server = format!("{base}/server-{:x}-{:x}", meta.dev(), meta.ino());
        fs::create_dir_all(&server).map_err(|err| format!("create {server}: {err}"))?;
        fs::set_permissions(&server, fs::Permissions::from_mode(0o700))
            .map_err(|err| format!("chmod {server}: {err}"))?;
        Ok((base, server))
    }

    /// Run the installed-app seccomp probes on a fresh file in the app's
    /// writable temp folder. The per-PID name and `create_new` avoid following
    /// a symlink the app could leave behind, and the file is always removed.
    fn probe_installed_app_seccomp(
        policy: &rustyos_shell::compat::LaunchPolicy,
    ) -> Result<(), String> {
        use std::io::Write;
        let probe_path = policy
            .tmp_dir
            .join(format!(".seccomp-probe-{}", std::process::id()));
        let _ = fs::remove_file(&probe_path);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe_path)
            .map_err(|err| format!("create seccomp probe file: {err}"))?;
        if let Err(err) = file.write_all(b"probe") {
            let _ = fs::remove_file(&probe_path);
            return Err(format!("write seccomp probe file: {err}"));
        }
        drop(file);
        let probe_path_text = probe_path.to_string_lossy().to_string();
        let signal_probe = rustyos_sys::probe_installed_app_signals_denied();
        let metadata_probe = rustyos_sys::probe_installed_app_metadata_denied(&probe_path_text);
        let _ = fs::remove_file(&probe_path);
        signal_probe.map_err(|err| format!("signal probe failed: {err}"))?;
        metadata_probe.map_err(|err| format!("metadata probe failed: {err}"))?;
        Ok(())
    }

    /// Apply a per-app Landlock profile and either run a native helper
    /// operation or exec a command. This is an additional layer over the
    /// already-hardened session; `terminal` keeps its strict device policy and
    /// the other profiles limit writes to the app's own paths. Only uid 1000
    /// may call it.
    pub fn run_app_sandbox(args: &[String]) -> i32 {
        use std::os::unix::process::CommandExt;
        let mut status_file: Option<fs::File> = None;
        let Some(profile) = args.first().map(String::as_str) else {
            return app_sandbox_fail(&mut status_file, "missing-profile");
        };
        let known = matches!(
            profile,
            "terminal"
                | "files"
                | "notes"
                | "settings"
                | "reminders"
                | "calculator"
                | "gallery"
                | "compat"
                | "installed"
        );
        if !known {
            return app_sandbox_fail(
                &mut status_file,
                &format!("unknown-profile profile={profile}"),
            );
        }
        let installed = profile == "installed";
        let minimum_args = if installed { 3 } else { 2 };
        if args.len() < minimum_args {
            return app_sandbox_fail(
                &mut status_file,
                &format!("missing-command profile={profile}"),
            );
        }
        if effective_uid() != Some(USER_UID) {
            return app_sandbox_fail(
                &mut status_file,
                &format!("requires-uid-1000 profile={profile}"),
            );
        }
        // Open the status file before stacking the app Landlock layer. The
        // session already grants /tmp; the app profiles intentionally do not,
        // so the pre-opened descriptor is used after the layer is active.
        status_file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(APP_SANDBOX_STATUS)
            .ok();
        if let Some(file) = status_file.as_mut() {
            let _ = file.set_len(0);
        }
        let mut installed_policy = None;
        let mut wine_runtime: Option<(String, String)> = None;
        if installed {
            let app_id = &args[1];
            let policy = match rustyos_shell::compat::launch_policy(Path::new(HOME), app_id) {
                Ok(policy) => policy,
                Err(error) => {
                    return app_sandbox_fail(
                        &mut status_file,
                        &format!("app={app_id} profile=installed policy-failed error=\"{error}\""),
                    )
                }
            };
            for dir in [
                policy.tmp_dir.clone(),
                policy.tmp_dir.join("home"),
                policy.tmp_dir.join("tmp"),
            ] {
                if let Err(error) = fs::create_dir_all(&dir) {
                    return app_sandbox_fail(
                        &mut status_file,
                        &format!(
                            "app={} profile=installed mkdir-failed path={} error={error}",
                            policy.app_id,
                            dir.display()
                        ),
                    );
                }
            }
            if let Some(prefix) = &policy.wine_prefix {
                if let Err(error) = fs::create_dir_all(prefix) {
                    return app_sandbox_fail(
                        &mut status_file,
                        &format!(
                            "app={} profile=installed wine-prefix-failed error={error}",
                            policy.app_id
                        ),
                    );
                }
                match prepare_wine_runtime_dir(prefix) {
                    Ok(paths) => wine_runtime = Some(paths),
                    Err(error) => {
                        return app_sandbox_fail(
                            &mut status_file,
                            &format!(
                                "app={} profile=installed wine-runtime-failed error=\"{error}\"",
                                policy.app_id
                            ),
                        )
                    }
                }
            }
            installed_policy = Some(policy);
        }
        let status = if let Some(policy) = installed_policy.as_ref() {
            let app_dir = policy.app_dir.to_string_lossy().to_string();
            let files_dir = policy.files_dir.to_string_lossy().to_string();
            let tmp_dir = policy.tmp_dir.to_string_lossy().to_string();
            let wine_prefix = policy
                .wine_prefix
                .as_ref()
                .map(|path| path.to_string_lossy().to_string());
            let approved: Vec<String> = policy
                .approved_reads
                .iter()
                .map(|path| path.to_string_lossy().to_string())
                .collect();
            let sandbox = rustyos_sys::InstalledAppSandbox {
                app_dir: &app_dir,
                files_dir: &files_dir,
                tmp_dir: &tmp_dir,
                wine_prefix: wine_prefix.as_deref(),
                wine_runtime_base: wine_runtime.as_ref().map(|(base, _)| base.as_str()),
                wine_runtime_dir: wine_runtime.as_ref().map(|(_, server)| server.as_str()),
                approved_reads: &approved,
                allow_unix_sockets: policy.allow_unix_sockets,
            };
            match rustyos_sys::harden_installed_app(&sandbox) {
                Ok(status) => status,
                Err(error) => {
                    return app_sandbox_fail(
                        &mut status_file,
                        &format!(
                            "app={} profile=installed status=failed error={error}",
                            policy.app_id
                        ),
                    )
                }
            }
        } else {
            match rustyos_sys::harden_app(profile) {
                Ok(Some(status)) => status,
                Ok(None) => {
                    return app_sandbox_fail(
                        &mut status_file,
                        &format!("unknown-profile profile={profile}"),
                    )
                }
                Err(error) => {
                    return app_sandbox_fail(
                        &mut status_file,
                        &format!("app={profile} status=failed error={error}"),
                    )
                }
            }
        };
        // Installed apps must also deny signal and metadata syscalls. Probe
        // them under the live filter before exec; fail closed if any call is
        // allowed or fails for a reason other than EPERM.
        if let Some(policy) = installed_policy.as_ref() {
            if let Err(error) = probe_installed_app_seccomp(policy) {
                return app_sandbox_fail(
                    &mut status_file,
                    &format!(
                        "app={} profile=installed probe-failed error=\"{error}\"",
                        policy.app_id
                    ),
                );
            }
        }
        // Probe raw /dev access, which every app profile must deny.
        let probe = match fs::File::open("/dev/zero") {
            Ok(_) => "allowed",
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => "blocked",
            Err(_) => "error",
        };
        if probe != "blocked" {
            return app_sandbox_fail(
                &mut status_file,
                &format!("probe-not-blocked profile={profile}"),
            );
        }
        // Probe writes in the home root: allowed for Terminal and Files,
        // blocked for Notes/Settings/Reminders/Calculator/Gallery.
        let write_probe_path = format!("/home/rusty/.rustyos-app-probe-{}", std::process::id());
        let write_probe = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&write_probe_path)
        {
            Ok(_) => {
                let _ = fs::remove_file(&write_probe_path);
                "allowed"
            }
            Err(error)
                if matches!(error.raw_os_error(), Some(1 | 13 | 30))
                    || error.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                "blocked"
            }
            Err(_) => "error",
        };
        let expected_write = if installed {
            "blocked"
        } else if matches!(profile, "terminal" | "files" | "compat") {
            "allowed"
        } else {
            "blocked"
        };
        if write_probe != expected_write {
            return app_sandbox_fail(
                &mut status_file,
                &format!(
                    "write-probe-unexpected profile={profile} expected={expected_write} got={write_probe}"
                ),
            );
        }
        let status_text = if let Some(policy) = installed_policy.as_ref() {
            format!(
                "app={} profile=installed landlock_abi={} probe=/dev/zero:{probe} write={write_probe} seccomp={} signals=blocked metadata=blocked approved={}\n",
                policy.app_id,
                status.landlock_abi,
                if policy.allow_unix_sockets {
                    "socket-unix"
                } else {
                    "strict"
                },
                policy.approved_reads.len()
            )
        } else {
            format!(
                "app={profile} landlock_abi={} probe=/dev/zero:{probe} write={write_probe}\n",
                status.landlock_abi
            )
        };
        if !write_app_status(&mut status_file, &status_text) {
            eprintln!("rustyos-app-sandbox: status write failed");
            return 1;
        }
        let command = if installed { &args[2] } else { &args[1] };
        if !installed && profile != "terminal" && command.starts_with("--") {
            return run_app_op(profile, &args[1..]);
        }
        let mut process = Command::new(command);
        process.args(if installed { &args[3..] } else { &args[2..] });
        let error = process.exec();
        app_sandbox_fail(
            &mut status_file,
            &format!("exec-failed profile={profile} command={command} error={error}"),
        )
    }

    /// Non-root desktop session entry point (`rustyos-init --session ...`).
    /// Applies the sandbox and builds the desktop while PID 1 keeps the
    /// splash displayed, then opens the framebuffer after PID 1 closes its
    /// own handle.
    pub fn run_session(args: &[String]) -> i32 {
        let parse_u32 = |value: Option<&String>| -> Option<u32> { value?.parse().ok() };
        let width = parse_u32(args.first());
        let height = parse_u32(args.get(1));
        let display_drm = match args.get(2).map(String::as_str) {
            Some("drm") => true,
            Some("fbdev") => false,
            _ => {
                log("ERROR: session args need drm or fbdev display mode");
                return 1;
            }
        };
        let Some(mode) = args
            .get(3)
            .map(String::as_str)
            .and_then(SessionMode::from_arg)
        else {
            log("ERROR: session args need test, restore, restore-offdisk, crash, timeout, broker-failure, or desktop mode");
            return 1;
        };
        let test_mode = mode != SessionMode::Desktop;
        let restore_test = matches!(mode, SessionMode::Restore { .. });
        let (Some(width), Some(height)) = (width, height) else {
            log("ERROR: session args need numeric width and height");
            return 1;
        };
        let uid = effective_uid();
        log(&format!(
            "RUSTYOS_SESSION_START user=rusty uid={} width={} height={} test={} restore_test={}",
            uid.map(|uid| uid.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            width,
            height,
            test_mode,
            restore_test
        ));
        if uid != Some(USER_UID) {
            log(&format!(
                "RUSTYOS_SANDBOX_FAILED: session must run as uid {USER_UID}, got {}",
                uid.map(|uid| uid.to_string())
                    .unwrap_or_else(|| "unknown".to_string())
            ));
            return SESSION_EXIT_SANDBOX_FAILED;
        }
        if enable_session_sandbox().is_err() {
            return SESSION_EXIT_SANDBOX_FAILED;
        }
        if let SessionMode::Restore { offdisk } = mode {
            let _ = fs::write(SESSION_READY_FILE, b"ready\n");
            return run_restore_self_test(offdisk);
        }
        if mode == SessionMode::Test && home_is_ext4() {
            seed_private_selftest_file();
        }
        if mode == SessionMode::Crash {
            // Simulate a session that crashes after the display handoff.
            let _ = fs::write(SESSION_READY_FILE, b"ready\n");
            let deadline = Instant::now() + SESSION_READY_TIMEOUT;
            while !Path::new(SESSION_GO_FILE).exists() {
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            log("RUSTYOS_SESSION_CRASH_TEST");
            return 1;
        }
        if mode == SessionMode::Timeout {
            // Simulate a session that hangs before signaling display handoff.
            log("RUSTYOS_SESSION_TIMEOUT_TEST");
            thread::sleep(Duration::from_secs(60));
            return 1;
        }

        let clock_info = clock::now();
        let clock_unix = clock_info.unix_secs;
        let mut desktop = Desktop::new(width, height, PathBuf::from(HOME), clock_info.text, true);
        desktop.set_clock_time(clock_unix);
        let lock_screen = args.get(4).map(String::as_str) == Some("lock");
        if mode == SessionMode::Desktop && lock_screen {
            desktop.lock_screen();
        }
        log(&format!(
            "RUSTYOS_DESKTOP_INIT width={} height={} version={} uptime_ms={}",
            width,
            height,
            env!("CARGO_PKG_VERSION"),
            uptime_ms().unwrap_or(0)
        ));

        if let Err(error) = fs::write(SESSION_READY_FILE, b"ready\n") {
            log(&format!("WARN: could not signal desktop ready: {error}"));
            return 1;
        }
        let deadline = Instant::now() + SESSION_READY_TIMEOUT;
        while !Path::new(SESSION_GO_FILE).exists() {
            if Instant::now() >= deadline {
                log("WARN: timed out waiting for display handoff from PID 1");
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }

        let _ = display_drm;
        let (mut display, input) = match DisplayClient::connect(width, height) {
            Ok(pair) => pair,
            Err(error) => {
                log(&format!(
                    "RUSTYOS_SESSION_NO_FRAMEBUFFER broker=connect-failed error=\"{error}\""
                ));
                return SESSION_EXIT_NO_DISPLAY;
            }
        };
        log(&format!(
            "RUSTYOS_DISPLAY_CLIENT broker=connected backend={} sync={} devices={} uptime_ms={}",
            display.backend(),
            display.sync_mode(),
            display.devices(),
            uptime_ms().unwrap_or(0)
        ));
        match run_desktop(mode == SessionMode::Test, &mut display, &input, desktop) {
            SessionEnd::Action(action) => action_exit_code(action),
            SessionEnd::TestFailed => SESSION_EXIT_TEST_FAILED,
            SessionEnd::NoDisplay => SESSION_EXIT_NO_DISPLAY,
        }
    }

    /// Run as PID 1. Never returns.
    pub fn run_pid1() -> ! {
        let started = Instant::now();
        log(&format!(
            "RUSTYOS_INIT_START version={} uptime_ms={}",
            env!("CARGO_PKG_VERSION"),
            uptime_ms().unwrap_or(0)
        ));
        print!("{}", splash_text());
        let _ = std::io::stdout().flush();

        // Base filesystems and directories. Direct mount(2) avoids spawning a
        // BusyBox process per mount under slow TCG emulation.
        mount_target("proc", "/proc", "proc");
        mount_target("sysfs", "/sys", "sysfs");
        mount_target("devtmpfs", "/dev", "devtmpfs");
        let _ = fs::create_dir_all("/tmp");
        let _ = fs::create_dir_all("/run");
        let run_channels = Path::new(crate::broker::RUN_DIR);
        let _ = fs::create_dir_all(run_channels);
        let _ = chown(run_channels, Some(0), Some(USER_GID));
        let _ = fs::set_permissions(run_channels, fs::Permissions::from_mode(0o770));
        let _ = fs::create_dir_all("/dev/pts");
        mount_target("devpts", "/dev/pts", "devpts");
        mount_target("tmpfs", "/tmp", "tmpfs");
        let _ = fs::set_permissions("/tmp", fs::Permissions::from_mode(0o1777));
        if let Err(error) = rustyos_sys::sethostname("rustyos") {
            log(&format!("WARN: sethostname failed: {error}"));
        }

        let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
        let options = BootOptions::parse(&cmdline);
        log(&format!(
            "cmdline parsed: desktop={} test={} restore_test={} crash_test={} timeout_test={} splash_ms={} persistence={} display={} reset={} install={} recovery={} lock={} backup_install={} restore={} backup_keep={} debug={}",
            options.desktop,
            options.test_mode != crate::TestMode::Off,
            matches!(
                options.test_mode,
                crate::TestMode::Restore | crate::TestMode::RestoreOffdisk
            ),
            options.test_mode == crate::TestMode::Crash,
            options.test_mode == crate::TestMode::Timeout,
            options.splash_ms,
            options.persistence,
            if options.display_drm { "drm" } else { "fbdev" },
            options.reset,
            options.install,
            options.recovery,
            options.lock,
            options.backup_install,
            options
                .restore
                .as_deref()
                .unwrap_or("none"),
            options.backup_keep,
            options.debug
        ));

        if options.recovery {
            log("rustyos.recovery=1: mounting home and starting root rescue shell");
            let store = ModuleStore::open();
            load_roots(store.as_ref(), &PERSISTENCE_MODULES, "persistence modules");
            prepare_home(&options);
            log("RUSTYOS_RECOVERY_READY mode=rescue");
            start_interactive_shell(&options);
        }

        if !options.desktop {
            log("rustyos.desktop=off: skipping splash and starting shell");
            start_interactive_shell(&options);
        }

        let store = ModuleStore::open();
        if store.is_none() {
            log("WARN: modules.dep not found; using BusyBox modprobe fallback");
        }
        load_gpu_roots(store.as_ref());
        let renderer = Renderer::default_dark();

        if let Some(mut fb) = wait_for_framebuffer(options.display_drm) {
            let info = *fb.info();
            log(&format!(
                "splash framebuffer: {}x{} stride={} bpp={} backend={} uptime_ms={}",
                info.width,
                info.height,
                info.stride,
                info.bits_per_pixel,
                fb.backend(),
                uptime_ms().unwrap_or(0)
            ));
            let splash = renderer.render_splash_with_progress(
                info.width,
                info.height,
                0.72,
                "Starting desktop preview",
            );
            match fb.blit(&splash) {
                Ok(()) => {
                    fb.flush();
                    log(&format!(
                        "RUSTYOS_SPLASH_READY uptime_ms={} fb={}x{}",
                        uptime_ms().unwrap_or(0),
                        info.width,
                        info.height
                    ));
                }
                Err(error) => log(&format!("WARN: splash blit failed: {error}")),
            }
            let splash_at = Instant::now();

            // Input and storage drivers load while the splash is visible, so
            // their work overlaps the splash hold instead of delaying it.
            load_roots(store.as_ref(), &PERSISTENCE_MODULES, "persistence modules");
            load_roots(store.as_ref(), &INPUT_MODULES, "input modules");
            log(&format!(
                "RUSTYOS_MODULES_READY uptime_ms={} init_ms={}",
                uptime_ms().unwrap_or(0),
                started.elapsed().as_millis()
            ));
            prepare_home(&options);
            grant_session_devices();

            let mut child = match spawn_session(info.width, info.height, &options) {
                Ok(child) => child,
                Err(error) => {
                    log(&format!("WARN: could not start non-root session: {error}"));
                    drop(fb);
                    log("RUSTYOS_NO_FRAMEBUFFER: continuing to shell");
                    if options.test_mode != crate::TestMode::Off {
                        run_test_shell();
                    }
                    start_interactive_shell(&options);
                }
            };
            log(&format!(
                "RUSTYOS_SESSION_SPAWN user=rusty uid={} pid={}",
                USER_UID,
                child.id()
            ));
            let ready = wait_for_session_ready(&mut child);
            if options.splash_ms > 0 {
                let shown = splash_at.elapsed().as_millis() as u64;
                if shown < options.splash_ms {
                    thread::sleep(Duration::from_millis(options.splash_ms - shown));
                }
            }
            log(&format!(
                "boot stage complete in {} ms (init clock) uptime_ms={}",
                started.elapsed().as_millis(),
                uptime_ms().unwrap_or(0)
            ));
            // Release the display before the broker opens it. The broker is
            // the only process with /dev access; the session connects to it
            // over /run/rustyos after PID 1 signals handoff.
            drop(fb);
            let mut broker = None;
            if ready {
                setup_broker_channels();
                match spawn_broker(info.width, info.height, &options) {
                    Ok(mut broker_child) => {
                        log(&format!(
                            "RUSTYOS_BROKER_SPAWN user=broker uid={} gid={} pid={}",
                            BROKER_UID,
                            USER_GID,
                            broker_child.id()
                        ));
                        if wait_for_broker_ready(&mut broker_child) {
                            broker = Some(broker_child);
                        } else {
                            let _ = broker_child.kill();
                            let _ = broker_child.wait();
                            log("WARN: display broker not ready; session has no display channel");
                        }
                    }
                    Err(error) => {
                        log(&format!("WARN: could not start display broker: {error}"));
                    }
                }
                if let Err(error) = fs::write(SESSION_GO_FILE, b"go\n") {
                    log(&format!("WARN: could not signal session handoff: {error}"));
                }
            } else {
                let _ = child.kill();
            }
            let status = child.wait();
            reap_broker(broker);
            let _ = fs::remove_file(SESSION_READY_FILE);
            let _ = fs::remove_file(SESSION_GO_FILE);
            let code = status.ok().and_then(|status| status.code());
            log(&format!("RUSTYOS_SESSION_EXIT code={:?}", code));
            if let Some(ok) = test_completion(options.test_mode != crate::TestMode::Off, code) {
                log(&format!(
                    "RUSTYOS_TEST_DONE uptime_ms={} ok={}",
                    uptime_ms().unwrap_or(0),
                    ok
                ));
            }
            if code == Some(SESSION_EXIT_TEST_FAILED) {
                log("RUSTYOS_SELFTEST_FAILED: powering off after failed self-test");
                finish(DesktopAction::PowerOff);
            }
            if code == Some(SESSION_EXIT_SANDBOX_FAILED) {
                log("RUSTYOS_SANDBOX_FAILED: powering off; desktop session refused to start unsandboxed");
                finish(DesktopAction::PowerOff);
            }
            if let Some(action) = exit_code_action(code) {
                finish(action);
            }
            if code == Some(SESSION_EXIT_NO_DISPLAY) {
                log("RUSTYOS_NO_FRAMEBUFFER: continuing to shell");
                if options.test_mode != crate::TestMode::Off {
                    run_test_shell();
                }
                start_interactive_shell(&options);
            }
            log(&format!(
                "WARN: desktop session ended without a power action (code={code:?}); starting compatibility shell"
            ));
            if options.test_mode != crate::TestMode::Off {
                run_test_shell();
            }
            start_interactive_shell(&options);
        }

        log("RUSTYOS_NO_FRAMEBUFFER: continuing to shell");
        if options.test_mode != crate::TestMode::Off {
            run_test_shell();
        }
        start_interactive_shell(&options);
    }
}

#[cfg(unix)]
pub use platform::{
    run_app_sandbox, run_compat_cli, run_install_command, run_pid1, run_restore_command,
    run_session,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_enable_desktop() {
        let o = BootOptions::parse("console=ttyS0 quiet loglevel=3 rdinit=/init");
        assert!(o.desktop);
        assert_eq!(o.test_mode, TestMode::Off);
        assert_eq!(o.splash_ms, 800);
        assert!(o.persistence);
        assert!(o.display_drm);
        assert!(!o.reset);
        assert!(!o.poweroff_on_shell_exit);
        assert!(!o.install);
        assert!(!o.recovery);
        assert!(o.lock);
        assert!(!o.debug);
        assert!(!o.backup_install);
        assert_eq!(o.restore, None);
        assert_eq!(o.backup_keep, 3);
    }

    #[test]
    fn desktop_off_is_the_compatibility_escape_hatch() {
        let o = BootOptions::parse("console=ttyS0 rustyos.desktop=off");
        assert!(!o.desktop);
    }

    #[test]
    fn test_and_splash_options_parse() {
        let o = BootOptions::parse(
            "rustyos.test=1 rustyos.splash_ms=250 rustyos.poweroff_on_shell_exit=on rustyos.persistence=off rustyos.display=fbdev rustyos.reset=1 rustyos.install=1 rustyos.recovery=1 rustyos.lock=off rustyos.backup_install=1 rustyos.restore=offdisk:latest rustyos.backup_keep=5 debug",
        );
        assert_eq!(o.test_mode, TestMode::Desktop);
        assert_eq!(o.splash_ms, 250);
        assert!(!o.persistence);
        assert!(!o.display_drm);
        assert!(o.reset);
        assert!(o.poweroff_on_shell_exit);
        assert!(o.install);
        assert!(o.recovery);
        assert!(!o.lock);
        assert!(o.backup_install);
        assert_eq!(o.restore.as_deref(), Some("offdisk:latest"));
        assert_eq!(o.backup_keep, 5);
        assert!(o.debug);
        let disabled = BootOptions::parse("rustyos.restore=off rustyos.backup_keep=0");
        assert_eq!(disabled.restore, None);
        assert_eq!(disabled.backup_keep, 3);
        let back = BootOptions::parse("rustyos.display=drm");
        assert!(back.display_drm);
        let ignored = BootOptions::parse("rustyos.display=unknown");
        assert!(ignored.display_drm);
    }

    #[test]
    fn invalid_and_huge_splash_values_are_safe() {
        let o = BootOptions::parse("rustyos.splash_ms=not-a-number");
        assert_eq!(o.splash_ms, 800);
        let o = BootOptions::parse("rustyos.splash_ms=999999999");
        assert_eq!(o.splash_ms, 10_000);
    }

    #[test]
    fn uptime_parser_reads_proc_format() {
        assert_eq!(uptime_ms_from_proc("1234.56 789.01\n"), Some(1_234_560));
        assert_eq!(uptime_ms_from_proc("0.00 0.00\n"), Some(0));
        assert_eq!(uptime_ms_from_proc("bad"), None);
        assert_eq!(uptime_ms_from_proc(""), None);
    }

    #[test]
    fn splash_text_contains_brand_and_desktop_preview() {
        let text = splash_text();
        assert!(text.contains("RustyOS") || text.contains("R U S T Y O S"));
        assert!(text.contains("Desktop Preview"));
        assert!(text.contains("PID 1"));
    }

    #[test]
    fn test_shell_script_has_markers() {
        assert!(TEST_SHELL_SCRIPT.contains("RUSTYOS_SHELL_OK"));
        assert!(TEST_SHELL_SCRIPT.contains("busybox uname -r"));
        assert!(!TEST_SHELL_SCRIPT.contains("poweroff"));
    }

    #[test]
    fn test_done_only_after_completed_selftest() {
        assert_eq!(
            (
                SESSION_EXIT_POWEROFF,
                SESSION_EXIT_REBOOT,
                SESSION_EXIT_NO_DISPLAY,
                SESSION_EXIT_TEST_FAILED,
                SESSION_EXIT_SANDBOX_FAILED
            ),
            (10, 11, 12, 13, 14)
        );
        assert_eq!(test_completion(true, Some(10)), Some(true));
        assert_eq!(test_completion(true, Some(13)), Some(false));
        assert_eq!(test_completion(true, Some(12)), None);
        assert_eq!(test_completion(true, Some(14)), None);
        assert_eq!(test_completion(true, Some(1)), None);
        assert_eq!(test_completion(true, None), None);
        assert_eq!(test_completion(false, Some(10)), None);
        assert_eq!(test_completion(false, None), None);
    }

    fn temp_backup_root(label: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("rustyos-backup-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn reset_backup_copies_tree_then_removes_home() {
        let root = temp_backup_root("success");
        let home = root.join("home");
        let backups = root.join("backups");
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        std::fs::write(home.join("Documents/note.txt"), b"hello").unwrap();
        std::fs::write(home.join("top.txt"), b"top").unwrap();
        let outcome = crate::backup::reset_home_at(&home, &backups, 42);
        assert!(outcome.backup_error.is_none());
        assert!(outcome.remove_warnings.is_empty());
        assert_eq!(outcome.removed, 2);
        assert_eq!(outcome.files, 2);
        assert_eq!(outcome.bytes, 8);
        let backup = outcome.backup.unwrap();
        assert_eq!(backup, backups.join("reset-42"));
        assert_eq!(
            std::fs::read(backup.join("Documents/note.txt")).unwrap(),
            b"hello"
        );
        assert_eq!(std::fs::read(backup.join("top.txt")).unwrap(), b"top");
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
        assert!(backup.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_backup_empty_home_has_no_backup() {
        let root = temp_backup_root("empty");
        let home = root.join("home");
        let backups = root.join("backups");
        std::fs::create_dir_all(&home).unwrap();
        let outcome = crate::backup::reset_home_at(&home, &backups, 7);
        assert!(outcome.backup_error.is_none());
        assert!(outcome.backup.is_none());
        assert_eq!(outcome.removed, 0);
        assert!(!backups.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_backup_collision_gets_numeric_suffix() {
        let root = temp_backup_root("collision");
        let home = root.join("home");
        let backups = root.join("backups");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("file.txt"), b"data").unwrap();
        std::fs::create_dir_all(backups.join("reset-9")).unwrap();
        std::fs::write(backups.join("reset-9/marker"), b"old").unwrap();
        let outcome = crate::backup::reset_home_at(&home, &backups, 9);
        assert!(outcome.backup_error.is_none());
        assert_eq!(outcome.backup.unwrap(), backups.join("reset-9-1"));
        assert_eq!(
            std::fs::read(backups.join("reset-9/marker")).unwrap(),
            b"old"
        );
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_backup_failure_keeps_home_files() {
        let root = temp_backup_root("failure");
        let home = root.join("home");
        let backups = root.join("backups");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("keep.txt"), b"keep").unwrap();
        // A regular file at the backup root makes create_dir_all fail.
        std::fs::write(&backups, b"not a directory").unwrap();
        let outcome = crate::backup::reset_home_at(&home, &backups, 11);
        assert!(outcome.backup_error.is_some());
        assert!(outcome.backup.is_none());
        assert_eq!(outcome.removed, 0);
        assert_eq!(std::fs::read(home.join("keep.txt")).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reset_backup_missing_home_is_an_error_not_empty() {
        let root = temp_backup_root("missing");
        let outcome = crate::backup::reset_home_at(&root.join("missing"), &root.join("backups"), 1);
        assert!(outcome.backup_error.is_some());
        assert_eq!(outcome.removed, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_test_option_parses() {
        assert_eq!(
            BootOptions::parse("rustyos.test=restore").test_mode,
            TestMode::Restore
        );
        assert_eq!(
            BootOptions::parse("rustyos.test=1").test_mode,
            TestMode::Desktop
        );
        assert_eq!(
            BootOptions::parse("rustyos.test=restore rustyos.test=1").test_mode,
            TestMode::Desktop
        );
        assert_eq!(
            BootOptions::parse("rustyos.test=bogus").test_mode,
            TestMode::Off
        );
    }

    #[test]
    fn crash_and_timeout_test_options_parse() {
        assert_eq!(
            BootOptions::parse("rustyos.test=crash").test_mode,
            TestMode::Crash
        );
        assert_eq!(
            BootOptions::parse("rustyos.test=timeout").test_mode,
            TestMode::Timeout
        );
        assert_eq!(
            BootOptions::parse("rustyos.test=crash rustyos.test=timeout").test_mode,
            TestMode::Timeout
        );
        assert_eq!(
            BootOptions::parse("rustyos.test=crash rustyos.test=1").test_mode,
            TestMode::Desktop
        );
    }

    #[test]
    fn restore_names_and_arguments_parse() {
        use crate::backup::{is_backup_name, parse_restore_args, RestoreCommand};
        assert!(is_backup_name("reset-42"));
        assert!(is_backup_name("reset-42-1"));
        assert!(!is_backup_name("reset-"));
        assert!(!is_backup_name("reset-x"));
        assert!(!is_backup_name("reset-42-"));
        assert!(!is_backup_name("reset-42-1-2"));
        assert!(!is_backup_name("notes"));
        assert!(!is_backup_name("reset-42/.."));
        assert_eq!(parse_restore_args(&[]), Ok(RestoreCommand::Restore(None)));
        assert_eq!(
            parse_restore_args(&["latest".to_string()]),
            Ok(RestoreCommand::Restore(None))
        );
        assert_eq!(
            parse_restore_args(&["list".to_string()]),
            Ok(RestoreCommand::List)
        );
        assert_eq!(
            parse_restore_args(&["reset-42".to_string()]),
            Ok(RestoreCommand::Restore(Some("reset-42".to_string())))
        );
        assert_eq!(
            parse_restore_args(&["prune".to_string()]),
            Ok(RestoreCommand::Prune(3))
        );
        assert_eq!(
            parse_restore_args(&["prune".to_string(), "2".to_string()]),
            Ok(RestoreCommand::Prune(2))
        );
        assert!(parse_restore_args(&["prune".to_string(), "0".to_string()]).is_err());
        assert_eq!(
            parse_restore_args(&["delete".to_string(), "reset-42".to_string()]),
            Ok(RestoreCommand::Delete("reset-42".to_string()))
        );
        assert!(parse_restore_args(&["delete".to_string(), "notes".to_string()]).is_err());
        assert!(parse_restore_args(&["--bad".to_string()]).is_err());
        assert!(parse_restore_args(&["".to_string()]).is_err());
        assert!(parse_restore_args(&["list".to_string(), "extra".to_string()]).is_err());
    }

    #[test]
    fn prune_keeps_newest_and_delete_removes_one_backup() {
        let root = temp_backup_root("prune");
        let backups = root.join("backups");
        for stamp in [1u64, 2, 3] {
            let dir = backups.join(format!("reset-{stamp}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("note.txt"), b"x").unwrap();
        }
        std::fs::create_dir_all(backups.join("notes")).unwrap();
        let pruned = crate::backup::prune_backups(&backups, 2).unwrap();
        assert_eq!(pruned.kept, 2);
        assert_eq!(pruned.removed, vec!["reset-1".to_string()]);
        let names: Vec<String> = crate::backup::list_backups(&backups)
            .unwrap()
            .into_iter()
            .map(|info| info.name)
            .collect();
        assert_eq!(names, vec!["reset-2".to_string(), "reset-3".to_string()]);
        let deleted = crate::backup::delete_backup_at(&backups, "reset-2").unwrap();
        assert_eq!(deleted, backups.join("reset-2"));
        assert!(!deleted.exists());
        assert!(backups.join("notes").exists(), "unrelated entries survive");
        assert!(crate::backup::delete_backup_at(&backups, "../backups/reset-3").is_err());
        assert!(crate::backup::delete_backup_at(&backups, "reset-3").is_ok());
        assert!(crate::backup::prune_backups(&root.join("missing"), 2)
            .unwrap()
            .removed
            .is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mirror_backup_copies_tree_and_replaces_same_name() {
        let root = temp_backup_root("mirror");
        let source = root.join("local/reset-7");
        let dest_root = root.join("offdisk");
        std::fs::create_dir_all(source.join("Documents")).unwrap();
        std::fs::write(source.join("Documents/note.txt"), b"hello").unwrap();
        let (dest, files, bytes) =
            crate::backup::mirror_backup(&source, &dest_root, "reset-7").unwrap();
        assert_eq!(dest, dest_root.join("reset-7"));
        assert_eq!((files, bytes), (1, 5));
        assert_eq!(
            std::fs::read(dest.join("Documents/note.txt")).unwrap(),
            b"hello"
        );
        std::fs::write(source.join("extra.txt"), b"new").unwrap();
        let (_, files, bytes) =
            crate::backup::mirror_backup(&source, &dest_root, "reset-7").unwrap();
        assert_eq!((files, bytes), (2, 8));
        assert!(dest.join("extra.txt").exists());
        assert!(crate::backup::mirror_backup(&source, &dest_root, "../bad").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_replaces_home_with_backup_and_cleans_staging() {
        let root = temp_backup_root("restore-success");
        let home = root.join("home");
        let backups = root.join("backups");
        let work = root.join("work");
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(home.join("current.txt"), b"current").unwrap();
        std::fs::write(home.join("Documents/new.txt"), b"new").unwrap();
        std::fs::create_dir_all(backups.join("reset-42/Documents")).unwrap();
        std::fs::write(backups.join("reset-42/Documents/note.txt"), b"hello").unwrap();
        std::fs::write(backups.join("reset-42/top.txt"), b"top").unwrap();

        let outcome =
            crate::backup::restore_backup_at(&home, &backups, Some("reset-42"), &work).unwrap();
        assert_eq!(outcome.backup, backups.join("reset-42"));
        assert_eq!(outcome.files, 2);
        assert_eq!(outcome.bytes, 8);
        assert_eq!(outcome.removed, 2);
        assert!(outcome.cleanup_warnings.is_empty());
        assert_eq!(
            std::fs::read(home.join("Documents/note.txt")).unwrap(),
            b"hello"
        );
        assert_eq!(std::fs::read(home.join("top.txt")).unwrap(), b"top");
        assert!(!home.join("current.txt").exists());
        assert!(!home.join("Documents/new.txt").exists());
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
        assert_eq!(
            std::fs::read(backups.join("reset-42/top.txt")).unwrap(),
            b"top"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_lists_and_picks_latest_backup() {
        let root = temp_backup_root("restore-latest");
        let home = root.join("home");
        let backups = root.join("backups");
        let work = root.join("work");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(backups.join("reset-100")).unwrap();
        std::fs::write(backups.join("reset-100/old.txt"), b"old").unwrap();
        std::fs::create_dir_all(backups.join("reset-200")).unwrap();
        std::fs::write(backups.join("reset-200/new.txt"), b"new").unwrap();
        std::fs::create_dir_all(backups.join("reset-50")).unwrap();
        std::fs::create_dir_all(backups.join("notes")).unwrap();
        std::fs::write(backups.join("reset-5"), b"not a directory").unwrap();

        let listed = crate::backup::list_backups(&backups).unwrap();
        let names: Vec<&str> = listed.iter().map(|info| info.name.as_str()).collect();
        assert_eq!(names, vec!["reset-100", "reset-200"]);
        assert_eq!((listed[0].files, listed[0].bytes), (1, 3));
        assert!(crate::backup::resolve_backup(&backups, None)
            .unwrap()
            .ends_with("reset-200"));

        // Explicit name.
        let outcome =
            crate::backup::restore_backup_at(&home, &backups, Some("reset-100"), &work).unwrap();
        assert_eq!(outcome.backup, backups.join("reset-100"));
        assert_eq!(std::fs::read(home.join("old.txt")).unwrap(), b"old");
        assert!(!home.join("new.txt").exists());

        // Explicit full path.
        let full = backups.join("reset-200").to_string_lossy().to_string();
        let outcome =
            crate::backup::restore_backup_at(&home, &backups, Some(&full), &work).unwrap();
        assert_eq!(outcome.backup, backups.join("reset-200"));
        assert_eq!(std::fs::read(home.join("new.txt")).unwrap(), b"new");
        assert!(!home.join("old.txt").exists());

        // Default/latest after switching back to reset-100.
        crate::backup::restore_backup_at(&home, &backups, Some("reset-100"), &work).unwrap();
        let outcome = crate::backup::restore_backup_at(&home, &backups, None, &work).unwrap();
        assert_eq!(outcome.backup, backups.join("reset-200"));
        assert_eq!(std::fs::read(home.join("new.txt")).unwrap(), b"new");
        assert!(!home.join("old.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn restore_latest_uses_modification_time_not_name() {
        use std::time::{Duration, SystemTime};
        let root = temp_backup_root("restore-mtime");
        let home = root.join("home");
        let backups = root.join("backups");
        let work = root.join("work");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        for (name, file) in [("reset-100", "newer.txt"), ("reset-200", "older.txt")] {
            std::fs::create_dir_all(backups.join(name)).unwrap();
            std::fs::write(backups.join(name).join(file), name).unwrap();
        }
        let stamp = |secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        std::fs::File::open(backups.join("reset-100"))
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp(200)))
            .unwrap();
        std::fs::File::open(backups.join("reset-200"))
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp(100)))
            .unwrap();
        let listed = crate::backup::list_backups(&backups).unwrap();
        let names: Vec<&str> = listed.iter().map(|info| info.name.as_str()).collect();
        assert_eq!(names, vec!["reset-200", "reset-100"]);
        let outcome = crate::backup::restore_backup_at(&home, &backups, None, &work).unwrap();
        assert_eq!(outcome.backup, backups.join("reset-100"));
        assert_eq!(std::fs::read(home.join("newer.txt")).unwrap(), b"reset-100");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn restore_rejects_symlinked_backup_directory() {
        let root = temp_backup_root("restore-symlink");
        let home = root.join("home");
        let backups = root.join("backups");
        let work = root.join("work");
        let real = root.join("real-backup");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(home.join("keep.txt"), b"keep").unwrap();
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("file.txt"), b"data").unwrap();
        std::os::unix::fs::symlink(&real, backups.join("reset-1")).unwrap();
        let err = crate::backup::restore_backup_at(&home, &backups, Some("reset-1"), &work)
            .expect_err("symlinked backup must fail");
        assert!(err.contains("not a directory"), "unexpected error: {err}");
        assert_eq!(std::fs::read(home.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_failure_after_clear_rolls_back_home() {
        let root = temp_backup_root("restore-rollback");
        let home = root.join("home");
        let backups = root.join("backups");
        let work = root.join("work");
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(home.join("Documents/current.txt"), b"current").unwrap();
        std::fs::write(home.join("top.txt"), b"top").unwrap();
        std::fs::create_dir_all(backups.join("reset-7")).unwrap();
        std::fs::write(backups.join("reset-7/replacement.txt"), b"replacement").unwrap();

        let error = crate::backup::restore_backup_with_hook(
            &home,
            &backups,
            Some("reset-7"),
            &work,
            || Err("injected copy failure".to_string()),
        )
        .expect_err("injected failure must abort restore");
        assert!(error.contains("rolled back"), "unexpected error: {error}");
        assert_eq!(
            std::fs::read(home.join("Documents/current.txt")).unwrap(),
            b"current"
        );
        assert_eq!(std::fs::read(home.join("top.txt")).unwrap(), b"top");
        assert!(!home.join("replacement.txt").exists());
        assert_eq!(
            std::fs::read(backups.join("reset-7/replacement.txt")).unwrap(),
            b"replacement"
        );
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_rejects_bad_targets_and_keeps_home() {
        let root = temp_backup_root("restore-reject");
        let home = root.join("home");
        let backups = root.join("backups");
        let work = root.join("work");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(home.join("keep.txt"), b"keep").unwrap();
        std::fs::create_dir_all(backups.join("reset-1")).unwrap();
        std::fs::create_dir_all(backups.join("reset-2")).unwrap();
        std::fs::write(backups.join("reset-2/file.txt"), b"x").unwrap();
        std::fs::write(backups.join("reset-3"), b"file").unwrap();

        assert!(crate::backup::list_backups(&root.join("missing"))
            .unwrap()
            .is_empty());
        for target in [
            "reset-1",
            "reset-404",
            "../home",
            "reset-2/..",
            "notes",
            "reset-abc",
            "reset-3",
            "/etc/passwd",
        ] {
            assert!(
                crate::backup::restore_backup_at(&home, &backups, Some(target), &work).is_err(),
                "target {target} should be rejected"
            );
        }
        let empty = root.join("empty-backups");
        std::fs::create_dir_all(empty.join("reset-1")).unwrap();
        assert!(crate::backup::restore_backup_at(&home, &empty, None, &work).is_err());
        assert_eq!(std::fs::read(home.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_missing_home_is_an_error() {
        let root = temp_backup_root("restore-nohome");
        let backups = root.join("backups");
        std::fs::create_dir_all(backups.join("reset-1")).unwrap();
        std::fs::write(backups.join("reset-1/file.txt"), b"x").unwrap();
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let err = crate::backup::restore_backup_at(
            &root.join("missing"),
            &backups,
            Some("reset-1"),
            &work,
        )
        .expect_err("missing home must fail");
        assert!(err.contains("does not exist"));
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn app_files_guard_accepts_home_children_and_rejects_escapes() {
        assert!(crate::app_files::home_subpath("/home/rusty/Documents/a.txt").is_ok());
        assert!(crate::app_files::home_subpath("/home/rusty/Pictures").is_ok());
        for path in [
            "/home/rusty",
            "/home/rusty/",
            "/home/rusty/..",
            "/home/rusty/Documents/../etc/passwd",
            "/home/rusty/./a.txt",
            "/home/other/a.txt",
            "/home/rusty2/a.txt",
            "/etc/passwd",
            "home/rusty/a.txt",
            "",
            "/home/rusty/a\0b",
        ] {
            assert!(
                crate::app_files::home_subpath(path).is_err(),
                "path {path:?} should be rejected"
            );
        }
    }

    #[test]
    fn app_files_copy_and_remove_are_bounded_and_reject_existing_targets() {
        let root = std::env::temp_dir().join(format!("rustyos-app-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("source");
        std::fs::create_dir_all(source.join("sub")).unwrap();
        std::fs::write(source.join("a.txt"), b"hello").unwrap();
        std::fs::write(source.join("sub/b.txt"), b"world").unwrap();
        let target = root.join("copy");
        crate::app_files::copy_tree_bounded(
            &source,
            &target,
            crate::app_files::MAX_COPY_BYTES,
            crate::app_files::MAX_COPY_ENTRIES,
        )
        .unwrap();
        assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(target.join("sub/b.txt")).unwrap(), b"world");
        assert!(crate::app_files::copy_tree_bounded(&source, &target, 1024, 10).is_err());
        assert!(
            crate::app_files::copy_tree_bounded(&source, &source.join("inner"), 1024, 10).is_err()
        );
        let too_small = root.join("tiny");
        assert!(crate::app_files::copy_tree_bounded(&source, &too_small, 4, 10).is_err());
        assert!(!too_small.exists());
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
        #[cfg(unix)]
        {
            let link_source = root.join("link");
            std::os::unix::fs::symlink(&outside, &link_source).unwrap();
            assert!(crate::app_files::copy_tree_bounded(
                &link_source,
                &root.join("linked"),
                1024,
                10
            )
            .is_err());
            assert!(crate::app_files::remove_entry(&link_source, 10).is_err());
            assert!(outside.join("keep.txt").exists());
        }
        crate::app_files::remove_entry(&target, crate::app_files::MAX_REMOVE_ENTRIES).unwrap();
        assert!(!target.exists());
        crate::app_files::remove_entry(&source, crate::app_files::MAX_REMOVE_ENTRIES).unwrap();
        assert!(!source.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn welcome_text_mentions_desktop_limits() {
        assert!(WELCOME_TEXT.contains("CPU software renderer"));
        assert!(WELCOME_TEXT.contains("DRM/KMS"));
        assert!(WELCOME_TEXT.contains("not Wayland"));
        assert!(WELCOME_TEXT.contains("persist across reboots"));
        assert!(WELCOME_TEXT.contains("resets on reboot"));
        assert!(WELCOME_TEXT.contains("non-root user rusty"));
        assert!(WELCOME_TEXT.contains("rustyos.reset=1"));
        assert!(WELCOME_TEXT.contains("rustyos-restore"));
    }
}
