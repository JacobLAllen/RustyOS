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
for `clone3`, and denial of namespace flags on `clone`. On non-Linux hosts
the functions return `io::ErrorKind::Unsupported` (or do nothing for `sync`)
so host builds and tests work without Linux. Host tests cover interior-NUL
rejection, Landlock masks across ABI 1–6, the seccomp filter program shape,
and the non-Linux stubs.

Owner: RustyOS platform team.
