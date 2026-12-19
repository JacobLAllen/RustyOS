# ADR 0010 — Restore Command for Reset Backups

- Status: Accepted
- Date: 2026-12-18
- Owner: RustyOS platform team
- Supersedes in part: ADR 0009 (listed a restore command as open)

## Context

ADR 0009 makes `rustyos.reset=1` copy `/home/rusty` to
`/home/.rustyos-backups/reset-<uptime_ms>` before clearing it. A user could
recover that backup only by reading the FAT16 disk outside RustyOS. The
backup lives beside `/home/rusty` on the same `/home` mount; under the
session Landlock policy `/home/.rustyos-backups` is readable (read/execute on
`/`) but not writable, while `/home/rusty` and `/tmp` are writable. A restore
path should work from the desktop Terminal as `rusty` inside that sandbox,
without new privileges or write access to the backup directory. The
`rustyos.desktop=off` rescue shell skips persistence modules and does not
mount `/home`, so restore is a normal desktop-boot feature.

## Decision

1. **Command surface.** Install `/bin/rustyos-restore` as a symlink to
   `../init`, and accept the same arguments through `rustyos-init restore`.
   - No argument or `latest`: restore the newest valid reset backup, ordered
     by backup directory modification time with the name as tie-break.
   - `list`: print `reset-<ms> files=<n> bytes=<n> path=<path>` for each valid
     backup, oldest first.
   - `reset-<ms>` or `reset-<ms>-<suffix>`: restore that backup.
   - A full path inside `/home/.rustyos-backups`: restore that backup.
   - `--help` / `-h` / `help`: print command usage.
   The command refuses to run unless `/etc/rustyos-release` exists, so a
   Linux host build cannot change a host `/home/rusty`. It also requires a
   mounted `/home`; `rustyos.desktop=off` does not mount `/home`.
2. **Validation.** Only names matching `reset-<digits>` or
   `reset-<digits>-<digits>` are accepted, which are the names written by
   `backup_home_at`. Backslashes and paths outside
   `/home/.rustyos-backups` are rejected. `symlink_metadata` requires a real
   directory and rejects symlinks. A missing home, missing backup, or empty
   backup directory is an error. The backup directory is never modified.
3. **Safe replace with staging and rollback.** The restore copies the backup
   into a private (`0700`) staging directory under `/tmp`, using
   `create_dir` with a pid/counter name so an existing file or symlink is
   never reused. It copies the current home into a second rollback directory
   in `/tmp` before removing anything. It then removes the contents of
   `/home/rusty` and copies the staged tree in. If a remove or copy fails, the
   rollback copy is restored into `/home/rusty`. Both temporary directories
   are removed on success and failure, and a successful restore calls
   `sync(2)`. All paths used are allowed by the session Landlock rule, so the
   non-root session can run the command without a policy change. If run as
   root with `/home` mounted (for example in a manual test), the command
   chowns the restored tree to `rusty` when needed (for tmpfs); the uid 1000
   session skips chown.
4. **Output and logs.** Success prints
   `Restored /home/rusty from <backup> (<n> files, <n> bytes; removed <n> entries)`
   and logs `RUSTYOS_HOME_RESTORE backup=<path> path=/home/rusty files=<n>
   bytes=<n> removed=<n> uptime_ms=<ms>`. Failure prints
   `rustyos-restore: <error>` to stderr, logs
   `RUSTYOS_HOME_RESTORE_FAILED error="<error>"`, and exits nonzero. `list`
   prints one line per backup and exits 0 (also when there are no backups).
5. **Verification.** Unit tests cover argument and name validation,
   list/latest selection (including directory modification-time order on
   Unix), explicit name and full-path selection, replace-and-cleanup, a
   forced failure after home is cleared that proves the rollback restores
   the previous home, rejected targets and symlinked backups (Unix), and
   missing home. The initramfs test checks the `/bin/rustyos-restore` symlink target.
   `rustyos.test=restore` starts the normal sandboxed session, logs
   `RUSTYOS_RESTORE_SELFTEST_START`, runs `/bin/rustyos-restore list` and
   `/bin/rustyos-restore latest` as uid 1000 under Landlock + seccomp after
   writing a sentinel file and changing `README.txt`, checks that the
   sentinel is gone, `README.txt` is restored, no `rustyos-restore-*` staging
   directories remain in `/tmp`, and the backup directory is intact, then
   logs `RUSTYOS_RESTORE_SELFTEST ok=true` and powers off. The fourth
   `tests/qemu-boot-modes.mjs` mode runs this test on the shared disk after
   the reset mode created a backup. In the final run the reset backup was
   `/home/.rustyos-backups/reset-4760` (`files=5 bytes=1582`) and the restore
   logged `files=5 bytes=1582 removed=7`, `RUSTYOS_RESTORE_SELFTEST ok=true`,
   and `RUSTYOS_TEST_DONE uptime_ms=5240 ok=true`.

## Alternatives

- **Desktop restore UI:** more discoverable, but needs a settings/app
  workflow, confirmation dialog, and refresh of open app state. A command is
  smaller to review and works in Terminal without root; restore UI remains
  open.
- **Delete home and copy directly from the backup:** simpler, but a read
  error or full disk after deletion could leave the user without a usable
  home. Staging and a rollback copy cost `/tmp` RAM equal to the backup and
  provide a tested recovery path.
- **Boot option to restore before the session:** would restore earlier, but
  needs a selection syntax and a way to choose among backups. The command
  works on a running system and keeps boot flow unchanged.
- **Let the session write `/home/.rustyos-backups`:** would allow backing up
  the current home before restore, but weakens the Landlock rule that
  protects reset backups from the session. The `/tmp` rollback copy gives
  failure safety without that permission.

## Consequences

- A user can run `rustyos-restore list` and `rustyos-restore latest` in
  Terminal as `rusty` under the session sandbox during a normal desktop boot.
  No host disk tools are needed. Reset backups stay read-only to the session.
  `rustyos.desktop=off` does not mount `/home`, so it cannot list or restore
  backups.
- Restore replaces all current `/home/rusty` contents with the backup; it is
  not a merge. Open Notes buffers or Files views may need to be reopened or
  refreshed after a restore. `/tmp` must have space (RAM) for the backup and
  rollback copies while the command runs.
- No restore UI, automatic restore on boot, backup encryption/compression,
  backup deletion/retention policy, off-disk copy, or cross-disk restore is
  added. Backups remain on the same unencrypted FAT16 disk as `/home/rusty`.
  `rustyos.reset=1` still deletes `/home/rusty` after the copy.
- The initramfs now includes the `bin/rustyos-restore` symlink and the init
  binary adds the `restore` command and `rustyos.test=restore` test mode, so
  ISO, initramfs, and summary hashes change.
