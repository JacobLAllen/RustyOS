# ADR 0009 — Session Landlock/seccomp Sandbox, Reset Backup, Timer Workaround Removal

- Status: Accepted
- Date: 2026-12-18
- Owner: RustyOS platform team
- Supersedes in part: ADR 0002 (kernel command line), ADR 0008 (session
  privilege layer, reset flow)
- Superseded in part by: ADR 0010 (restore command for reset backups; backup
  format and reset flow unchanged)

## Context

After ADR 0008 the default desktop ran as a non-root uid/gid 1000 session
process, but the open list still had limits that could be reduced on the
available Windows TCG verification host:

- The session had no kernel-enforced sandbox: no Landlock policy and no
  seccomp filter. It shared uid/gid 1000, `/home/rusty`, and broad
  `root:rusty` 0660 device access with Terminal commands.
- `rustyos.reset=1` deleted `/home/rusty` contents without a backup.
- The kernel command line still carried `no_timer_check` because an earlier
  run panicked with `IO-APIC + timer doesn't work!` under QEMU TCG.

The 5 s boot target, Wayland/GPU stack, installer, ext4/journaling/fsck,
encryption, login manager, display/input broker, real hardware, and remote CI
remain outside what this host can deliver.

## Decision

1. **Kernel-enforced session sandbox.** `rustyos-sys` adds
   `harden_session()`:
   - Set `PR_SET_NO_NEW_PRIVS` before enforcing policy.
   - Query the Landlock ABI, create a ruleset handling filesystem access
     bits through ABI 5 (including `REFER`, `TRUNCATE`, and `IOCTL_DEV` when
     supported), and add path rules: read/execute on `/`; read/write/ioctl on
     `/dev`; read/write/execute plus create, remove, rename, and truncate
     operations on `/home/rusty` and `/tmp`. Creating device nodes and
     writing anywhere else are denied by Landlock.
   - Install a seccomp-bpf filter with an x86-64 architecture check, an
     `EPERM` denylist for privileged and dangerous syscalls (mount family,
     module load/unload, reboot/kexec, ptrace/process-vm, keyring, bpf,
     perf, userfaultfd, io_uring, new mount API, `mount_setattr`,
     hostname/time changes, namespaces), `ENOSYS` for `clone3` so
     libc falls back to `clone`, and an `EPERM` for namespace flags passed to
     `clone`. Normal shell, file, thread, and device operations stay
     allowed.
   - The session fails closed: if hardening fails or either probe does not
     confirm the policy, it logs `RUSTYOS_SANDBOX_FAILED` and exits with
     session code `14`; PID 1 powers off instead of starting an unsandboxed
     desktop. On success the session logs
     `RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi=<n>
     no_new_privs=1 seccomp_mode=2 landlock_probe=blocked
     seccomp_probe=blocked`. Probes are a write open of `/proc/self/comm`
     (allowed by DAC for the owning user, denied by Landlock's read-only
     root rule) and `unshare(0)` (normally succeeds, denied by the seccomp
     filter).
2. **Back up `/home/rusty` before reset.** `rustyos.reset=1` first copies the
   tree to `/home/.rustyos-backups/reset-<uptime_ms>` (with a numeric suffix
   if that path exists), syncs the filesystem, and logs
   `RUSTYOS_HOME_BACKUP path=... files=<n> bytes=<n> uptime_ms=<ms>`. It then
   removes `/home/rusty` contents and logs
   `RUSTYOS_HOME_RESET removed=<n> backup=<path|none> path=/home/rusty
   uptime_ms=<ms>`. If the backup fails (including a read error or an
   unsupported entry type), the reset is skipped, the files stay in place,
   and it logs `removed=0 backup=skipped`. The backup directory sits beside
   `/home/rusty` on the same `/home` mount; the session Landlock rule can read
   it but cannot write, rename, or delete it.
3. **Remove the `no_timer_check` workaround.** Remove `no_timer_check` from
   `boot/limine/limine.conf`, the boot-mode script base command line, the
   builder test, and the builder README. The pinned kernel booted without the
   option in all five boot-mode cases (DRM/disk, fbdev/RAM, reset, legacy
   superfloppy, `desktop=off`), both smoke-test boots (desktop and
   persistence reboot, QMP-driven), and repeated quick runs with default,
   `loglevel=7`, and `apic=debug` command lines. No timer panic appeared.
   The earlier panic could not be reproduced and its root cause is not
   isolated; if it returns on another host, re-add the option and reopen
   B-002.
4. **Verification.** `tests/qemu-boot-modes.mjs` asserts the full sandbox
   log and both blocked probes in all self-test modes, requires the backup
   and reset paths to match in the reset mode, and confirms the compatibility
   root shell has no sandbox. `tests/qemu-smoke.mjs` asserts the sandbox log,
   types `echo x > /proc/self/comm` in Terminal and requires exit code 1, and
   keeps the existing non-root persistence and shutdown checks. Unit tests
   cover Landlock masks for ABI 1–6, the seccomp filter shape, and backup
   copy, empty home, suffix collision, and failure-skip behavior.

## Alternatives

- **Per-app sandbox or display/input broker:** stronger isolation, but apps
  run in one in-process shell and a broker would need a protocol and
  descriptor-passing design. Landlock + seccomp on the whole session is a
  smaller, verifiable kernel boundary now; per-app isolation remains open.
- **Allowlist seccomp filter:** stricter, but BusyBox ash, file utilities,
  and Rust runtime syscalls would need a large audited list. A denylist plus
  Landlock keeps the desktop working while blocking privileged and dangerous
  interfaces; the remaining surface is documented.
- **Back up reset data to the host or a second partition:** a second
  partition or archive format needs disk-layout and extraction work. Copying
  to `/home/.rustyos-backups` on the existing FAT16 volume is simple and
  tested; it does not protect against disk loss or corruption.
- **Keep `no_timer_check` permanently:** safe but hides a stale workaround.
  Removing it and recording the verification lets the default command line
  stand on its own on this setup while noting the root cause is unknown.

## Consequences

- The non-root session now runs with Landlock ABI 11 and seccomp filter mode
  2, `NoNewPrivs=1`, and both policy probes blocked. Terminal commands still
  run as `rusty` and can write `/home/rusty` and `/tmp`, but cannot write
  `/proc/self/comm` (verified as exit code 1 in the smoke test) or create
  device nodes. The desktop session refuses to start if the sandbox fails.
- Reset is no longer silent data loss: a successful reset logs a backup path
  and copied file/byte counts, and a failed backup leaves `/home/rusty`
  untouched. At adoption there was no restore command or UI; ADR 0010 adds
  the `rustyos-restore` command while restore UI remains open. Backup
  encryption and off-disk copy also remain open, and reset still deletes
  `/home/rusty` after the copy.
- The default kernel command line is
  `console=ttyS0 quiet loglevel=3 rdinit=/init`. No timer workaround is
  present in the shipped config or tests.
- Remaining open limits stay explicit: no login manager, lock screen,
  display/input broker, mount namespace, or per-app sandbox; device access
  is still coarse `root:rusty` 0660; `/home/.rustyos-backups` is on the same
  unencrypted, unjournaled FAT16 disk; no ext4, installer, fsck repair,
  encryption/key management, recovery UI, custom kernel, Wayland, GPU
  shaders, real-hardware test, packages/Wine, or remote CI run. The 5 s boot
  target remains unmet on the TCG host (12,307 ms desktop-ready; pre-init
  6,478 ms).

## Update (2026-12-18, B-002)

The intermittent `IO-APIC + timer doesn't work!` panic was later reproduced
and isolated: under QEMU TCG a host stall lets the host-rate guest TSC jump
past Linux's 40,000,000-cycle (13.3 ms at 3 GHz) timer-check window. The
default command line still has no `no_timer_check`; the TCG test scripts and
VM launcher now pass `-cpu qemu64,-tsc`, which uses the kernel's CPU-delay
check and HPET clocksource. Direct TCG launches without that option, KVM, and
real hardware remain untested. See B-002 in `docs/blockers.md`.
