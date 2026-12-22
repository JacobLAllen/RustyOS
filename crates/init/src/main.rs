//! `rustyos-init` entry point.

#![forbid(unsafe_code)]

fn usage() {
    println!(
        r#"rustyos-init — RustyOS PID 1 init (desktop preview)

On Linux boot, this binary runs as /init (PID 1): it mounts base
filesystems, mounts the optional MBR-partitioned FAT16 data disk as /home
(or a RAM home without a data disk), loads graphics, input, and
persistence modules, draws the RustyOS splash through DRM/KMS (with a
/dev/fb0 fallback), then starts the non-root desktop session with evdev
keyboard and tablet/mouse input.

Kernel command-line options:
  rustyos.desktop=off             Skip graphics and start a rescue BusyBox shell
  rustyos.test=1                  Run the scripted desktop self-test and power off
  rustyos.test=restore            Run the restore-command self-test and power off
  rustyos.test=restore-offdisk    Run the off-disk restore self-test and power off
  rustyos.test=crash              Run the session-crash recovery test and power off
  rustyos.test=timeout            Run the session-timeout recovery test and power off
  rustyos.test=broker-disconnect  Broker exits after frame 1; session must exit 12
  rustyos.test=present-fail       Broker rejects every frame; session must exit 12
  rustyos.test=present-fail-after-first
                                  Broker rejects frames after frame 1; session must exit 12
  rustyos.test=present-fail-after-first-clock
                                  No input; clock tick triggers the rejected frame; session must exit 12
  rustyos.splash_ms=<ms>          Splash time before the desktop (default 800)
  rustyos.persistence=off         Keep /home in RAM even when a data disk is attached
  rustyos.display=fbdev           Force the /dev/fb0 fallback (default prefers DRM/KMS)
  rustyos.reset=1                 Back up /home/rusty, then reset it to defaults
  rustyos.install=1               Format /dev/vda1 as ext4 and install defaults
  rustyos.restore=<spec>          Restore a backup at boot: latest, reset-<ms>,
                                  offdisk:latest, or offdisk:reset-<ms>
  rustyos.backup_install=1        Format /dev/vdb as ext4 and mount /mnt/backup
  rustyos.backup_keep=<n>         Number of reset backups to keep (default 3)
  rustyos.recovery=1              Mount /home (fsck) and start a root rescue shell
  rustyos.poweroff_on_shell_exit=1  Power off when the compatibility shell exits
  debug                           Kernel debug logging

Guest commands (also installed as /bin/rustyos-restore, /bin/rustyos-install, and /bin/rustyos-run):
  rustyos-init restore [--offdisk] [list | latest | reset-<ms> | prune [keep] | delete reset-<ms>]
                                  List, restore, prune, or delete reset backups
  rustyos-init install [/dev/vda]
                                  Format a data disk as ext4 (root only)
  rustyos-init compat <list | scan | info <file> | install <file> | run <app> | remove <app> | approve <app> <file> | revoke <app> <file> | runtimes>
                                  Install and launch apps in ~/Applications (alias: rustyos-run)

Host options:
  --version    Print version
  --help       Show this help
  --plan       Print the boot plan without running as PID 1
  --session    Internal entry point for the non-root desktop session
  --broker     Internal display/input broker (uid 1001)

Build for the image with:
  cargo build --release --target x86_64-unknown-linux-musl -p rustyos-init"#
    )
}

fn compat_usage() {
    println!(
        r#"rustyos-run — install and launch apps in ~/Applications

Usage:
  rustyos-run list                 List installed apps
  rustyos-run scan                 Find packages in ~/Downloads, ~/Desktop, ~
  rustyos-run info <file>          Detect a package format and show details
  rustyos-run install <file>       Install a package into ~/Applications
  rustyos-run run <app>            Launch an installed app (id or name)
  rustyos-run remove <app>         Remove an installed app
  rustyos-run approve <app> <file> Approve read-only access to a home file
  rustyos-run revoke <app> <file>  Revoke an approved home file
  rustyos-run runtimes             Show Wine, Darling, and Android runtimes
  rustyos-init compat ...          Same commands through the init binary

Formats: static x86-64 Linux ELF, .deb, .rpm, Alpine .apk, .tar/.tar.gz,
64-bit Windows .exe/.msi (bundled Wine), macOS .dmg (Darling), Android .apk
(Waydroid/ADB). Extra runtime folders live in
~/.local/share/rustyos/runtimes/<engine>/bin/."#
    );
}

fn restore_usage() {
    println!(
        r#"rustyos-restore — restore /home/rusty from a reset backup

Usage:
  rustyos-restore [--offdisk] [list | latest | reset-<ms>]
  rustyos-restore [--offdisk] prune [keep]
  rustyos-restore [--offdisk] delete reset-<ms>
  rustyos-init restore [--offdisk] ...

With no argument or "latest", restore the newest backup in
/home/.rustyos-backups (or /mnt/backup/rustyos-backups with --offdisk).
"list" prints available backups and their sizes. An explicit name or full
path must name a reset-<ms> backup in that directory. The current
/home/rusty contents are replaced; if the copy fails, the previous contents
are rolled back. prune keeps the newest <keep> backups (default 3); delete
removes one named backup. Prune and delete need write access to the backup
directory, so run them as root (recovery shell) when the session sandbox
blocks them."#
    )
}

fn main() {
    let raw: Vec<String> = std::env::args().collect();
    let program = raw.first().cloned().unwrap_or_default();
    let args: Vec<String> = raw.into_iter().skip(1).collect();
    let alias = program.ends_with("rustyos-restore") || program.ends_with("rustyos-restore.exe");
    let install_alias =
        program.ends_with("rustyos-install") || program.ends_with("rustyos-install.exe");
    let run_alias = program.ends_with("rustyos-run") || program.ends_with("rustyos-run.exe");
    let compat_args: Option<&[String]> = if run_alias {
        Some(&args[..])
    } else if args.first().map(String::as_str) == Some("compat") {
        Some(&args[1..])
    } else {
        None
    };
    if let Some(compat_args) = compat_args {
        if compat_args
            .iter()
            .any(|a| a == "--help" || a == "-h" || a == "help")
        {
            compat_usage();
            return;
        }
        #[cfg(unix)]
        {
            std::process::exit(rustyos_init::run_compat_cli(compat_args));
        }
        #[cfg(not(unix))]
        {
            let _ = compat_args;
            eprintln!("rustyos-run is available inside RustyOS.");
            std::process::exit(1);
        }
    }
    let restore_args: Option<&[String]> = if alias {
        Some(&args[..])
    } else if args.first().map(String::as_str) == Some("restore") {
        Some(&args[1..])
    } else {
        None
    };
    if install_alias || args.first().map(String::as_str) == Some("install") {
        let install_args: &[String] = if install_alias { &args[..] } else { &args[1..] };
        #[cfg(unix)]
        {
            std::process::exit(rustyos_init::run_install_command(install_args));
        }
        #[cfg(not(unix))]
        {
            let _ = install_args;
            eprintln!("rustyos-install is available inside RustyOS.");
            std::process::exit(1);
        }
    }
    if let Some(restore_args) = restore_args {
        if restore_args
            .iter()
            .any(|a| a == "--help" || a == "-h" || a == "help")
        {
            restore_usage();
            return;
        }
        #[cfg(unix)]
        {
            std::process::exit(rustyos_init::run_restore_command(restore_args));
        }
        #[cfg(not(unix))]
        {
            let _ = restore_args;
            eprintln!("rustyos-restore is available inside RustyOS.");
            std::process::exit(1);
        }
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("rustyos-init {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--plan") {
        println!("{}", rustyos_init::splash_text());
        println!("modes: PID 1 supervisor (default) | non-root desktop session (--session)");
        return;
    }

    #[cfg(unix)]
    {
        if args.first().map(String::as_str) == Some("--session") {
            std::process::exit(rustyos_init::run_session(&args[1..]));
        }
        if args.first().map(String::as_str) == Some("--broker") {
            std::process::exit(rustyos_init::broker::run_broker(&args[1..]));
        }
        if args.first().map(String::as_str) == Some("--app-sandbox") {
            std::process::exit(rustyos_init::run_app_sandbox(&args[1..]));
        }
        rustyos_init::run_pid1();
    }
    #[cfg(not(unix))]
    {
        eprintln!(
            "rustyos-init is a Linux PID 1 program. Build it for x86_64-unknown-linux-musl and boot it in QEMU."
        );
        std::process::exit(1);
    }
}
