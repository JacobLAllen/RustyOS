// Shared QEMU CPU arguments for the VM scripts.
//
// B-002: under TCG the guest TSC advances at host wall speed, so a host stall
// during Linux's timer check can make it time out falsely. Without the TSC
// CPUID bit Linux uses its CPU-delay loop and HPET clocksource instead.
// The flag applies only when QEMU_ACCEL is unset (default TCG) or starts with
// "tcg"; KVM runs keep the default CPU.
export function tcgCpuArgs(qemuAccel) {
  const accel = (qemuAccel || '').trim();
  return !accel || accel.split(',')[0] === 'tcg' ? ['-cpu', 'qemu64,-tsc'] : [];
}
