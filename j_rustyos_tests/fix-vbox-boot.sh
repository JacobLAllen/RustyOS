#!/usr/bin/env bash
# Fix the VirtualBox "failed to boot / missing operating system" error.
# Legacy repair helper: prefer image/build-and-boot-vbox.sh for new VMs.
# Use: bash fix-vbox-boot.sh [VM name] [ISO path]
set -u

VBM="/c/Program Files/Oracle/VirtualBox/VBoxManage.exe"
VM="${1:-RustyOS}"
ISO_IN="${2:-test.iso}"

die() { echo "ERROR: $*" >&2; exit 1; }
step() { echo "==> $*"; }

[ -x "$VBM" ] || die "VBoxManage not found at $VBM"
[ -f "$ISO_IN" ] || die "ISO not found: $ISO_IN"
SIZE=$(stat -c %s "$ISO_IN")
[ "$SIZE" -gt 1000000 ] || die "ISO looks empty ($SIZE bytes)"
ISO="$(cygpath -m "$(cd "$(dirname "$ISO_IN")" && pwd)/$(basename "$ISO_IN")")"
step "ISO: $ISO ($SIZE bytes)"

step "Checking VM exists"
"$VBM" showvminfo "$VM" --machinereadable >/dev/null 2>&1 \
  || die "VM '$VM' not found. Check: \"$VBM\" list vms"

STATE=$("$VBM" showvminfo "$VM" --machinereadable | sed -n 's/^VMState="\(.*\)"$/\1/p')
if [ "$STATE" != "poweroff" ]; then
  step "VM is '$STATE'. Powering off"
  "$VBM" controlvm "$VM" poweroff 2>/dev/null || \
    "$VBM" controlvm "$VM" acpipowerbutton 2>/dev/null || true
  for _ in $(seq 1 30); do
    sleep 1
    STATE=$("$VBM" showvminfo "$VM" --machinereadable | sed -n 's/^VMState="\(.*\)"$/\1/p')
    [ "$STATE" = "poweroff" ] && break
  done
  [ "$STATE" = "poweroff" ] || die "VM did not power off"
fi

step "Fixing CD drive and boot order"
"$VBM" modifyvm "$VM" --firmware bios \
  --uart1 0x3F8 4 --uartmode1 disconnected \
  --boot1 dvd --boot2 none --boot3 none --boot4 none || die "modifyvm boot order failed"

# Remove old CD controllers so a stale or empty ISO entry cannot win.
for CTL in IDE SATA; do
  if "$VBM" showvminfo "$VM" --machinereadable | grep -qi "$CTL"; then
    "$VBM" storagectl "$VM" --name "$CTL" --remove 2>/dev/null || true
  fi
done

"$VBM" storagectl "$VM" --name SATA --add sata --portcount 2 --bootable on \
  || die "storagectl failed"
"$VBM" storageattach "$VM" --storagectl SATA --port 1 --device 0 \
  --type dvddrive --medium "$ISO" || die "storageattach failed"

step "Checking result"
OUT=$("$VBM" showvminfo "$VM" | grep -iE "Firmware|Boot Device|test.iso")
echo "$OUT"
echo "$OUT" | grep -qi "test.iso" || die "ISO is still not attached"
echo "$OUT" | grep -qi "Firmware: *BIOS" || die "Firmware is not BIOS"

step "Starting $VM"
"$VBM" startvm "$VM" || die "startvm failed"
echo "OK: VM started from the ISO. Log in as 'rusty' when the lock screen shows."