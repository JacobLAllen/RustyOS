# ADR 0012 — DRM page flips, display/input broker, per-app profiles, and off-disk backups

- Status: accepted for 0.2 follow-up work
- Date: 2026-12-18

## Context

ADR 0011 left four concrete gaps in B-004, B-007, and B-008: single-buffer
DRM presentation with full-screen `DIRTYFB`, the desktop session opening
display/input devices directly, stricter app sandboxing only for Terminal,
and reset backups confined to the same disk with no retention, restore UI,
boot-time restore, or home schema marker. This ADR records the next partial
step. It does not complete any of the three blockers.

## Decisions

### B-004: double-buffered DRM page flips

1. When DRM dumb buffers are available, `framebuffer` creates two buffers and
   draws into the back buffer. `present` submits `DRM_IOCTL_MODE_PAGE_FLIP`
   with `DRM_MODE_PAGE_FLIP_EVENT` and a sequence cookie, then waits up to
   250 ms for a matching `DRM_EVENT_FLIP_COMPLETE` vblank event from the card
   node. Event parsing uses the kernel `drm_event_vblank` layout (`user_data`
   immediately after the 8-byte `drm_event` header).
2. If the page-flip ioctl fails or the completion event does not arrive in
   time, presentation falls back to `SETCRTC` plus full-screen `DIRTYFB`; if
   both the flip and the fallback `SETCRTC` fail, the draw pointer is reset to
   the still-active buffer so later `DIRTYFB` frames are drawn into scanout. If
   DRM setup fails, the existing `/dev/fb0` fbdev path is used. The active
   mode is logged as `sync=page-flip`, `sync=dirtyfb`, or `sync=fbdev`, and the
   broker logs `sync=` on its frame markers so a silent fallback is visible.
3. This is still direct DRM/KMS presentation of a CPU-rendered XRGB8888
   buffer: no Wayland protocol stack, GPU shader pipeline, XWayland, damage
   tracking, or real-hardware GPU verification. The fbdev and fallback paths
   are not verified on real hardware.

### B-008: display/input broker and per-app profiles

1. PID 1 creates `/run/rustyos` (`0770`, `root:rusty`) and starts
   `rustyos-init --broker <width> <height> <drm|fbdev>` as uid 1001, gid 1000,
   before the session. The broker applies its own Landlock + seccomp policy
   limited to `/dev` and `/run/rustyos`, probes `/proc/self/comm` writes,
   `unshare(0)`, and a write probe outside its policy (blocked), and opens the
   framebuffer and input devices.
2. The broker exposes `/run/rustyos/display.sock`, `/run/rustyos/input.sock`,
   a fixed-size `/run/rustyos/frame.bin` (`width * height * 4` bytes), and
   `/run/rustyos/broker.ready`. Both sockets check `SO_PEERCRED` for uid 1000.
   The session connects with `DisplayClient`/`InputClient`: it writes an RGBA
   frame or changed rectangle into `frame.bin`, sends `FRAME <checksum> <w> <h>
   [x y w h]` on the display socket, and the broker copies that frame or region
   into both DRM buffers and presents it. Input
   events are serialized by the broker to the session. The broker input thread
   blocks on the input channel (no idle timer wakeups); if the broker channel
   closes or presentation fails, the session exits with no-display code 12
   instead of sleeping forever.
3. The session Landlock policy removes the broad `/dev` grant and allows only
   `/dev/null` plus the broker channel under `/run/rustyos`. PID 1 still
   grants device nodes `root:rusty` mode `0660` for the broker; the session
   relies on Landlock, not device DAC, to block raw device opens. The broker
   shares gid 1000 and is a single fixed-protocol helper, not a general
   service; it is not a mount namespace or a multi-user broker.
4. `rustyos-init --app-sandbox <profile> <op>` gains profiles `terminal`,
   `files`, `notes`, `settings`, `calculator`, and `gallery`. Each applies an
   additive Landlock layer on top of the inherited session policy, keeps
   `/dev/null` usable, denies raw `/dev` nodes, and checks a write probe
   outside the profile. `files` can write only `/home/rusty`, `notes` only
   `/home/rusty/Documents` and `/home/rusty/Projects`, `settings` only
   `/home/rusty/.config/rustyos`, and `calculator`/`gallery` are read-only.
   Native helper operations (`--list`, `--read`, `--mkdir`, `--write`) run
   inside the helper so the desktop process does not perform those file
   operations itself.
5. The shell routes Files listing/read/mkdir, Notes save, Settings save, and
   trash-folder creation through the helper. Calculator and Gallery have
   profiles exercised by the init self-test, but perform no file I/O to route.
   App UI state and the desktop process still run in the session as uid 1000;
   these are per-operation Landlock profiles, not separate app processes,
   mount namespaces, or a Wayland client boundary.

### B-007: off-disk backup, retention, boot restore, schema marker, UI

1. A second virtio-blk disk (`/dev/vdb`, partition `/dev/vdb1`) can hold an
   ext4 backup disk mounted at `/mnt/backup`. Boot option
   `rustyos.backup_install=1` formats a blank `/dev/vdb` with the same
   installer function (a RustyOS layout that already holds an ext4
   superblock is never reformatted; it logs `status=existing`; foreign tables
   refuse), runs `e2fsck`, and mounts it; without the option an existing ext4
   `/dev/vdb1` is fsck-checked and mounted. `rustyos.install=1` on `/dev/vda`
   uses the same idempotent check, so leaving an install flag on the command
   line does not wipe data on later boots. The backup root is
   `/mnt/backup/rustyos-backups`.
2. Reset and pre-upgrade backups are mirrored to the off-disk root when it is
   mounted. `rustyos.backup_keep=<n>` accepts 1..=100 (default 3) and prunes
   the oldest valid backups on both roots after a backup, logging
   `RUSTYOS_BACKUP_PRUNE`. Prune and delete are available to root only
   (`rustyos-restore --offdisk prune [n]`, `rustyos-restore [--offdisk] delete
   reset-<ms>`); the session and its app profiles keep backup roots read-only.
   On Unix, backup trees are chowned to uid/gid 1000 so a uid 1000 restore can
   read private files copied from an ext4 home (for example mode `0600`);
   Landlock still blocks writes to the backup roots.
3. Boot restore option `rustyos.restore=<latest|reset-<ms>>` tries the local
   root first and then the off-disk root when mounted; the `local:` and
   `offdisk:` prefixes force one root. Restore runs before the desktop, logs
   `RUSTYOS_BOOT_RESTORE`, and is also available as
   `rustyos-restore [--offdisk] ...` and `rustyos-init restore ...`.
4. `/home/rusty/.rustyos-schema` records `version=2`. When it is missing on a
   non-reset, non-restore boot with existing home content, init first copies
   the home to a backup and logs `RUSTYOS_HOME_UPGRADE`; a fresh, reset, or
   restored home writes the marker without an extra pre-upgrade backup. This
   is a marker plus safety copy, not a migration engine.
5. Settings adds a **Restore Latest Backup** button. It runs
   `rustyos-restore latest` and then `rustyos-restore --offdisk latest` if the
   local restore fails, logging `RUSTYOS_RESTORE_UI`. The button is compiled
   and rendered; it was not clicked in the automated QEMU smoke test.
6. Still open: encryption/key management, a full bootloader/partition
   installer, backup of an arbitrary home path, merge restore, UI confirmation
   or restore progress, and root-session convenience for prune/delete. The
   backup disk holds plain ext4; backups and auth data are unencrypted.

## Consequences

- QEMU self-tests log `RUSTYOS_BROKER_SANDBOX ... home_probe=blocked`,
  `RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip`, and
  `RUSTYOS_BROKER_FRAME frames=1 ... sync=page-flip`, proving the DRM page-flip
  path completes on QEMU's virtio-gpu. A fallback would show `sync=dirtyfb`.
- Session raw-device access no longer comes from a broad `/dev` Landlock rule;
  only the broker opens the framebuffer and input nodes. The broker itself
  remains privileged over display/input and shares gid 1000.
- Off-disk backup modes add two QEMU boot cases: install+mirror+prune, and
  boot restore from a fresh home disk using the off-disk copy.
- The Settings restore action has no QEMU click coverage, and per-app
  profiles are operation-level helpers rather than full app isolation.

## Verification

- Unit tests cover DRM vblank event parsing, broker input encoding/banner
  parsing, per-app Landlock rules, backup mirror/prune/delete selection,
  boot-restore option parsing, and schema/upgrade helper logic.
- QEMU boot modes cover 21 cases, including broker sandbox probes, all six app
  profiles, ext4 reset backup of a hidden 0600 private fixture mirrored to an
  ext4 off-disk disk and restored as uid 1000 from both local and off-disk
  roots (content, mode, owner checked), broker disconnect and frame-present
  failure (every frame, input-triggered after frame 1, and clock-triggered
  after frame 1) ending the session with exit code 12, off-disk
  install/mirror/prune,
  and off-disk boot restore with `rustyos.backup_install=1` on the populated
  disk (requiring `status=existing`, so the backups survive).
- QEMU smoke covers lock/unlock, Terminal app profile denials, per-app helper
  saves for Notes/Settings/Files, frame-1 page-flip completion, idle CPU, and
  persistence reboot.

## Open items kept honest

- B-004: no Wayland, GPU shaders, XWayland, or real GPU/hardware test. DRM
  page flips are verified only on QEMU virtio-gpu; fallback paths are not
  re-verified on real hardware.
- B-007: no encryption/key management, full bootloader installer, restore UI
  click test, merge restore, or migration engine. Prune/delete require root.
- B-008: no mount namespaces, full separate app processes, multi-user login
  service, service supervision, or minimal seccomp allowlist. Calculator and
  Gallery profiles have no app file operation to route yet.
