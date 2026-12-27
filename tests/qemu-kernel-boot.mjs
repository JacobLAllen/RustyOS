#!/usr/bin/env node
// RustyOS experimental custom-kernel QEMU boot check.
//
// Builds the separate `kernel/` Limine-protocol crate, wraps it in a minimal
// Limine ISO with `rustyos-image-builder kernel-iso`, boots it under both
// legacy BIOS/SeaBIOS and UEFI/OVMF in QEMU, and asserts the startup markers
// on serial. The Linux-based RustyOS desktop image is not modified or booted.
//
// Environment overrides:
//   QEMU_BIN    QEMU binary (default: qemu-system-x86_64)
//   QEMU_L      QEMU firmware search dir (adds -L <dir>, finds OVMF there)
//   QEMU_ACCEL  accelerator, for example "kvm" or "tcg,thread=multi"
//   OVMF_CODE   UEFI firmware code image (auto-detected when omitted)
//   OVMF_VARS   optional UEFI variable store template (copied to temp)
//   TIMEOUT_MS  boot timeout per firmware (default: 60000)
//
// Requires Node.js 18+ and the x86_64-unknown-none Rust target.

import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { tcgCpuArgs } from './qemu-args.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const qemuBin = process.env.QEMU_BIN || 'qemu-system-x86_64';
const qemuL = process.env.QEMU_L || '';
const qemuAccel = (process.env.QEMU_ACCEL || '').trim();
const timeoutMs = Number(process.env.TIMEOUT_MS || 60000);
const artifactsDir = path.join(repo, 'artifacts');
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function fail(message) {
  console.error(`FAIL: ${message}`);
  process.exitCode = 1;
  throw new Error(message);
}

function findOvmf() {
  const candidates = [
    process.env.OVMF_CODE,
    qemuL ? path.join(qemuL, 'edk2-x86_64-code.fd') : '',
    '/usr/share/OVMF/OVMF_CODE_4M.fd',
    '/usr/share/OVMF/OVMF_CODE.fd',
    '/usr/share/edk2/x64/OVMF_CODE.4m.fd',
    '/usr/share/edk2-ovmf/x64/OVMF_CODE.fd',
  ].filter(Boolean);
  const code = candidates.find((candidate) => fs.existsSync(candidate));
  if (!code) {
    fail(`UEFI firmware code image not found. Set OVMF_CODE. Tried: ${candidates.join(', ')}`);
  }
  const varsCandidates = [process.env.OVMF_VARS];
  if (qemuL) varsCandidates.push(path.join(qemuL, 'edk2-x86_64-vars.fd'));
  const dir = path.dirname(code);
  const base = path.basename(code);
  if (base.includes('CODE')) {
    varsCandidates.push(path.join(dir, base.replace('CODE', 'VARS')));
  }
  const vars = varsCandidates.filter(Boolean).find((candidate) => fs.existsSync(candidate)) || '';
  if (process.env.OVMF_VARS && !fs.existsSync(process.env.OVMF_VARS)) {
    fail(`OVMF_VARS not found: ${process.env.OVMF_VARS}`);
  }
  return { code, vars };
}

const cleanText = (text) =>
  text.replace(/\x1b\[[0-9;?=]*[A-Za-z]/g, '').replace(/\x1b./g, '').replace(/\r/g, '\n');

function run(label, command, args, options = {}) {
  try {
    return execFileSync(command, args, {
      cwd: repo,
      encoding: 'utf8',
      timeout: 240000,
      stdio: ['ignore', 'pipe', 'pipe'],
      ...options,
    });
  } catch (error) {
    const detail = `${error.stdout || ''}${error.stderr || ''}`.trim();
    fail(`${label} failed: ${detail ? detail.slice(-2000) : error.message}`);
  }
}

const REGISTER_NAMES = ['rax', 'rbx', 'rcx', 'rdx', 'rsi', 'rdi', 'rbp', 'rsp', 'r8', 'r9', 'r10', 'r11', 'r12', 'r13', 'r14', 'r15'];

function parseRegisterMarker(log, fromIndex = 0) {
  const match = log.slice(fromIndex).match(
    /RUSTYOS_KERNEL_REGISTERS rax=0x([0-9a-f]+) rbx=0x([0-9a-f]+) rcx=0x([0-9a-f]+) rdx=0x([0-9a-f]+) rsi=0x([0-9a-f]+) rdi=0x([0-9a-f]+) rbp=0x([0-9a-f]+) rsp=0x([0-9a-f]+) r8=0x([0-9a-f]+) r9=0x([0-9a-f]+) r10=0x([0-9a-f]+) r11=0x([0-9a-f]+) r12=0x([0-9a-f]+) r13=0x([0-9a-f]+) r14=0x([0-9a-f]+) r15=0x([0-9a-f]+)/,
  );
  if (!match) return null;
  const registers = {};
  REGISTER_NAMES.forEach((name, index) => {
    registers[name] = BigInt(`0x${match[index + 1]}`);
  });
  return registers;
}

function verifyMarkers(log, label) {
  if (log.includes('RUSTYOS_KERNEL_PANIC')) throw new Error(`${label}: custom kernel panic detected`);
  if (!log.includes('RUSTYOS_KERNEL_HALT')) {
    throw new Error(`${label}: timeout waiting for RUSTYOS_KERNEL_HALT\n${log.slice(-1600)}`);
  }
  if (log.includes('ok=false')) {
    throw new Error(`${label}: custom kernel reported a failed check\n${log.slice(-1600)}`);
  }
  const required = [
    'RUSTYOS_KERNEL_START',
    'RUSTYOS_KERNEL_BASE_REVISION requested=3 ok=true',
    'RUSTYOS_KERNEL_BOOTLOADER ok=true name=Limine version=',
    'RUSTYOS_KERNEL_MEMMAP ok=true entries=',
    'RUSTYOS_KERNEL_HHDM ok=true offset=0x',
    'RUSTYOS_KERNEL_PMM_INIT ok=true',
    'RUSTYOS_KERNEL_PMM_TEST ok=true',
    'RUSTYOS_KERNEL_PAGING_MAP ok=true',
    'RUSTYOS_KERNEL_PAGING_SWITCH ok=true',
    'RUSTYOS_KERNEL_PAGING_TEST ok=true',
    'RUSTYOS_KERNEL_GDT_TSS ok=true',
    'RUSTYOS_KERNEL_IDT ok=true',
    'RUSTYOS_KERNEL_PIC ok=true',
    'RUSTYOS_KERNEL_TIMER_INIT ok=true',
    'RUSTYOS_KERNEL_TIMER_TEST ok=true',
    'RUSTYOS_KERNEL_FAULT_TEST ok=true',
    'RUSTYOS_KERNEL_BOOT ok=true',
    'RUSTYOS_KERNEL_HALT',
  ];
  for (const needle of required) {
    if (!log.includes(needle)) {
      throw new Error(
        `${label}: serial log does not contain ${JSON.stringify(needle)}\n${log.slice(-1600)}`,
      );
    }
  }
  const fbMatch = log.match(
    /RUSTYOS_KERNEL_FRAMEBUFFER ok=true count=(\d+) width=(\d+) height=(\d+) bpp=(\d+) pitch=(\d+)/,
  );
  if (!fbMatch) throw new Error(`${label}: serial log has no valid framebuffer marker`);
  const [, fbCount, width, height, bpp, pitch] = fbMatch.map(Number);
  if (fbCount < 1 || width < 640 || height < 480 || bpp < 24 || pitch < 640) {
    throw new Error(
      `${label}: framebuffer geometry is not usable: count=${fbCount} ${width}x${height} ${bpp}bpp pitch=${pitch}`,
    );
  }
  const mmMatch = log.match(/RUSTYOS_KERNEL_MEMMAP ok=true entries=(\d+) usable_bytes=(\d+)/);
  if (!mmMatch) throw new Error(`${label}: serial log has no valid memory map marker`);
  const entries = Number(mmMatch[1]);
  const usableBytes = Number(mmMatch[2]);
  if (entries < 1 || usableBytes < 1024 * 1024) {
    throw new Error(`${label}: memory map looks invalid: entries=${entries} usable_bytes=${usableBytes}`);
  }

  const pmmInit = log.match(
    /RUSTYOS_KERNEL_PMM_INIT ok=true page_size=(\d+) total_frames=(\d+) free_frames=(\d+)/,
  );
  if (!pmmInit) throw new Error(`${label}: serial log has no valid PMM init marker`);
  const pageSize = Number(pmmInit[1]);
  const totalFrames = Number(pmmInit[2]);
  const pmmFreeFrames = Number(pmmInit[3]);
  const usableFrames = Math.floor(usableBytes / pageSize);
  if (
    pageSize !== 4096 ||
    totalFrames < 1024 ||
    pmmFreeFrames !== totalFrames ||
    totalFrames > usableFrames ||
    usableFrames - totalFrames > 1
  ) {
    throw new Error(
      `${label}: PMM init looks invalid: page_size=${pageSize} total=${totalFrames} free=${pmmFreeFrames} usable_frames=${usableFrames}`,
    );
  }

  const pmmTest = log.match(
    /RUSTYOS_KERNEL_PMM_TEST ok=true first=0x([0-9a-f]+) second=0x([0-9a-f]+) aligned=(true|false) distinct=(true|false) zeroed=(true|false) readback=(true|false) reused=(true|false) free_restored=(true|false) free_frames=(\d+) total_frames=(\d+)/,
  );
  if (!pmmTest) throw new Error(`${label}: serial log has no valid PMM test marker`);
  const firstFrame = parseInt(pmmTest[1], 16);
  const secondFrame = parseInt(pmmTest[2], 16);
  const pmmTestFlagsOk = pmmTest.slice(3, 9).every((flag) => flag === 'true');
  const pmmFreeAfterTest = Number(pmmTest[9]);
  const pmmTotalAfterTest = Number(pmmTest[10]);
  if (
    !pmmTestFlagsOk ||
    firstFrame === 0 ||
    secondFrame === 0 ||
    firstFrame === secondFrame ||
    firstFrame % pageSize !== 0 ||
    secondFrame % pageSize !== 0 ||
    pmmFreeAfterTest !== totalFrames ||
    pmmTotalAfterTest !== totalFrames
  ) {
    throw new Error(
      `${label}: PMM test looks invalid: first=0x${firstFrame.toString(16)} second=0x${secondFrame.toString(16)} free=${pmmFreeAfterTest}/${totalFrames}`,
    );
  }

  const pagingMap = log.match(
    /RUSTYOS_KERNEL_PAGING_MAP ok=true regions=(\d+) mapped_2m=(\d+) mapped_4k=(\d+) hhdm_2m=true kernel_text=true kernel_rodata=true kernel_data=true/,
  );
  if (!pagingMap) throw new Error(`${label}: serial log has no valid paging map marker`);
  const regions = Number(pagingMap[1]);
  const mapped2m = Number(pagingMap[2]);
  const mapped4k = Number(pagingMap[3]);
  if (regions < 1 || mapped2m < 1 || mapped4k < 1) {
    throw new Error(
      `${label}: paging map looks invalid: regions=${regions} 2m=${mapped2m} 4k=${mapped4k}`,
    );
  }

  const pagingSwitch = log.match(
    /RUSTYOS_KERNEL_PAGING_SWITCH ok=true cr3=0x([0-9a-f]+) pml4=0x([0-9a-f]+)/,
  );
  if (!pagingSwitch) throw new Error(`${label}: serial log has no valid paging switch marker`);
  const cr3 = BigInt(`0x${pagingSwitch[1]}`);
  const pml4 = BigInt(`0x${pagingSwitch[2]}`);
  if (cr3 === 0n || cr3 !== pml4 || cr3 % BigInt(pageSize) !== 0n) {
    throw new Error(`${label}: paging switch looks invalid: cr3=0x${cr3.toString(16)} pml4=0x${pml4.toString(16)}`);
  }

  const pagingTest = log.match(
    /RUSTYOS_KERNEL_PAGING_TEST ok=true virt=0x([0-9a-f]+) phys=0x([0-9a-f]+) translated=(true|false) readback=(true|false) unmapped=(true|false) reused=(true|false) free_frames=(\d+)/,
  );
  if (!pagingTest) throw new Error(`${label}: serial log has no valid paging test marker`);
  const testVirt = BigInt(`0x${pagingTest[1]}`);
  const testPhys = BigInt(`0x${pagingTest[2]}`);
  const pagingTestFlagsOk = pagingTest.slice(3, 7).every((flag) => flag === 'true');
  const pagingFreeFrames = Number(pagingTest[7]);
  if (
    !pagingTestFlagsOk ||
    testVirt < 0xffff800000000000n ||
    testPhys === 0n ||
    testPhys % BigInt(pageSize) !== 0n ||
    pagingFreeFrames <= 0 ||
    pagingFreeFrames >= totalFrames
  ) {
    throw new Error(
      `${label}: paging test looks invalid: virt=0x${testVirt.toString(16)} phys=0x${testPhys.toString(16)} free=${pagingFreeFrames}/${totalFrames}`,
    );
  }

  const gdtTss = log.match(
    /RUSTYOS_KERNEL_GDT_TSS ok=true gdt_limit=(\d+) gdt_base=0x([0-9a-f]+) tss_base=0x([0-9a-f]+) ist1_top=0x([0-9a-f]+) cs=0x([0-9a-f]+) tr=0x([0-9a-f]+)/,
  );
  if (!gdtTss) throw new Error(`${label}: serial log has no valid GDT/TSS marker`);
  const gdtLimit = Number(gdtTss[1]);
  const gdtBase = BigInt(`0x${gdtTss[2]}`);
  const tssBase = BigInt(`0x${gdtTss[3]}`);
  const ist1Top = BigInt(`0x${gdtTss[4]}`);
  const gdtCs = parseInt(gdtTss[5], 16);
  const gdtTr = parseInt(gdtTss[6], 16);
  if (
    gdtLimit !== 39 ||
    gdtBase < 0xffffffff80000000n ||
    tssBase < 0xffffffff80000000n ||
    ist1Top < 0xffffffff80000000n ||
    gdtBase % 16n !== 0n ||
    tssBase % 16n !== 0n ||
    ist1Top % 16n !== 0n ||
    gdtCs !== 0x8 ||
    gdtTr !== 0x18
  ) {
    throw new Error(
      `${label}: GDT/TSS looks invalid: limit=${gdtLimit} gdt=0x${gdtBase.toString(16)} tss=0x${tssBase.toString(16)} ist1=0x${ist1Top.toString(16)} cs=0x${gdtCs.toString(16)} tr=0x${gdtTr.toString(16)}`,
    );
  }

  const idt = log.match(
    /RUSTYOS_KERNEL_IDT ok=true entries=(\d+) handlers=(\d+) limit=(\d+) base=0x([0-9a-f]+) cs=0x([0-9a-f]+)/,
  );
  if (!idt) throw new Error(`${label}: serial log has no valid IDT marker`);
  const idtEntries = Number(idt[1]);
  const idtHandlers = Number(idt[2]);
  const idtLimit = Number(idt[3]);
  const idtBase = BigInt(`0x${idt[4]}`);
  const idtCs = parseInt(idt[5], 16);
  if (
    idtEntries !== 256 ||
    idtHandlers !== 48 ||
    idtLimit !== 4095 ||
    idtBase < 0xffffffff80000000n ||
    idtBase % 8n !== 0n ||
    idtCs !== 0x8
  ) {
    throw new Error(
      `${label}: IDT looks invalid: entries=${idtEntries} handlers=${idtHandlers} limit=${idtLimit} base=0x${idtBase.toString(16)} cs=0x${idtCs.toString(16)}`,
    );
  }

  const pic = log.match(
    /RUSTYOS_KERNEL_PIC ok=true master_vector=(\d+) slave_vector=(\d+) master_mask=0x([0-9a-f]+) slave_mask=0x([0-9a-f]+)/,
  );
  if (!pic) throw new Error(`${label}: serial log has no valid PIC marker`);
  const masterVector = Number(pic[1]);
  const slaveVector = Number(pic[2]);
  const masterMask = parseInt(pic[3], 16);
  const slaveMask = parseInt(pic[4], 16);
  if (masterVector !== 32 || slaveVector !== 40 || masterMask !== 0xfe || slaveMask !== 0xff) {
    throw new Error(
      `${label}: PIC looks invalid: master_vector=${masterVector} slave_vector=${slaveVector} master_mask=0x${masterMask.toString(16)} slave_mask=0x${slaveMask.toString(16)}`,
    );
  }

  const timerInit = log.match(
    /RUSTYOS_KERNEL_TIMER_INIT ok=true frequency_hz=(\d+) divisor=(\d+) vector=(\d+) irq=(\d+)/,
  );
  if (!timerInit) throw new Error(`${label}: serial log has no valid timer init marker`);
  const timerHz = Number(timerInit[1]);
  const timerDivisor = Number(timerInit[2]);
  const timerVector = Number(timerInit[3]);
  const timerIrq = Number(timerInit[4]);
  if (timerHz !== 100 || timerDivisor !== 11931 || timerVector !== 32 || timerIrq !== 0) {
    throw new Error(
      `${label}: timer init looks invalid: hz=${timerHz} divisor=${timerDivisor} vector=${timerVector} irq=${timerIrq}`,
    );
  }

  const timerTest = log.match(
    /RUSTYOS_KERNEL_TIMER_TEST ok=true ticks=(\d+) target=(\d+) vector=(\d+) interrupts_enabled=(true|false) monotonic=(true|false)/,
  );
  if (!timerTest) throw new Error(`${label}: serial log has no valid timer test marker`);
  const timerTicks = Number(timerTest[1]);
  const timerTarget = Number(timerTest[2]);
  const timerTestVector = Number(timerTest[3]);
  const timerTestEnabled = timerTest[4] === 'true';
  const timerTestMonotonic = timerTest[5] === 'true';
  if (
    timerTarget !== 10 ||
    timerTicks < timerTarget ||
    timerTestVector !== 32 ||
    !timerTestEnabled ||
    !timerTestMonotonic
  ) {
    throw new Error(
      `${label}: timer test looks invalid: ticks=${timerTicks} target=${timerTarget} vector=${timerTestVector} enabled=${timerTestEnabled} monotonic=${timerTestMonotonic}`,
    );
  }

  const exception = log.match(
    /RUSTYOS_KERNEL_EXCEPTION vector=14 name=page-fault error=0x([0-9a-f]+) rip=0x([0-9a-f]+) cs=0x([0-9a-f]+) rflags=0x([0-9a-f]+) cr2=0x([0-9a-f]+) rsp=0x([0-9a-f]+) recovered=true/,
  );
  if (!exception) throw new Error(`${label}: serial log has no valid page-fault diagnostic marker`);
  const excError = BigInt(`0x${exception[1]}`);
  const excRip = BigInt(`0x${exception[2]}`);
  const excCs = parseInt(exception[3], 16);
  const excRflags = BigInt(`0x${exception[4]}`);
  const excCr2 = BigInt(`0x${exception[5]}`);
  const excRsp = BigInt(`0x${exception[6]}`);
  if (
    excError !== 0n ||
    excCr2 !== 0x1000n ||
    excCs !== 0x8 ||
    excRip < 0xffffffff80000000n ||
    excRflags === 0n ||
    excRsp < 0xffff800000000000n ||
    excRsp % 8n !== 0n
  ) {
    throw new Error(
      `${label}: page-fault diagnostics look invalid: error=0x${excError.toString(16)} cr2=0x${excCr2.toString(16)} rip=0x${excRip.toString(16)} cs=0x${excCs.toString(16)} rsp=0x${excRsp.toString(16)}`,
    );
  }

  const exceptionIndex = log.indexOf('RUSTYOS_KERNEL_EXCEPTION vector=14');
  const registersIndex = log.indexOf('RUSTYOS_KERNEL_REGISTERS');
  const faultTestIndex = log.indexOf('RUSTYOS_KERNEL_FAULT_TEST');
  const registers = parseRegisterMarker(log);
  if (!registers) throw new Error(`${label}: serial log has no valid register dump marker`);
  if (registers.rax !== 0x1000n || registers.rsp !== excRsp) {
    throw new Error(
      `${label}: register dump does not match the page fault: rax=0x${registers.rax.toString(16)} rsp=0x${registers.rsp.toString(16)} expected_rsp=0x${excRsp.toString(16)}`,
    );
  }
  if (!(exceptionIndex >= 0 && exceptionIndex < registersIndex && registersIndex < faultTestIndex)) {
    throw new Error(`${label}: exception, register, and fault-test markers are out of order`);
  }

  const faultTest = log.match(
    /RUSTYOS_KERNEL_FAULT_TEST ok=true vector=14 name=page-fault cr2=0x([0-9a-f]+) error=0x([0-9a-f]+) recovered=true cs=0x([0-9a-f]+) rip=0x([0-9a-f]+) rflags=0x([0-9a-f]+) rsp=0x([0-9a-f]+)/,
  );
  if (!faultTest) throw new Error(`${label}: serial log has no valid fault test marker`);
  const faultCr2 = BigInt(`0x${faultTest[1]}`);
  const faultError = BigInt(`0x${faultTest[2]}`);
  const faultCs = parseInt(faultTest[3], 16);
  const faultRip = BigInt(`0x${faultTest[4]}`);
  const faultRflags = BigInt(`0x${faultTest[5]}`);
  const faultRsp = BigInt(`0x${faultTest[6]}`);
  if (
    faultCr2 !== excCr2 ||
    faultError !== excError ||
    faultCs !== excCs ||
    faultRip !== excRip ||
    faultRflags !== excRflags ||
    faultRsp !== excRsp
  ) {
    throw new Error(`${label}: fault test record does not match the exception diagnostics`);
  }

  return {
    width,
    height,
    bpp,
    entries,
    usableBytes,
    totalFrames,
    regions,
    mapped2m,
    mapped4k,
    timerTicks,
  };
}

function verifyFatalMarkers(log, label) {
  if (log.includes('ok=false')) {
    throw new Error(`${label}: fatal kernel reported a failed check\n${log.slice(-1600)}`);
  }
  if (log.includes('RUSTYOS_KERNEL_HALT')) {
    throw new Error(`${label}: fatal kernel unexpectedly reached RUSTYOS_KERNEL_HALT`);
  }
  if (log.includes('RUSTYOS_KERNEL_BOOT ')) {
    throw new Error(`${label}: fatal kernel printed the normal boot marker`);
  }
  const fatal = log.match(
    /RUSTYOS_KERNEL_EXCEPTION vector=8 name=double-fault error=0x([0-9a-f]+) rip=0x([0-9a-f]+) cs=0x([0-9a-f]+) rflags=0x([0-9a-f]+) cr2=0x([0-9a-f]+) rsp=0x([0-9a-f]+) recovered=false/,
  );
  if (!fatal) throw new Error(`${label}: serial log has no valid double-fault diagnostic marker`);
  const fatalError = BigInt(`0x${fatal[1]}`);
  const fatalRip = BigInt(`0x${fatal[2]}`);
  const fatalCs = parseInt(fatal[3], 16);
  const fatalRflags = BigInt(`0x${fatal[4]}`);
  const fatalCr2 = BigInt(`0x${fatal[5]}`);
  const fatalRsp = BigInt(`0x${fatal[6]}`);
  if (
    fatalError !== 0n ||
    fatalCr2 !== 0n ||
    fatalCs !== 0x8 ||
    fatalRip < 0xffffffff80000000n ||
    fatalRflags === 0n ||
    fatalRsp !== 0n
  ) {
    throw new Error(
      `${label}: double-fault diagnostics look invalid: error=0x${fatalError.toString(16)} rip=0x${fatalRip.toString(16)} cs=0x${fatalCs.toString(16)} cr2=0x${fatalCr2.toString(16)} rsp=0x${fatalRsp.toString(16)}`,
    );
  }
  const fatalIndex = log.indexOf('RUSTYOS_KERNEL_FATAL_TEST armed=true mode=double-fault');
  const exceptionIndex = log.indexOf('RUSTYOS_KERNEL_EXCEPTION vector=8');
  const registers = parseRegisterMarker(log, exceptionIndex >= 0 ? exceptionIndex : fatalIndex);
  if (!registers) throw new Error(`${label}: fatal log has no valid register dump marker`);
  if (registers.rsp !== 0n) {
    throw new Error(`${label}: fatal register dump RSP is not 0: 0x${registers.rsp.toString(16)}`);
  }
  const panic = log.match(
    /RUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x([0-9a-f]+) rip=0x([0-9a-f]+) cr2=0x([0-9a-f]+)/,
  );
  if (!panic) throw new Error(`${label}: fatal log has no valid panic marker`);
  if (BigInt(`0x${panic[1]}`) !== fatalError || BigInt(`0x${panic[2]}`) !== fatalRip || BigInt(`0x${panic[3]}`) !== fatalCr2) {
    throw new Error(`${label}: panic marker does not match the double-fault diagnostics`);
  }
  const registersIndex = log.indexOf('RUSTYOS_KERNEL_REGISTERS', Math.max(exceptionIndex, 0));
  const panicIndex = log.indexOf('RUSTYOS_KERNEL_PANIC');
  if (!(fatalIndex >= 0 && fatalIndex < exceptionIndex && exceptionIndex < registersIndex && registersIndex < panicIndex)) {
    throw new Error(`${label}: fatal test, double-fault, register, and panic markers are out of order`);
  }
  return { rip: fatalRip };
}

const SAMPLE_LOG = [
  'RUSTYOS_KERNEL_START',
  'RUSTYOS_KERNEL_BASE_REVISION requested=3 ok=true',
  'RUSTYOS_KERNEL_BOOTLOADER ok=true name=Limine version=12.12.0',
  'RUSTYOS_KERNEL_FRAMEBUFFER ok=true count=1 width=1280 height=800 bpp=32 pitch=5120',
  'RUSTYOS_KERNEL_MEMMAP ok=true entries=16 usable_bytes=266985472',
  'RUSTYOS_KERNEL_HHDM ok=true offset=0xffff800000000000',
  'RUSTYOS_KERNEL_PMM_INIT ok=true page_size=4096 total_frames=65181 free_frames=65181',
  'RUSTYOS_KERNEL_PMM_TEST ok=true first=0xfe00000 second=0xfdff000 aligned=true distinct=true zeroed=true readback=true reused=true free_restored=true free_frames=65181 total_frames=65181',
  'RUSTYOS_KERNEL_PAGING_MAP ok=true regions=11 mapped_2m=126 mapped_4k=32 hhdm_2m=true kernel_text=true kernel_rodata=true kernel_data=true',
  'RUSTYOS_KERNEL_PAGING_SWITCH ok=true cr3=0xfd00000 pml4=0xfd00000',
  'RUSTYOS_KERNEL_PAGING_TEST ok=true virt=0xffffa00000000000 phys=0xfcef000 translated=true readback=true unmapped=true reused=true free_frames=65175',
  'RUSTYOS_KERNEL_GDT_TSS ok=true gdt_limit=39 gdt_base=0xffffffff80006000 tss_base=0xffffffff80007000 ist1_top=0xffffffff80008000 cs=0x8 tr=0x18',
  'RUSTYOS_KERNEL_IDT ok=true entries=256 handlers=48 limit=4095 base=0xffffffff80002100 cs=0x8',
  'RUSTYOS_KERNEL_PIC ok=true master_vector=32 slave_vector=40 master_mask=0xfe slave_mask=0xff',
  'RUSTYOS_KERNEL_TIMER_INIT ok=true frequency_hz=100 divisor=11931 vector=32 irq=0',
  'RUSTYOS_KERNEL_TIMER_TEST ok=true ticks=12 target=10 vector=32 interrupts_enabled=true monotonic=true',
  'RUSTYOS_KERNEL_EXCEPTION vector=14 name=page-fault error=0x0 rip=0xffffffff80001234 cs=0x8 rflags=0x246 cr2=0x1000 rsp=0xffff80000fffe000 recovered=true',
  'RUSTYOS_KERNEL_REGISTERS rax=0x1000 rbx=0x0 rcx=0x1869f rdx=0x3f8 rsi=0xffffffff80004c00 rdi=0x65 rbp=0xffff80000fffdf00 rsp=0xffff80000fffe000 r8=0x0 r9=0xffffffff r10=0x0 r11=0x60000020 r12=0x1 r13=0x2 r14=0x1 r15=0xffffffff80004000',
  'RUSTYOS_KERNEL_FAULT_TEST ok=true vector=14 name=page-fault cr2=0x1000 error=0x0 recovered=true cs=0x8 rip=0xffffffff80001234 rflags=0x246 rsp=0xffff80000fffe000',
  'RUSTYOS_KERNEL_BOOT ok=true',
  'RUSTYOS_KERNEL_HALT',
  '',
].join('\n');

const FATAL_SAMPLE_LOG = [
  'RUSTYOS_KERNEL_FATAL_TEST armed=true mode=double-fault',
  'RUSTYOS_KERNEL_EXCEPTION vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0 cs=0x8 rflags=0x246 cr2=0x0 rsp=0x0 recovered=false',
  'RUSTYOS_KERNEL_REGISTERS rax=0x0 rbx=0x0 rcx=0x0 rdx=0x0 rsi=0x0 rdi=0x0 rbp=0x0 rsp=0x0 r8=0x0 r9=0x0 r10=0x0 r11=0x0 r12=0x0 r13=0x0 r14=0x0 r15=0x0',
  'RUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0 cr2=0x0',
  '',
].join('\n');

function selfTest() {
  verifyMarkers(SAMPLE_LOG, 'self-test');
  const badCases = [
    ['missing halt', SAMPLE_LOG.replace('RUSTYOS_KERNEL_HALT', '')],
    ['missing marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_BOOTLOADER', 'RUSTYOS_KERNEL_OTHER')],
    ['failed check', SAMPLE_LOG.replace('RUSTYOS_KERNEL_BOOT ok=true', 'RUSTYOS_KERNEL_BOOT ok=false')],
    ['panic', `${SAMPLE_LOG}RUSTYOS_KERNEL_PANIC boom\n`],
    ['bad framebuffer', SAMPLE_LOG.replace('width=1280', 'width=0')],
    ['bad memmap', SAMPLE_LOG.replace('usable_bytes=266985472', 'usable_bytes=0')],
    ['missing pmm init', SAMPLE_LOG.replace('RUSTYOS_KERNEL_PMM_INIT', 'RUSTYOS_KERNEL_OTHER')],
    [
      'bad pmm init counts',
      SAMPLE_LOG.replace('total_frames=65181 free_frames=65181', 'total_frames=65181 free_frames=65180'),
    ],
    [
      'bad pmm test flag',
      SAMPLE_LOG.replace('reused=true free_restored=true', 'reused=false free_restored=true'),
    ],
    [
      'bad pmm test free count',
      SAMPLE_LOG.replace('free_frames=65181 total_frames=65181', 'free_frames=65180 total_frames=65181'),
    ],
    ['bad paging map 2m', SAMPLE_LOG.replace('mapped_2m=126', 'mapped_2m=0')],
    ['bad paging map 4k', SAMPLE_LOG.replace('mapped_4k=32', 'mapped_4k=0')],
    ['bad hhdm 2m probe', SAMPLE_LOG.replace('hhdm_2m=true', 'hhdm_2m=false')],
    ['bad kernel rodata mapping', SAMPLE_LOG.replace('kernel_rodata=true', 'kernel_rodata=false')],
    [
      'bad paging switch cr3',
      SAMPLE_LOG.replace('cr3=0xfd00000 pml4=0xfd00000', 'cr3=0xfd00000 pml4=0xfd01000'),
    ],
    [
      'bad paging test flag',
      SAMPLE_LOG.replace('unmapped=true reused=true', 'unmapped=false reused=true'),
    ],
    ['missing paging test', SAMPLE_LOG.replace('RUSTYOS_KERNEL_PAGING_TEST', 'RUSTYOS_KERNEL_OTHER')],
    ['bad gdt limit', SAMPLE_LOG.replace('gdt_limit=39', 'gdt_limit=0')],
    ['bad gdt tr', SAMPLE_LOG.replace('tr=0x18', 'tr=0x0')],
    ['missing gdt tss', SAMPLE_LOG.replace('RUSTYOS_KERNEL_GDT_TSS', 'RUSTYOS_KERNEL_OTHER')],
    ['bad idt limit', SAMPLE_LOG.replace('limit=4095', 'limit=0')],
    ['bad idt handler count', SAMPLE_LOG.replace('handlers=48', 'handlers=47')],
    ['bad idt cs', SAMPLE_LOG.replace('base=0xffffffff80002100 cs=0x8', 'base=0xffffffff80002100 cs=0x28')],
    ['bad pic master vector', SAMPLE_LOG.replace('master_vector=32', 'master_vector=31')],
    ['bad timer init divisor', SAMPLE_LOG.replace('divisor=11931', 'divisor=0')],
    ['bad timer test ticks', SAMPLE_LOG.replace('ticks=12 target=10', 'ticks=9 target=10')],
    [
      'bad timer test interrupts disabled',
      SAMPLE_LOG.replace('interrupts_enabled=true monotonic=true', 'interrupts_enabled=false monotonic=true'),
    ],
    ['missing exception diagnostics', SAMPLE_LOG.replace('RUSTYOS_KERNEL_EXCEPTION', 'RUSTYOS_KERNEL_OTHER')],
    ['bad exception cr2', SAMPLE_LOG.replace('cr2=0x1000 rsp=', 'cr2=0x2000 rsp=')],
    ['bad fault test recovery', SAMPLE_LOG.replace('recovered=true cs=0x8', 'recovered=false cs=0x8')],
    ['bad exception cs', SAMPLE_LOG.replace('cs=0x8 rflags=0x246 cr2=0x1000', 'cs=0x28 rflags=0x246 cr2=0x1000')],
    ['missing registers', SAMPLE_LOG.replace('RUSTYOS_KERNEL_REGISTERS', 'RUSTYOS_KERNEL_OTHER')],
    ['bad registers rax', SAMPLE_LOG.replace('RUSTYOS_KERNEL_REGISTERS rax=0x1000', 'RUSTYOS_KERNEL_REGISTERS rax=0x0')],
    ['bad registers rsp', SAMPLE_LOG.replace('rsp=0xffff80000fffe000 r8=', 'rsp=0xffff80000fffe008 r8=')],
    ['missing fault test', SAMPLE_LOG.replace('RUSTYOS_KERNEL_FAULT_TEST', 'RUSTYOS_KERNEL_OTHER')],
  ];
  for (const [name, log] of badCases) {
    let rejected = false;
    try {
      verifyMarkers(log, name);
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error(`self-test case '${name}' was accepted`);
  }
  verifyFatalMarkers(FATAL_SAMPLE_LOG, 'self-test fatal');
  const fatalBadCases = [
    ['fatal missing panic', FATAL_SAMPLE_LOG.replace('RUSTYOS_KERNEL_PANIC', 'RUSTYOS_KERNEL_OTHER')],
    ['fatal extra halt', `${FATAL_SAMPLE_LOG}RUSTYOS_KERNEL_HALT\n`],
    ['fatal normal boot marker', `${FATAL_SAMPLE_LOG}RUSTYOS_KERNEL_BOOT ok=true\n`],
    ['fatal recovered', FATAL_SAMPLE_LOG.replace('recovered=false', 'recovered=true')],
    ['fatal bad cs', FATAL_SAMPLE_LOG.replace('cs=0x8 rflags=0x246', 'cs=0x28 rflags=0x246')],
    ['fatal bad vector', FATAL_SAMPLE_LOG.replace('vector=8 name=double-fault', 'vector=14 name=page-fault')],
    ['fatal missing registers', FATAL_SAMPLE_LOG.replace('RUSTYOS_KERNEL_REGISTERS', 'RUSTYOS_KERNEL_OTHER')],
    ['fatal bad registers rsp', FATAL_SAMPLE_LOG.replace('rsp=0x0 r8=', 'rsp=0x10 r8=')],
    ['fatal bad panic rip', FATAL_SAMPLE_LOG.replace('RUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0', 'RUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x0 rip=0xffffffff800025c2')],
    ['fatal wrong order', FATAL_SAMPLE_LOG.replace('RUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0 cr2=0x0\n', '').replace('RUSTYOS_KERNEL_FATAL_TEST armed=true mode=double-fault\n', 'RUSTYOS_KERNEL_FATAL_TEST armed=true mode=double-fault\nRUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0 cr2=0x0\n')],
  ];
  for (const [name, log] of fatalBadCases) {
    let rejected = false;
    try {
      verifyFatalMarkers(log, name);
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error(`self-test case '${name}' was accepted`);
  }
  console.log('PASS: kernel marker self-test');
}

async function bootMode({
  label,
  firmware,
  iso,
  tempDir,
  ovmfCode,
  ovmfVars,
  expectPanic = false,
  serialKey = firmware,
}) {
  const serialFile = path.join(tempDir, `serial-${serialKey}.log`);
  const args = [
    '-machine', 'q35', ...tcgCpuArgs(qemuAccel), '-m', '256', '-smp', '1', '-nic', 'none',
    '-display', 'none', '-no-reboot',
    '-serial', `file:${serialFile.replace(/\\/g, '/')}`,
    '-cdrom', iso,
  ];
  if (firmware === 'uefi') {
    args.push('-drive', `if=pflash,format=raw,readonly=on,unit=0,file=${ovmfCode.replace(/\\/g, '/')}`);
    if (ovmfVars) {
      const varsCopy = path.join(tempDir, 'ovmf-vars.fd');
      fs.copyFileSync(ovmfVars, varsCopy);
      args.push('-drive', `if=pflash,format=raw,unit=1,file=${varsCopy.replace(/\\/g, '/')}`);
    }
  } else {
    args.push('-boot', 'd');
  }
  if (qemuL) args.unshift('-L', qemuL);
  if (qemuAccel) args.unshift('-accel', qemuAccel);

  let child = null;
  let exited = null;
  let spawnError = null;
  let qemuStderr = '';
  let serialText = '';
  const readSerial = () => {
    try {
      if (fs.existsSync(serialFile)) serialText = fs.readFileSync(serialFile, 'latin1');
    } catch {
      // QEMU may be creating or flushing the file; try again next loop.
    }
    return cleanText(serialText);
  };

  try {
    const start = Date.now();
    child = spawn(qemuBin, args, { cwd: tempDir, stdio: ['ignore', 'ignore', 'pipe'] });
    child.on('error', (error) => { spawnError = error; });
    child.on('exit', (code, signal) => { exited = { code, signal }; });
    child.stderr.on('data', (chunk) => { qemuStderr += chunk.toString(); });

    let haltedAt = 0;
    let panickedAt = 0;
    const deadline = start + timeoutMs;
    while (Date.now() < deadline) {
      const log = readSerial();
      if (log.includes('RUSTYOS_KERNEL_HALT')) {
        haltedAt = Date.now();
        break;
      }
      if (log.includes('RUSTYOS_KERNEL_PANIC')) {
        panickedAt = Date.now();
        break;
      }
      if (spawnError) fail(`${label}: cannot start QEMU (${qemuBin}): ${spawnError.message}`);
      if (exited) fail(`${label}: QEMU exited early (code ${exited.code}, signal ${exited.signal})`);
      await sleep(50);
    }
    const log = readSerial();
    if (expectPanic) {
      if (!panickedAt) fail(`${label}: timeout waiting for RUSTYOS_KERNEL_PANIC\n${log.slice(-1600)}`);
      verifyFatalMarkers(log, label);
    } else {
      if (panickedAt) fail(`${label}: custom kernel panic detected\n${log.slice(-1600)}`);
      const info = verifyMarkers(log, label);
      if (!haltedAt) fail(`${label}: boot did not complete in time`);
      console.log(
        `${label} booted in ${haltedAt - start} ms: Limine, ${info.width}x${info.height} ${info.bpp}bpp framebuffer, ${info.entries} memory map entries, ${Math.round(info.usableBytes / (1024 * 1024))} MiB usable, ${info.totalFrames} frames, ${info.regions} HHDM regions (${info.mapped2m}x2MiB + ${info.mapped4k}x4KiB), CR3 switch and paging test passed, ${info.timerTicks} timer ticks, GDT/TSS/IST1 and IDT loaded, ${info.bpp > 0 ? 'page-fault diagnostics and registers recovered' : 'fault recovery'}`,
      );
    }

    try { child.kill(); } catch {}
    const killDeadline = Date.now() + 5000;
    while (!exited && Date.now() < killDeadline) await sleep(50);

    if (expectPanic) {
      console.log(
        `${label} hit a fatal double fault after ${panickedAt - start} ms: IST1 stack, diagnostics, register dump, and panic marker verified`,
      );
    }
    return log;
  } catch (error) {
    const log = readSerial();
    if (log) fs.writeFileSync(path.join(artifactsDir, `qemu-kernel-boot-${serialKey}-failed.log`), log);
    if (qemuStderr.trim()) console.error(`--- qemu ${serialKey} stderr ---\n${qemuStderr.slice(-800)}`);
    if (log) console.error(`--- ${serialKey} serial tail ---\n${log.slice(-1600)}`);
    throw error;
  } finally {
    try { if (child && !exited) child.kill(); } catch {}
    if (child) {
      const killDeadline = Date.now() + 5000;
      while (!exited && Date.now() < killDeadline) await sleep(50);
    }
  }
}

function buildKernelIso(label, kernelBin, iso, workDir) {
  const isoOutput = run(label, 'cargo', [
    'run',
    '--release',
    '--locked',
    '-p',
    'rustyos-image-builder',
    '--',
    'kernel-iso',
    '--kernel-bin',
    kernelBin,
    '--out',
    iso,
    '--work-dir',
    workDir,
    '--cache-dir',
    path.join(repo, 'build', 'cache'),
    '--json',
  ], { env: { ...process.env, CARGO_TARGET_DIR: path.join(repo, 'target') } });
  let isoResult;
  try {
    isoResult = JSON.parse(isoOutput.trim().split(/\r?\n/).pop() || '');
  } catch {
    fail(`${label} did not print JSON: ${isoOutput.slice(-800)}`);
  }
  if (!fs.existsSync(iso) || fs.statSync(iso).size <= 0) fail('kernel ISO was not written');
  return isoResult;
}

async function main() {
  fs.mkdirSync(artifactsDir, { recursive: true });
  const targetDir = path.join(repo, 'target');
  const buildEnv = { ...process.env, CARGO_TARGET_DIR: targetDir, RUSTYOS_KERNEL_FAULT_TEST: '0' };
  const kernelOutDir = path.join(targetDir, 'x86_64-unknown-none', 'release');
  const kernelBuildArgs = [
    'build',
    '--release',
    '--manifest-path',
    path.join(repo, 'kernel', 'Cargo.toml'),
    '--target',
    'x86_64-unknown-none',
    '--locked',
  ];

  run('custom kernel build', 'cargo', kernelBuildArgs, { env: buildEnv });
  const kernelBin = [
    path.join(kernelOutDir, 'rustyos-kernel'),
    path.join(kernelOutDir, 'rustyos-kernel.exe'),
  ].find((candidate) => fs.existsSync(candidate));
  if (!kernelBin) fail(`custom kernel binary was not produced in ${kernelOutDir}`);

  const fatalTargetDir = path.join(targetDir, 'kernel-fatal-test');
  const fatalBuildEnv = {
    ...process.env,
    CARGO_TARGET_DIR: fatalTargetDir,
    RUSTYOS_KERNEL_FAULT_TEST: '1',
  };
  run('fatal kernel build', 'cargo', kernelBuildArgs, { env: fatalBuildEnv });
  const fatalKernelOutDir = path.join(fatalTargetDir, 'x86_64-unknown-none', 'release');
  const fatalKernelBin = [
    path.join(fatalKernelOutDir, 'rustyos-kernel'),
    path.join(fatalKernelOutDir, 'rustyos-kernel.exe'),
  ].find((candidate) => fs.existsSync(candidate));
  if (!fatalKernelBin) fail(`fatal kernel binary was not produced in ${fatalKernelOutDir}`);

  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-kernel-'));
  try {
    const iso = path.join(tempDir, 'rustyos-kernel.iso');
    const isoResult = buildKernelIso('kernel ISO build', kernelBin, iso, path.join(tempDir, 'work'));
    const fatalIso = path.join(tempDir, 'rustyos-kernel-fatal.iso');
    const fatalIsoResult = buildKernelIso(
      'fatal kernel ISO build',
      fatalKernelBin,
      fatalIso,
      path.join(tempDir, 'work-fatal'),
    );

    const { code: ovmfCode, vars: ovmfVars } = findOvmf();

    const biosLog = await bootMode({
      label: 'legacy BIOS',
      firmware: 'bios',
      iso,
      tempDir,
    });
    const uefiLog = await bootMode({
      label: 'UEFI',
      firmware: 'uefi',
      iso,
      tempDir,
      ovmfCode,
      ovmfVars,
    });
    const fatalLog = await bootMode({
      label: 'legacy BIOS fatal double-fault',
      firmware: 'bios',
      iso: fatalIso,
      tempDir,
      expectPanic: true,
      serialKey: 'fatal',
    });
    fs.writeFileSync(
      path.join(artifactsDir, 'qemu-kernel-boot.log'),
      `=== legacy BIOS ===\n${biosLog}\n=== UEFI ===\n${uefiLog}\n=== legacy BIOS fatal double-fault ===\n${fatalLog}\n`,
    );
    console.log(`kernel ISO: ${isoResult.iso_bytes} bytes, kernel ${isoResult.kernel_bytes} bytes; fatal kernel ${fatalIsoResult.kernel_bytes} bytes`);
    console.log('PASS: QEMU custom kernel boot test (BIOS, UEFI, fatal double-fault)');
  } finally {
    for (let attempt = 0; attempt < 10; attempt++) {
      try {
        fs.rmSync(tempDir, { recursive: true, force: true });
        break;
      } catch {
        await sleep(200);
      }
    }
  }
}

if (process.argv.includes('--self-test')) {
  try {
    selfTest();
  } catch (error) {
    console.error(`FAIL: ${error.message}`);
    process.exitCode = 1;
  }
} else {
  main().catch((error) => {
    if (!process.exitCode) process.exitCode = 1;
    if (error && error.message && !`${error.message}`.startsWith('FAIL:')) {
      console.error(`FAIL: ${error.message}`);
    }
  });
}
