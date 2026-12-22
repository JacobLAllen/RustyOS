# rustyos-sys

Minimal Linux syscall wrappers for RustyOS PID 1. This is a marked
hardware/OS FFI boundary that allows `unsafe` (along with `framebuffer` and
`rustyos-linux-input`); every unsafe block has a `// SAFETY:` comment.

It wraps `mount(2)`, `sethostname(2)`, `finit_module(2)`, and `sync(2)` for
use by `rustyos-init`, plus the desktop-session sandbox helpers
`harden_session()` and `probe_seccomp_denied()` (ADR 0009).
`harden_session()` sets `PR_SET_NO_NEW_PRIVS`, applies a Landlock filesystem
policy (read-only root; read/write `/dev`, `/home/rusty`, and `/tmp`), and
installs a seccomp-bpf denylist with an x86-64 architecture check, `ENOSYS`
for `clone3`, and denial of namespace flags on `clone`. `harden_app()` adds
the built-in app profiles, and `harden_installed_app()` adds the installed-app
sandbox: read-only app root and system tools, writable only the app's
`files/` folder, private temp folder, optional Wine prefix, and read-only
approved home files, plus a seccomp filter that denies signal syscalls
(including same-process signals) and metadata syscalls for every installed
app. Native apps also deny all sockets; Wine and other adapters allow only
AF_UNIX sockets. The helper probes `kill`/`tgkill`,
`fchmodat`/`fchmodat2`/`utimensat`, `/dev/zero`, and a home-root write under
the live filter. Wine also gets
directory-only access to `/tmp` (for its
hard-coded `/tmp/.wine-<uid>` base), read-only names in that base, and
read/write access only to its own `server-<dev>-<ino>` directory. On
Landlock ABI 9+ the installed-app layer also handles `RESOLVE_UNIX` and grants
it only on writable app paths, denying pathname Unix socket connections to
broker sockets or other apps' Wine server directories. On non-Linux hosts the functions return
`io::ErrorKind::Unsupported` (or do nothing for `sync`) so host builds and
tests work without Linux. Host tests cover interior-NUL rejection, Landlock
masks across ABI 1–6, the built-in and installed-app rule sets, the seccomp
filter program shapes (including Wine/adapters' AF_UNIX domain checks and
signal/metadata deny pairs), and the non-Linux stubs.

Owner: RustyOS platform team.
