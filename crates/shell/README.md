# rustyos-shell

Interactive RustyOS desktop for the 0.2 desktop preview. It owns the desktop
state, window manager, menu bar, Dock, overlays, and built-in apps:

- Files: browse `/home/rusty`, open text files in Notes, create folders;
  listing, reads, and folder creation run through `/init --app-sandbox files`
  helper ops (host previews fall back to direct file I/O).
- Terminal: real BusyBox `sh` commands with output, run as the non-root
  session user `rusty`. When the desktop session is already non-root (the
  default: uid/gid 1000 child process), commands run through
  `/init --app-sandbox terminal /bin/busybox sh -c <cmd>` when `/init` exists
  (host previews use plain `sh`) and log `RUSTYOS_TERMINAL_EXEC user=rusty
  mode=direct` plus `RUSTYOS_APP_SANDBOX app=terminal ...`; BusyBox
  `su -s /bin/sh rusty -c ...` remains only as a fallback when the shell is
  launched privileged (`mode=su`). The helper adds a stricter per-app
  Landlock layer. The UID parser has a distinct real/effective UID test.
- Notes: editable text editor with save to the writable home directory
  through the `notes` helper profile (`Documents`/`Projects` only), persisted
  on an attached FAT16 data disk or ext4 install target when present.
- Reminders: checklist with an input field, Add button, done toggles, delete
  controls, and open/done counts. Tasks save as `[ ]`/`[x]` lines in
  `/home/rusty/.config/rustyos/reminders.txt` through the `reminders` helper
  profile.
- Lock screen: `/home/.rustyos-auth` holds a salted iterated SHA-256 record
  (fresh password `rusty`); the normal desktop starts locked, wrong passwords
  are denied, and System menu → Lock Screen re-locks. `rustyos.lock=0` skips
  the lock screen for debug/automated boots.
- Calculator: mouse and keyboard calculator with a safe expression parser.
- System Settings: six pages. **Appearance** has theme, accent, reduce
  transparency, and wallpaper. **Desktop** toggles desktop icons, the Dock,
  and hidden files in Files. **Display** sets Low/Medium/High brightness and
  Night Light as software overlays. **Accessibility** toggles Reduce Motion,
  Increase Contrast, and Larger Pointer. **Date & Time** toggles a 24-hour
  clock and the menu bar date. **System** shows About and Reset All
  Settings. **Reset Appearance** resets only theme/accent/transparency/
  wallpaper; **Reset All Settings** resets every option. **Restore Latest
  Backup** runs `rustyos-restore latest`, then `rustyos-restore --offdisk
  latest` if that fails, and logs `RUSTYOS_RESTORE_UI`; not clicked in QEMU.
  Changes apply live and write `settings.toml` through the `settings` helper
  profile. About is also in the system menu.
- Wallpaper Gallery: four original procedural wallpapers.

The crate is `#![forbid(unsafe_code)]` and renders with `glass-render` into
cached layers presented through the DRM/KMS (or `/dev/fb0`) backend. It
starts no timers; the session loop in `rustyos-init` blocks on input events
and wakes at the next minute boundary only to update the clock.

`Desktop::run_self_test()` (used by `rustyos.test=1`) checks 13 items:
Terminal command execution, Notes save, Calculator `6*7`, Settings light
theme, Reset Appearance defaults, Gallery wallpaper, Files listing, Files
create/rename/Trash, Calendar month navigation, Activity Monitor refresh,
Reminders add/complete save, screenshot PNG save, and non-empty frame
composition. It returns `(DesktopAction::PowerOff, all_ok)`;
`rustyos-init` maps a failed check run to session exit code 13 and logs
`RUSTYOS_TEST_DONE ... ok=false`. The desktop runs as uid/gid 1000 in a
separate session process; display frames and input pass through the uid
1001 broker (`DisplayClient`/`InputClient`). Terminal, Files, Notes,
Settings, Reminders, Calculator, and Gallery each have an additive per-app
Landlock helper profile; these are operation-level file profiles, not separate app
processes or mount namespaces. Calculator and Gallery have no file I/O routed
through their profiles yet.

Owner: RustyOS desktop team.
