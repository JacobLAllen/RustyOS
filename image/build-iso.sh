#!/usr/bin/env bash
# One-command RustyOS desktop preview ISO build (writes test.iso + test.json).
# Also creates a blank rustyos-data.img on first use; an existing data image is
# never overwritten so files saved across reboots stay intact.
# Works from Git Bash on Windows and from Linux/macOS hosts with Rust, rustup,
# curl, and the pinned targets installed.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

echo "==> Building static rustyos-init (x86_64-unknown-linux-musl)"
cargo build --release --locked --target x86_64-unknown-linux-musl -p rustyos-init

INIT_BIN="target/x86_64-unknown-linux-musl/release/rustyos-init"
if [ ! -f "$INIT_BIN" ] && [ -f "$INIT_BIN.exe" ]; then
  INIT_BIN="$INIT_BIN.exe"
fi
if [ ! -f "$INIT_BIN" ]; then
  echo "error: rustyos-init binary was not produced at $INIT_BIN" >&2
  exit 1
fi

echo "==> Building bootable ISO"
cargo run --release --locked -p rustyos-image-builder -- iso --init-bin "$INIT_BIN" "$@"

if [ ! -e rustyos-data.img ]; then
  echo "==> Creating blank persistent data image (64 MiB MBR-partitioned FAT16)"
  cargo run --release --locked -p rustyos-image-builder -- data --out rustyos-data.img
fi
