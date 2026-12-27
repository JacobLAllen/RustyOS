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

  return { width, height, bpp, entries, usableBytes, totalFrames, regions, mapped2m, mapped4k };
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
  'RUSTYOS_KERNEL_BOOT ok=true',
  'RUSTYOS_KERNEL_HALT',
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
  console.log('PASS: kernel marker self-test');
}

async function bootMode({ label, firmware, iso, tempDir, ovmfCode, ovmfVars }) {
  const serialFile = path.join(tempDir, `serial-${firmware}.log`);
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
    const deadline = start + timeoutMs;
    while (Date.now() < deadline) {
      const log = readSerial();
      if (log.includes('RUSTYOS_KERNEL_HALT')) {
        haltedAt = Date.now();
        break;
      }
      if (log.includes('RUSTYOS_KERNEL_PANIC')) break;
      if (spawnError) fail(`${label}: cannot start QEMU (${qemuBin}): ${spawnError.message}`);
      if (exited) fail(`${label}: QEMU exited early (code ${exited.code}, signal ${exited.signal})`);
      await sleep(50);
    }
    const log = readSerial();
    if (!haltedAt && log.includes('RUSTYOS_KERNEL_PANIC')) {
      fail(`${label}: custom kernel panic detected\n${log.slice(-1600)}`);
    }
    const info = verifyMarkers(log, label);
    if (!haltedAt) fail(`${label}: boot did not complete in time`);

    try { child.kill(); } catch {}
    const killDeadline = Date.now() + 5000;
    while (!exited && Date.now() < killDeadline) await sleep(50);

    console.log(
      `${label} booted in ${haltedAt - start} ms: Limine, ${info.width}x${info.height} ${info.bpp}bpp framebuffer, ${info.entries} memory map entries, ${Math.round(info.usableBytes / (1024 * 1024))} MiB usable, ${info.totalFrames} frames, ${info.regions} HHDM regions (${info.mapped2m}x2MiB + ${info.mapped4k}x4KiB), CR3 switch and paging test passed`,
    );
    return log;
  } catch (error) {
    const log = readSerial();
    if (log) fs.writeFileSync(path.join(artifactsDir, `qemu-kernel-boot-${firmware}-failed.log`), log);
    if (qemuStderr.trim()) console.error(`--- qemu ${firmware} stderr ---\n${qemuStderr.slice(-800)}`);
    if (log) console.error(`--- ${firmware} serial tail ---\n${log.slice(-1600)}`);
    throw error;
  } finally {
    try { if (child && !exited) child.kill(); } catch {}
    if (child) {
      const killDeadline = Date.now() + 5000;
      while (!exited && Date.now() < killDeadline) await sleep(50);
    }
  }
}

async function main() {
  fs.mkdirSync(artifactsDir, { recursive: true });
  const targetDir = path.join(repo, 'target');
  const buildEnv = { ...process.env, CARGO_TARGET_DIR: targetDir };
  const kernelOutDir = path.join(targetDir, 'x86_64-unknown-none', 'release');

  run('custom kernel build', 'cargo', [
    'build',
    '--release',
    '--manifest-path',
    path.join(repo, 'kernel', 'Cargo.toml'),
    '--target',
    'x86_64-unknown-none',
    '--locked',
  ], { env: buildEnv });
  const kernelBin = [
    path.join(kernelOutDir, 'rustyos-kernel'),
    path.join(kernelOutDir, 'rustyos-kernel.exe'),
  ].find((candidate) => fs.existsSync(candidate));
  if (!kernelBin) fail(`custom kernel binary was not produced in ${kernelOutDir}`);

  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-kernel-'));
  try {
    const iso = path.join(tempDir, 'rustyos-kernel.iso');
    const isoOutput = run('kernel ISO build', 'cargo', [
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
      path.join(tempDir, 'work'),
      '--cache-dir',
      path.join(repo, 'build', 'cache'),
      '--json',
    ]);
    let isoResult;
    try {
      isoResult = JSON.parse(isoOutput.trim().split(/\r?\n/).pop() || '');
    } catch {
      fail(`kernel ISO builder did not print JSON: ${isoOutput.slice(-800)}`);
    }
    if (!fs.existsSync(iso) || fs.statSync(iso).size <= 0) fail('kernel ISO was not written');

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
    fs.writeFileSync(
      path.join(artifactsDir, 'qemu-kernel-boot.log'),
      `=== legacy BIOS ===\n${biosLog}\n=== UEFI ===\n${uefiLog}\n`,
    );
    console.log(`kernel ISO: ${isoResult.iso_bytes} bytes, kernel ${isoResult.kernel_bytes} bytes`);
    console.log('PASS: QEMU custom kernel boot test');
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
