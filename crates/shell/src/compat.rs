//! App Installer and compatibility engine.
//!
//! RustyOS installs user packages into `~/Applications/<id>/` with a small
//! `rustyos-app.conf` manifest. Linux ELF apps, Debian/RPM/Alpine packages,
//! and Linux tar archives install and run natively. Windows `.exe`/`.msi`,
//! macOS `.dmg`, and Android `.apk` packages are validated, staged, and
//! launched through pluggable runtime adapters (Wine, Darling, Waydroid/ADB).

mod archive;
mod formats;
#[cfg(test)]
mod tests;

use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use archive::{
    apk_members, choose_app_entry, decompress_by_compressor, decompress_deb_payload, extract_cpio,
    extract_tar, gunzip_bounded, read_alpine_meta, read_tar_control_file, safe_rel_path,
    set_executable,
};
pub use archive::{
    sandbox_probe_package, test_android_apk, test_bad_appimage, test_darwin_dmg, test_msi_package,
    test_sleep_windows_exe, test_wine_api_probe_exe, welcome_alpine_package, welcome_package,
    welcome_rpm_package, welcome_windows_exe, welcome_xz_package, welcome_zstd_package,
};
pub use formats::{detect_bytes, ApkManifestInfo, Backend, PackageFormat, MAX_PACKAGE_BYTES};
use formats::{
    detect_file, dmg_summary, elf_interp_from_file, parse_apk_manifest, parse_ar,
    parse_deb_control, parse_elf_prefix, parse_pe, parse_rpm, valid_dmg_trailer,
};

/// Directory under the user's home that holds installed apps.
pub const APPS_DIR: &str = "Applications";
/// Manifest filename inside each installed app directory.
pub const MANIFEST_NAME: &str = "rustyos-app.conf";
/// Runtime plug-in root under the user's home.
pub const RUNTIME_ROOT: &str = ".local/share/rustyos/runtimes";

const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Shown on package probes and install manifests: RustyOS extracts and runs
/// package payloads but does not verify distro signatures or checksums.
pub const UNSIGNED_PACKAGE_NOTE: &str = "Package signatures are not verified.";

/// Launch timeout in seconds for a backend: 12 s for native adapters and
/// 120 s for Wine (its first launch creates the prefix with wineboot, which
/// is slow under CPU emulation; later launches reuse the prefix).
pub const fn timeout_secs(backend: Backend) -> u64 {
    match backend {
        Backend::Wine => 120,
        Backend::Native | Backend::Darling | Backend::Android => 12,
    }
}

const LAUNCH_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(timeout_secs(Backend::Native));
const WINE_LAUNCH_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(timeout_secs(Backend::Wine));

/// A package candidate found in Downloads, Desktop, or the home directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageProbe {
    pub path: PathBuf,
    pub file_name: String,
    pub format: PackageFormat,
    pub backend: Backend,
    pub size_bytes: u64,
    pub summary: String,
    pub notes: Vec<String>,
}

/// Availability of a launch runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeStatus {
    pub backend: Backend,
    pub available: bool,
    pub executable: Option<PathBuf>,
    pub hint: String,
}

/// An installed app recorded by its manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub version: String,
    pub format: PackageFormat,
    pub backend: Backend,
    pub source_name: String,
    pub source_sha256: String,
    pub installed_at: u64,
    /// Executable path relative to the app's `files/` directory (native apps).
    pub exec: Option<String>,
    pub args: Vec<String>,
    /// Package identifier (Debian/RPM/Alpine name or Android package id).
    pub package: String,
    pub notes: Vec<String>,
    /// User-approved home files, relative to the home folder (read-only).
    pub approved_files: Vec<String>,
}

/// Launch policy read from an installed app's manifest for the sandbox helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPolicy {
    pub app_id: String,
    pub app_dir: PathBuf,
    pub files_dir: PathBuf,
    pub tmp_dir: PathBuf,
    pub wine_prefix: Option<PathBuf>,
    pub approved_reads: Vec<PathBuf>,
    pub allow_unix_sockets: bool,
}

/// Result of launching an installed app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchOutcome {
    pub app_id: String,
    pub name: String,
    pub backend: Backend,
    pub exit_code: Option<i32>,
    pub ok: bool,
    pub timed_out: bool,
    pub output: String,
}

fn clean_line(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Keep a manifest field on one line without collapsing internal spaces.
fn field_value(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Make a stable directory id from a display name.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() {
            pending_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 48 {
        out.truncate(48);
        while out.ends_with('-') {
            out.pop();
        }
    }
    if out.is_empty() {
        "app".to_string()
    } else {
        out
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn display_name_from_file(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    let mut stem = file_name;
    for suffix in [
        ".tar.gz",
        ".tgz",
        ".tar.xz",
        ".tar",
        ".deb",
        ".rpm",
        ".apk",
        ".exe",
        ".msi",
        ".dmg",
        ".appimage",
        ".bin",
        ".run",
        ".x86_64",
    ] {
        if lower.ends_with(suffix) && file_name.len() > suffix.len() {
            stem = &file_name[..file_name.len() - suffix.len()];
            break;
        }
    }
    let cleaned = clean_line(&stem.replace(['_', '.'], " "));
    if cleaned.is_empty() {
        "App".to_string()
    } else {
        cleaned
    }
}

fn safe_payload_name(file_name: &str) -> String {
    let cleaned: String = file_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+' | ' ') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "payload.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn read_bounded_file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let meta =
        fs::metadata(path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("not a regular file: {}", path.display()));
    }
    if meta.len() > max {
        return Err(format!(
            "package is too large ({} bytes; limit {} MiB)",
            meta.len(),
            max / (1024 * 1024)
        ));
    }
    let file =
        fs::File::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    let mut data = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    if data.len() as u64 > max {
        return Err("package is too large".to_string());
    }
    Ok(data)
}

// ---------- Manifest ----------

fn manifest_path(app_dir: &Path) -> PathBuf {
    app_dir.join(MANIFEST_NAME)
}

fn write_manifest(app_dir: &Path, app: &InstalledApp) -> Result<(), String> {
    let mut text = String::new();
    let mut line = |key: &str, value: &str| {
        text.push_str(key);
        text.push('=');
        text.push_str(&field_value(value));
        text.push('\n');
    };
    line("id", &app.id);
    line("name", &app.name);
    line("version", &app.version);
    line("format", app.format.id());
    line("backend", app.backend.id());
    line("source", &app.source_name);
    line("sha256", &app.source_sha256);
    line("installed_at", &app.installed_at.to_string());
    line("exec", app.exec.as_deref().unwrap_or(""));
    line("package", &app.package);
    for arg in &app.args {
        line("arg", arg);
    }
    for note in &app.notes {
        line("note", note);
    }
    for path in &app.approved_files {
        line("allow", path);
    }
    fs::write(manifest_path(app_dir), text).map_err(|error| format!("write app manifest: {error}"))
}

fn parse_format_id(text: &str) -> Result<PackageFormat, String> {
    PackageFormat::from_id(text).ok_or_else(|| format!("unknown package format '{text}'"))
}

fn parse_manifest(text: &str) -> Result<InstalledApp, String> {
    let mut id = String::new();
    let mut name = String::new();
    let mut version = String::new();
    let mut format = PackageFormat::Unknown;
    let mut backend = Backend::Native;
    let mut source_name = String::new();
    let mut source_sha256 = String::new();
    let mut installed_at = 0u64;
    let mut exec: Option<String> = None;
    let mut package = String::new();
    let mut args = Vec::new();
    let mut notes = Vec::new();
    let mut approved_files = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "id" => id = value.trim().to_string(),
            "name" => name = value.trim().to_string(),
            "version" => version = value.trim().to_string(),
            "format" => format = parse_format_id(value.trim())?,
            "backend" => {
                backend = Backend::from_id(value.trim())
                    .ok_or_else(|| format!("unknown runtime backend '{}'", value.trim()))?;
            }
            "source" => source_name = value.trim().to_string(),
            "sha256" => source_sha256 = value.trim().to_string(),
            "installed_at" => installed_at = value.trim().parse().unwrap_or(0),
            "exec" => {
                let value = value.trim();
                exec = if value.is_empty() {
                    None
                } else {
                    // Reject unsafe relative paths from a modified manifest.
                    Some(
                        safe_rel_path(value)
                            .ok_or_else(|| "unsafe executable path in manifest".to_string())?
                            .to_string_lossy()
                            .replace('\\', "/"),
                    )
                };
            }
            "arg" => args.push(value.to_string()),
            "package" => package = value.trim().to_string(),
            "note" => notes.push(value.trim().to_string()),
            "allow" => {
                let value = value.trim();
                let rel = safe_rel_path(value)
                    .ok_or_else(|| "unsafe approved path in manifest".to_string())?;
                let rel = rel.to_string_lossy().replace('\\', "/");
                if rel.split('/').next() != Some(APPS_DIR) && !approved_files.contains(&rel) {
                    approved_files.push(rel);
                }
            }
            _ => {}
        }
    }
    if !valid_id(&id) {
        return Err("installed app manifest has an invalid id".to_string());
    }
    if name.is_empty() {
        name = id.clone();
    }
    if format == PackageFormat::Unknown {
        return Err("installed app manifest has no format".to_string());
    }
    Ok(InstalledApp {
        id,
        name: clean_line(&name),
        version,
        format,
        backend,
        source_name,
        source_sha256,
        installed_at,
        exec,
        args,
        package,
        notes,
        approved_files,
    })
}

// ---------- Runtime discovery ----------

fn executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn runtime_candidates(home: &Path, backend: Backend) -> Vec<PathBuf> {
    let runtime_base = home.join(RUNTIME_ROOT);
    let mut out = Vec::new();
    let mut push_dir = |dir: PathBuf, names: &[&str]| {
        for name in names {
            out.push(dir.join(name));
        }
    };
    match backend {
        Backend::Wine => {
            push_dir(runtime_base.join("wine/bin"), &["wine", "wine64"]);
            for dir in ["/usr/local/bin", "/usr/bin", "/bin"] {
                push_dir(PathBuf::from(dir), &["wine", "wine64"]);
            }
            push_dir(PathBuf::from("/opt/wine/bin"), &["wine", "wine64"]);
        }
        Backend::Darling => {
            push_dir(runtime_base.join("darling/bin"), &["darling"]);
            for dir in ["/usr/local/bin", "/usr/bin"] {
                push_dir(PathBuf::from(dir), &["darling"]);
            }
        }
        Backend::Android => {
            push_dir(runtime_base.join("android/bin"), &["waydroid", "adb"]);
            for dir in ["/usr/local/bin", "/usr/bin", "/bin"] {
                push_dir(PathBuf::from(dir), &["waydroid", "adb"]);
            }
        }
        Backend::Native => {}
    }
    out
}

/// Find the executable for a runtime backend, if one is installed.
pub fn find_runtime(home: &Path, backend: Backend) -> Option<PathBuf> {
    runtime_candidates(home, backend)
        .into_iter()
        .find(|path| executable_file(path))
}

fn runtime_hint(backend: Backend) -> &'static str {
    match backend {
        Backend::Native => "Built in: runs static x86-64 Linux apps and shell apps.",
        Backend::Wine => {
            "Bundled 64-bit Wine runs x86-64 Windows apps; you can also add Wine at ~/.local/share/rustyos/runtimes/wine/bin/wine"
        }
        Backend::Darling => {
            "Add a Darling wrapper at ~/.local/share/rustyos/runtimes/darling/bin/darling"
        }
        Backend::Android => {
            "Add Waydroid or ADB at ~/.local/share/rustyos/runtimes/android/bin/waydroid or adb"
        }
    }
}

/// Current runtime availability for the Runtimes view and CLI.
pub fn runtime_statuses(home: &Path) -> Vec<RuntimeStatus> {
    let mut out = vec![RuntimeStatus {
        backend: Backend::Native,
        available: true,
        executable: None,
        hint: runtime_hint(Backend::Native).to_string(),
    }];
    for backend in [Backend::Wine, Backend::Darling, Backend::Android] {
        let executable = find_runtime(home, backend);
        out.push(RuntimeStatus {
            backend,
            available: executable.is_some(),
            executable,
            hint: runtime_hint(backend).to_string(),
        });
    }
    out
}

// ---------- Scanning ----------

fn probe_with_summary(path: &Path) -> PackageProbe {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let size_bytes = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    let format = detect_file(path);
    let mut notes = Vec::new();
    let summary = match format {
        PackageFormat::LinuxElf => {
            let head = formats::read_prefix(path, 64 * 1024);
            match parse_elf_prefix(&head) {
                Ok(info) => {
                    let linkage = if info.interp.is_some() {
                        "dynamic"
                    } else if info.interp_known {
                        "static"
                    } else {
                        "ELF"
                    };
                    if let Some(interp) = &info.interp {
                        notes.push(format!(
                            "Needs dynamic linker {interp}; RustyOS runs static Linux apps."
                        ));
                    } else if info.interp_known {
                        notes.push("Statically linked: runs directly on RustyOS.".to_string());
                    }
                    format!("{} {} ELF", info.machine_name, linkage)
                }
                Err(error) => {
                    notes.push(error);
                    "Linux ELF file".to_string()
                }
            }
        }
        PackageFormat::LinuxDeb => {
            notes.push(
                "Extracts app files to ~/Applications. Maintainer scripts are not run.".to_string(),
            );
            notes.push(UNSIGNED_PACKAGE_NOTE.to_string());
            "Debian package".to_string()
        }
        PackageFormat::LinuxRpm => {
            notes.push(
                "Extracts cpio payload to ~/Applications. RPM scriptlets are not run.".to_string(),
            );
            notes.push(UNSIGNED_PACKAGE_NOTE.to_string());
            "RPM package".to_string()
        }
        PackageFormat::LinuxApk => {
            notes.push("Alpine .apk package; extracts files to ~/Applications.".to_string());
            notes.push(UNSIGNED_PACKAGE_NOTE.to_string());
            "Alpine package".to_string()
        }
        PackageFormat::LinuxTarGz | PackageFormat::LinuxTar => "Linux app archive".to_string(),
        PackageFormat::AppImage => {
            notes.push(
                "AppImage needs SquashFS/FUSE; use a static ELF, .deb, .rpm, or tar package."
                    .to_string(),
            );
            "AppImage (not supported)".to_string()
        }
        PackageFormat::WindowsExe => {
            let head = formats::read_prefix(path, 64 * 1024);
            let summary = match parse_pe(&head) {
                Ok(info) => {
                    let subsystem = match info.subsystem {
                        2 => "GUI",
                        3 => "console",
                        _ => "Windows",
                    };
                    if info.machine == 0x8664 {
                        notes.push(
                            "Installs an app entry and launches with the bundled 64-bit Wine runtime."
                                .to_string(),
                        );
                    } else {
                        notes.push(format!(
                            "Bundled Wine runs x86-64 Windows apps only; this file is {}.",
                            info.machine_name
                        ));
                    }
                    format!("{} {subsystem} executable", info.machine_name)
                }
                Err(error) => {
                    notes.push(error);
                    "Windows executable".to_string()
                }
            };
            summary
        }
        PackageFormat::WindowsMsi => {
            notes.push("Validated and staged; MSI launch (msiexec) is disabled.".to_string());
            "Windows Installer package".to_string()
        }
        PackageFormat::MacDmg => {
            let tail = formats::read_tail(path, 512);
            let summary = dmg_summary(&tail).unwrap_or_else(|| "UDIF disk image".to_string());
            notes.push(
                "Installs an app entry and needs the Darling runtime adapter to launch."
                    .to_string(),
            );
            summary
        }
        PackageFormat::AndroidApk => {
            notes.push(
                "Validated and staged; needs Waydroid or ADB to install and launch.".to_string(),
            );
            "Android package".to_string()
        }
        PackageFormat::Unknown => "Unrecognized file".to_string(),
    };
    PackageProbe {
        path: path.to_path_buf(),
        file_name,
        format,
        backend: format.backend(),
        size_bytes,
        summary,
        notes,
    }
}

/// Probe one file and return its detected format and basic details.
pub fn probe_file(path: &Path) -> PackageProbe {
    probe_with_summary(path)
}

/// Find installable packages in `~/Downloads`, `~/Desktop`, and `~`.
pub fn scan_packages(home: &Path) -> Vec<PackageProbe> {
    let mut out = Vec::new();
    for dir in [
        home.join("Downloads"),
        home.join("Desktop"),
        home.to_path_buf(),
    ] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    return None;
                }
                let path = entry.path();
                if !path.is_file() {
                    return None;
                }
                Some(path)
            })
            .collect();
        paths.sort_by_key(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default()
        });
        for path in paths {
            if out.len() >= 32 {
                break;
            }
            let probe = probe_with_summary(&path);
            if probe.format != PackageFormat::Unknown {
                out.push(probe);
            }
        }
    }
    out
}

/// List installed apps, sorted by display name.
pub fn scan_installed(home: &Path) -> Vec<InstalledApp> {
    let apps_dir = home.join(APPS_DIR);
    let Ok(entries) = fs::read_dir(&apps_dir) else {
        return Vec::new();
    };
    let mut apps = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(text) = fs::read_to_string(manifest_path(&path)) else {
            continue;
        };
        if let Ok(app) = parse_manifest(&text) {
            // The manifest id must match the app directory; otherwise a
            // tampered manifest could address a different app on remove/run.
            if valid_id(&app.id) && app.id == name {
                apps.push(app);
            }
        }
    }
    apps.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    apps
}

/// Find an installed app by id or display name (case-insensitive).
pub fn find_installed(home: &Path, query: &str) -> Option<InstalledApp> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    scan_installed(home).into_iter().find(|app| {
        app.id.eq_ignore_ascii_case(&needle)
            || app.name.to_ascii_lowercase() == needle
            || slugify(&app.name) == needle
    })
}

fn remove_path(path: &Path) -> Result<(), String> {
    let meta =
        fs::symlink_metadata(path).map_err(|error| format!("stat {}: {error}", path.display()))?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path).map_err(|error| format!("remove {}: {error}", path.display()))
    } else {
        fs::remove_file(path).map_err(|error| format!("remove {}: {error}", path.display()))
    }
}

/// Remove an installed app directory. Only directories inside `~/Applications`
/// with a valid manifest can be removed.
pub fn remove_installed(home: &Path, query: &str) -> Result<InstalledApp, String> {
    let app = find_installed(home, query)
        .ok_or_else(|| format!("installed app '{query}' was not found"))?;
    if !valid_id(&app.id) {
        return Err("installed app has an invalid id".to_string());
    }
    let dir = home.join(APPS_DIR).join(&app.id);
    if !manifest_path(&dir).is_file() {
        return Err(format!("installed app '{}' has no manifest", app.id));
    }
    remove_path(&dir)?;
    if app.backend == Backend::Wine {
        let prefix = wine_prefix_dir(&app.id);
        if prefix.exists() {
            let _ = remove_path(&prefix);
        }
    }
    let tmp = app_tmp_dir(&app.id);
    if tmp.exists() {
        let _ = remove_path(&tmp);
    }
    Ok(app)
}

/// Temporary root for installed-app files. The guest and Unix hosts use
/// `/tmp`, independent of `TMPDIR`, so the launcher and sandbox helper agree.
fn tmp_base(name: &str) -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/tmp").join(name)
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir().join(name)
    }
}

/// Private temporary folder for one installed app.
pub fn app_tmp_dir(app_id: &str) -> PathBuf {
    tmp_base("rustyos-apps").join(app_id)
}

/// Wine prefixes are large (~230 MiB), while the default persistent home disk
/// is 64 MiB. Keep each generated prefix on the writable tmpfs under /tmp;
/// installed app files stay in `~/Applications`.
fn wine_prefix_dir(app_id: &str) -> PathBuf {
    tmp_base("rustyos-wine").join(app_id)
}

fn approved_relative_path(home: &Path, path: &Path, require_file: bool) -> Result<String, String> {
    let home_canon =
        fs::canonicalize(home).map_err(|error| format!("resolve home folder: {error}"))?;
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        home.join(path)
    };
    let resolved = if candidate.exists() {
        fs::canonicalize(&candidate)
            .map_err(|error| format!("resolve {}: {error}", candidate.display()))?
    } else if require_file {
        return Err(format!("file does not exist: {}", candidate.display()));
    } else {
        // Revoke can name a file that was deleted after approval. Canonicalize
        // the nearest existing ancestor, then append the missing names so the
        // result has the same prefix form as the canonical home.
        let mut suffix: Vec<std::ffi::OsString> = Vec::new();
        let mut ancestor = candidate.clone();
        while !ancestor.exists() {
            let Some(name) = ancestor.file_name().map(|name| name.to_os_string()) else {
                break;
            };
            suffix.push(name);
            let Some(parent) = ancestor.parent() else {
                break;
            };
            ancestor = parent.to_path_buf();
        }
        let mut resolved = fs::canonicalize(&ancestor).unwrap_or(ancestor);
        for name in suffix.iter().rev() {
            resolved.push(name);
        }
        resolved
    };
    if !resolved.starts_with(&home_canon) {
        return Err("approved path must be inside your home folder".to_string());
    }
    let relative = resolved
        .strip_prefix(&home_canon)
        .map_err(|_| "approved path must be inside your home folder".to_string())?;
    let text = relative.to_string_lossy().replace('\\', "/");
    let safe = safe_rel_path(&text).ok_or_else(|| "approved path is not safe".to_string())?;
    let safe_text = safe.to_string_lossy().replace('\\', "/");
    if safe_text.split('/').next() == Some(APPS_DIR) {
        return Err("cannot approve files inside Applications".to_string());
    }
    if require_file && !resolved.is_file() {
        return Err("only regular files can be approved".to_string());
    }
    Ok(safe_text)
}

/// Approve read-only access to one home file for an installed app. The path
/// must be a regular file inside the user's home and outside `Applications`.
/// The approval is stored in the app manifest and takes effect on next launch.
pub fn approve_path(home: &Path, query: &str, path: &Path) -> Result<InstalledApp, String> {
    let mut app = find_installed(home, query)
        .ok_or_else(|| format!("installed app '{query}' was not found"))?;
    let relative = approved_relative_path(home, path, true)?;
    if !app.approved_files.contains(&relative) {
        app.approved_files.push(relative);
        app.approved_files.sort();
    }
    let dir = home.join(APPS_DIR).join(&app.id);
    write_manifest(&dir, &app)?;
    Ok(app)
}

/// Revoke a previously approved file from an installed app's manifest.
pub fn revoke_path(home: &Path, query: &str, path: &Path) -> Result<InstalledApp, String> {
    let mut app = find_installed(home, query)
        .ok_or_else(|| format!("installed app '{query}' was not found"))?;
    let relative = approved_relative_path(home, path, false)?;
    let before = app.approved_files.len();
    app.approved_files.retain(|item| item != &relative);
    if app.approved_files.len() == before {
        return Err(format!("path is not approved for {}: {relative}", app.name));
    }
    let dir = home.join(APPS_DIR).join(&app.id);
    write_manifest(&dir, &app)?;
    Ok(app)
}

/// Read the launch policy for an installed app. The sandbox helper calls this
/// before it restricts itself, so only approvals stored in the manifest (not
/// caller-supplied paths) become read-only rules.
pub fn launch_policy(home: &Path, app_id: &str) -> Result<LaunchPolicy, String> {
    if !valid_id(app_id) {
        return Err("installed app has an invalid id".to_string());
    }
    let home_canon =
        fs::canonicalize(home).map_err(|error| format!("resolve home folder: {error}"))?;
    let apps_canon = fs::canonicalize(home_canon.join(APPS_DIR))
        .map_err(|error| format!("resolve Applications folder: {error}"))?;
    let app = find_installed(home, app_id)
        .filter(|candidate| candidate.id == app_id)
        .ok_or_else(|| format!("installed app '{app_id}' was not found"))?;
    let app_dir = fs::canonicalize(apps_canon.join(&app.id))
        .map_err(|error| format!("resolve app folder: {error}"))?;
    if !app_dir.starts_with(&apps_canon) || app_dir == apps_canon {
        return Err("app folder escapes Applications".to_string());
    }
    let files_dir = fs::canonicalize(app_dir.join("files"))
        .map_err(|error| format!("resolve app files folder: {error}"))?;
    if !files_dir.starts_with(&app_dir) {
        return Err("app files folder escapes app folder".to_string());
    }
    let mut approved_reads = Vec::new();
    for relative in &app.approved_files {
        let Some(rel) = safe_rel_path(relative) else {
            continue;
        };
        let path = home_canon.join(rel);
        let Ok(resolved) = fs::canonicalize(&path) else {
            continue;
        };
        if !resolved.starts_with(&home_canon) {
            continue;
        }
        let Ok(stripped) = resolved.strip_prefix(&home_canon) else {
            continue;
        };
        if stripped
            .to_string_lossy()
            .replace('\\', "/")
            .split('/')
            .next()
            == Some(APPS_DIR)
        {
            continue;
        }
        if !resolved.is_file() || approved_reads.contains(&resolved) {
            continue;
        }
        approved_reads.push(resolved);
    }
    Ok(LaunchPolicy {
        app_id: app.id.clone(),
        app_dir,
        files_dir,
        tmp_dir: app_tmp_dir(&app.id),
        wine_prefix: (app.backend == Backend::Wine).then(|| wine_prefix_dir(&app.id)),
        approved_reads,
        allow_unix_sockets: app.backend != Backend::Native,
    })
}

// ---------- Installation ----------

struct StagedPayload {
    name: String,
    version: String,
    package: String,
    exec: Option<String>,
    args: Vec<String>,
    notes: Vec<String>,
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

fn write_payload(files: &Path, name: &str, data: &[u8], executable: bool) -> Result<(), String> {
    fs::create_dir_all(files).map_err(|error| format!("create app folder: {error}"))?;
    let path = files.join(name);
    fs::write(&path, data).map_err(|error| format!("write {}: {error}", path.display()))?;
    set_executable(&path, executable);
    Ok(())
}

fn entry_payload(
    files: &Path,
    fallback_name: &str,
    version: &str,
    package: &str,
    mut notes: Vec<String>,
) -> StagedPayload {
    let entry = choose_app_entry(files);
    if entry.exec.is_none() && !notes.iter().any(|note| note.contains("No runnable")) {
        notes.push("No runnable entry was found (data-only package).".to_string());
    }
    let name = entry
        .display_name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    StagedPayload {
        name,
        version: version.to_string(),
        package: package.to_string(),
        exec: entry.exec,
        args: entry.args,
        notes,
    }
}

fn install_elf(bytes: &[u8], file_name: &str, files: &Path) -> Result<StagedPayload, String> {
    let info = parse_elf_prefix(bytes)?;
    if bytes.len() < 64 || !bytes.starts_with(b"\x7fELF") {
        return Err("not an ELF file".to_string());
    }
    if info.machine != 0x3e {
        return Err(format!(
            "unsupported ELF architecture {} (RustyOS needs x86-64)",
            info.machine_name
        ));
    }
    if !matches!(info.elf_type, 2 | 3) {
        return Err("ELF file is not an executable".to_string());
    }
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".so") || lower.contains(".so.") {
        return Err("ELF shared libraries are not installable apps".to_string());
    }
    let payload_name = safe_payload_name(file_name);
    write_payload(files, &payload_name, bytes, true)?;
    let mut notes = Vec::new();
    match &info.interp {
        Some(interp) => notes.push(format!("Dynamic ELF; needs linker {interp} at launch.")),
        None if info.interp_known => notes.push("Statically linked ELF.".to_string()),
        _ => {}
    }
    Ok(StagedPayload {
        name: display_name_from_file(file_name),
        version: String::new(),
        package: String::new(),
        exec: Some(payload_name),
        args: Vec::new(),
        notes,
    })
}

fn install_deb(bytes: &[u8], files: &Path) -> Result<StagedPayload, String> {
    let members = parse_ar(bytes)?;
    let control_member = members
        .iter()
        .find(|member| member.name.starts_with("control.tar"))
        .ok_or("Debian package has no control archive")?;
    let data_member = members
        .iter()
        .find(|member| member.name.starts_with("data.tar"))
        .ok_or("Debian package has no data archive")?;
    let control_tar = decompress_deb_payload(
        &control_member.name,
        &bytes[control_member.start..control_member.end],
    )?;
    let control_text = read_tar_control_file(&control_tar)?;
    let control = parse_deb_control(&control_text);
    if !matches!(control.architecture.as_str(), "" | "amd64" | "all") {
        return Err(format!(
            "Debian architecture '{}' is not supported (need amd64 or all)",
            control.architecture
        ));
    }
    let data = decompress_deb_payload(
        &data_member.name,
        &bytes[data_member.start..data_member.end],
    )?;
    extract_tar(Cursor::new(&data), files, false)?;
    let fallback = if control.package.is_empty() {
        "Debian app"
    } else {
        control.package.as_str()
    };
    Ok(entry_payload(
        files,
        fallback,
        &control.version,
        &control.package,
        vec![
            "Debian maintainer scripts (if any) are not run.".to_string(),
            UNSIGNED_PACKAGE_NOTE.to_string(),
        ],
    ))
}

fn install_rpm(bytes: &[u8], files: &Path) -> Result<StagedPayload, String> {
    let info = parse_rpm(bytes)?;
    if !matches!(info.arch.as_str(), "" | "x86_64" | "noarch") {
        return Err(format!(
            "RPM architecture '{}' is not supported (need x86_64 or noarch)",
            info.arch
        ));
    }
    if info.payload_format != "cpio" {
        return Err(format!(
            "RPM payload format '{}' is not supported (need cpio)",
            info.payload_format
        ));
    }
    let payload = bytes
        .get(info.payload_start..)
        .ok_or("RPM payload is missing")?;
    let cpio = decompress_by_compressor(&info.payload_compressor, payload)?;
    extract_cpio(&cpio, files)?;
    let version = if info.release.is_empty() {
        info.version.clone()
    } else {
        format!("{}-{}", info.version, info.release)
    };
    Ok(entry_payload(
        files,
        &info.name,
        &version,
        &info.name,
        vec![
            "RPM scriptlets are not run.".to_string(),
            "Dependencies are not resolved automatically.".to_string(),
            UNSIGNED_PACKAGE_NOTE.to_string(),
        ],
    ))
}

fn install_alpine(bytes: &[u8], files: &Path) -> Result<StagedPayload, String> {
    let meta = read_alpine_meta(bytes)?;
    if !matches!(meta.arch.as_str(), "" | "x86_64" | "noarch") {
        return Err(format!(
            "Alpine architecture '{}' is not supported (need x86_64 or noarch)",
            meta.arch
        ));
    }
    // Alpine .apk files are concatenated gzip members (signature, control,
    // data). Extract the data member(s) and skip dot-prefixed package metadata.
    for member in apk_members(bytes)? {
        extract_tar(Cursor::new(member), files, true)?;
    }
    Ok(entry_payload(
        files,
        &meta.pkgname,
        &meta.pkgver,
        &meta.pkgname,
        vec![
            "Alpine dependencies are not resolved automatically.".to_string(),
            UNSIGNED_PACKAGE_NOTE.to_string(),
        ],
    ))
}

fn install_tar(
    bytes: &[u8],
    gzip: bool,
    file_name: &str,
    files: &Path,
) -> Result<StagedPayload, String> {
    let data = if gzip {
        gunzip_bounded(bytes)?
    } else {
        bytes.to_vec()
    };
    extract_tar(Cursor::new(&data), files, false)?;
    Ok(entry_payload(
        files,
        &display_name_from_file(file_name),
        "",
        "",
        Vec::new(),
    ))
}

fn install_staged_payload(
    bytes: &[u8],
    file_name: &str,
    format: PackageFormat,
    files: &Path,
) -> Result<StagedPayload, String> {
    let payload_name = safe_payload_name(file_name);
    let stem = display_name_from_file(file_name);
    let mut name = stem.clone();
    let mut version = String::new();
    let mut package = String::new();
    let mut notes = Vec::new();
    match format {
        PackageFormat::WindowsExe => {
            let info = parse_pe(bytes)?;
            if info.machine != 0x8664 {
                return Err(format!(
                    "Windows executable is {}; the bundled Wine runtime runs x86-64 Windows apps only",
                    info.machine_name
                ));
            }
            notes.push("Staged for the bundled 64-bit Wine runtime.".to_string());
        }
        PackageFormat::WindowsMsi => {
            if bytes.len() < 512
                || !bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1])
            {
                return Err("not a valid MSI compound file".to_string());
            }
            notes.push("Staged only; MSI launch (msiexec) is disabled.".to_string());
        }
        PackageFormat::MacDmg => {
            let tail = bytes.get(bytes.len().saturating_sub(512)..).unwrap_or(&[]);
            if !valid_dmg_trailer(tail) {
                return Err("not a valid UDIF disk image (missing koly trailer)".to_string());
            }
            notes.push("Staged for the Darling runtime adapter.".to_string());
        }
        PackageFormat::AndroidApk => {
            let info = parse_apk_manifest(bytes)?;
            if info.package.is_empty() {
                return Err("AndroidManifest.xml has no package name".to_string());
            }
            package = info.package;
            if !info.label.trim().is_empty() {
                name = info.label;
            }
            version = if !info.version_name.is_empty() {
                info.version_name
            } else {
                info.version_code
            };
            if !info.permissions.is_empty() {
                notes.push(format!(
                    "Android manifest requests {} permission(s).",
                    info.permissions.len()
                ));
            }
            notes.push("Staged for Waydroid or ADB.".to_string());
        }
        _ => return Err("unsupported staged payload format".to_string()),
    }
    write_payload(files, &payload_name, bytes, false)?;
    Ok(StagedPayload {
        name,
        version,
        package,
        exec: None,
        args: Vec::new(),
        notes,
    })
}

/// Install a package into `~/Applications` and return its manifest.
pub fn install_package(home: &Path, source: &Path) -> Result<InstalledApp, String> {
    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .ok_or("package path has no file name")?;
    let format = detect_file(source);
    if format == PackageFormat::Unknown {
        return Err(format!("unrecognized package format: {}", source.display()));
    }
    if !format.installable() {
        return Err(match format {
            PackageFormat::AppImage => {
                "AppImage is detected but not supported: it needs SquashFS/FUSE. Use a static ELF, .deb, .rpm, or tar package.".to_string()
            }
            _ => "this package format is not installable".to_string(),
        });
    }
    let meta = fs::metadata(source)
        .map_err(|error| format!("cannot read {}: {error}", source.display()))?;
    if !meta.is_file() {
        return Err(format!("not a regular file: {}", source.display()));
    }
    if meta.len() > MAX_PACKAGE_BYTES {
        return Err(format!(
            "package is too large ({} bytes; limit {} MiB)",
            meta.len(),
            MAX_PACKAGE_BYTES / (1024 * 1024)
        ));
    }
    let applications = home.join(APPS_DIR);
    fs::create_dir_all(&applications)
        .map_err(|error| format!("create Applications folder: {error}"))?;
    let staging = applications.join(format!(".tmp-{}", unique_suffix()));
    let files = staging.join("files");
    fs::create_dir_all(&files).map_err(|error| format!("create staging folder: {error}"))?;

    let built = (|| -> Result<InstalledApp, String> {
        let bytes = read_bounded_file(source, MAX_PACKAGE_BYTES)?;
        if bytes.is_empty() {
            return Err("package file is empty".to_string());
        }
        let sha256 = sha256_hex(&bytes);
        let payload = match format {
            PackageFormat::LinuxElf => install_elf(&bytes, &file_name, &files)?,
            PackageFormat::LinuxDeb => install_deb(&bytes, &files)?,
            PackageFormat::LinuxRpm => install_rpm(&bytes, &files)?,
            PackageFormat::LinuxApk => install_alpine(&bytes, &files)?,
            PackageFormat::LinuxTarGz => install_tar(&bytes, true, &file_name, &files)?,
            PackageFormat::LinuxTar => install_tar(&bytes, false, &file_name, &files)?,
            PackageFormat::WindowsExe
            | PackageFormat::WindowsMsi
            | PackageFormat::MacDmg
            | PackageFormat::AndroidApk => {
                install_staged_payload(&bytes, &file_name, format, &files)?
            }
            _ => return Err("this package format is not installable".to_string()),
        };
        let name = if clean_line(&payload.name).is_empty() {
            display_name_from_file(&file_name)
        } else {
            clean_line(&payload.name)
        };
        let app = InstalledApp {
            id: slugify(&name),
            name,
            version: clean_line(&payload.version),
            format,
            backend: format.backend(),
            source_name: file_name,
            source_sha256: sha256,
            installed_at: unix_timestamp(),
            exec: payload.exec,
            args: payload.args,
            package: payload.package,
            notes: payload.notes,
            approved_files: Vec::new(),
        };
        write_manifest(&staging, &app)?;
        Ok(app)
    })();

    let app = match built {
        Ok(app) => app,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    let target = applications.join(&app.id);
    let backup = applications.join(format!(".old-{}", unique_suffix()));
    let had_existing = fs::symlink_metadata(&target).is_ok();
    if had_existing {
        if let Err(error) = fs::rename(&target, &backup) {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("prepare app replacement: {error}"));
        }
    }
    if let Err(error) = fs::rename(&staging, &target) {
        let _ = fs::remove_dir_all(&staging);
        if had_existing {
            // Put the previous install back so a failed update keeps it.
            let _ = fs::rename(&backup, &target);
        }
        return Err(format!("finalize install: {error}"));
    }
    if had_existing {
        let _ = remove_path(&backup);
    }
    Ok(app)
}

// ---------- Launching ----------

fn native_executable_path(app_dir: &Path, app: &InstalledApp) -> Result<PathBuf, String> {
    let files = app_dir.join("files");
    let canonical_files = fs::canonicalize(&files)
        .map_err(|error| format!("app files folder is missing: {error}"))?;
    let exec = app
        .exec
        .as_deref()
        .ok_or("this app has no runnable entry")?;
    let rel = safe_rel_path(exec).ok_or("app executable path is unsafe")?;
    let path = files.join(rel);
    let canonical =
        fs::canonicalize(&path).map_err(|error| format!("app executable is missing: {error}"))?;
    if !canonical.starts_with(&canonical_files) {
        return Err("app executable escapes its app folder".to_string());
    }
    if !canonical.is_file() {
        return Err("app executable is not a regular file".to_string());
    }
    Ok(canonical)
}

fn staged_payload_path(app_dir: &Path, app: &InstalledApp) -> Result<PathBuf, String> {
    let files = app_dir.join("files");
    let canonical_files = fs::canonicalize(&files)
        .map_err(|error| format!("app files folder is missing: {error}"))?;
    let path = files.join(safe_payload_name(&app.source_name));
    let canonical =
        fs::canonicalize(&path).map_err(|error| format!("packaged payload is missing: {error}"))?;
    if !canonical.starts_with(&canonical_files) {
        return Err("packaged payload escapes its app folder".to_string());
    }
    Ok(canonical)
}

fn preflight_native_executable(path: &Path) -> Result<(), String> {
    let head = formats::read_prefix(path, 64 * 1024);
    if head.starts_with(b"\x7fELF") {
        let info = parse_elf_prefix(&head)?;
        if info.machine != 0x3e {
            return Err(format!(
                "unsupported ELF architecture {} (need x86-64)",
                info.machine_name
            ));
        }
        if !matches!(info.elf_type, 2 | 3) {
            return Err("ELF file is not an executable".to_string());
        }
        if let Some(interp) = elf_interp_from_file(path)? {
            if !Path::new(&interp).exists() {
                return Err(format!(
                    "This Linux app needs dynamic linker {interp}, which RustyOS does not include. Use a statically linked app."
                ));
            }
        }
        return Ok(());
    }
    if head.starts_with(b"#!") {
        let line_end = head.iter().position(|&b| b == b'\n').unwrap_or(head.len());
        let line = String::from_utf8_lossy(&head[2..line_end]);
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.is_empty() {
            return Err("app script has an empty interpreter line".to_string());
        }
        #[cfg(unix)]
        {
            let interp = tokens[0];
            let (target, found) = if interp == "/usr/bin/env" || interp == "/bin/env" {
                let command = tokens.get(1).copied().unwrap_or("");
                let found = !command.is_empty()
                    && (Path::new(&format!("/bin/{command}")).exists()
                        || Path::new(&format!("/usr/bin/{command}")).exists());
                (command, found)
            } else {
                (interp, Path::new(interp).exists())
            };
            if !found {
                return Err(format!(
                    "script interpreter '{target}' is not available in RustyOS"
                ));
            }
        }
        return Ok(());
    }
    Err("installed entry is not an executable ELF file or script".to_string())
}

fn installed_helper_available() -> bool {
    Path::new("/init").exists() && Path::new("/etc/rustyos-release").exists()
}

fn helper_launch_args(app_id: &str, program: &Path, args: &[String]) -> Vec<String> {
    let mut out = vec![
        "--app-sandbox".to_string(),
        "installed".to_string(),
        app_id.to_string(),
        program.to_string_lossy().to_string(),
    ];
    out.extend(args.iter().cloned());
    out
}

fn build_launch_command(
    home: &Path,
    app_id: &str,
    program: &Path,
    args: &[String],
    cwd: &Path,
) -> Command {
    let helper = installed_helper_available();
    let mut command = if helper {
        let mut command = Command::new("/init");
        command.args(helper_launch_args(app_id, program, args));
        command
    } else {
        let mut command = Command::new(program);
        command.args(args);
        command
    };
    command
        .current_dir(cwd)
        .env("HOME", home)
        .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
        .env("TERM", "dumb");
    if helper {
        let tmp = app_tmp_dir(app_id);
        command
            .env("TMPDIR", tmp.join("tmp"))
            .env("HOME", tmp.join("home"));
    }
    command
}

fn read_limited<R: Read>(reader: Option<R>) -> String {
    let Some(reader) = reader else {
        return String::new();
    };
    let mut data = Vec::new();
    let _ = reader
        .take(MAX_OUTPUT_BYTES as u64 + 1)
        .read_to_end(&mut data);
    let truncated = data.len() > MAX_OUTPUT_BYTES;
    let mut text = String::from_utf8_lossy(&data[..data.len().min(MAX_OUTPUT_BYTES)]).to_string();
    if truncated {
        text.push_str("\n[output truncated]");
    }
    text
}

fn truncate_output(mut text: String) -> String {
    if text.len() > MAX_OUTPUT_BYTES {
        let mut end = MAX_OUTPUT_BYTES;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n[output truncated]");
    }
    text
}

fn join_reader_bounded(
    reader: std::thread::JoinHandle<String>,
    grace: std::time::Duration,
) -> String {
    let deadline = std::time::Instant::now() + grace;
    while !reader.is_finished() {
        if std::time::Instant::now() >= deadline {
            // A helper process (for example Wine's wineserver) can keep the
            // pipe open after the direct child exits or is killed. Stop
            // waiting so the launch still returns; the detached reader ends
            // when the last writer closes the pipe.
            return String::new();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    reader.join().unwrap_or_default()
}

/// Kill every process in a child process group and wait briefly for the
/// group to disappear. Wine leaves child processes and wineserver behind when
/// its launcher is killed; without this, a timed-out Wine app can keep its
/// deleted prefix files open on the `/tmp` tmpfs.
#[cfg(unix)]
fn kill_process_group(pid: i32) {
    if pid <= 0 {
        return;
    }
    rustyos_sys::kill_process_group(pid);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    while std::time::Instant::now() < deadline {
        if !rustyos_sys::process_group_alive(pid) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(not(unix))]
fn kill_process_group(_pid: i32) {}

fn run_bounded(
    command: Command,
    timeout: std::time::Duration,
) -> Result<(Option<i32>, bool, String), String> {
    run_bounded_inner(command, timeout, false)
}

/// Like `run_bounded`, but also kills remaining child processes and Wine's
/// wineserver after the direct child exits so a removed Wine prefix is not
/// kept open and the output pipes close promptly.
fn run_bounded_clean(
    command: Command,
    timeout: std::time::Duration,
) -> Result<(Option<i32>, bool, String), String> {
    run_bounded_inner(command, timeout, true)
}

fn run_bounded_inner(
    mut command: Command,
    timeout: std::time::Duration,
    kill_group_after_exit: bool,
) -> Result<(Option<i32>, bool, String), String> {
    use std::process::Stdio;
    use std::time::Instant;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("launch failed: {error}"))?;
    let child_pid = child.id() as i32;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_reader = std::thread::spawn(move || read_limited(stdout));
    let err_reader = std::thread::spawn(move || read_limited(stderr));
    let deadline = Instant::now() + timeout;
    let mut exit_code = None;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                if kill_group_after_exit {
                    kill_process_group(child_pid);
                }
                break;
            }
            Ok(None) => {}
            Err(error) => {
                kill_process_group(child_pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("wait for app: {error}"));
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            kill_process_group(child_pid);
            let _ = child.kill();
            if let Ok(Some(status)) = child.try_wait() {
                exit_code = status.code();
            }
            let _ = child.wait();
            kill_process_group(child_pid);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let grace = if timed_out {
        std::time::Duration::from_millis(500)
    } else {
        std::time::Duration::from_secs(2)
    };
    let stdout = join_reader_bounded(out_reader, grace);
    let stderr = join_reader_bounded(err_reader, grace);
    let mut output = stdout;
    let stderr = stderr.trim();
    if !stderr.is_empty() {
        if !output.trim().is_empty() {
            output.push('\n');
        }
        output.push_str(stderr);
    }
    Ok((
        exit_code,
        timed_out,
        truncate_output(output.trim().to_string()),
    ))
}

fn native_path(files_dir: &Path) -> String {
    let mut parts = Vec::new();
    for dir in ["usr/bin", "usr/local/bin", "bin", "usr/sbin", "sbin"] {
        let path = files_dir.join(dir);
        if path.is_dir() {
            parts.push(path.to_string_lossy().to_string());
        }
    }
    parts.push("/bin:/sbin:/usr/bin:/usr/sbin".to_string());
    parts.join(":")
}

/// Launch an installed app and capture its output (bounded to 12 seconds,
/// or 120 seconds for Wine).
pub fn launch_installed(home: &Path, query: &str) -> Result<LaunchOutcome, String> {
    let app = find_installed(home, query)
        .ok_or_else(|| format!("installed app '{query}' was not found"))?;
    let app_dir = home.join(APPS_DIR).join(&app.id);
    let files_dir = app_dir.join("files");
    let outcome = |exit_code, timed_out, output: String, ok: bool| LaunchOutcome {
        app_id: app.id.clone(),
        name: app.name.clone(),
        backend: app.backend,
        exit_code,
        ok,
        timed_out,
        output,
    };
    match app.backend {
        Backend::Native => {
            let program = native_executable_path(&app_dir, &app)?;
            preflight_native_executable(&program)?;
            let mut command = build_launch_command(home, &app.id, &program, &app.args, &files_dir);
            command.env("PATH", native_path(&files_dir));
            let (exit_code, timed_out, output) = run_bounded(command, LAUNCH_TIMEOUT)?;
            let ok = !timed_out && exit_code == Some(0);
            Ok(outcome(exit_code, timed_out, output, ok))
        }
        Backend::Wine => {
            if app.format == PackageFormat::WindowsMsi {
                return Err(
                    "Windows Installer (.msi) packages are staged only; running msiexec is disabled."
                        .to_string(),
                );
            }
            let runtime = find_runtime(home, Backend::Wine).ok_or_else(|| {
                format!(
                    "Windows runtime (Wine) is not installed. {}",
                    runtime_hint(Backend::Wine)
                )
            })?;
            let payload = staged_payload_path(&app_dir, &app)?;
            if app.format == PackageFormat::WindowsExe {
                let head = formats::read_prefix(&payload, 64 * 1024);
                let info = parse_pe(&head)?;
                if info.machine != 0x8664 {
                    return Err(format!(
                        "this Windows app is {}; the bundled Wine runtime runs x86-64 Windows apps only",
                        info.machine_name
                    ));
                }
            }
            let prefix = wine_prefix_dir(&app.id);
            fs::create_dir_all(&prefix).map_err(|error| format!("create Wine prefix: {error}"))?;
            let payload_text = payload.to_string_lossy().to_string();
            let args = vec![payload_text];
            let mut command = build_launch_command(home, &app.id, &runtime, &args, &files_dir);
            command
                .env("WINEPREFIX", &prefix)
                .env("WINEDEBUG", "-all")
                // No Mono/Gecko install prompts, no X11/Wayland display, and
                // no Explorer desktop: without a display driver Explorer would
                // respawn in a loop. Console apps run with Wine's bare streams.
                .env("WINEDLLOVERRIDES", "mscoree,mshtml=;explorer.exe=d")
                .env("WINEARCH", "win64")
                .env("DISPLAY", "");
            let (exit_code, timed_out, output) = run_bounded_clean(command, WINE_LAUNCH_TIMEOUT)?;
            let ok = !timed_out && exit_code == Some(0);
            Ok(outcome(exit_code, timed_out, output, ok))
        }
        Backend::Darling => {
            let runtime = find_runtime(home, Backend::Darling).ok_or_else(|| {
                format!(
                    "macOS runtime adapter (Darling) is not installed. {}",
                    runtime_hint(Backend::Darling)
                )
            })?;
            let payload = staged_payload_path(&app_dir, &app)?;
            let args = vec![payload.to_string_lossy().to_string()];
            let command = build_launch_command(home, &app.id, &runtime, &args, &files_dir);
            let (exit_code, timed_out, output) = run_bounded(command, LAUNCH_TIMEOUT)?;
            let ok = !timed_out && exit_code == Some(0);
            Ok(outcome(exit_code, timed_out, output, ok))
        }
        Backend::Android => {
            let runtime = find_runtime(home, Backend::Android).ok_or_else(|| {
                format!(
                    "Android runtime (Waydroid or ADB) is not installed. {}",
                    runtime_hint(Backend::Android)
                )
            })?;
            if app.package.is_empty() {
                return Err("Android app has no package name".to_string());
            }
            let payload = staged_payload_path(&app_dir, &app)?;
            let payload_text = payload.to_string_lossy().to_string();
            let tool = runtime
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let commands: Vec<Vec<String>> = if tool.contains("waydroid") {
                vec![
                    vec!["app".to_string(), "install".to_string(), payload_text],
                    vec!["app".to_string(), "launch".to_string(), app.package.clone()],
                ]
            } else {
                vec![
                    vec!["install".to_string(), "-r".to_string(), payload_text],
                    vec![
                        "shell".to_string(),
                        "monkey".to_string(),
                        "-p".to_string(),
                        app.package.clone(),
                        "-c".to_string(),
                        "android.intent.category.LAUNCHER".to_string(),
                        "1".to_string(),
                    ],
                ]
            };
            let mut combined = String::new();
            let mut last_exit = None;
            let mut all_ok = true;
            let mut any_timeout = false;
            for args in commands {
                let command = build_launch_command(home, &app.id, &runtime, &args, &files_dir);
                let (exit_code, timed_out, output) = run_bounded(command, LAUNCH_TIMEOUT)?;
                if !output.is_empty() {
                    if !combined.is_empty() {
                        combined.push('\n');
                    }
                    combined.push_str(&output);
                }
                last_exit = exit_code;
                if timed_out {
                    any_timeout = true;
                }
                if timed_out || exit_code != Some(0) {
                    all_ok = false;
                    break;
                }
            }
            let ok = all_ok && !any_timeout && last_exit == Some(0);
            Ok(outcome(
                last_exit,
                any_timeout,
                truncate_output(combined.trim().to_string()),
                ok,
            ))
        }
    }
}

/// Print a one-line description of a probe for CLI output.
pub fn describe_probe(probe: &PackageProbe) -> String {
    format!(
        "{} [{}] {} — {}",
        probe.file_name,
        probe.format.short_label(),
        format_size(probe.size_bytes),
        probe.summary
    )
}

/// Format a byte count for UI and CLI text.
pub fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
