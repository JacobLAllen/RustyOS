# Compatibility test fixtures

Small binary fixtures used by `crates/shell/src/compat/tests.rs`. Three are
seeded into the guest home by `crates/init/src/lib.rs` (`seed_home`). These
are RustyOS original test data, MIT licensed (see root `LICENSE`).

| File | Use | Verified result |
|---|---|---|
| `Hello-RustyOS-XZ-1.0-linux.deb` | Real Debian package with `control.tar.xz` and `data.tar.xz`; seeded as `~/Downloads/Hello-RustyOS-XZ-1.0-linux.deb` | Installs as `hello-rustyos-xz`; runs natively and prints `Hello from RustyOS XZ!` then `This Debian package used xz-compressed control and data archives.` (QEMU smoke); host test installs it when `xz` is on `PATH` |
| `Hello-RustyOS-ZSTD-1.0-linux.deb` | Real Debian package with `control.tar.zst` and `data.tar.zst`; seeded as `~/Downloads/Hello-RustyOS-ZSTD-1.0-linux.deb` | Installs as `hello-rustyos-zstd`; runs natively and prints `Hello from RustyOS ZSTD!` then `This Debian package used zstd-compressed control and data archives.` (QEMU smoke); host test `seeded_zstd_package_installs` checks the archives, install, and remove |
| `Hello-Windows.exe` | 2,560-byte `no_std` x86-64 PE console program; seeded as `~/Downloads/Hello-Windows.exe` | Installs as `hello-windows`; Wine runs it with exit 0 and prints `Hello from Windows on Wine!` (QEMU smoke) |
| `zstd-deb_1.0_amd64.deb` | Debian package with zstd-compressed control and data archives; payload script echoes `hello zstd deb` | Host unit test `zstd_deb_and_rpm_payloads_install`: detects, installs as `zstd-deb-test`, checks the script, and rejects bad zstd frames |
| `zstd-rpm-1.0-1.x86_64.rpm` | RPM package with a zstd payload; payload script echoes `hello zstd rpm` | Host unit test `zstd_deb_and_rpm_payloads_install`: detects and installs as `zstd-rpm`, checks the script |

The zstd fixtures (including the seeded `Hello-RustyOS-ZSTD` sample) were
generated with Node.js `zlib.zstdCompressSync` from small shell-app payloads,
the same kind of payload the other host tests use.

Host tests detect and validate the xz Debian sample and install it when an
`xz` tool is on `PATH` (the test skips the install step cleanly when none is
available). The seeded zstd Debian sample installs in a host test without an
external tool because zstd decode is in Rust. In the guest, xz payloads use
the bundled Alpine `xz` 5.8.5 tool and `liblzma` in the initramfs. The xz and
zstd install paths and the Wine run path are verified in the QEMU smoke test.
A host regression test also feeds an oversized xz stream and checks that
decompression fails at the 128 MiB limit without hanging.
