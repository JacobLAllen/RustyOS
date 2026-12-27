//! Minimal Linux syscall wrappers for RustyOS PID 1.
//!
//! This is a marked hardware/OS FFI boundary: `mount(2)`, `sethostname(2)`,
//! and `finit_module(2)` are called here. Every unsafe block has a `// SAFETY:`
//! comment. All other crates keep `#![forbid(unsafe_code)]`.
//!
//! Owner: RustyOS platform team.

#![allow(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(any(target_os = "linux", test))]
use std::ffi::CString;
use std::io;
use std::path::Path;

#[cfg(any(target_os = "linux", test))]
fn c_string(label: &str, value: &str) -> io::Result<CString> {
    CString::new(value).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} contains an interior NUL byte"),
        )
    })
}

/// Send SIGKILL to the process group `pgid` (a child started in its own
/// process group). Returns true when the signal was sent.
#[cfg(target_os = "linux")]
pub fn kill_process_group(pgid: i32) -> bool {
    if pgid <= 0 {
        return false;
    }
    // SAFETY: kill(2) has no memory effects; a negative pid targets the
    // process group with that id.
    unsafe { libc::kill(-pgid, libc::SIGKILL) == 0 }
}

/// Non-Linux stub: process-group signals are only used inside the Linux guest.
#[cfg(not(target_os = "linux"))]
pub fn kill_process_group(_pgid: i32) -> bool {
    false
}

/// Return true when the process group `pgid` still has a member.
#[cfg(target_os = "linux")]
pub fn process_group_alive(pgid: i32) -> bool {
    if pgid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only probes the process group; it touches no memory.
    let rc = unsafe { libc::kill(-pgid, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(target_os = "linux"))]
pub fn process_group_alive(_pgid: i32) -> bool {
    false
}

/// Return true when process `pid` exists.
#[cfg(target_os = "linux")]
pub fn process_is_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only probes the process; it touches no memory.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(target_os = "linux"))]
pub fn process_is_alive(_pid: i32) -> bool {
    false
}

/// Mount `source` on `target` with filesystem type `fstype`.
///
/// `data` is the optional comma-separated mount option string.
#[cfg(target_os = "linux")]
pub fn mount(
    source: &str,
    target: &str,
    fstype: &str,
    flags: u64,
    data: Option<&str>,
) -> io::Result<()> {
    let c_source = c_string("mount source", source)?;
    let c_target = c_string("mount target", target)?;
    let c_fstype = c_string("mount fstype", fstype)?;
    let c_data = match data {
        Some(value) => Some(c_string("mount data", value)?),
        None => None,
    };
    let data_ptr = c_data
        .as_ref()
        .map_or(std::ptr::null(), |value| value.as_ptr().cast());
    // SAFETY: all three C strings and the optional data string are valid,
    // NUL-terminated, and live for the duration of the call. The kernel copies
    // the strings and does not keep the pointers after mount(2) returns.
    let rc = unsafe {
        libc::mount(
            c_source.as_ptr(),
            c_target.as_ptr(),
            c_fstype.as_ptr(),
            flags as libc::c_ulong,
            data_ptr,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Non-Linux stub: mounting is only available in the Linux VM.
#[cfg(not(target_os = "linux"))]
pub fn mount(
    _source: &str,
    _target: &str,
    _fstype: &str,
    _flags: u64,
    _data: Option<&str>,
) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "mount is only available on Linux",
    ))
}

/// Set the kernel host name.
#[cfg(target_os = "linux")]
pub fn sethostname(name: &str) -> io::Result<()> {
    let c_name = c_string("hostname", name)?;
    // SAFETY: c_name is a valid C string that lives through the call; the
    // length covers exactly the bytes before the trailing NUL.
    let rc = unsafe { libc::sethostname(c_name.as_ptr(), name.len()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Non-Linux stub: sethostname is only available on Linux.
#[cfg(not(target_os = "linux"))]
pub fn sethostname(_name: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "sethostname is only available on Linux",
    ))
}

/// Load one kernel module file with `finit_module(2)`.
///
/// Parameters are passed as an empty string for normal modules.
#[cfg(target_os = "linux")]
pub fn load_module(path: &Path, parameters: &str) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;

    let file = std::fs::File::open(path)?;
    let c_params = c_string("module parameters", parameters)?;
    // SAFETY: `file` owns a valid open read-only descriptor for the duration
    // of the call, and `c_params` is a valid NUL-terminated string. The kernel
    // reads the module image from the descriptor and copies the parameters
    // string; it does not retain either pointer after the syscall returns.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_finit_module,
            file.as_raw_fd(),
            c_params.as_ptr(),
            0 as libc::c_int,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Non-Linux stub: module loading is only available on Linux.
#[cfg(not(target_os = "linux"))]
pub fn load_module(_path: &Path, _parameters: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "module loading is only available on Linux",
    ))
}

/// Flush dirty file data to storage (Linux `sync(2)`).
#[cfg(target_os = "linux")]
pub fn sync_filesystems() {
    // SAFETY: sync(2) takes no pointers and has no memory-safety preconditions.
    unsafe {
        libc::sync();
    }
}

/// Re-read the partition table of a block device (Linux `BLKRRPART`).
#[cfg(target_os = "linux")]
pub fn reread_partition_table(path: &str) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;

    let file = std::fs::File::open(path)?;
    // SAFETY: `file` owns a valid open block-device descriptor. BLKRRPART
    // takes no pointer argument and only asks the kernel to re-read the
    // partition table from that device; the fd stays open for the call.
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), BLKRRPART as _, 0 as libc::c_int) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Non-Linux stub: partition table re-read is Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn reread_partition_table(_path: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "reread_partition_table is only available on Linux",
    ))
}

/// Non-Linux stub: no filesystem sync is needed on the host.
#[cfg(not(target_os = "linux"))]
pub fn sync_filesystems() {}

#[cfg(target_os = "linux")]
const BLKRRPART: libc::c_ulong = 0x125F;

/// Result of applying the desktop-session sandbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SandboxStatus {
    /// Landlock ABI version reported by the running kernel.
    pub landlock_abi: u32,
}

/// Per-app filesystem and syscall policy for an installed App Installer app.
#[derive(Clone, Copy, Debug)]
pub struct InstalledAppSandbox<'a> {
    /// Read-only app root (manifest and payload tree).
    pub app_dir: &'a str,
    /// Writable payload folder inside the app root.
    pub files_dir: &'a str,
    /// Private writable temp directory for this app.
    pub tmp_dir: &'a str,
    /// Wine prefix for Windows apps (writable when present).
    pub wine_prefix: Option<&'a str>,
    /// Shared Wine server base (`/tmp/.wine-1000`): directory-only access,
    /// created by the helper so Wine's hard-coded base path is usable.
    pub wine_runtime_base: Option<&'a str>,
    /// Per-prefix Wine server directory (`server-<dev>-<ino>`) under the base:
    /// read/write for sockets and locks, without access to other prefixes.
    pub wine_runtime_dir: Option<&'a str>,
    /// User-approved home files (read-only).
    pub approved_reads: &'a [String],
    /// Allow AF_UNIX sockets (Wine), deny other socket domains.
    pub allow_unix_sockets: bool,
}

/// Apply the desktop-session sandbox before the session opens devices or
/// builds the desktop: `PR_SET_NO_NEW_PRIVS`, a Landlock filesystem policy,
/// and a seccomp-bpf denylist.
///
/// The policy only grants read/execute access to the root filesystem,
/// read/write/ioctl access to `/dev` (device nodes stay protected by their
/// ownership and mode), and read/write access to `/home/rusty` and `/tmp`.
/// The seccomp filter rejects privileged and dangerous syscalls with `EPERM`
/// (and returns `ENOSYS` for `clone3` so libc falls back to `clone`).
#[cfg(target_os = "linux")]
pub fn harden_session() -> io::Result<SandboxStatus> {
    // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1) takes scalar arguments and has no
    // pointer preconditions. It must be set before Landlock and seccomp.
    let rc = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let landlock_abi = apply_landlock()?;
    install_session_seccomp()?;
    Ok(SandboxStatus { landlock_abi })
}

/// Non-Linux stub: the desktop session sandbox is Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn harden_session() -> io::Result<SandboxStatus> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "session sandbox is only available on Linux",
    ))
}

/// Apply an additional, stricter Landlock layer for a Terminal app profile.
/// The session seccomp filter is inherited; this layer denies raw display and
/// input device access while keeping the shell, home, `/tmp`, and restore
/// backups readable. Call after `harden_session`.
#[cfg(target_os = "linux")]
pub fn harden_terminal_app() -> io::Result<SandboxStatus> {
    // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1) takes scalar arguments and has no
    // pointer preconditions. It is already set by the session; setting it
    // again is harmless and keeps the helper safe if invoked alone.
    let rc = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let abi = landlock_abi()?;
    // Optional rules (for example `/home/.rustyos-backups` before the first
    // reset backup exists) are omitted when their path is absent. Required
    // session paths are always present; only Terminal's extra read rule is
    // optional.
    let rules = landlock_terminal_rules(abi)
        .into_iter()
        .filter(|(path, _)| std::path::Path::new(path).exists())
        .collect();
    apply_landlock_rules(abi, rules)?;
    Ok(SandboxStatus { landlock_abi: abi })
}

/// Non-Linux stub: the app sandbox is Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn harden_terminal_app() -> io::Result<SandboxStatus> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "app sandbox is only available on Linux",
    ))
}

/// Apply and self-check the display/input broker sandbox. The broker is the
/// only process that keeps access to `/dev`; it runs as uid 1001 and talks to
/// the desktop over `/run/rustyos` sockets and a shared frame file.
#[cfg(target_os = "linux")]
pub fn harden_broker() -> io::Result<SandboxStatus> {
    // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1) takes scalar arguments and has no
    // pointer preconditions. It must be set before Landlock and seccomp.
    let rc = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let abi = landlock_abi()?;
    let rules = landlock_broker_rules(abi)
        .into_iter()
        .filter(|(path, _)| std::path::Path::new(path).exists())
        .collect();
    apply_landlock_rules(abi, rules)?;
    install_session_seccomp()?;
    Ok(SandboxStatus { landlock_abi: abi })
}

/// Non-Linux stub: the broker sandbox is Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn harden_broker() -> io::Result<SandboxStatus> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "broker sandbox is only available on Linux",
    ))
}

/// Apply and self-check a named per-app Landlock profile on top of the
/// session policy. Supported profiles: `terminal`, `files`, `notes`,
/// `settings`, `reminders`, `calculator`, and `gallery`. Returns `None` for
/// an unknown profile.
#[cfg(target_os = "linux")]
pub fn harden_app(profile: &str) -> io::Result<Option<SandboxStatus>> {
    // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1) takes scalar arguments and has no
    // pointer preconditions. The session already set it; setting it again is
    // harmless and keeps the helper safe if invoked alone.
    let rc = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let abi = landlock_abi()?;
    let Some(rules) = landlock_app_rules(profile, abi) else {
        return Ok(None);
    };
    let rules = rules
        .into_iter()
        .filter(|(path, _)| std::path::Path::new(path).exists())
        .collect();
    apply_landlock_rules(abi, rules)?;
    Ok(Some(SandboxStatus { landlock_abi: abi }))
}

/// Non-Linux stub: the app sandbox is Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn harden_app(_profile: &str) -> io::Result<Option<SandboxStatus>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "app sandbox is only available on Linux",
    ))
}

/// Apply the per-app sandbox for an installed App Installer app: Landlock
/// access only to its own app folder, private temp folder, Wine prefix, and
/// user-approved home files, plus a narrower seccomp filter.
#[cfg(target_os = "linux")]
pub fn harden_installed_app(sandbox: &InstalledAppSandbox<'_>) -> io::Result<SandboxStatus> {
    // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1) takes scalar arguments and has no
    // pointer preconditions. It is already set by the session; setting it
    // again is harmless and keeps the helper safe if invoked alone.
    let rc = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let abi = landlock_abi()?;
    let rules = landlock_installed_app_rules(
        abi,
        sandbox.app_dir,
        sandbox.files_dir,
        sandbox.tmp_dir,
        sandbox.wine_prefix,
        sandbox.wine_runtime_base.zip(sandbox.wine_runtime_dir),
        sandbox.approved_reads,
    );
    apply_landlock_rules_owned(landlock_installed_handled_access(abi), rules)?;
    install_installed_app_seccomp(sandbox.allow_unix_sockets)?;
    Ok(SandboxStatus { landlock_abi: abi })
}

/// Non-Linux stub: installed-app isolation is Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn harden_installed_app(_sandbox: &InstalledAppSandbox<'_>) -> io::Result<SandboxStatus> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "installed-app sandbox is only available on Linux",
    ))
}

/// Effective UID of the peer connected over a Unix domain socket
/// (`SO_PEERCRED`). Returns a Linux `EPERM`/`ENOTSUP` error as `io::Error`.
#[cfg(target_os = "linux")]
pub fn unix_peer_uid(stream: &std::os::unix::net::UnixStream) -> io::Result<u32> {
    use std::os::unix::io::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` is a valid writable ucred and `len` points to its size;
    // getsockopt(SO_PEERCRED) writes at most that many bytes into `cred`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc == 0 {
        Ok(cred.uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Non-Linux stub: Unix peer credentials are Linux-only.
#[cfg(not(target_os = "linux"))]
pub fn unix_peer_uid(_stream: &std::ffi::c_void) -> io::Result<u32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "peer credentials are only available on Linux",
    ))
}

/// Probe that the seccomp filter blocks `unshare(0)`. Before the filter this
/// syscall succeeds; with the sandbox it returns `EPERM`.
#[cfg(target_os = "linux")]
pub fn probe_seccomp_denied() -> io::Result<()> {
    // SAFETY: unshare(0) takes a scalar flags value and no pointers. With
    // flags == 0 it has no side effects beyond the permission check.
    let rc = unsafe { libc::syscall(SYS_UNSHARE, 0) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Non-Linux stub: there is no seccomp filter on the host.
#[cfg(not(target_os = "linux"))]
pub fn probe_seccomp_denied() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "seccomp probe is only available on Linux",
    ))
}

#[cfg(target_os = "linux")]
fn expect_seccomp_eperm(result: libc::c_long, name: &str) -> io::Result<()> {
    if result == -1 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EPERM) {
            return Ok(());
        }
        return Err(io::Error::new(
            error.kind(),
            format!("{name} probe failed with {error}, expected EPERM"),
        ));
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{name} probe was allowed"),
    ))
}

/// Probe that the installed-app seccomp filter blocks `kill(self, 0)` and
/// `tgkill(self, tid, 0)` with `EPERM`. Signal 0 checks permission and sends
/// no signal, so the probe is harmless when a filter is missing.
#[cfg(target_os = "linux")]
pub fn probe_installed_app_signals_denied() -> io::Result<()> {
    let pid = libc::c_long::from(std::process::id());
    // SAFETY: gettid(2) takes no arguments and has no pointer preconditions.
    let tid = unsafe { libc::syscall(SYS_GETTID as libc::c_long) };
    if tid <= 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: kill(pid, 0) only performs a permission check and sends no signal.
    let kill_rc = unsafe { libc::syscall(SYS_KILL as libc::c_long, pid, 0 as libc::c_long) };
    expect_seccomp_eperm(kill_rc, "kill")?;
    // SAFETY: tgkill(pid, tid, 0) only checks permission; signal 0 sends no signal.
    let tgkill_rc =
        unsafe { libc::syscall(SYS_TGKILL as libc::c_long, pid, tid, 0 as libc::c_long) };
    expect_seccomp_eperm(tgkill_rc, "tgkill")?;
    Ok(())
}

/// Non-Linux stub: there is no seccomp filter on the host.
#[cfg(not(target_os = "linux"))]
pub fn probe_installed_app_signals_denied() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "seccomp signal probe is only available on Linux",
    ))
}

/// Probe that the installed-app seccomp filter blocks `fchmodat`,
/// `fchmodat2`, and `utimensat` on an existing writable file with `EPERM`.
#[cfg(target_os = "linux")]
pub fn probe_installed_app_metadata_denied(path: &str) -> io::Result<()> {
    const AT_FDCWD: libc::c_long = -100;
    let c_path = c_string("probe path", path)?;
    // SAFETY: c_path is a valid NUL-terminated path; fchmodat reads it during
    // the call and has no other pointer preconditions.
    let chmod_rc = unsafe {
        libc::syscall(
            SYS_FCHMODAT as libc::c_long,
            AT_FDCWD,
            c_path.as_ptr(),
            0o600 as libc::c_long,
            0 as libc::c_long,
        )
    };
    expect_seccomp_eperm(chmod_rc, "fchmodat")?;
    // SAFETY: same arguments as fchmodat; fchmodat2 takes a flags word.
    let chmod2_rc = unsafe {
        libc::syscall(
            SYS_FCHMODAT2 as libc::c_long,
            AT_FDCWD,
            c_path.as_ptr(),
            0o600 as libc::c_long,
            0 as libc::c_long,
        )
    };
    expect_seccomp_eperm(chmod2_rc, "fchmodat2")?;
    let times = std::ptr::null::<libc::timespec>();
    // SAFETY: c_path is a valid NUL-terminated path and a null times pointer
    // asks utimensat to use the current time; both are valid for the call.
    let utime_rc = unsafe {
        libc::syscall(
            SYS_UTIMENSAT as libc::c_long,
            AT_FDCWD,
            c_path.as_ptr(),
            times,
            0 as libc::c_long,
        )
    };
    expect_seccomp_eperm(utime_rc, "utimensat")?;
    Ok(())
}

/// Non-Linux stub: there is no seccomp filter on the host.
#[cfg(not(target_os = "linux"))]
pub fn probe_installed_app_metadata_denied(_path: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "seccomp metadata probe is only available on Linux",
    ))
}

#[cfg(target_os = "linux")]
const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;
#[cfg(target_os = "linux")]
const PR_SET_SECCOMP: libc::c_int = 22;
#[cfg(target_os = "linux")]
const SECCOMP_MODE_FILTER: libc::c_ulong = 2;
#[cfg(target_os = "linux")]
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
#[cfg(target_os = "linux")]
const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
#[cfg(target_os = "linux")]
const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
#[cfg(target_os = "linux")]
const SYS_UNSHARE: libc::c_long = 272;
#[cfg(target_os = "linux")]
const LANDLOCK_CREATE_RULESET_VERSION: libc::c_long = 1 << 0;
#[cfg(target_os = "linux")]
const LANDLOCK_RULE_PATH_BENEATH: libc::c_long = 1;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_HANDLED_ABI1: u64 = (1 << 13) - 1;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_REFER: u64 = 1 << 13;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_TRUNCATE: u64 = 1 << 14;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_IOCTL_DEV: u64 = 1 << 15;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_RESOLVE_UNIX: u64 = 1 << 16;

// Shared Landlock/seccomp helpers are also compiled for host unit tests.
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
#[cfg(any(target_os = "linux", test))]
const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;

/// Landlock filesystem access bits handled for the given ABI version. Bits
/// the running kernel does not know are left unhandled by Landlock.
#[cfg(any(target_os = "linux", test))]
fn landlock_handled_access(abi: u32) -> u64 {
    let mut handled = LANDLOCK_HANDLED_ABI1;
    if abi >= 2 {
        handled |= LANDLOCK_ACCESS_FS_REFER;
    }
    if abi >= 3 {
        handled |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    if abi >= 5 {
        handled |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
    }
    handled
}

/// Full read/write filesystem rights used for the user home and `/tmp` rules.
#[cfg(any(target_os = "linux", test))]
fn landlock_writable_access(abi: u32) -> u64 {
    let handled = landlock_handled_access(abi);
    let mut writable = LANDLOCK_ACCESS_FS_EXECUTE
        | LANDLOCK_ACCESS_FS_READ_FILE
        | LANDLOCK_ACCESS_FS_READ_DIR
        | LANDLOCK_ACCESS_FS_WRITE_FILE
        | LANDLOCK_ACCESS_FS_REMOVE_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_FILE
        | LANDLOCK_ACCESS_FS_MAKE_DIR
        | LANDLOCK_ACCESS_FS_MAKE_REG
        | LANDLOCK_ACCESS_FS_MAKE_SOCK
        | LANDLOCK_ACCESS_FS_MAKE_FIFO
        | LANDLOCK_ACCESS_FS_MAKE_SYM;
    if handled & LANDLOCK_ACCESS_FS_REFER != 0 {
        writable |= LANDLOCK_ACCESS_FS_REFER;
    }
    if handled & LANDLOCK_ACCESS_FS_TRUNCATE != 0 {
        writable |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    writable
}

/// Handled rights for the installed-app layer. On ABI 9+ this includes
/// pathname Unix socket lookup (`RESOLVE_UNIX`), so a Wine app cannot connect
/// to sockets created outside its own layer (the broker or another app's
/// Wine server) unless the path is in one of its own writable rules.
#[cfg(any(target_os = "linux", test))]
fn landlock_installed_handled_access(abi: u32) -> u64 {
    let mut handled = landlock_handled_access(abi);
    if abi >= 9 {
        handled |= LANDLOCK_ACCESS_FS_RESOLVE_UNIX;
    }
    handled
}

/// Writable rights for installed-app rules, including Unix socket lookup when
/// the kernel handles it so own services (wineserver) stay reachable.
#[cfg(any(target_os = "linux", test))]
fn landlock_installed_writable_access(abi: u32) -> u64 {
    let mut writable = landlock_writable_access(abi);
    if abi >= 9 {
        writable |= LANDLOCK_ACCESS_FS_RESOLVE_UNIX;
    }
    writable
}

/// Landlock path rules for the desktop session: read-only root, read/write
/// user home and `/tmp`, and read/write access to the broker channel
/// directory `/run/rustyos`. The session has no `/dev` grant; only the broker
/// process keeps display and input device access. Creating device nodes and
/// writing anywhere else remain denied by Landlock.
#[cfg(any(target_os = "linux", test))]
fn landlock_rules(abi: u32) -> Vec<(&'static str, u64)> {
    let read_only =
        LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let writable = landlock_writable_access(abi);
    let channel =
        LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR | LANDLOCK_ACCESS_FS_WRITE_FILE;
    vec![
        ("/", read_only),
        // The session has no broad /dev grant, but /dev/null stays usable for
        // shell redirection and for stacking the per-app profiles.
        (
            "/dev/null",
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
        ("/home/rusty", writable),
        ("/tmp", writable),
        ("/run/rustyos", channel),
    ]
}

/// Landlock path rules for the display/input broker. It keeps the device
/// access removed from the session and can write only its channel directory.
#[cfg(any(target_os = "linux", test))]
fn landlock_broker_rules(abi: u32) -> Vec<(&'static str, u64)> {
    let handled = landlock_handled_access(abi);
    let read_only =
        LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let mut device =
        LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR | LANDLOCK_ACCESS_FS_WRITE_FILE;
    if handled & LANDLOCK_ACCESS_FS_IOCTL_DEV != 0 {
        device |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
    }
    let mut channel = LANDLOCK_ACCESS_FS_READ_FILE
        | LANDLOCK_ACCESS_FS_READ_DIR
        | LANDLOCK_ACCESS_FS_WRITE_FILE
        | LANDLOCK_ACCESS_FS_REMOVE_FILE
        | LANDLOCK_ACCESS_FS_MAKE_REG
        | LANDLOCK_ACCESS_FS_MAKE_SOCK;
    if handled & LANDLOCK_ACCESS_FS_TRUNCATE != 0 {
        channel |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    vec![
        ("/", read_only),
        ("/dev", device),
        ("/run/rustyos", channel),
    ]
}

/// Stricter Landlock rules for the Terminal and Compat app profiles:
/// executable files under `/` may run, `/init` is readable and executable
/// for the `rustyos-restore`/`rustyos-install`/`rustyos-run` aliases, and only
/// the listed directories are readable. Raw `/dev` nodes other than `/dev/null` are not
/// accessible. Local and off-disk reset backups are readable so
/// `rustyos-restore` continues to work inside Terminal.
#[cfg(any(target_os = "linux", test))]
fn landlock_terminal_rules(abi: u32) -> Vec<(&'static str, u64)> {
    let read_only =
        LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let read_dir = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let writable = landlock_writable_access(abi);
    vec![
        ("/", LANDLOCK_ACCESS_FS_EXECUTE),
        // `/bin/rustyos-restore` and `/bin/rustyos-install` are symlinks to
        // `/init`; grant the init binary directly so restore/install tools run
        // inside Terminal while other root-level files stay non-executable.
        (
            "/init",
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE,
        ),
        ("/bin", read_only),
        ("/sbin", read_only),
        ("/usr", read_only),
        ("/lib", read_only),
        ("/etc", read_dir),
        ("/proc", read_dir),
        ("/sys", read_dir),
        ("/home/rusty", writable),
        ("/tmp", writable),
        ("/home/.rustyos-backups", read_dir),
        ("/mnt/backup/rustyos-backups", read_dir),
        (
            "/dev/null",
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
    ]
}

#[cfg(any(target_os = "linux", test))]
fn app_read_only_tools() -> u64 {
    LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR
}

/// Profile rules for the Files app helper: read-only root for navigation,
/// create/read/write only under `/home/rusty`, and `/dev/null` only.
#[cfg(any(target_os = "linux", test))]
fn landlock_files_rules(abi: u32) -> Vec<(&'static str, u64)> {
    let read_dir = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let writable = landlock_writable_access(abi);
    vec![
        // The root itself is listable for navigation, but files are readable
        // only under the explicit trees below; `/dev/zero` and other raw
        // device nodes stay unreachable.
        ("/", LANDLOCK_ACCESS_FS_READ_DIR),
        (
            "/init",
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE,
        ),
        ("/bin", app_read_only_tools()),
        ("/sbin", app_read_only_tools()),
        ("/usr", app_read_only_tools()),
        ("/lib", app_read_only_tools()),
        ("/etc", read_dir),
        ("/proc", read_dir),
        ("/sys", read_dir),
        ("/home/rusty", writable),
        (
            "/dev/null",
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
    ]
}

/// Profile rules for the Notes app helper: tools and `/home/rusty` are
/// readable, but writes go only to Documents and Projects.
#[cfg(any(target_os = "linux", test))]
fn landlock_notes_rules(abi: u32) -> Vec<(&'static str, u64)> {
    let read_dir = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let writable = landlock_writable_access(abi);
    vec![
        ("/", LANDLOCK_ACCESS_FS_EXECUTE),
        (
            "/init",
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE,
        ),
        ("/bin", app_read_only_tools()),
        ("/sbin", app_read_only_tools()),
        ("/usr", app_read_only_tools()),
        ("/lib", app_read_only_tools()),
        ("/etc", read_dir),
        ("/proc", read_dir),
        ("/sys", read_dir),
        ("/home/rusty", read_dir),
        ("/home/rusty/Documents", writable),
        ("/home/rusty/Projects", writable),
        (
            "/dev/null",
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
    ]
}

/// Profile rules for the Settings app helper: only the RustyOS config
/// directory is writable.
#[cfg(any(target_os = "linux", test))]
fn landlock_settings_rules(abi: u32) -> Vec<(&'static str, u64)> {
    let read_dir = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let writable = landlock_writable_access(abi);
    vec![
        ("/", LANDLOCK_ACCESS_FS_EXECUTE),
        (
            "/init",
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE,
        ),
        ("/bin", app_read_only_tools()),
        ("/sbin", app_read_only_tools()),
        ("/usr", app_read_only_tools()),
        ("/lib", app_read_only_tools()),
        ("/etc", read_dir),
        ("/proc", read_dir),
        ("/sys", read_dir),
        ("/home/rusty", read_dir),
        ("/home/rusty/.config/rustyos", writable),
        (
            "/dev/null",
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
    ]
}

/// Profile rules for Reminders: only the RustyOS config directory is writable,
/// matching Settings.
#[cfg(any(target_os = "linux", test))]
fn landlock_reminders_rules(abi: u32) -> Vec<(&'static str, u64)> {
    landlock_settings_rules(abi)
}

/// Profile rules for Calculator and Gallery: read-only tools, no writable
/// user paths except `/dev/null`.
#[cfg(any(target_os = "linux", test))]
fn landlock_readonly_app_rules(_abi: u32) -> Vec<(&'static str, u64)> {
    let read_dir = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    vec![
        ("/", LANDLOCK_ACCESS_FS_EXECUTE),
        (
            "/init",
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE,
        ),
        ("/bin", app_read_only_tools()),
        ("/sbin", app_read_only_tools()),
        ("/usr", app_read_only_tools()),
        ("/lib", app_read_only_tools()),
        ("/etc", read_dir),
        ("/proc", read_dir),
        ("/sys", read_dir),
        (
            "/dev/null",
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
    ]
}

/// Landlock rules for an installed app: read-only system tools and app root,
/// writable only the app's own `files` folder, private temp folder, and Wine
/// prefix, plus read-only access to user-approved home files. Wine also gets
/// directory-only access to its server base and read/write to its own server
/// directory, with `/tmp` limited to directory creation for the base path.
/// On ABI 9+ the layer also handles `RESOLVE_UNIX` (only writable app paths
/// grant it), so pathname Unix socket connections to broker sockets or other
/// apps' Wine server directories are denied. The user's home root, other apps,
/// other `/tmp` files, and raw device nodes get no rule.
#[cfg(any(target_os = "linux", test))]
fn landlock_installed_app_rules(
    abi: u32,
    app_dir: &str,
    files_dir: &str,
    tmp_dir: &str,
    wine_prefix: Option<&str>,
    wine_runtime: Option<(&str, &str)>,
    approved_reads: &[String],
) -> Vec<(String, u64)> {
    let read_dir = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let read_only =
        LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
    let writable = landlock_installed_writable_access(abi);
    let mut rules = vec![
        ("/".to_string(), LANDLOCK_ACCESS_FS_EXECUTE),
        ("/bin".to_string(), app_read_only_tools()),
        ("/sbin".to_string(), app_read_only_tools()),
        ("/usr".to_string(), app_read_only_tools()),
        ("/lib".to_string(), app_read_only_tools()),
        ("/etc".to_string(), read_dir),
        ("/proc".to_string(), read_dir),
        ("/sys".to_string(), read_dir),
        (
            "/dev/null".to_string(),
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE,
        ),
        // The app manifest and payload tree are read-only; only `files/`
        // below the app root is writable.
        (app_dir.to_string(), read_only),
        (files_dir.to_string(), writable),
        (tmp_dir.to_string(), writable),
    ];
    if let Some(prefix) = wine_prefix {
        rules.push((prefix.to_string(), writable));
    }
    if let Some((base, runtime)) = wine_runtime {
        // Wine's wineserver calls mkdir on its hard-coded `/tmp/.wine-<uid>`
        // base even when the helper already created it. Directory creation is
        // the only right granted on `/tmp`; base names are readable, and only
        // this prefix's own server directory is writable.
        rules.push(("/tmp".to_string(), LANDLOCK_ACCESS_FS_MAKE_DIR));
        rules.push((
            base.to_string(),
            LANDLOCK_ACCESS_FS_READ_DIR | LANDLOCK_ACCESS_FS_MAKE_DIR,
        ));
        rules.push((runtime.to_string(), writable));
    }
    for path in approved_reads {
        rules.push((path.clone(), LANDLOCK_ACCESS_FS_READ_FILE));
    }
    rules
}

/// Resolve a per-app Landlock profile name to its rules.
#[cfg(any(target_os = "linux", test))]
pub fn landlock_app_rules(profile: &str, abi: u32) -> Option<Vec<(&'static str, u64)>> {
    match profile {
        // Installed apps launched by App Installer or `rustyos-run` use the
        // same strict profile as Terminal (home execute/write, /tmp, no raw
        // device nodes).
        "compat" => Some(landlock_terminal_rules(abi)),
        "terminal" => Some(landlock_terminal_rules(abi)),
        "files" => Some(landlock_files_rules(abi)),
        "notes" => Some(landlock_notes_rules(abi)),
        "settings" => Some(landlock_settings_rules(abi)),
        "reminders" => Some(landlock_reminders_rules(abi)),
        "calculator" | "gallery" => Some(landlock_readonly_app_rules(abi)),
        _ => None,
    }
}

/// One classic BPF instruction for the seccomp filter (`struct sock_filter`).
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct BpfInstruction {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

#[cfg(any(target_os = "linux", test))]
const BPF_LD_W_ABS: u16 = 0x20;
#[cfg(any(target_os = "linux", test))]
const BPF_JMP_JEQ_K: u16 = 0x15;
#[cfg(any(target_os = "linux", test))]
const BPF_ALU_AND_K: u16 = 0x54;
#[cfg(any(target_os = "linux", test))]
const BPF_RET_K: u16 = 0x06;
#[cfg(any(target_os = "linux", test))]
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
#[cfg(any(target_os = "linux", test))]
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
#[cfg(any(target_os = "linux", test))]
const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
#[cfg(any(target_os = "linux", test))]
const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
#[cfg(any(target_os = "linux", test))]
const SYSCALL_EPERM: u32 = 1;
#[cfg(any(target_os = "linux", test))]
const SYSCALL_ENOSYS: u32 = 38;
#[cfg(any(target_os = "linux", test))]
const SYS_CLONE: u32 = 56;
#[cfg(any(target_os = "linux", test))]
const SYS_CLONE3: u32 = 435;
/// `CLONE_NEW*` namespace flags that the session may not pass to `clone`.
#[cfg(any(target_os = "linux", test))]
const CLONE_NAMESPACE_FLAGS: u32 = 0x7E02_0000;

/// Syscalls refused by the session seccomp filter (x86-64 syscall numbers).
/// The filter is a denylist so normal BusyBox shell commands and Rust thread
/// creation keep working; Landlock restricts filesystem access separately.
#[cfg(any(target_os = "linux", test))]
const SESSION_DENIED_SYSCALLS: &[u32] = &[
    101, // ptrace
    103, // syslog
    135, // personality
    154, // modify_ldt
    155, // pivot_root
    159, // adjtimex
    161, // chroot
    163, // acct
    164, // settimeofday
    165, // mount
    166, // umount2
    167, // swapon
    168, // swapoff
    169, // reboot
    170, // sethostname
    171, // setdomainname
    172, // iopl
    173, // ioperm
    174, // create_module
    175, // init_module
    176, // delete_module
    177, // get_kernel_syms
    178, // query_module
    179, // quotactl
    180, // nfsservctl
    212, // lookup_dcookie
    227, // clock_settime
    246, // kexec_load
    248, // add_key
    249, // request_key
    250, // keyctl
    272, // unshare
    298, // perf_event_open
    300, // fanotify_init
    301, // fanotify_mark
    304, // open_by_handle_at
    305, // clock_adjtime
    308, // setns
    310, // process_vm_readv
    311, // process_vm_writev
    312, // kcmp
    313, // finit_module
    320, // kexec_file_load
    321, // bpf
    323, // userfaultfd
    425, // io_uring_setup
    426, // io_uring_enter
    427, // io_uring_register
    428, // open_tree
    429, // move_mount
    430, // fsopen
    431, // fsconfig
    432, // fsmount
    433, // fspick
    438, // pidfd_getfd
    442, // mount_setattr
    443, // quotactl_fd
    447, // memfd_secret
];

#[cfg(any(target_os = "linux", test))]
fn bpf_stmt(code: u16, k: u32) -> BpfInstruction {
    BpfInstruction {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

#[cfg(any(target_os = "linux", test))]
fn bpf_jump(code: u16, k: u32, jt: u8, jf: u8) -> BpfInstruction {
    BpfInstruction { code, jt, jf, k }
}

/// Build the seccomp-bpf program: check the architecture, return `EPERM` for
/// denied syscalls, return `ENOSYS` for `clone3`, reject namespace flags on
/// `clone`, and allow everything else.
#[cfg(any(target_os = "linux", test))]
fn session_seccomp_filter() -> Vec<BpfInstruction> {
    // struct seccomp_data { int nr; __u32 arch; ... }: arch is at offset 4.
    let mut filter = vec![
        bpf_stmt(BPF_LD_W_ABS, 4),
        bpf_jump(BPF_JMP_JEQ_K, AUDIT_ARCH_X86_64, 1, 0),
        bpf_stmt(BPF_RET_K, SECCOMP_RET_KILL_PROCESS),
        bpf_stmt(BPF_LD_W_ABS, 0),
    ];
    for &nr in SESSION_DENIED_SYSCALLS {
        filter.push(bpf_jump(BPF_JMP_JEQ_K, nr, 0, 1));
        filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM));
    }
    // clone3 takes a pointer to clone_args, which seccomp cannot inspect.
    // Refuse it with ENOSYS so libc falls back to clone, whose flags are
    // checked below.
    filter.push(bpf_jump(BPF_JMP_JEQ_K, SYS_CLONE3, 0, 1));
    filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_ENOSYS));
    // clone(flags, ...): args[0] is at offset 16; reject namespace flags.
    filter.push(bpf_jump(BPF_JMP_JEQ_K, SYS_CLONE, 0, 4));
    filter.push(bpf_stmt(BPF_LD_W_ABS, 16));
    filter.push(bpf_stmt(BPF_ALU_AND_K, CLONE_NAMESPACE_FLAGS));
    filter.push(bpf_jump(BPF_JMP_JEQ_K, 0, 1, 0));
    filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM));
    filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    filter
}

#[cfg(target_os = "linux")]
const SYS_GETTID: u32 = 186;
#[cfg(any(target_os = "linux", test))]
const SYS_KILL: u32 = 62;
#[cfg(any(target_os = "linux", test))]
const SYS_TGKILL: u32 = 234;
#[cfg(any(target_os = "linux", test))]
const SYS_FCHMODAT: u32 = 268;
#[cfg(any(target_os = "linux", test))]
const SYS_UTIMENSAT: u32 = 280;
#[cfg(any(target_os = "linux", test))]
const SYS_FCHMODAT2: u32 = 452;

/// Socket syscalls blocked for native installed apps. Wine and other
/// runtime adapters use the AF_UNIX domain checks instead so wineserver can
/// work, but inherit the signal and metadata denials below.
#[cfg(any(target_os = "linux", test))]
const INSTALLED_APP_SOCKET_SYSCALLS: &[u32] = &[
    41,  // socket
    42,  // connect
    43,  // accept
    44,  // sendto
    45,  // recvfrom
    46,  // sendmsg
    47,  // recvmsg
    48,  // shutdown
    49,  // bind
    50,  // listen
    51,  // getsockname
    52,  // getpeername
    53,  // socketpair
    54,  // setsockopt
    55,  // getsockopt
    288, // accept4
    299, // recvmmsg
    307, // sendmmsg
];

/// Signal syscalls blocked for every installed app, including same-process
/// signals. The helper probes `kill` and `tgkill` after applying the filter.
#[cfg(any(target_os = "linux", test))]
const INSTALLED_APP_SIGNAL_SYSCALLS: &[u32] = &[
    SYS_KILL,   // kill
    129,        // rt_sigqueueinfo
    200,        // tkill
    SYS_TGKILL, // tgkill
    297,        // rt_tgsigqueueinfo
    424,        // pidfd_send_signal
];

/// Metadata syscalls blocked for every installed app because Landlock does
/// not mediate permission, owner, time, or extended-attribute changes.
#[cfg(any(target_os = "linux", test))]
const INSTALLED_APP_METADATA_SYSCALLS: &[u32] = &[
    90,            // chmod
    91,            // fchmod
    92,            // chown
    93,            // fchown
    94,            // lchown
    132,           // utime
    188,           // setxattr
    189,           // lsetxattr
    190,           // fsetxattr
    197,           // removexattr
    198,           // lremovexattr
    199,           // fremovexattr
    235,           // utimes
    260,           // fchownat
    261,           // futimesat
    SYS_FCHMODAT,  // fchmodat
    SYS_UTIMENSAT, // utimensat
    SYS_FCHMODAT2, // fchmodat2
];

#[cfg(any(target_os = "linux", test))]
const SYS_SOCKET: u32 = 41;
#[cfg(any(target_os = "linux", test))]
const SYS_SOCKETPAIR: u32 = 53;
#[cfg(any(target_os = "linux", test))]
const AF_UNIX: u32 = 1;

/// Seccomp layer for an installed app. Native apps deny all sockets, signal
/// syscalls, and metadata syscalls. Wine-related backends allow only AF_UNIX
/// sockets for wineserver and deny other socket domains, signal syscalls, and
/// metadata syscalls.
#[cfg(any(target_os = "linux", test))]
fn installed_app_seccomp_filter(allow_unix_sockets: bool) -> Vec<BpfInstruction> {
    let mut filter = vec![
        bpf_stmt(BPF_LD_W_ABS, 4),
        bpf_jump(BPF_JMP_JEQ_K, AUDIT_ARCH_X86_64, 1, 0),
        bpf_stmt(BPF_RET_K, SECCOMP_RET_KILL_PROCESS),
        bpf_stmt(BPF_LD_W_ABS, 0),
    ];
    if allow_unix_sockets {
        for list in [
            INSTALLED_APP_SIGNAL_SYSCALLS,
            INSTALLED_APP_METADATA_SYSCALLS,
        ] {
            for &nr in list {
                filter.push(bpf_jump(BPF_JMP_JEQ_K, nr, 0, 1));
                filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM));
            }
        }
        for nr in [SYS_SOCKET, SYS_SOCKETPAIR] {
            filter.push(bpf_jump(BPF_JMP_JEQ_K, nr, 0, 3));
            filter.push(bpf_stmt(BPF_LD_W_ABS, 16));
            filter.push(bpf_jump(BPF_JMP_JEQ_K, AF_UNIX, 1, 0));
            filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM));
        }
    } else {
        for list in [
            INSTALLED_APP_SOCKET_SYSCALLS,
            INSTALLED_APP_SIGNAL_SYSCALLS,
            INSTALLED_APP_METADATA_SYSCALLS,
        ] {
            for &nr in list {
                filter.push(bpf_jump(BPF_JMP_JEQ_K, nr, 0, 1));
                filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM));
            }
        }
    }
    filter.push(bpf_stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    filter
}

#[cfg(target_os = "linux")]
#[repr(C)]
struct SockFprog {
    len: u16,
    filter: *const BpfInstruction,
}

#[cfg(target_os = "linux")]
fn landlock_add_path_rule(ruleset_fd: i32, path: &str, allowed_access: u64) -> io::Result<()> {
    let c_path = c_string("landlock path", path)?;
    // SAFETY: c_path is a valid NUL-terminated string; open(2) only reads it
    // during the call and returns an owned descriptor or -1.
    let path_fd = unsafe { libc::open(c_path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if path_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // struct landlock_path_beneath_attr is packed: __u64 allowed_access,
    // __s32 parent_fd (12 bytes). Build the bytes explicitly to avoid layout
    // assumptions.
    let mut attr = [0u8; 12];
    attr[0..8].copy_from_slice(&allowed_access.to_le_bytes());
    attr[8..12].copy_from_slice(&path_fd.to_le_bytes());
    // SAFETY: path_fd is an open O_PATH descriptor for the duration of the
    // call, and attr is a valid 12-byte packed landlock_path_beneath_attr.
    let rc = unsafe {
        libc::syscall(
            SYS_LANDLOCK_ADD_RULE,
            ruleset_fd,
            LANDLOCK_RULE_PATH_BENEATH,
            attr.as_ptr(),
            0 as libc::c_int,
        )
    };
    let result = if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    // SAFETY: path_fd was returned by open(2) above and is not used again.
    let _ = unsafe { libc::close(path_fd) };
    result
}

#[cfg(target_os = "linux")]
fn landlock_abi() -> io::Result<u32> {
    // SAFETY: a null attribute pointer with size 0 and VERSION flag asks the
    // kernel for the supported Landlock ABI; no memory is dereferenced.
    let abi_raw = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            0 as libc::c_long,
            0 as libc::c_long,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    if abi_raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let abi = u32::try_from(abi_raw)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid Landlock ABI"))?;
    if abi < 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Landlock ABI is zero",
        ));
    }
    Ok(abi)
}

#[cfg(target_os = "linux")]
fn apply_landlock_rules(abi: u32, rules: Vec<(&'static str, u64)>) -> io::Result<()> {
    apply_landlock_rules_owned(
        landlock_handled_access(abi),
        rules
            .into_iter()
            .map(|(path, access)| (path.to_string(), access))
            .collect(),
    )
}

#[cfg(target_os = "linux")]
fn apply_landlock_rules_owned(handled: u64, rules: Vec<(String, u64)>) -> io::Result<()> {
    let attr = handled.to_le_bytes();
    // SAFETY: attr is a valid 8-byte landlock_ruleset_attr containing only
    // handled_access_fs; the kernel copies it and returns a ruleset fd.
    let fd_raw = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            attr.as_ptr(),
            attr.len() as libc::c_long,
            0 as libc::c_long,
        )
    };
    if fd_raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let ruleset_fd = i32::try_from(fd_raw)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid Landlock ruleset fd"))?;

    let mut rules_result = Ok(());
    for (path, allowed) in rules {
        if let Err(error) = landlock_add_path_rule(ruleset_fd, &path, allowed) {
            rules_result = Err(error);
            break;
        }
    }
    if rules_result.is_ok() {
        // SAFETY: ruleset_fd is an open Landlock ruleset with our rules, and
        // PR_SET_NO_NEW_PRIVS is already set, so restrict_self may enforce it.
        let rc =
            unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0 as libc::c_long) };
        if rc < 0 {
            rules_result = Err(io::Error::last_os_error());
        }
    }
    // SAFETY: ruleset_fd was returned by landlock_create_ruleset(2) above and
    // is not used after this close.
    let _ = unsafe { libc::close(ruleset_fd) };
    rules_result
}

#[cfg(target_os = "linux")]
fn apply_landlock() -> io::Result<u32> {
    let abi = landlock_abi()?;
    apply_landlock_rules(abi, landlock_rules(abi))?;
    Ok(abi)
}

#[cfg(target_os = "linux")]
fn install_seccomp_filter(filter: &[BpfInstruction]) -> io::Result<()> {
    let len = u16::try_from(filter.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "seccomp filter too large"))?;
    let prog = SockFprog {
        len,
        filter: filter.as_ptr(),
    };
    // SAFETY: prog points to a valid BPF instruction array that lives through
    // the prctl call; the kernel copies the filter and retains no pointer.
    let rc = unsafe {
        libc::prctl(
            PR_SET_SECCOMP,
            SECCOMP_MODE_FILTER,
            &prog as *const SockFprog as libc::c_ulong,
        )
    };
    if rc != 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn install_session_seccomp() -> io::Result<()> {
    install_seccomp_filter(&session_seccomp_filter())
}

#[cfg(target_os = "linux")]
fn install_installed_app_seccomp(allow_unix_sockets: bool) -> io::Result<()> {
    install_seccomp_filter(&installed_app_seccomp_filter(allow_unix_sockets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nul_bytes_are_rejected_before_the_syscall() {
        assert!(c_string("value", "has\0nul").is_err());
        assert!(c_string("value", "plain").is_ok());
    }

    #[test]
    fn landlock_handled_bits_follow_the_abi() {
        assert_eq!(landlock_handled_access(1), 0x1fff);
        assert_eq!(landlock_handled_access(2), 0x3fff);
        assert_eq!(landlock_handled_access(3), 0x7fff);
        assert_eq!(landlock_handled_access(4), 0x7fff);
        assert_eq!(landlock_handled_access(5), 0xffff);
        assert_eq!(landlock_handled_access(6), 0xffff);
        assert_eq!(landlock_handled_access(11), 0xffff);
        assert_eq!(landlock_installed_handled_access(8), 0xffff);
        assert_eq!(
            landlock_installed_handled_access(9),
            0xffff | LANDLOCK_ACCESS_FS_RESOLVE_UNIX
        );
        assert_eq!(
            landlock_installed_writable_access(9) & LANDLOCK_ACCESS_FS_RESOLVE_UNIX,
            LANDLOCK_ACCESS_FS_RESOLVE_UNIX
        );
        assert_eq!(
            landlock_writable_access(9) & LANDLOCK_ACCESS_FS_RESOLVE_UNIX,
            0
        );
    }

    #[test]
    fn landlock_rules_keep_root_read_only_and_limit_writes() {
        let rules = landlock_rules(6);
        let rule = |path: &str| rules.iter().find(|(p, _)| *p == path).expect("rule").1;
        assert_eq!(
            rule("/"),
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR
        );
        assert_eq!(rule("/") & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        assert!(
            rules.iter().all(|(path, _)| *path != "/dev"),
            "session must not keep broad /dev access when the broker owns devices"
        );
        assert_eq!(
            rule("/dev/null"),
            LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE
        );
        for path in ["/home/rusty", "/tmp"] {
            let access = rule(path);
            assert_ne!(access & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
            assert_ne!(access & LANDLOCK_ACCESS_FS_TRUNCATE, 0);
            assert_ne!(access & LANDLOCK_ACCESS_FS_REFER, 0);
            assert_eq!(access & (1 << 6), 0, "device creation stays denied");
            assert_eq!(access & (1 << 11), 0, "block device creation stays denied");
        }
        let channel = rule("/run/rustyos");
        assert_ne!(channel & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        assert_eq!(channel & LANDLOCK_ACCESS_FS_MAKE_REG, 0);
        // Older ABIs do not know REFER/TRUNCATE/IOCTL_DEV; rules omit them.
        let old = landlock_rules(1);
        let root = old.iter().find(|(p, _)| *p == "/").expect("root").1;
        assert_eq!(root & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        let home = old
            .iter()
            .find(|(p, _)| *p == "/home/rusty")
            .expect("home")
            .1;
        assert_eq!(
            home & (LANDLOCK_ACCESS_FS_REFER | LANDLOCK_ACCESS_FS_TRUNCATE),
            0
        );
    }

    #[test]
    fn broker_rules_keep_device_access_and_channel_only() {
        let rules = landlock_broker_rules(6);
        let rule = |path: &str| rules.iter().find(|(p, _)| *p == path).expect("rule").1;
        assert_ne!(rule("/dev") & LANDLOCK_ACCESS_FS_IOCTL_DEV, 0);
        assert_ne!(rule("/dev") & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        assert_ne!(rule("/run/rustyos") & LANDLOCK_ACCESS_FS_MAKE_SOCK, 0);
        assert_eq!(
            rule("/"),
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR
        );
        assert!(rules.iter().all(|(path, _)| *path != "/home/rusty"));
    }

    #[test]
    fn terminal_app_rules_deny_raw_devices_but_keep_home_and_restore() {
        let rules = landlock_terminal_rules(6);
        let rule = |path: &str| rules.iter().find(|(p, _)| *p == path).map(|(_, a)| *a);
        assert!(
            rule("/dev").is_none(),
            "terminal must not get broad /dev access"
        );
        assert_eq!(
            rule("/dev/null"),
            Some(LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE)
        );
        assert_eq!(rule("/"), Some(LANDLOCK_ACCESS_FS_EXECUTE));
        assert_eq!(
            rule("/init"),
            Some(LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE)
        );
        let home = rule("/home/rusty").expect("home rule");
        assert_ne!(home & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        let backups = rule("/home/.rustyos-backups").expect("backup read rule");
        assert_ne!(backups & LANDLOCK_ACCESS_FS_READ_FILE, 0);
        assert_eq!(backups & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        let offdisk = rule("/mnt/backup/rustyos-backups").expect("offdisk read rule");
        assert_ne!(offdisk & LANDLOCK_ACCESS_FS_READ_FILE, 0);
        assert_eq!(offdisk & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
    }

    #[test]
    fn app_profiles_limit_writes_by_app() {
        let rule = |profile: &str, path: &str| {
            landlock_app_rules(profile, 6)
                .expect("profile")
                .into_iter()
                .find(|(p, _)| *p == path)
                .map(|(_, access)| access)
        };
        // Files can write home but not /tmp or devices, and root navigation
        // does not grant read access to raw device nodes such as /dev/zero.
        assert!(rule("files", "/home/rusty").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE != 0);
        assert!(rule("files", "/tmp").is_none());
        assert!(rule("files", "/dev").is_none());
        assert_eq!(rule("files", "/"), Some(LANDLOCK_ACCESS_FS_READ_DIR));
        for profile in ["notes", "settings", "reminders", "calculator", "gallery"] {
            assert_eq!(
                rule(profile, "/"),
                Some(LANDLOCK_ACCESS_FS_EXECUTE),
                "{profile} root rule must not grant read access to /dev/zero"
            );
        }
        assert_eq!(
            rule("files", "/dev/null"),
            Some(LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE)
        );
        // Notes can write Documents and Projects, not home root or /tmp.
        assert!(
            rule("notes", "/home/rusty/Documents").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE != 0
        );
        assert!(
            rule("notes", "/home/rusty/Projects").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE != 0
        );
        assert_eq!(
            rule("notes", "/home/rusty").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE,
            0
        );
        assert!(rule("notes", "/tmp").is_none());
        // Settings and Reminders write only their app files in the config
        // directory, never the home root.
        for profile in ["settings", "reminders"] {
            assert!(
                rule(profile, "/home/rusty/.config/rustyos").unwrap()
                    & LANDLOCK_ACCESS_FS_WRITE_FILE
                    != 0
            );
            assert_eq!(
                rule(profile, "/home/rusty").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE,
                0
            );
        }
        // Calculator and Gallery are read-only.
        for profile in ["calculator", "gallery"] {
            let rules = landlock_app_rules(profile, 6).expect("profile");
            assert!(rules
                .iter()
                .all(|(p, access)| *p == "/dev/null"
                    || (access & LANDLOCK_ACCESS_FS_WRITE_FILE) == 0));
        }
        // Compat (installed app launches) shares the Terminal rules.
        assert_eq!(rule("compat", "/"), Some(LANDLOCK_ACCESS_FS_EXECUTE));
        assert!(rule("compat", "/home/rusty").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE != 0);
        assert!(rule("compat", "/tmp").unwrap() & LANDLOCK_ACCESS_FS_WRITE_FILE != 0);
        assert!(rule("compat", "/dev").is_none());
        assert!(landlock_app_rules("unknown", 6).is_none());
    }

    #[test]
    fn seccomp_filter_checks_arch_and_denies_dangerous_syscalls() {
        let filter = session_seccomp_filter();
        assert_eq!(std::mem::size_of::<BpfInstruction>(), 8);
        assert!(filter.len() < u16::MAX as usize);
        assert_eq!(filter[0], bpf_stmt(BPF_LD_W_ABS, 4));
        assert_eq!(filter[1], bpf_jump(BPF_JMP_JEQ_K, AUDIT_ARCH_X86_64, 1, 0));
        assert_eq!(filter[2], bpf_stmt(BPF_RET_K, SECCOMP_RET_KILL_PROCESS));
        assert_eq!(filter[3], bpf_stmt(BPF_LD_W_ABS, 0));
        for nr in [101u32, 165, 169, 175, 272, 313, 321, 425, 442, 447] {
            assert!(SESSION_DENIED_SYSCALLS.contains(&nr));
            let pos = filter
                .windows(2)
                .position(|pair| {
                    pair[0] == bpf_jump(BPF_JMP_JEQ_K, nr, 0, 1)
                        && pair[1] == bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM)
                })
                .unwrap_or_else(|| panic!("missing deny pair for syscall {nr}"));
            assert!(pos > 3);
        }
        let tail = &filter[filter.len() - 8..];
        assert_eq!(tail[0], bpf_jump(BPF_JMP_JEQ_K, SYS_CLONE3, 0, 1));
        assert_eq!(
            tail[1],
            bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_ENOSYS)
        );
        assert_eq!(tail[2], bpf_jump(BPF_JMP_JEQ_K, SYS_CLONE, 0, 4));
        assert_eq!(tail[3], bpf_stmt(BPF_LD_W_ABS, 16));
        assert_eq!(tail[4], bpf_stmt(BPF_ALU_AND_K, CLONE_NAMESPACE_FLAGS));
        assert_eq!(tail[5], bpf_jump(BPF_JMP_JEQ_K, 0, 1, 0));
        assert_eq!(
            tail[6],
            bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM)
        );
        assert_eq!(tail[7], bpf_stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    }

    #[test]
    fn installed_app_rules_limit_home_to_app_and_approved_files() {
        let approved = vec!["/home/rusty/Documents/approved.txt".to_string()];
        let rules = landlock_installed_app_rules(
            6,
            "/home/rusty/Applications/demo",
            "/home/rusty/Applications/demo/files",
            "/tmp/rustyos-apps/demo",
            Some("/tmp/rustyos-wine/demo"),
            Some(("/tmp/.wine-1000", "/tmp/.wine-1000/server-1-2")),
            &approved,
        );
        let rule = |path: &str| {
            rules
                .iter()
                .find(|(candidate, _)| candidate == path)
                .map(|(_, access)| *access)
        };
        let app = rule("/home/rusty/Applications/demo").expect("app root rule");
        assert_ne!(app & LANDLOCK_ACCESS_FS_READ_FILE, 0);
        assert_ne!(app & LANDLOCK_ACCESS_FS_EXECUTE, 0);
        assert_eq!(app & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        for path in [
            "/home/rusty/Applications/demo/files",
            "/tmp/rustyos-apps/demo",
            "/tmp/rustyos-wine/demo",
            "/tmp/.wine-1000/server-1-2",
        ] {
            let access = rule(path).unwrap_or_else(|| panic!("missing {path}"));
            assert_ne!(access & LANDLOCK_ACCESS_FS_WRITE_FILE, 0, "{path}");
            assert_ne!(access & LANDLOCK_ACCESS_FS_TRUNCATE, 0, "{path}");
            assert_ne!(access & LANDLOCK_ACCESS_FS_REFER, 0, "{path}");
        }
        assert_eq!(rule("/tmp"), Some(LANDLOCK_ACCESS_FS_MAKE_DIR));
        assert_eq!(
            rule("/tmp/.wine-1000"),
            Some(LANDLOCK_ACCESS_FS_READ_DIR | LANDLOCK_ACCESS_FS_MAKE_DIR)
        );
        assert!(
            rule("/tmp/.wine-1000/server-other").is_none(),
            "another Wine app's server directory must have no rule"
        );
        assert_eq!(
            rule("/home/rusty/Documents/approved.txt"),
            Some(LANDLOCK_ACCESS_FS_READ_FILE)
        );
        for denied in [
            "/home/rusty",
            "/home",
            "/home/rusty/Documents",
            "/home/rusty/Applications",
            "/init",
            "/dev",
        ] {
            assert!(
                rule(denied).is_none(),
                "installed app must not get a rule for {denied}"
            );
        }
        assert_eq!(
            rule("/dev/null"),
            Some(LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_WRITE_FILE)
        );
        // Without a Wine prefix the app gets only its own temp folder.
        let native = landlock_installed_app_rules(
            6,
            "/home/rusty/Applications/demo",
            "/home/rusty/Applications/demo/files",
            "/tmp/rustyos-apps/demo",
            None,
            None,
            &[],
        );
        assert!(native.iter().all(|(path, _)| path != "/tmp"));
        assert!(native
            .iter()
            .all(|(path, _)| path != "/tmp/rustyos-wine/demo"));
        // On ABI 9+ the installed layer handles RESOLVE_UNIX: only writable
        // app paths grant Unix socket lookup, not /tmp or the Wine base.
        let abi9 = landlock_installed_app_rules(
            9,
            "/home/rusty/Applications/demo",
            "/home/rusty/Applications/demo/files",
            "/tmp/rustyos-apps/demo",
            Some("/tmp/rustyos-wine/demo"),
            Some(("/tmp/.wine-1000", "/tmp/.wine-1000/server-1-2")),
            &approved,
        );
        let rule9 = |path: &str| {
            abi9.iter()
                .find(|(candidate, _)| candidate == path)
                .map(|(_, access)| *access)
        };
        for path in [
            "/home/rusty/Applications/demo/files",
            "/tmp/rustyos-apps/demo",
            "/tmp/rustyos-wine/demo",
            "/tmp/.wine-1000/server-1-2",
        ] {
            let access = rule9(path).unwrap_or_else(|| panic!("missing {path}"));
            assert_ne!(access & LANDLOCK_ACCESS_FS_RESOLVE_UNIX, 0, "{path}");
        }
        for no_unix in [
            "/tmp",
            "/tmp/.wine-1000",
            "/home/rusty/Applications/demo",
            "/home/rusty/Documents/approved.txt",
        ] {
            let access = rule9(no_unix).unwrap_or_else(|| panic!("missing {no_unix}"));
            assert_eq!(access & LANDLOCK_ACCESS_FS_RESOLVE_UNIX, 0, "{no_unix}");
        }
        assert!(rule9("/run/rustyos").is_none());
    }

    #[test]
    fn installed_app_seccomp_filters_shape() {
        let native = installed_app_seccomp_filter(false);
        let native_denied = INSTALLED_APP_SOCKET_SYSCALLS.len()
            + INSTALLED_APP_SIGNAL_SYSCALLS.len()
            + INSTALLED_APP_METADATA_SYSCALLS.len();
        assert_eq!(
            native.len(),
            native_denied * 2 + 5,
            "header, deny pairs, and allow"
        );
        for nr in [41u32, 53, 62, 90, 234, 280, 452] {
            assert!(native.windows(2).any(|pair| {
                pair[0] == bpf_jump(BPF_JMP_JEQ_K, nr, 0, 1)
                    && pair[1] == bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM)
            }));
        }
        assert_eq!(native.last(), Some(&bpf_stmt(BPF_RET_K, SECCOMP_RET_ALLOW)));
        let wine = installed_app_seccomp_filter(true);
        let wine_denied =
            INSTALLED_APP_SIGNAL_SYSCALLS.len() + INSTALLED_APP_METADATA_SYSCALLS.len();
        assert_eq!(
            wine.len(),
            4 + 2 * 4 + wine_denied * 2 + 1,
            "header, two socket domain checks, deny pairs, and allow"
        );
        for nr in [
            62u32, 129, 200, 234, 297, 424, 90, 91, 92, 94, 132, 190, 235, 260, 268, 280, 452,
        ] {
            assert!(
                INSTALLED_APP_SIGNAL_SYSCALLS.contains(&nr)
                    || INSTALLED_APP_METADATA_SYSCALLS.contains(&nr),
                "{nr}"
            );
            assert!(
                wine.windows(2).any(|pair| {
                    pair[0] == bpf_jump(BPF_JMP_JEQ_K, nr, 0, 1)
                        && pair[1] == bpf_stmt(BPF_RET_K, SECCOMP_RET_ERRNO | SYSCALL_EPERM)
                }),
                "Wine filter is missing deny pair for {nr}"
            );
        }
        // Wine keeps AF_UNIX socket/socketpair: two domain checks, each loads
        // args[0] and allows only AF_UNIX.
        assert_eq!(
            wine.iter()
                .filter(|ins| **ins == bpf_jump(BPF_JMP_JEQ_K, AF_UNIX, 1, 0))
                .count(),
            2
        );
        assert_eq!(
            wine.iter()
                .filter(|ins| **ins == bpf_stmt(BPF_LD_W_ABS, 16))
                .count(),
            2
        );
        // Native socket syscalls are not denied individually in the Wine
        // filter; the socket/socketpair domain checks guard them.
        for nr in INSTALLED_APP_SOCKET_SYSCALLS {
            assert!(
                !wine
                    .windows(2)
                    .any(|pair| pair[0] == bpf_jump(BPF_JMP_JEQ_K, *nr, 0, 1)),
                "Wine filter must not blanket-deny socket syscall {nr}"
            );
        }
        assert!(wine.len() < native.len());
        assert_eq!(wine.last(), Some(&bpf_stmt(BPF_RET_K, SECCOMP_RET_ALLOW)));
    }

    fn run_installed_filter(filter: &[BpfInstruction], nr: u32, arch: u32, args: [u64; 2]) -> u32 {
        let mut pc = 0usize;
        let mut a = 0u32;
        while pc < filter.len() {
            let ins = filter[pc];
            match ins.code {
                BPF_LD_W_ABS => {
                    a = match ins.k {
                        0 => nr,
                        4 => arch,
                        16 => args[0] as u32,
                        24 => args[1] as u32,
                        other => panic!("unexpected load offset {other}"),
                    };
                    pc += 1;
                }
                BPF_JMP_JEQ_K => {
                    pc += 1 + if a == ins.k {
                        usize::from(ins.jt)
                    } else {
                        usize::from(ins.jf)
                    };
                }
                BPF_ALU_AND_K => {
                    a &= ins.k;
                    pc += 1;
                }
                BPF_RET_K => return ins.k,
                other => panic!("unexpected opcode {other:#x}"),
            }
        }
        panic!("seccomp filter fell off the end");
    }

    #[test]
    fn installed_app_seccomp_filters_execute_expected_policy() {
        let native = installed_app_seccomp_filter(false);
        let wine = installed_app_seccomp_filter(true);
        let allowed = SECCOMP_RET_ALLOW;
        let denied = SECCOMP_RET_ERRNO | SYSCALL_EPERM;
        let arch = AUDIT_ARCH_X86_64;
        for filter in [&native, &wine] {
            assert_eq!(run_installed_filter(filter, 39, arch, [0, 0]), allowed);
            assert_eq!(
                run_installed_filter(filter, 39, arch ^ 1, [0, 0]),
                SECCOMP_RET_KILL_PROCESS
            );
            for nr in INSTALLED_APP_SIGNAL_SYSCALLS
                .iter()
                .chain(INSTALLED_APP_METADATA_SYSCALLS.iter())
            {
                assert_eq!(
                    run_installed_filter(filter, *nr, arch, [0, 0]),
                    denied,
                    "syscall {nr} must be denied"
                );
            }
        }
        for nr in INSTALLED_APP_SOCKET_SYSCALLS {
            assert_eq!(
                run_installed_filter(&native, *nr, arch, [u64::from(AF_UNIX), 0]),
                denied,
                "native socket syscall {nr} must be denied"
            );
        }
        for nr in [SYS_SOCKET, SYS_SOCKETPAIR] {
            assert_eq!(
                run_installed_filter(&wine, nr, arch, [u64::from(AF_UNIX), 0]),
                allowed,
                "Wine AF_UNIX socket syscall {nr} must be allowed"
            );
            for domain in [2u64, 10, 16] {
                assert_eq!(
                    run_installed_filter(&wine, nr, arch, [domain, 0]),
                    denied,
                    "Wine domain {domain} socket syscall {nr} must be denied"
                );
            }
        }
        // Wine needs connect/bind/send on its AF_UNIX sockets; only socket
        // creation is domain-checked, while native denies every socket call.
        assert_eq!(run_installed_filter(&wine, 42, arch, [0, 0]), allowed);
        assert_eq!(run_installed_filter(&native, 42, arch, [0, 0]), denied);
        assert_eq!(run_installed_filter(&wine, 60, arch, [0, 0]), allowed);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn non_linux_stubs_report_unsupported() {
        assert_eq!(
            mount("proc", "/proc", "proc", 0, None)
                .expect_err("must fail")
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            sethostname("rustyos").expect_err("must fail").kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            load_module(Path::new("x.ko"), "")
                .expect_err("must fail")
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            reread_partition_table("/dev/vda")
                .expect_err("must fail")
                .kind(),
            io::ErrorKind::Unsupported
        );
        sync_filesystems();
        assert_eq!(
            harden_session().expect_err("must fail").kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            harden_terminal_app().expect_err("must fail").kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            harden_broker().expect_err("must fail").kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            harden_app("files").expect_err("must fail").kind(),
            io::ErrorKind::Unsupported
        );
        let approved = Vec::new();
        let installed = InstalledAppSandbox {
            app_dir: "/home/rusty/Applications/demo",
            files_dir: "/home/rusty/Applications/demo/files",
            tmp_dir: "/tmp/rustyos-apps/demo",
            wine_prefix: None,
            wine_runtime_base: None,
            wine_runtime_dir: None,
            approved_reads: &approved,
            allow_unix_sockets: false,
        };
        assert_eq!(
            harden_installed_app(&installed)
                .expect_err("must fail")
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            probe_seccomp_denied().expect_err("must fail").kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            probe_installed_app_signals_denied()
                .expect_err("must fail")
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            probe_installed_app_metadata_denied("/tmp/probe")
                .expect_err("must fail")
                .kind(),
            io::ErrorKind::Unsupported
        );
    }
}
