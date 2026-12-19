#!/usr/bin/env bash
# Build test.iso and create a ready-to-boot Oracle VirtualBox VM for RustyOS.
#
# Verified settings (VirtualBox 7.2.24): 1024 MB RAM, 2 vCPUs, 64 MB VRAM,
# 3D acceleration off, VMSVGA by default (VBoxSVGA with --vboxsvga), legacy
# BIOS by default (UEFI with --efi), PS/2 keyboard and mouse, no network, no
# audio, a UART at 0x3F8 (needed by the guest console=ttyS0 command line),
# and the ISO on a SATA CD-ROM as the first boot device. No data disk is
# attached, so RustyOS uses a RAM-only /home in VirtualBox.
#
# Use: bash image/build-and-boot-vbox.sh [options]
set -euo pipefail

VM="${VM:-RustyOS}"
CONTROLLER="${CONTROLLER:-vmsvga}"
USE_EFI="${USE_EFI:-0}"
SKIP_BUILD="${SKIP_BUILD:-0}"
START_VM="${START_VM:-1}"
REPLACE="${REPLACE:-0}"
BASE_DIR="${BASE_DIR:-}"
ISO_INPUT="${ISO:-}"
RAM_MB=1024
CPUS=2
VRAM_MB=64
VM_OSTYPE=Other_64

usage() {
  cat <<'EOF'
Usage: bash image/build-and-boot-vbox.sh [options]

Builds test.iso (unless --no-build), creates a registered Oracle VirtualBox
VM with RustyOS settings, and starts it (unless --no-start).
The lock-screen password is rusty.

Options:
  --iso <path>        ISO file to attach (default: test.iso in repo root)
  --name <name>       VirtualBox VM name (default: RustyOS)
  --base-dir <dir>    Folder for the new VM files (default: VirtualBox's
                      configured machine folder)
  --no-build          Use the existing test.iso; do not run image/build-iso.sh
  --replace           Power off and delete an existing VM with the same name
                      (including its snapshots and attached disk files) first
  --no-start          Create and configure the VM, but do not start it
  --vmsvga            Use the VMSVGA graphics controller (default)
  --vboxsvga          Use the VBoxSVGA graphics controller
  --bios              Use legacy BIOS firmware (default)
  --efi               Use 64-bit UEFI firmware
  -h, --help          Show this help

Environment:
  VBM                 Path to VBoxManage (auto-detected when omitted)
  VM, BASE_DIR, CONTROLLER, USE_EFI, SKIP_BUILD, START_VM, REPLACE, ISO
EOF
}

say() { printf '==> %s\n' "$*"; }
die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --iso)
      [ $# -ge 2 ] || die "--iso needs a value"
      ISO_INPUT="$2"
      shift 2
      ;;
    --iso=*)
      ISO_INPUT="${1#*=}"
      shift
      ;;
    --name)
      [ $# -ge 2 ] || die "--name needs a value"
      VM="$2"
      shift 2
      ;;
    --name=*)
      VM="${1#*=}"
      shift
      ;;
    --base-dir)
      [ $# -ge 2 ] || die "--base-dir needs a value"
      BASE_DIR="$2"
      shift 2
      ;;
    --base-dir=*)
      BASE_DIR="${1#*=}"
      shift
      ;;
    --no-build)
      SKIP_BUILD=1
      shift
      ;;
    --replace)
      REPLACE=1
      shift
      ;;
    --no-start)
      START_VM=0
      shift
      ;;
    --vmsvga)
      CONTROLLER=vmsvga
      shift
      ;;
    --vboxsvga)
      CONTROLLER=vboxsvga
      shift
      ;;
    --bios)
      USE_EFI=0
      shift
      ;;
    --efi)
      USE_EFI=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1 (try --help)"
      ;;
  esac
done

[ -n "$VM" ] || die "VM name must not be empty"
case "$CONTROLLER" in
  vmsvga|vboxsvga) ;;
  *) die "CONTROLLER must be vmsvga or vboxsvga" ;;
esac
for flag in USE_EFI SKIP_BUILD START_VM REPLACE; do
  value="${!flag}"
  case "$value" in
    0|1) ;;
    *) die "$flag must be 0 or 1" ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ -f "$ROOT/image/build-iso.sh" ] || die "image/build-iso.sh not found under $ROOT"

if [ "$SKIP_BUILD" = 0 ]; then
  say "Building test.iso"
  (cd "$ROOT" && bash image/build-iso.sh)
fi

if [ -n "$ISO_INPUT" ]; then
  ISO_PARENT="$(cd "$(dirname "$ISO_INPUT")" 2>/dev/null && pwd)" \
    || die "ISO folder not found for $ISO_INPUT"
  ISO_UNIX="$ISO_PARENT/$(basename "$ISO_INPUT")"
else
  ISO_UNIX="$ROOT/test.iso"
fi
[ -f "$ISO_UNIX" ] || die "ISO not found: $ISO_UNIX (run without --no-build or check --iso)"
SIZE="$(wc -c < "$ISO_UNIX" | tr -d '[:space:]')"
[ "$SIZE" -gt 1000000 ] || die "ISO looks too small ($SIZE bytes): $ISO_UNIX"
say "ISO: $ISO_UNIX ($SIZE bytes)"

native_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -m "$1"
  else
    printf '%s\n' "$1"
  fi
}
ISO="$(native_path "$ISO_UNIX")"

if [ -n "${VBM:-}" ]; then
  VBM_BIN="$VBM"
  if [ ! -f "$VBM_BIN" ] && ! command -v "$VBM_BIN" >/dev/null 2>&1; then
    die "VBoxManage not found or not executable: $VBM"
  fi
elif [ -x "/c/Program Files/Oracle/VirtualBox/VBoxManage.exe" ]; then
  VBM_BIN="/c/Program Files/Oracle/VirtualBox/VBoxManage.exe"
elif command -v VBoxManage >/dev/null 2>&1; then
  VBM_BIN="$(command -v VBoxManage)"
else
  die "VBoxManage not found; install VirtualBox or set VBM=/path/to/VBoxManage"
fi
say "VirtualBox $("$VBM_BIN" --version)"

BASE=""
if [ -n "$BASE_DIR" ]; then
  mkdir -p "$BASE_DIR" || die "cannot create base folder: $BASE_DIR"
  BASE_ABS="$(cd "$BASE_DIR" && pwd)"
  BASE="$(native_path "$BASE_ABS")"
fi

vm_state() {
  "$VBM_BIN" showvminfo "$VM" --machinereadable 2>/dev/null \
    | tr -d '\r' \
    | sed -n 's/^VMState="\(.*\)"$/\1/p' \
    | head -n 1
}

if "$VBM_BIN" showvminfo "$VM" >/dev/null 2>&1; then
  if [ "$REPLACE" != 1 ]; then
    die "VirtualBox VM '$VM' already exists. Use --replace to delete and recreate it, or --name <other-name> to keep it."
  fi
  say "Removing existing VM '$VM' (--replace)"
  STATE="$(vm_state)"
  if [ -n "$STATE" ] && [ "$STATE" != "poweroff" ] && [ "$STATE" != "aborted" ]; then
    say "Powering off '$VM' (state: $STATE)"
    "$VBM_BIN" controlvm "$VM" poweroff >/dev/null 2>&1 || true
    for _ in $(seq 1 30); do
      sleep 1
      STATE="$(vm_state)"
      if [ "$STATE" = "poweroff" ] || [ "$STATE" = "aborted" ]; then
        break
      fi
    done
  fi
  if [ -n "$STATE" ] && [ "$STATE" != "poweroff" ] && [ "$STATE" != "aborted" ]; then
    die "VM '$VM' did not power off (state: $STATE)"
  fi
  "$VBM_BIN" unregistervm "$VM" --delete || die "could not delete existing VM '$VM'"
fi

say "Creating VM '$VM'"
if [ -n "$BASE" ]; then
  "$VBM_BIN" createvm --name "$VM" --ostype "$VM_OSTYPE" --basefolder "$BASE" --register
else
  "$VBM_BIN" createvm --name "$VM" --ostype "$VM_OSTYPE" --register
fi

FIRMWARE="bios"
if [ "$USE_EFI" = 1 ]; then
  FIRMWARE="efi64"
fi

say "Configuring VM"
"$VBM_BIN" modifyvm "$VM" \
  --firmware "$FIRMWARE" \
  --memory "$RAM_MB" --cpus "$CPUS" \
  --vram "$VRAM_MB" --graphicscontroller "$CONTROLLER" --accelerate-3d off \
  --mouse ps2 --keyboard ps2 \
  --nic1 none --audio-enabled off \
  --uart1 0x3F8 4 --uart-mode1 disconnected \
  --boot1 dvd --boot2 none --boot3 none --boot4 none

"$VBM_BIN" storagectl "$VM" --name SATA --add sata \
  --controller IntelAhci --portcount 1 --bootable on
"$VBM_BIN" storageattach "$VM" \
  --storagectl SATA --port 0 --device 0 \
  --type dvddrive --medium "$ISO"

say "Checking VM settings"
INFO="$("$VBM_BIN" showvminfo "$VM" --machinereadable 2>/dev/null | tr -d '\r')"
expect_line() {
  printf '%s\n' "$INFO" | grep -Fqx -- "$1" \
    || die "VM setting check failed: expected $1"
}
expect_line "memory=$RAM_MB"
expect_line "cpus=$CPUS"
expect_line "vram=$VRAM_MB"
expect_line "graphicscontroller=\"$CONTROLLER\""
expect_line "accelerate3d=\"off\""
expect_line "hidpointing=\"ps2mouse\""
expect_line "hidkeyboard=\"ps2kbd\""
expect_line "nic1=\"none\""
expect_line "audio=\"none\""
expect_line "uart1=\"0x03f8,4\""
expect_line "uartmode1=\"disconnected\""
expect_line "boot1=\"dvd\""
expect_line "boot2=\"none\""
expect_line "boot3=\"none\""
expect_line "boot4=\"none\""
expect_line "storagecontrollername0=\"SATA\""
expect_line "storagecontrollertype0=\"IntelAhci\""
expect_line "storagecontrollerportcount0=\"1\""
INFO_ISO="$(printf '%s\n' "$INFO" | sed -n 's/^"SATA-0-0"="\(.*\)"$/\1/p' | head -n 1)"
[ -n "$INFO_ISO" ] || die "SATA CD-ROM attachment is missing on VM '$VM'"
INFO_ISO_PATH="$(printf '%s\n' "$INFO_ISO" | sed 's/\\\\/\\/g' | tr '\\' '/')"
ISO_PATH_NORM="$(printf '%s\n' "$ISO" | tr '\\' '/')"
[ "$INFO_ISO_PATH" = "$ISO_PATH_NORM" ] \
  || die "ISO attachment path mismatch: expected $ISO_PATH_NORM, got $INFO_ISO_PATH"
FOUND_FIRMWARE="$(printf '%s\n' "$INFO" | sed -n 's/^firmware="\(.*\)"$/\1/p' | head -n 1)"
if [ "$USE_EFI" = 1 ]; then
  case "$FOUND_FIRMWARE" in
    EFI*) ;;
    *) die "VM firmware check failed: expected EFI, got $FOUND_FIRMWARE" ;;
  esac
else
  [ "$FOUND_FIRMWARE" = "BIOS" ] \
    || die "VM firmware check failed: expected BIOS, got $FOUND_FIRMWARE"
fi

CFG_FILE="$(printf '%s\n' "$INFO" | sed -n 's/^CfgFile="\(.*\)"$/\1/p' | head -n 1)"
CFG_DISPLAY="$(printf '%s\n' "$CFG_FILE" | sed 's/\\\\/\\/g')"

say "VM '$VM' is ready"
if [ "$USE_EFI" = 1 ]; then
  printf '  Firmware: UEFI (x86_64)\n'
else
  printf '  Firmware: legacy BIOS\n'
fi
printf '  Display:  %s, %s MB VRAM, 3D off\n' "$CONTROLLER" "$VRAM_MB"
printf '  Compute:  %s MB RAM, %s vCPUs\n' "$RAM_MB" "$CPUS"
printf '  ISO:      %s (SATA CD-ROM)\n' "$ISO_UNIX"
[ -z "$CFG_DISPLAY" ] || printf '  VM file:  %s\n' "$CFG_DISPLAY"
printf '  Serial:   0x3F8 (disconnected, guest console)\n'
printf '  Home:     RAM-only (no data disk attached)\n'
printf '  Password: rusty\n'

if [ "$START_VM" = 1 ]; then
  say "Starting '$VM'"
  "$VBM_BIN" startvm "$VM" || die "could not start VM '$VM'"
  say "VM started. Log in as user 'rusty' when the lock screen shows."
else
  say "VM not started (--no-start). Start it in VirtualBox Manager or run:"
  printf '  VBoxManage startvm "%s"\n' "$VM"
fi
