# Compatibility test fixtures

Small binary fixtures used by `crates/shell/src/compat/tests.rs`. Five are
seeded into `~/Downloads` and six test-only fixtures are seeded into
`~/Documents/.rustyos-test/` by `crates/init/src/lib.rs` (`seed_home`). The
Documents fixtures are not scanned by App Installer; QEMU smoke copies the
invalid AppImage and the sleeping Windows app into `~/Downloads` for the UI
checks. These are RustyOS original test data, MIT licensed (see root `LICENSE`).

| File | Use | Verified result |
|---|---|---|
| `Hello-RustyOS-XZ-1.0-linux.deb` | Real Debian package with `control.tar.xz` and `data.tar.xz`; seeded as `~/Downloads/Hello-RustyOS-XZ-1.0-linux.deb` | Installs as `hello-rustyos-xz`; runs natively and prints `Hello from RustyOS XZ!` then `This Debian package used xz-compressed control and data archives.` (QEMU smoke); host test installs it when `xz` is on `PATH` |
| `Hello-RustyOS-ZSTD-1.0-linux.deb` | Real Debian package with `control.tar.zst` and `data.tar.zst`; seeded as `~/Downloads/Hello-RustyOS-ZSTD-1.0-linux.deb` | Installs as `hello-rustyos-zstd`; runs natively and prints `Hello from RustyOS ZSTD!` then `This Debian package used zstd-compressed control and data archives.` (QEMU smoke); host test `seeded_zstd_package_installs` checks the archives, install, and remove |
| `Hello-RustyOS-Alpine-1.0-r0.apk` | Alpine package with `.SIGN.RSA.rustyos-test`, `.PKGINFO` control, and data gzip members plus `usr/bin/hello-rustyos-alpine` and a `.desktop` entry; seeded as `~/Downloads/Hello-RustyOS-Alpine-1.0-r0.apk` | Installs as `hello-rustyos-alpine`; runs natively and prints `Hello from RustyOS Alpine!` then `This Alpine package used a gzip-compressed data archive.` (QEMU smoke); host test `seeded_alpine_package_installs` checks metadata skipping, install, and remove |
| `Hello-RustyOS-RPM-1.0-1.x86_64.rpm` | RPM package with a zstd-compressed newc cpio payload (`usr/bin/hello-rustyos-rpm` and a `.desktop` entry); seeded as `~/Downloads/Hello-RustyOS-RPM-1.0-1.x86_64.rpm` | Installs as `hello-rustyos-rpm`; runs natively and prints `Hello from RustyOS RPM!` then `This RPM package used a zstd-compressed cpio payload.` (QEMU smoke); host test `seeded_rpm_package_installs` checks the payload, install, and remove |
| `Hello-Windows.exe` | 2,560-byte `no_std` x86-64 PE console program; seeded as `~/Downloads/Hello-Windows.exe` | Installs as `hello-windows`; Wine runs it with exit 0 and prints `Hello from Windows on Wine!` (QEMU smoke) |
| `zstd-deb_1.0_amd64.deb` | Debian package with zstd-compressed control and data archives; payload script echoes `hello zstd deb` | Host unit test `zstd_deb_and_rpm_payloads_install`: detects, installs as `zstd-deb-test`, checks the script, and rejects bad zstd frames |
| `zstd-rpm-1.0-1.x86_64.rpm` | RPM package with a zstd payload; payload script echoes `hello zstd rpm` | Host unit test `zstd_deb_and_rpm_payloads_install`: detects and installs as `zstd-rpm`, checks the script |
| `bad-appimage.appimage` | 256-byte ELF header with the AppImage `AI` marker; seeded as `~/Documents/.rustyos-test/bad-appimage.appimage` | Host test sees `AppImage` and rejects install; QEMU smoke copies it to `~/Downloads`, checks the App Installer error row in the UI, and checks `rustyos-run install` exits 1 |
| `Sleep-Windows.exe` | 3,072-byte `no_std` x86-64 PE console program that calls `Sleep(600000)`; seeded in `~/Documents/.rustyos-test/` | Host test parses the PE and stages it as `sleep-windows`; QEMU smoke copies it to `~/Downloads` and checks the App Installer run marker `ok=false timed_out=true` after the 120 s Wine timeout, then removes it |
| `Wine-Api-Probe.exe` | 11,264-byte `no_std` x86-64 PE console program; seeded in `~/Documents/.rustyos-test/` | Host test parses the PE and stages it as `wine-api-probe`. QEMU smoke installs and runs it through Wine under the stricter filter and checks each output line with `grep -q` exit 0: `SetFileTime` returns `filetime=fail:err=5` (`ERROR_ACCESS_DENIED`), `SetFileAttributesW` returns `attr=fail:err=5` (`ERROR_ACCESS_DENIED`), and `CreateProcessW` plus `TerminateProcess` of a live `--sleep` child returns `signal=terminate-ok:pre=258:wait=0:exit=7` (a 100 ms wait before termination timed out, then the child stopped with exit code 7), then `wine-api-probe=done`; the helper logs `seccomp=socket-unix signals=blocked metadata=blocked`. QEMU removes the app and output file |
| `Test-Darwin.dmg` | 2,048-byte UDIF image with a valid `koly` trailer; seeded in `~/Documents/.rustyos-test/` | Host test stages it as `test-darwin` for Darling and checks the missing-runtime error; QEMU smoke checks CLI install succeeds, run exits 1 without Darling, and remove succeeds |
| `HelloDroid.apk` | Stored ZIP with a minimal binary Android manifest (`com.example.hello`, label `Hello Droid`, versionName `2.5`, INTERNET permission); seeded in `~/Documents/.rustyos-test/` | Host test stages it as `hello-droid` for Android and checks the missing-runtime error; QEMU smoke checks CLI install succeeds, run exits 1 without Waydroid/ADB, and remove succeeds |
| `Test-MSI.msi` | 1,024-byte OLE compound-file header stub; seeded in `~/Documents/.rustyos-test/` | Host test stages it as `test-msi` for Wine and checks launch is disabled; QEMU smoke checks CLI install, the disabled-launch error (exit 1), and remove. MSI launch is disabled because `wine msiexec /i` on the stub ended the desktop session during testing; no real MSI payload is available |

`SandboxProbe-1.0-linux.tar.gz` is generated at runtime by
`compat::sandbox_probe_package()` and seeded under
`~/Documents/.rustyos-test/`; its script exits 0 only when the installed-app
sandbox blocks other home reads, writes, chmod, manifest changes, and `/tmp`
reads while allowing its own folder, private `TMPDIR`, and one approved file.
The zstd, RPM, and Alpine fixtures (including the seeded `Hello-RustyOS-ZSTD`,
`Hello-RustyOS-RPM`, and `Hello-RustyOS-Alpine` samples) were generated with
Node.js `zlib` from small shell-app payloads, the same kind of payload the
other host tests use. `Sleep-Windows.exe` is built from `Sleep-Windows.rs`
with `rustc --edition 2024 --target x86_64-pc-windows-msvc -C opt-level=s -C
panic=abort -C link-arg=/ENTRY:mainCRTStartup -C link-arg=/SUBSYSTEM:CONSOLE`;
`Wine-Api-Probe.exe` is built from `Wine-Api-Probe.rs` with the same `rustc`
command; `node crates/shell/assets/generate-test-fixtures.mjs` regenerates
`bad-appimage.appimage`, `Test-Darwin.dmg`, `Test-MSI.msi`, and
`HelloDroid.apk` into `crates/shell/assets/` with the same byte layouts as
their host-test builders. MSI launch is disabled and not verified in QEMU.

Host tests detect and validate the xz Debian sample and install it when an
`xz` tool is on `PATH` (the test skips the install step cleanly when none is
available). The seeded zstd Debian, RPM, and Alpine `.apk` samples install and
remove in host tests without an external tool because zstd and gzip decode are
in Rust. In the guest, xz payloads use the bundled Alpine `xz` 5.8.5 tool and
`liblzma` in the initramfs. The xz and zstd Debian, Alpine `.apk`, RPM, and
Wine paths are verified in the QEMU smoke test. A host regression test also
feeds an oversized xz stream and checks that decompression fails at the 128
MiB limit without hanging.
