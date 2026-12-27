# rustyos-init

RustyOS PID 1 supervisor and desktop-session runner. It forbids unsafe code;
hardware and kernel access goes through the `rustyos-sys`, `framebuffer`,
and `rustyos-linux-input` FFI crates, while policy and state stay in safe
Rust.

The static musl binary has three main modes in one executable (plus the
guest `restore` and `install` commands and the per-app `--app-sandbox`
helpers described below):

- **PID 1 supervisor (root):** mounts, modules, `/home`, splash, device
  grants, broker/session spawn and wait, and final sync/poweroff/reboot.
- **Display/input broker (`--broker <width> <height> <drm|fbdev>`, uid 1001
  gid 1000):** applies Landlock + seccomp, opens the framebuffer and input
  devices, serves checksummed frames from `/run/rustyos/frame.bin` over
  `/run/rustyos/display.sock`, and forwards evdev input over
  `/run/rustyos/input.sock` to the session.
- **Desktop session (`--session <width> <height> <desktop|test|restore|crash|timeout> [lock|unlock]`,
  uid/gid 1000):** applies the Landlock + seccomp sandbox, starts the lock
  screen for normal desktop boots unless `unlock` is passed, connects to the
  broker after the handoff, builds `Desktop`, runs the event loop (or
  self-test / restore self-test), and exits with a status code that carries a
  confirmed action (`10` PowerOff, `11` Reboot, `12` no display, `13` failed
  self-test, `14` sandbox failure).

Supervisor flow:

1. Parse `rustyos.*` kernel options (`desktop`, `test`, `splash_ms`,
   `poweroff_on_shell_exit`, `persistence`, `display`, `reset`, `install`,
   `recovery`, `lock`) and `debug`. Mount `proc`, `sysfs`, `devtmpfs`,
   `devpts`, and tmpfs `/tmp` (mode 1777) with direct `mount(2)` calls and set
   the hostname with `sethostname(2)`.
2. Load the GPU module closure with `finit_module(2)` in `modules.dep` order
   (BusyBox `modprobe` fallback), then open the framebuffer backend (DRM/KMS
   by default; `rustyos.display=fbdev` forces `/dev/fb0`).
3. Render the RustyOS splash; while it is visible load the persistence and
   input module closures directly with `finit_module(2)`.
4. Prepare `/home`: with `rustyos.install=1`, format `/dev/vda1` as ext4
   (writing a fresh MBR partition table if needed) via `mke2fs`; detect ext4
   by superblock and run `e2fsck -p` (with `-y` fallback) before mounting ext4
   with Unix permissions; otherwise mount `/dev/vda1` (MBR-partitioned FAT16
   `rustyos-data.img`, uid/gid 1000, umask 022, utf8) when present and
   persistence is not disabled; fall back to legacy `/dev/vda` superfloppy
   images; otherwise mount tmpfs. Seed `/home/.rustyos-auth` (0644; root-owned
   on ext4/tmpfs, uid 1000 on vfat) for the lock screen. If ext4 `e2fsck`
   fails, skip the read-write mount, log `RUSTYOS_HOME_EXT4_SKIPPED`, and use
   RAM `/home`. If `rustyos.reset=1`, first copy
   `/home/rusty` to `/home/.rustyos-backups/reset-<uptime_ms>`, sync the
   filesystem, and log `RUSTYOS_HOME_BACKUP path=... files=<n> bytes=<n>`; if
   the copy fails (including a read error), skip the reset, keep the files,
   and log `RUSTYOS_HOME_RESET removed=0 backup=skipped`. Otherwise remove
   `/home/rusty` contents and log `RUSTYOS_HOME_RESET removed=<n>
   backup=<path|none>`. Seed missing welcome files/settings and set tmpfs
   ownership to `1000:1000`.
5. Make `/dev/dri/card0`, `/dev/dri/renderD128`, `/dev/fb0`, and
   `/dev/input/event*` group-accessible (`root:rusty`, mode `0660`) for the
   broker, create `/run/rustyos` (`0770`, `root:rusty`), then spawn
   `/init --session ...` with `uid(1000)`/`gid(1000)` and log
   `RUSTYOS_SESSION_SPAWN user=rusty uid=1000`.
6. Wait for the session to build `Desktop` and write
   `/tmp/rustyos-session.ready`, keep the splash visible for the remaining
   `rustyos.splash_ms` hold (default 800 ms), drop the supervisor
   framebuffer, spawn `/init --broker ...` as uid 1001 gid 1000, wait for
   `/run/rustyos/broker.ready` (`RUSTYOS_BROKER_READY`), and write
   `/tmp/rustyos-session.go` so the session connects to the broker and starts
   the desktop loop. The splash stays scanned out until the broker presents
   the first frame.
7. Wait for the session: exit code 10 syncs and powers off, 11 syncs and
   reboots, 12 (no display) falls back to the compatibility shell, 13
   (failed self-test) powers off after logging failure, and 14 (sandbox
   failure) powers off so the desktop never runs unsandboxed. A crash,
   timeout, or exit without a power action starts the compatibility shell (or
   the shell self-test in test mode) instead of powering off silently. The
   supervisor
   logs `RUSTYOS_SESSION_EXIT`, `RUSTYOS_BROKER_REAPED`,
   `RUSTYOS_SHUTDOWN_REQUESTED`, and `RUSTYOS_TEST_DONE` only after a
   completed self-test (with `ok=true/false`) or shell test.

Session flow (`src/lib.rs` `run_session`, `src/input.rs`):

- Log `RUSTYOS_SESSION_START user=rusty uid=<effective uid>` and reject any
  effective UID other than 1000 (exit 14, so PID 1 powers off). Then call
  `rustyos_sys::harden_session()`: set `PR_SET_NO_NEW_PRIVS`, apply the
  Landlock filesystem policy (read/execute `/`, read/write `/run/rustyos` and
  `/dev/null`, read/write/execute `/home/rusty` and `/tmp`; no broad `/dev`
  rule), install the seccomp-bpf denylist, and probe both policies. Log
  `RUSTYOS_SANDBOX applied=landlock+seccomp landlock_abi=<n> no_new_privs=1
  seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked`; exit 14 on
  failure. Construct `Desktop`, write `/tmp/rustyos-session.ready`, wait for
  `/tmp/rustyos-session.go`, connect to the uid 1001 broker's display and
  input sockets (`DisplayClient`/`InputClient`; logs `RUSTYOS_DISPLAY_CLIENT
  broker=connected backend=... sync=... devices=<n>`), and log
  `RUSTYOS_DESKTOP_READY`. The session has no broad `/dev` Landlock rule; it
  allows only `/dev/null` and `/run/rustyos` besides home, `/tmp`, and
  read-only root.
- Block in `recv_timeout` until input, an animation frame (16 ms), a running
  Clock tick (250 ms from `Desktop::next_tick_ms()`), or the next minute
  boundary; call `Desktop::tick_live()` after input and on timeouts, and
  render and present only when dirty. Confirmed Restart/Shut Down from the
  desktop dialog become session exit codes 11/10; the supervisor calls
  `sync(2)` through `rustyos-sys` and then BusyBox `reboot -f` /
  `poweroff -f`.
- `rustyos.test=1` runs the 15-check `Desktop::run_self_test()`, logs
  `RUSTYOS_SELFTEST_*` and `RUSTYOS_TEST_DONE`, then exits for poweroff.

Modes:

- Default: interactive desktop session as non-root `rusty`, starting on the
  lock screen (`rustyos.lock=0` skips it for debug/automated boots). Password
  is read from `/home/.rustyos-auth` (fresh password `rusty`).
- `rustyos.install=1`: format `/dev/vda1` as ext4 with pinned `mke2fs` when
  the partition has no ext4 superblock, run `e2fsck`, and mount ext4; an
  existing ext4 partition is kept and logged `status=existing`. Same for
  `rustyos.backup_install=1` on `/dev/vdb1`. `rustyos-install [block-device]`
  (also `/bin/rustyos-install`) is the root recovery-shell command.
- `rustyos.recovery=1`: load persistence modules, prepare/fsck `/home`,
  log `RUSTYOS_RECOVERY_READY mode=rescue`, and start the root BusyBox shell
  without graphics. The normal lock screen and session sandbox are not started.
- `rustyos.desktop=off`: skip graphics and start a root BusyBox rescue shell
  with `busybox setsid busybox cttyhack busybox sh -i` (no tty warning,
  working job control) and the direct `sh -i` spawn fallback. With
  `rustyos.poweroff_on_shell_exit=1`, exiting the shell powers the VM off.
- `rustyos.test=1`: run the 15-check self-test (adds Reset Appearance),
  return pass/fail through session code 10/13, and power off. A failed run
  logs `RUSTYOS_SELFTEST_FAILED` and `RUSTYOS_TEST_DONE ... ok=false`; a
  crash/timeout falls back to the shell self-test.
- `rustyos.persistence=off`: force a RAM-only `/home` even if a data disk is
  attached.
- `rustyos.display=fbdev`: force the `/dev/fb0` display fallback.
- `rustyos.test=restore`: run the restore-command self-test in the
  sandboxed session then power off. It runs `/bin/rustyos-restore list` and
  `latest` as uid 1000, checks that a sentinel file is gone, `README.txt` is
  restored, no `/tmp/rustyos-restore-*` staging directories remain, and a
  backup still exists, then logs `RUSTYOS_RESTORE_SELFTEST ok=true` (or
  `ok=false` / `RUSTYOS_RESTORE_SELFTEST_FAILED`) and exits for poweroff. On
  ext4, the uid 1000 self-test session seeds a hidden 0600 fixture and a later
  root-run reset copies it to the backup; the restore then requires
  `RUSTYOS_RESTORE_PRIVATE_SELFTEST path=... mode=0600 uid=1000 content=ok`
  (backup tree chowned to uid/gid 1000) before it logs `ok=true`.
- `rustyos.test=restore-offdisk`: same restore self-test but runs
  `/bin/rustyos-restore --offdisk list` and `--offdisk latest` as uid 1000,
  requires the backup under `/mnt/backup/rustyos-backups`, and logs
  `RUSTYOS_RESTORE_SELFTEST_START mode=offdisk`. On ext4 it requires the same
  restored 0600 private fixture check, covering the off-disk mirror chown.
- Broker mode: `/init --broker <width> <height> <drm|fbdev> [disconnect|present-fail|present-fail-after-first]`
  runs as uid
  1001 gid 1000, applies Landlock (`/dev` and `/run/rustyos`) + seccomp, probes
  `/proc/self/comm`, `unshare(0)`, and a home write blocked, opens the
  framebuffer and input devices, binds `/run/rustyos/display.sock` and
  `input.sock` (peer uid 1000 via `SO_PEERCRED`), creates `frame.bin`, and
  writes `broker.ready`. On `FRAME <checksum> <w> <h>` it reads `frame.bin`,
  verifies checksum/geometry, blits, and flushes (DRM page flip or fallback);
  it forwards serialized input events. PID 1 spawns it after releasing the
  framebuffer and writes session handoff only after `broker.ready` exists.
  The optional test failure argument is passed only by `rustyos.test=broker-disconnect`
  (exit after frame 1 ACK), `rustyos.test=present-fail` (reject every
  presented frame), and `rustyos.test=present-fail-after-first` or
  `rustyos.test=present-fail-after-first-clock` (accept frame 1, then reject
  later frames). All make the session exit with no-display code 12.
- App-sandbox helpers: `/init --app-sandbox <profile> <command...>` supports
  `terminal`, `files`, `notes`, `settings`, `reminders`, `calculator`, and
  `gallery`. Requires uid 1000, applies an additive Landlock layer over the
  session policy (raw `/dev` denied, `/dev/null` kept), probes `/dev/zero`
  blocked and a write outside the profile, writes
  `/tmp/rustyos-app-sandbox.status`, and execs the command. Terminal writes
  home and `/tmp` and reads both backup roots; Files writes only
  `/home/rusty`; Notes writes `Documents`/`Projects`; Settings and Reminders
  write `.config/rustyos`; Calculator/Gallery are read-only. Native ops
  `--list`, `--read`, `--mkdir`, `--write` let the shell pass file work to the
  helper. `rustyos.test=1` runs all seven profiles and logs
  `RUSTYOS_APP_SANDBOX_SELFTEST ok=true profiles=7` before the 15 desktop
  checks.
- `rustyos.test=crash`: the sandboxed session signals display handoff, logs
  `RUSTYOS_SESSION_CRASH_TEST`, and exits with code 1 without a power action.
  PID 1 logs the fallback warning, runs the shell self-test, and powers off.
- `rustyos.test=timeout`: the sandboxed session logs
  `RUSTYOS_SESSION_TIMEOUT_TEST` and never signals display handoff. PID 1
  times out after 30 s, kills the session, runs the shell self-test, and
  powers off.
- `rustyos.test=broker-disconnect`: the broker exits after acknowledging
  frame 1; the session logs `WARN: broker input channel closed; exiting
  session`, exits with code 12, and PID 1 falls back to the shell self-test
  and powers off.
- `rustyos.test=present-fail`: the broker rejects every presented frame
  with an error, so frame 1 fails; the session logs `WARN: initial desktop
  present failed`, exits with code 12, and PID 1 falls back to the shell
  self-test and powers off.
- `rustyos.test=present-fail-after-first`: the broker accepts frame 1 and
  rejects every later frame. The VM test moves the pointer after
  `RUSTYOS_DESKTOP_READY`; the resulting input-triggered present logs
  `WARN: present failed`, exits with code 12, and PID 1 falls back to the
  shell self-test and powers off.
- `rustyos.test=present-fail-after-first-clock`: the same broker behavior as
  `present-fail-after-first`, but the VM test sends no input. After
  `RUSTYOS_DESKTOP_READY` the session waits for the minute rollover; the
  clock-triggered present logs `WARN: clock present failed`, exits with code
  12, and PID 1 falls back to the shell self-test and powers off.
- `rustyos.reset=1`: copy `/home/rusty` to
  `/home/.rustyos-backups/reset-<uptime_ms>` on the prepared `/home`, sync,
  then remove its contents before seeding defaults. If the backup fails
  (including a read error), the reset is skipped and files stay in place. The
  backup shares the disk with `/home/rusty` unless an off-disk backup disk is
  mounted; run `rustyos-restore` to restore one. With
  `rustyos.backup_install=1`, a blank `/dev/vdb` is formatted ext4, checked,
  and mounted at `/mnt/backup`; reset/pre-upgrade backups are mirrored to
  `/mnt/backup/rustyos-backups` and pruned to `rustyos.backup_keep` (1..=100,
  default 3). `rustyos.restore=<latest|reset-<ms>>` (or `offdisk:...`)
  restores before seeding; `/home/rusty/.rustyos-schema` records `version=2`,
  and a missing marker with existing home content creates a pre-upgrade
  backup (`RUSTYOS_HOME_UPGRADE`; reset/restore/fresh boots skip it).

Guest restore command:

- `/bin/rustyos-restore` is a symlink to `../init`; `rustyos-init restore`
  accepts the same arguments. With no argument or `latest`, restore the most
  recently modified valid backup in `/home/.rustyos-backups`; `list` prints
  `reset-<ms> files=<n> bytes=<n> path=<path>` lines; `reset-<ms>` or a full
  path inside `/home/.rustyos-backups` selects one backup. `--offdisk` uses
  `/mnt/backup/rustyos-backups`; `prune [n]` removes the oldest valid backups
  beyond `n` (default 3), and `delete reset-<ms>` removes one; prune/delete
  need root because the session keeps both backup roots read-only. Boot
  option `rustyos.restore=` uses the same selection, trying local then
  off-disk unless `local:`/`offdisk:` is given. `--help` prints usage. Only
  names matching `reset-<digits>` or `reset-<digits>-<digits>` are accepted;
  traversal, symlinks, non-directories, missing/empty backups, and a missing
  `/home/rusty` fail before home is changed. The command refuses to run
  outside RustyOS (`/etc/rustyos-release` absent). Run it in Terminal during a
  normal desktop boot; `rustyos.desktop=off` skips persistence modules and
  does not mount `/home`.
- Restore stages the backup in a private `0700` `/tmp/rustyos-restore-<pid>-stage`
  directory, copies current home to a matching `-rollback` directory, removes
  home contents, copies the staged tree in, and restores the rollback copy if
  a remove/copy fails. Both temporary directories are removed and success is
  synced. Success prints a summary and logs `RUSTYOS_HOME_RESTORE
  backup=<path> path=/home/rusty files=<n> bytes=<n> removed=<n>
  uptime_ms=<ms>`; failure logs `RUSTYOS_HOME_RESTORE_FAILED error="..."` and
  exits nonzero. Because it reads the backup and writes only `/home/rusty`
  and `/tmp`, it works in the uid 1000 sandboxed session without changing
  Landlock; both backup roots remain read-only to the session. On Unix,
  backup trees are chowned to uid/gid 1000 so restore can read private files
  (for example mode `0600`) that root copied from an ext4 home; ownership
  does not make the roots writable under Landlock. Restore
  replaces home contents (not a merge). Settings has a **Restore Latest
  Backup** button that runs `rustyos-restore latest` then `--offdisk latest`
  and logs `RUSTYOS_RESTORE_UI`; it was not clicked in QEMU. There is no merge
  restore or migration engine.

Owner: RustyOS platform team.
