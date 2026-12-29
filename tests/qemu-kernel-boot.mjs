#!/usr/bin/env node
// RustyOS experimental custom-kernel QEMU boot check.
//
// Builds the separate `kernel/` Limine-protocol crate, wraps it in a minimal
// Limine ISO with `rustyos-image-builder kernel-iso`, boots it under both
// legacy BIOS/SeaBIOS and UEFI/OVMF in QEMU, and asserts the startup markers
// on serial. The boot check also drives the QEMU monitor to take screenshots
// and verifies the framebuffer splash screen and the fatal double-fault panic
// screen pixels. The Linux-based RustyOS desktop image is not modified or
// booted.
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
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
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

function getFreePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const port = server.address().port;
      server.close(() => resolve(port));
    });
  });
}

function connectTcp(port, connectTimeoutMs = 15000) {
  const start = Date.now();
  return new Promise((resolve, reject) => {
    const attempt = () => {
      const socket = net.connect(port, '127.0.0.1');
      socket.once('connect', () => resolve(socket));
      socket.once('error', () => {
        socket.destroy();
        if (Date.now() - start > connectTimeoutMs) {
          reject(new Error(`TCP connect to 127.0.0.1:${port} timed out`));
        } else {
          setTimeout(attempt, 50);
        }
      });
    };
    attempt();
  });
}

function crc32(buf) {
  let crc = 0xffffffff;
  for (const byte of buf) {
    crc ^= byte;
    for (let i = 0; i < 8; i++) {
      crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length, 0);
  const typeAndData = Buffer.concat([Buffer.from(type, 'latin1'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(typeAndData), 0);
  return Buffer.concat([length, typeAndData, crc]);
}

// True when a binary PPM (P6) screendump has a complete header and full pixel payload.
function ppmFileReady(file) {
  try {
    const buf = fs.readFileSync(file);
    let i = 0;
    const header = [];
    while (header.length < 4) {
      while (i < buf.length && [10, 13, 32, 9].includes(buf[i])) i++;
      if (i >= buf.length) return false;
      if (buf[i] === 35) {
        while (i < buf.length && buf[i] !== 10) i++;
        continue;
      }
      let token = '';
      while (i < buf.length && buf[i] > 32) token += String.fromCharCode(buf[i++]);
      if (i >= buf.length) return false;
      header.push(token);
    }
    i++;
    const width = Number(header[1]);
    const height = Number(header[2]);
    if (header[0] !== 'P6' || Number(header[3]) !== 255 || !(width > 0) || !(height > 0)) {
      return false;
    }
    return buf.length >= i + width * height * 3;
  } catch {
    return false;
  }
}

// Parse a binary PPM (P6) monitor screendump and encode it as an 8-bit RGB PNG.
function parsePpm(buf) {
  const header = [];
  let i = 0;
  while (header.length < 4) {
    while (i < buf.length && [10, 13, 32, 9].includes(buf[i])) i++;
    if (buf[i] === 35) {
      while (i < buf.length && buf[i] !== 10) i++;
      continue;
    }
    let token = '';
    while (i < buf.length && buf[i] > 32) token += String.fromCharCode(buf[i++]);
    header.push(token);
  }
  i++;
  const [magic, widthText, heightText, maxText] = header;
  const width = Number(widthText);
  const height = Number(heightText);
  if (magic !== 'P6' || Number(maxText) !== 255 || !(width > 0) || !(height > 0)) {
    fail(`unsupported PPM screendump header: ${header.join(' ')}`);
  }
  const rgb = buf.subarray(i, i + width * height * 3);
  if (rgb.length < width * height * 3) fail('truncated PPM screendump');
  const stride = width * 3;
  const raw = Buffer.alloc(height * (1 + stride));
  for (let y = 0; y < height; y++) {
    raw[y * (1 + stride)] = 0;
    rgb.copy(raw, y * (1 + stride) + 1, y * stride, (y + 1) * stride);
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  return {
    width,
    height,
    rgb,
    png: Buffer.concat([
      Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
      pngChunk('IHDR', ihdr),
      pngChunk('IDAT', zlib.deflateSync(raw)),
      pngChunk('IEND', Buffer.alloc(0)),
    ]),
  };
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

const DEFAULT_VOLUME_EXPECTATION = {
  fresh: true,
  bootCount: 1,
  previousCount: 0,
  persisted: false,
  generation: 10,
  files: 1,
};

function parseVirtioBlkMarker(log, label) {
  const match = log.match(
    /RUSTYOS_KERNEL_VIRTIO_BLK ok=true pci=([0-9a-f]{2}):([0-9a-f]{2})\.(\d) io=0x([0-9a-f]+) capacity_sectors=(\d+) blocks=(\d+) queue_size=(\d+) flush=(true|false) features=0x([0-9a-f]+)/,
  );
  if (!match) throw new Error(`${label}: serial log has no valid virtio-blk marker`);
  const info = {
    bus: parseInt(match[1], 16),
    slot: parseInt(match[2], 16),
    function: Number(match[3]),
    ioBase: parseInt(match[4], 16),
    capacitySectors: Number(match[5]),
    blocks: Number(match[6]),
    queueSize: Number(match[7]),
    flush: match[8] === 'true',
    features: BigInt(`0x${match[9]}`),
  };
  if (
    info.bus > 7 ||
    info.slot > 31 ||
    info.function > 7 ||
    info.ioBase < 0x100 ||
    info.ioBase > 0xfffc ||
    info.ioBase % 4 !== 0 ||
    info.capacitySectors !== 8192 ||
    info.blocks !== 1024 ||
    info.queueSize !== 256 ||
    !info.flush ||
    (info.features & 0x200n) === 0n
  ) {
    throw new Error(
      `${label}: virtio-blk marker looks invalid: pci=${info.bus.toString(16)}:${info.slot.toString(16)}.${info.function} io=0x${info.ioBase.toString(16)} capacity=${info.capacitySectors} blocks=${info.blocks} queue=${info.queueSize} flush=${info.flush} features=0x${info.features.toString(16)}`,
    );
  }
  return info;
}

function parseVolumeMarker(log, label, expected = DEFAULT_VOLUME_EXPECTATION) {
  const match = log.match(
    /RUSTYOS_KERNEL_VOLUME ok=true fresh=(true|false) total_blocks=(\d+) block_size=(\d+) journal_entries=(\d+) generation=(\d+) files=(\d+) boot_count=(\d+) previous_count=(\d+) persisted=(true|false) api_checks=(\d+) api_ok=(true|false) crash_cases=(\d+) crash_ok=(true|false) corrupt_rejected=(\d+) corrupt_ok=(true|false) sync_ok=(true|false)/,
  );
  if (!match) throw new Error(`${label}: serial log has no valid volume marker`);
  const info = {
    fresh: match[1] === 'true',
    totalBlocks: Number(match[2]),
    blockSize: Number(match[3]),
    journalEntries: Number(match[4]),
    generation: Number(match[5]),
    files: Number(match[6]),
    bootCount: Number(match[7]),
    previousCount: Number(match[8]),
    persisted: match[9] === 'true',
    apiChecks: Number(match[10]),
    apiOk: match[11] === 'true',
    crashCases: Number(match[12]),
    crashOk: match[13] === 'true',
    corruptRejected: Number(match[14]),
    corruptOk: match[15] === 'true',
    syncOk: match[16] === 'true',
  };
  if (
    info.totalBlocks !== 1024 ||
    info.blockSize !== 4096 ||
    info.journalEntries !== 20 ||
    info.files !== expected.files ||
    info.apiChecks !== 24 ||
    !info.apiOk ||
    info.crashCases !== 104 ||
    !info.crashOk ||
    info.corruptRejected !== 6 ||
    !info.corruptOk ||
    !info.syncOk ||
    info.fresh !== expected.fresh ||
    info.bootCount !== expected.bootCount ||
    info.previousCount !== expected.previousCount ||
    info.persisted !== expected.persisted ||
    info.generation !== expected.generation
  ) {
    throw new Error(
      `${label}: volume marker looks invalid: fresh=${info.fresh} total=${info.totalBlocks} block=${info.blockSize} journal=${info.journalEntries} generation=${info.generation} files=${info.files} boot=${info.bootCount} previous=${info.previousCount} persisted=${info.persisted} api=${info.apiChecks}/${info.apiOk} crash=${info.crashCases}/${info.crashOk} corrupt=${info.corruptRejected}/${info.corruptOk} sync=${info.syncOk} expected=${JSON.stringify(expected)}`,
    );
  }
  return info;
}

function parseUserFsMarker(log, label) {
  const match = log.match(
    /RUSTYOS_KERNEL_USER_FS ok=true code=(\d+) create_calls=(\d+) create_ok=(\d+) create_errors=(\d+) read_calls=(\d+) read_ok=(\d+) read_errors=(\d+) write_calls=(\d+) write_ok=(\d+) write_errors=(\d+) remove_calls=(\d+) remove_ok=(\d+) remove_errors=(\d+) stat_calls=(\d+) stat_ok=(\d+) stat_errors=(\d+) list_calls=(\d+) list_ok=(\d+) list_errors=(\d+) sync_calls=(\d+) sync_ok=(\d+) sync_errors=(\d+) bytes_read=(\d+) bytes_written=(\d+) fault_errors=(\d+) file_ok=(true|false) frames_before=(\d+) frames_after=(\d+) frame_leak=(\d+) heap_before=(\d+) heap_after=(\d+) heap_leak=(\d+) alive=(\d+) cr3_restored=(true|false) invariants=(true|false)/,
  );
  if (!match) throw new Error(`${label}: serial log has no valid user file-system marker`);
  const info = {
    code: Number(match[1]),
    createCalls: Number(match[2]),
    createOk: Number(match[3]),
    createErrors: Number(match[4]),
    readCalls: Number(match[5]),
    readOk: Number(match[6]),
    readErrors: Number(match[7]),
    writeCalls: Number(match[8]),
    writeOk: Number(match[9]),
    writeErrors: Number(match[10]),
    removeCalls: Number(match[11]),
    removeOk: Number(match[12]),
    removeErrors: Number(match[13]),
    statCalls: Number(match[14]),
    statOk: Number(match[15]),
    statErrors: Number(match[16]),
    listCalls: Number(match[17]),
    listOk: Number(match[18]),
    listErrors: Number(match[19]),
    syncCalls: Number(match[20]),
    syncOkCount: Number(match[21]),
    syncErrors: Number(match[22]),
    bytesRead: Number(match[23]),
    bytesWritten: Number(match[24]),
    faultErrors: Number(match[25]),
    fileOk: match[26] === 'true',
    framesBefore: Number(match[27]),
    framesAfter: Number(match[28]),
    frameLeak: Number(match[29]),
    heapBefore: Number(match[30]),
    heapAfter: Number(match[31]),
    heapLeak: Number(match[32]),
    alive: Number(match[33]),
    cr3Restored: match[34] === 'true',
    invariants: match[35] === 'true',
  };
  if (
    info.code !== 0x900d ||
    info.createCalls !== 3 ||
    info.createOk !== 2 ||
    info.createErrors !== 1 ||
    info.readCalls !== 7 ||
    info.readOk !== 5 ||
    info.readErrors !== 2 ||
    info.writeCalls !== 6 ||
    info.writeOk !== 3 ||
    info.writeErrors !== 3 ||
    info.removeCalls !== 2 ||
    info.removeOk !== 1 ||
    info.removeErrors !== 1 ||
    info.statCalls !== 2 ||
    info.statOk !== 1 ||
    info.statErrors !== 1 ||
    info.listCalls !== 4 ||
    info.listOk !== 3 ||
    info.listErrors !== 1 ||
    info.syncCalls !== 1 ||
    info.syncOkCount !== 1 ||
    info.syncErrors !== 0 ||
    info.bytesRead !== 60 ||
    info.bytesWritten !== 37 ||
    info.faultErrors !== 2 ||
    !info.fileOk ||
    info.framesBefore < 1 ||
    info.framesAfter !== info.framesBefore ||
    info.frameLeak !== 0 ||
    info.heapBefore < 1 ||
    info.heapAfter !== info.heapBefore ||
    info.heapLeak !== 0 ||
    info.alive !== 2 ||
    !info.cr3Restored ||
    !info.invariants
  ) {
    throw new Error(
      `${label}: user file-system marker looks invalid: code=${info.code} create=${info.createCalls}/${info.createOk}/${info.createErrors} read=${info.readCalls}/${info.readOk}/${info.readErrors} write=${info.writeCalls}/${info.writeOk}/${info.writeErrors} remove=${info.removeCalls}/${info.removeOk}/${info.removeErrors} stat=${info.statCalls}/${info.statOk}/${info.statErrors} list=${info.listCalls}/${info.listOk}/${info.listErrors} sync=${info.syncCalls}/${info.syncOkCount}/${info.syncErrors} bytes=${info.bytesRead}/${info.bytesWritten} faults=${info.faultErrors} file=${info.fileOk} frames=${info.framesBefore}->${info.framesAfter}/${info.frameLeak} heap=${info.heapBefore}->${info.heapAfter}/${info.heapLeak} alive=${info.alive} cr3=${info.cr3Restored} invariants=${info.invariants}`,
    );
  }
  return info;
}

function verifyMarkers(log, label, expectedVolume = DEFAULT_VOLUME_EXPECTATION) {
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
    'RUSTYOS_KERNEL_DISPLAY ok=true',
    'RUSTYOS_KERNEL_CONSOLE_TEST ok=true',
    'RUSTYOS_KERNEL_HEAP ok=true',
    'RUSTYOS_KERNEL_SYNC ok=true',
    'RUSTYOS_KERNEL_GDT_TSS ok=true',
    'RUSTYOS_KERNEL_IDT ok=true',
    'RUSTYOS_KERNEL_PIC ok=true',
    'RUSTYOS_KERNEL_TIMER_INIT ok=true',
    'RUSTYOS_KERNEL_TIMER_TEST ok=true',
    'RUSTYOS_KERNEL_FAULT_TEST ok=true',
    'RUSTYOS_KERNEL_SYNC_IRQ ok=true',
    'RUSTYOS_KERNEL_SCHED_INIT ok=true',
    'RUSTYOS_KERNEL_SCHED ok=true',
    'RUSTYOS_KERNEL_SCHED_PREEMPT ok=true',
    'RUSTYOS_KERNEL_FS ok=true',
    'RUSTYOS_KERNEL_VIRTIO_BLK ok=true',
    'RUSTYOS_KERNEL_VOLUME ok=true',
    'RUSTYOS_KERNEL_USER_INIT ok=true',
    'RUSTYOS_KERNEL_USER_ELF ok=true',
    'RUSTYOS_KERNEL_USER ok=true',
    'RUSTYOS_KERNEL_USER_MEM ok=true',
    'RUSTYOS_KERNEL_USER_PROC ok=true',
    'RUSTYOS_KERNEL_USER_FS ok=true',
    'hello from ring 3',
    'exec ok',
    'spawn wait ok',
    'spawn exec ok',
    'RUSTYOS_KERNEL_SPLASH ok=true',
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

  const display = log.match(
    /RUSTYOS_KERNEL_DISPLAY ok=true width=(\d+) height=(\d+) bpp=(\d+) pitch=(\d+) bytes=(\d+) address=0x([0-9a-f]+) pages=(\d+) mapped=true writable=true nx=true readback=true red_size=(\d+) red_shift=(\d+) green_size=(\d+) green_shift=(\d+) blue_size=(\d+) blue_shift=(\d+) memory_model=1/,
  );
  if (!display) throw new Error(`${label}: serial log has no valid display marker`);
  const displayWidth = Number(display[1]);
  const displayHeight = Number(display[2]);
  const displayBpp = Number(display[3]);
  const displayPitch = Number(display[4]);
  const displayBytes = Number(display[5]);
  const displayAddress = BigInt(`0x${display[6]}`);
  const displayPages = Number(display[7]);
  const channels = [
    ['red', Number(display[8]), Number(display[9])],
    ['green', Number(display[10]), Number(display[11])],
    ['blue', Number(display[12]), Number(display[13])],
  ];
  let channelMask = 0;
  for (const [name, size, shift] of channels) {
    if (size < 1 || size > 8 || shift >= 32 || size + shift > displayBpp) {
      throw new Error(
        `${label}: ${name} channel is invalid: size=${size} shift=${shift} bpp=${displayBpp}`,
      );
    }
    const mask = (((1 << size) - 1) << shift) >>> 0;
    if (mask === 0 || (mask & channelMask) !== 0) {
      throw new Error(`${label}: ${name} channel mask 0x${mask.toString(16)} overlaps or is empty`);
    }
    channelMask |= mask;
  }
  if (
    displayWidth !== width ||
    displayHeight !== height ||
    displayBpp !== bpp ||
    displayPitch !== pitch ||
    displayBytes !== displayPitch * displayHeight ||
    displayAddress < 0xffff800000000000n ||
    displayPages !== Math.ceil(displayBytes / pageSize)
  ) {
    throw new Error(
      `${label}: display marker looks invalid: ${displayWidth}x${displayHeight} ${displayBpp}bpp pitch=${displayPitch} bytes=${displayBytes} address=0x${displayAddress.toString(16)} pages=${displayPages}`,
    );
  }

  const consoleTest = log.match(
    /RUSTYOS_KERNEL_CONSOLE_TEST ok=true cols=(\d+) rows=(\d+) cell_w=(\d+) cell_h=(\d+) glyphs=(\d+) chars=(\d+) wraps=(\d+) scrolls=(\d+) wrapped=true scrolled=true colored=true cleared=true glyphs_drawn=true/,
  );
  if (!consoleTest) throw new Error(`${label}: serial log has no valid console test marker`);
  const consoleCols = Number(consoleTest[1]);
  const consoleRows = Number(consoleTest[2]);
  const consoleCellW = Number(consoleTest[3]);
  const consoleCellH = Number(consoleTest[4]);
  const consoleGlyphs = Number(consoleTest[5]);
  const consoleChars = Number(consoleTest[6]);
  const consoleWraps = Number(consoleTest[7]);
  const consoleScrolls = Number(consoleTest[8]);
  if (
    consoleCols < 52 ||
    consoleRows < 25 ||
    consoleCellW !== 12 ||
    consoleCellH !== 16 ||
    consoleGlyphs !== 95 ||
    consoleChars <= 0 ||
    consoleWraps < 1 ||
    consoleScrolls < 1
  ) {
    throw new Error(
      `${label}: console test looks invalid: cols=${consoleCols} rows=${consoleRows} cell=${consoleCellW}x${consoleCellH} glyphs=${consoleGlyphs} chars=${consoleChars} wraps=${consoleWraps} scrolls=${consoleScrolls}`,
    );
  }

  const heap = log.match(
    /RUSTYOS_KERNEL_HEAP ok=true base=0x([0-9a-f]+) pages=(\d+) peak_pages=(\d+) grows=(\d+) allocs=(\d+) frees=(\d+) failed=(\d+) alignments=(\d+) aligned=true readback=true reuse=true coalesce=true large=true blocks=true boxed=true vec=true string=true zeroed=true realloc=true oom=true integrity=true leak_free=true exhaust=true invalid_probe=true live_allocs=0 live_bytes=0 invalid_frees=2 free_frames=(\d+) total_frames=(\d+)/,
  );
  if (!heap) throw new Error(`${label}: serial log has no valid heap marker`);
  const heapBase = BigInt(`0x${heap[1]}`);
  const heapPages = Number(heap[2]);
  const heapPeakPages = Number(heap[3]);
  const heapGrows = Number(heap[4]);
  const heapAllocs = Number(heap[5]);
  const heapFrees = Number(heap[6]);
  const heapFailed = Number(heap[7]);
  const heapAlignments = Number(heap[8]);
  const heapFreeFrames = Number(heap[9]);
  const heapTotalFrames = Number(heap[10]);
  if (
    heapBase < 0xffff800000000000n ||
    heapBase % BigInt(pageSize) !== 0n ||
    heapPages !== 1024 ||
    heapPeakPages !== heapPages ||
    heapGrows !== heapPages ||
    heapAlignments !== 13 ||
    heapFailed < 4 ||
    heapAllocs < 250 ||
    heapAllocs !== heapFrees ||
    heapFreeFrames <= 0 ||
    heapFreeFrames >= totalFrames ||
    heapFreeFrames + heapPages > totalFrames ||
    heapTotalFrames !== totalFrames
  ) {
    throw new Error(
      `${label}: heap marker looks invalid: base=0x${heapBase.toString(16)} pages=${heapPages} peak=${heapPeakPages} grows=${heapGrows} allocs=${heapAllocs} frees=${heapFrees} failed=${heapFailed} alignments=${heapAlignments} free=${heapFreeFrames}/${heapTotalFrames}`,
    );
  }

  const sync = log.match(
    /RUSTYOS_KERNEL_SYNC ok=true spin=true spin_masked=true spin_restore=true init_once=true init_calls=1 ring_fifo=true ring_wrap=true ring_full=true ring_drop=true ring_capacity=4/,
  );
  if (!sync) throw new Error(`${label}: serial log has no valid sync marker`);

  const gdtTss = log.match(
    /RUSTYOS_KERNEL_GDT_TSS ok=true gdt_limit=(\d+) gdt_base=0x([0-9a-f]+) tss_base=0x([0-9a-f]+) ist1_top=0x([0-9a-f]+) cs=0x([0-9a-f]+) tr=0x([0-9a-f]+) user_cs=0x([0-9a-f]+) user_data=0x([0-9a-f]+)/,
  );
  if (!gdtTss) throw new Error(`${label}: serial log has no valid GDT/TSS marker`);
  const gdtLimit = Number(gdtTss[1]);
  const gdtBase = BigInt(`0x${gdtTss[2]}`);
  const tssBase = BigInt(`0x${gdtTss[3]}`);
  const ist1Top = BigInt(`0x${gdtTss[4]}`);
  const gdtCs = parseInt(gdtTss[5], 16);
  const gdtTr = parseInt(gdtTss[6], 16);
  const gdtUserCs = parseInt(gdtTss[7], 16);
  const gdtUserData = parseInt(gdtTss[8], 16);
  if (
    gdtLimit !== 55 ||
    gdtBase < 0xffffffff80000000n ||
    tssBase < 0xffffffff80000000n ||
    ist1Top < 0xffffffff80000000n ||
    gdtBase % 16n !== 0n ||
    tssBase % 16n !== 0n ||
    ist1Top % 16n !== 0n ||
    gdtCs !== 0x8 ||
    gdtTr !== 0x18 ||
    gdtUserCs !== 0x2b ||
    gdtUserData !== 0x33
  ) {
    throw new Error(
      `${label}: GDT/TSS looks invalid: limit=${gdtLimit} gdt=0x${gdtBase.toString(16)} tss=0x${tssBase.toString(16)} ist1=0x${ist1Top.toString(16)} cs=0x${gdtCs.toString(16)} tr=0x${gdtTr.toString(16)} user_cs=0x${gdtUserCs.toString(16)} user_data=0x${gdtUserData.toString(16)}`,
    );
  }

  const idt = log.match(
    /RUSTYOS_KERNEL_IDT ok=true entries=(\d+) handlers=(\d+) limit=(\d+) base=0x([0-9a-f]+) cs=0x([0-9a-f]+) syscall_vector=(\d+) syscall_dpl=(\d+)/,
  );
  if (!idt) throw new Error(`${label}: serial log has no valid IDT marker`);
  const idtEntries = Number(idt[1]);
  const idtHandlers = Number(idt[2]);
  const idtLimit = Number(idt[3]);
  const idtBase = BigInt(`0x${idt[4]}`);
  const idtCs = parseInt(idt[5], 16);
  const idtSyscallVector = Number(idt[6]);
  const idtSyscallDpl = Number(idt[7]);
  if (
    idtEntries !== 256 ||
    idtHandlers !== 50 ||
    idtLimit !== 4095 ||
    idtBase < 0xffffffff80000000n ||
    idtBase % 8n !== 0n ||
    idtCs !== 0x8 ||
    idtSyscallVector !== 128 ||
    idtSyscallDpl !== 3
  ) {
    throw new Error(
      `${label}: IDT looks invalid: entries=${idtEntries} handlers=${idtHandlers} limit=${idtLimit} base=0x${idtBase.toString(16)} cs=0x${idtCs.toString(16)} syscall_vector=${idtSyscallVector} syscall_dpl=${idtSyscallDpl}`,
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

  const syncIrq = log.match(
    /RUSTYOS_KERNEL_SYNC_IRQ ok=true masked=true restored=true quiet=true try_lock=true ticks_advanced=true ticks_before=(\d+) ticks_during=(\d+) ticks_after=(\d+)/,
  );
  if (!syncIrq) throw new Error(`${label}: serial log has no valid IRQ lock marker`);
  const syncTicksBefore = Number(syncIrq[1]);
  const syncTicksDuring = Number(syncIrq[2]);
  const syncTicksAfter = Number(syncIrq[3]);
  if (syncTicksBefore !== syncTicksDuring || syncTicksAfter <= syncTicksDuring) {
    throw new Error(
      `${label}: IRQ lock ticks look invalid: before=${syncTicksBefore} during=${syncTicksDuring} after=${syncTicksAfter}`,
    );
  }

  const schedInit = log.match(
    /RUSTYOS_KERNEL_SCHED_INIT ok=true max_threads=(\d+) stack_bytes=(\d+) stack_align=(\d+) yield_vector=(\d+) main_slot=(\d+) idle_slot=(\d+) idle_stack=0x([0-9a-f]+) preempt=true/,
  );
  if (!schedInit) throw new Error(`${label}: serial log has no valid scheduler init marker`);
  const schedMaxThreads = Number(schedInit[1]);
  const schedStackBytes = Number(schedInit[2]);
  const schedStackAlign = Number(schedInit[3]);
  const schedYieldVector = Number(schedInit[4]);
  const schedMainSlot = Number(schedInit[5]);
  const schedIdleSlot = Number(schedInit[6]);
  const schedIdleStack = BigInt(`0x${schedInit[7]}`);
  if (
    schedMaxThreads !== 16 ||
    schedStackBytes !== 16384 ||
    schedStackAlign !== 4096 ||
    schedYieldVector !== 48 ||
    schedMainSlot !== 0 ||
    schedIdleSlot !== 1 ||
    schedIdleStack < 0xffff800000000000n ||
    schedIdleStack % BigInt(schedStackAlign) !== 0n
  ) {
    throw new Error(
      `${label}: scheduler init looks invalid: max_threads=${schedMaxThreads} stack_bytes=${schedStackBytes} stack_align=${schedStackAlign} yield_vector=${schedYieldVector} main_slot=${schedMainSlot} idle_slot=${schedIdleSlot} idle_stack=0x${schedIdleStack.toString(16)}`,
    );
  }

  const sched = log.match(
    /RUSTYOS_KERNEL_SCHED ok=true initialized=true max_threads=(\d+) stack_bytes=(\d+) created=(\d+) exited=(\d+) joined=(\d+) yields=(\d+) blocks=(\d+) switches=(\d+) sleeps=(\d+) wakes=(\d+) round_robin=true args=true exit_codes=true join_blocked=true join_errors=true sleep_delta=(\d+) sleep_wake=true idle_ran=true capacity=(\d+) capacity_full=true slots_reused=true stacks_aligned=true guards=true guard_probe=true guard_checks=(\d+) reap=true heap_live_before=(\d+) heap_live_after=(\d+) alive=(\d+) preempts=(\d+) invariants=true/,
  );
  if (!sched) throw new Error(`${label}: serial log has no valid scheduler marker`);
  const schedMaxThreadsCopy = Number(sched[1]);
  const schedStackBytesCopy = Number(sched[2]);
  const schedCreated = Number(sched[3]);
  const schedExited = Number(sched[4]);
  const schedJoined = Number(sched[5]);
  const schedYields = Number(sched[6]);
  const schedBlocks = Number(sched[7]);
  const schedSwitches = Number(sched[8]);
  const schedSleeps = Number(sched[9]);
  const schedWakes = Number(sched[10]);
  const schedSleepDelta = Number(sched[11]);
  const schedCapacity = Number(sched[12]);
  const schedGuardChecks = Number(sched[13]);
  const schedHeapBefore = Number(sched[14]);
  const schedHeapAfter = Number(sched[15]);
  const schedAlive = Number(sched[16]);
  const schedPreempts = Number(sched[17]);
  if (
    schedMaxThreadsCopy !== schedMaxThreads ||
    schedStackBytesCopy !== schedStackBytes ||
    schedCreated !== 21 ||
    schedExited !== 21 ||
    schedJoined !== 21 ||
    schedYields < 6 ||
    schedSwitches <= schedYields ||
    schedSwitches < schedCreated ||
    schedSleeps < 1 ||
    schedWakes < schedSleeps ||
    schedSleepDelta < 4 ||
    schedSleepDelta > 25 ||
    schedCapacity !== schedMaxThreads - 2 ||
    schedGuardChecks < 1 ||
    schedHeapBefore <= 0 ||
    schedHeapBefore !== schedHeapAfter ||
    schedAlive !== 2 ||
    schedPreempts !== 0
  ) {
    throw new Error(
      `${label}: scheduler marker looks invalid: created=${schedCreated} exited=${schedExited} joined=${schedJoined} yields=${schedYields} blocks=${schedBlocks} switches=${schedSwitches} sleeps=${schedSleeps} wakes=${schedWakes} sleep_delta=${schedSleepDelta} capacity=${schedCapacity} guard_checks=${schedGuardChecks} heap=${schedHeapBefore}/${schedHeapAfter} alive=${schedAlive} preempts=${schedPreempts}`,
    );
  }

  const preempt = log.match(
    /RUSTYOS_KERNEL_SCHED_PREEMPT ok=true workers=(\d+) target_ticks=(\d+) p_code=(\d+) q_code=(\d+) p_ticks=(\d+) q_ticks=(\d+) both_ran=true preempts=(\d+) yields=(\d+) switches=(\d+) ticks_before=(\d+) ticks_after=(\d+) idle_before=(\d+) idle_after=(\d+) idle_quiet=true preempt_enabled=true/,
  );
  if (!preempt) throw new Error(`${label}: serial log has no valid scheduler preemption marker`);
  const preemptWorkers = Number(preempt[1]);
  const preemptTargetTicks = Number(preempt[2]);
  const preemptPCode = Number(preempt[3]);
  const preemptQCode = Number(preempt[4]);
  const preemptPTicks = Number(preempt[5]);
  const preemptQTicks = Number(preempt[6]);
  const preemptCount = Number(preempt[7]);
  const preemptYields = Number(preempt[8]);
  const preemptSwitches = Number(preempt[9]);
  const preemptTicksBefore = Number(preempt[10]);
  const preemptTicksAfter = Number(preempt[11]);
  const preemptIdleBefore = Number(preempt[12]);
  const preemptIdleAfter = Number(preempt[13]);
  if (
    preemptWorkers !== 2 ||
    preemptTargetTicks !== 4 ||
    preemptPCode !== 0x600d ||
    preemptQCode !== 0x600d ||
    preemptPTicks < preemptTargetTicks ||
    preemptQTicks < preemptTargetTicks ||
    preemptCount < 4 ||
    preemptYields !== 0 ||
    preemptSwitches < preemptCount ||
    preemptTicksAfter <= preemptTicksBefore ||
    preemptIdleBefore !== preemptIdleAfter
  ) {
    throw new Error(
      `${label}: scheduler preemption marker looks invalid: workers=${preemptWorkers} target_ticks=${preemptTargetTicks} p_code=${preemptPCode} q_code=${preemptQCode} p_ticks=${preemptPTicks} q_ticks=${preemptQTicks} preempts=${preemptCount} yields=${preemptYields} switches=${preemptSwitches} ticks=${preemptTicksBefore}->${preemptTicksAfter} idle=${preemptIdleBefore}->${preemptIdleAfter}`,
    );
  }

  const fs = log.match(
    /RUSTYOS_KERNEL_FS ok=true files=(\d+) total_bytes=(\d+) directory_bytes=(\d+) data_bytes=(\d+) header_size=(\d+) entry_size=(\d+) name_bytes=(\d+) max_name_len=(\d+) crc32=true sorted=true read_only=true elf_headers=true names_ok=true validation_cases=(\d+) validation_rejected=(\d+) synthetic_ok=true read_checks=(\d+) read_ok=(\d+) eof_checks=(\d+) missing_rejected=(\d+) bad_names_rejected=(\d+) lookups=(\d+) lookup_hits=(\d+) lookup_misses=(\d+) bytes_served=(\d+) reads=(\d+) read_bytes=(\d+) read_errors=(\d+)/,
  );
  if (!fs) throw new Error(`${label}: serial log has no valid program store marker`);
  const fsFiles = Number(fs[1]);
  const fsTotalBytes = Number(fs[2]);
  const fsDirectoryBytes = Number(fs[3]);
  const fsDataBytes = Number(fs[4]);
  const fsHeaderSize = Number(fs[5]);
  const fsEntrySize = Number(fs[6]);
  const fsNameBytes = Number(fs[7]);
  const fsMaxNameLen = Number(fs[8]);
  const fsValidationCases = Number(fs[9]);
  const fsValidationRejected = Number(fs[10]);
  const fsReadChecks = Number(fs[11]);
  const fsReadOk = Number(fs[12]);
  const fsEofChecks = Number(fs[13]);
  const fsMissingRejected = Number(fs[14]);
  const fsBadNamesRejected = Number(fs[15]);
  const fsLookups = Number(fs[16]);
  const fsLookupHits = Number(fs[17]);
  const fsLookupMisses = Number(fs[18]);
  const fsBytesServed = Number(fs[19]);
  const fsReads = Number(fs[20]);
  const fsReadBytes = Number(fs[21]);
  const fsReadErrors = Number(fs[22]);
  if (
    fsFiles !== 16 ||
    fsHeaderSize !== 32 ||
    fsEntrySize !== 64 ||
    fsNameBytes !== 32 ||
    fsDirectoryBytes !== fsHeaderSize + fsFiles * fsEntrySize ||
    fsDataBytes < 1 ||
    fsTotalBytes !== fsDirectoryBytes + fsDataBytes ||
    fsMaxNameLen !== 17 ||
    fsValidationCases < 20 ||
    fsValidationCases !== fsValidationRejected ||
    fsReadChecks < 2 ||
    fsReadOk !== fsReadChecks ||
    fsEofChecks < 1 ||
    fsMissingRejected < 6 ||
    fsBadNamesRejected < 4 ||
    fsLookups !== fsLookupHits + fsLookupMisses ||
    fsLookupHits < 16 ||
    fsLookupMisses < 7 ||
    fsBytesServed < 1 ||
    fsReads < 4 ||
    fsReadBytes < 96 ||
    fsReadErrors < 2
  ) {
    throw new Error(
      `${label}: program store marker looks invalid: files=${fsFiles} total=${fsTotalBytes} dir=${fsDirectoryBytes} data=${fsDataBytes} header=${fsHeaderSize} entry=${fsEntrySize} name=${fsNameBytes} max_name=${fsMaxNameLen} validation=${fsValidationCases}/${fsValidationRejected} read=${fsReadChecks}/${fsReadOk} eof=${fsEofChecks} missing=${fsMissingRejected} bad_names=${fsBadNamesRejected} lookups=${fsLookups}/${fsLookupHits}/${fsLookupMisses} served=${fsBytesServed} reads=${fsReads}/${fsReadBytes}/${fsReadErrors}`,
    );
  }

  const virtio = parseVirtioBlkMarker(log, label);
  const volume = parseVolumeMarker(log, label, expectedVolume);

  const userInit = log.match(
    /RUSTYOS_KERNEL_USER_INIT ok=true max_processes=(\d+) user_code=0x([0-9a-f]+) user_data=0x([0-9a-f]+) syscall_vector=(\d+) stack_pages=(\d+) stack_top=0x([0-9a-f]+) stack_guard=0x([0-9a-f]+)/,
  );
  if (!userInit) throw new Error(`${label}: serial log has no valid user init marker`);
  const userMaxProcesses = Number(userInit[1]);
  const userCodeSelector = parseInt(userInit[2], 16);
  const userDataSelector = parseInt(userInit[3], 16);
  const userInitSyscallVector = Number(userInit[4]);
  const userStackPages = Number(userInit[5]);
  const userStackTop = BigInt(`0x${userInit[6]}`);
  const userStackGuard = BigInt(`0x${userInit[7]}`);
  if (
    userMaxProcesses !== 14 ||
    userCodeSelector !== 0x2b ||
    userDataSelector !== 0x33 ||
    userInitSyscallVector !== 128 ||
    userStackPages !== 4 ||
    userStackTop !== 0x7ffffffff000n ||
    userStackGuard !== 0x7fffffffa000n ||
    userStackGuard !== userStackTop - BigInt(userStackPages + 1) * BigInt(pageSize)
  ) {
    throw new Error(
      `${label}: user init marker looks invalid: max_processes=${userMaxProcesses} user_code=0x${userCodeSelector.toString(16)} user_data=0x${userDataSelector.toString(16)} syscall_vector=${userInitSyscallVector} stack_pages=${userStackPages} stack_top=0x${userStackTop.toString(16)} stack_guard=0x${userStackGuard.toString(16)}`,
    );
  }

  const userElf = log.match(
    /RUSTYOS_KERNEL_USER_ELF ok=true entry=0x([0-9a-f]+) segments=(\d+) rx_pages=(\d+) ro_pages=(\d+) rw_pages=(\d+) bss_bytes=(\d+) file_bytes=(\d+) permissions=true stack_mapping=true validation_cases=(\d+) validation_rejected=(\d+) header_ok=true isolation=true tables_freed=true frames_before=(\d+) frames_after=(\d+)/,
  );
  if (!userElf) throw new Error(`${label}: serial log has no valid user ELF marker`);
  const userElfEntry = BigInt(`0x${userElf[1]}`);
  const userElfSegments = Number(userElf[2]);
  const userElfRxPages = Number(userElf[3]);
  const userElfRoPages = Number(userElf[4]);
  const userElfRwPages = Number(userElf[5]);
  const userElfBssBytes = Number(userElf[6]);
  const userElfFileBytes = Number(userElf[7]);
  const userElfCases = Number(userElf[8]);
  const userElfRejected = Number(userElf[9]);
  const userElfFramesBefore = Number(userElf[10]);
  const userElfFramesAfter = Number(userElf[11]);
  if (
    userElfEntry < 0x400000n ||
    userElfEntry >= userStackGuard ||
    userElfSegments < 3 ||
    userElfRxPages < 1 ||
    userElfRoPages < 1 ||
    userElfRwPages < 1 ||
    userElfBssBytes < 1 ||
    userElfFileBytes < 1 ||
    userElfCases < 24 ||
    userElfRejected !== userElfCases ||
    userElfFramesBefore < 1 ||
    userElfFramesAfter !== userElfFramesBefore
  ) {
    throw new Error(
      `${label}: user ELF marker looks invalid: entry=0x${userElfEntry.toString(16)} segments=${userElfSegments} pages=${userElfRxPages}/${userElfRoPages}/${userElfRwPages} bss=${userElfBssBytes} file=${userElfFileBytes} validation=${userElfRejected}/${userElfCases} frames=${userElfFramesBefore}->${userElfFramesAfter}`,
    );
  }

  const helloText = 'hello from ring 3';
  let helloCount = 0;
  let helloCursor = 0;
  while ((helloCursor = log.indexOf(helloText, helloCursor)) !== -1) {
    helloCount += 1;
    helloCursor += helloText.length;
  }
  if (helloCount !== 3) {
    throw new Error(`${label}: expected 3 hello output lines from ring 3, saw ${helloCount}`);
  }

  const userFaultMatches = [
    ...log.matchAll(
      /RUSTYOS_KERNEL_USER_FAULT ok=true pid=(\d+) vector=(\d+) name=([a-z-]+) error=0x([0-9a-f]+) rip=0x([0-9a-f]+) cs=0x([0-9a-f]+) rflags=0x([0-9a-f]+) cr2=0x([0-9a-f]+) rsp=0x([0-9a-f]+) code=0x([0-9a-f]{8})/g,
    ),
  ];
  if (userFaultMatches.length !== 6) {
    throw new Error(`${label}: expected 6 user fault markers, saw ${userFaultMatches.length}`);
  }
  const expectedUserFaults = [
    { vector: 14, name: 'page-fault', error: 0x4n, cr2: 0x1000n, kind: 'fixed', code: 0xfa00000en },
    { vector: 14, name: 'page-fault', error: 0x7n, cr2: 0n, kind: 'user', code: 0xfa00000en },
    { vector: 13, name: 'general-protection', error: 0x0n, cr2: 0x0n, kind: 'fixed', code: 0xfa00000dn },
    { vector: 14, name: 'page-fault', error: 0x5n, cr2: 0xffffffff80000000n, kind: 'fixed', code: 0xfa00000en },
    { vector: 14, name: 'page-fault', error: 0x4n, cr2: 0n, kind: 'mmap', code: 0xfa00000en },
    { vector: 14, name: 'page-fault', error: 0x7n, cr2: 0n, kind: 'mmap', code: 0xfa00000en },
  ];
  userFaultMatches.forEach((match, index) => {
    const pid = Number(match[1]);
    const vector = Number(match[2]);
    const name = match[3];
    const error = BigInt(`0x${match[4]}`);
    const rip = BigInt(`0x${match[5]}`);
    const cs = parseInt(match[6], 16);
    const rflags = BigInt(`0x${match[7]}`);
    const cr2 = BigInt(`0x${match[8]}`);
    const rsp = BigInt(`0x${match[9]}`);
    const code = BigInt(`0x${match[10]}`);
    const expected = expectedUserFaults[index];
    const cr2Ok = expected.kind === 'user'
      ? cr2 >= 0x400000n && cr2 < userStackGuard
      : expected.kind === 'mmap'
        ? cr2 >= 0x40000000n && cr2 < 0x50000000n && cr2 % BigInt(pageSize) === 0n
        : cr2 === expected.cr2;
    if (
      pid !== 4 + index ||
      vector !== expected.vector ||
      name !== expected.name ||
      error !== expected.error ||
      !cr2Ok ||
      code !== expected.code ||
      cs !== userCodeSelector ||
      rip < 0x400000n ||
      rip >= userStackGuard ||
      rflags === 0n ||
      rsp < userStackGuard + BigInt(pageSize) ||
      rsp >= userStackTop
    ) {
      throw new Error(
        `${label}: user fault ${index} looks invalid: pid=${pid} vector=${vector} name=${name} error=0x${error.toString(16)} rip=0x${rip.toString(16)} cs=0x${cs.toString(16)} rflags=0x${rflags.toString(16)} cr2=0x${cr2.toString(16)} rsp=0x${rsp.toString(16)} code=0x${code.toString(16)}`,
      );
    }
  });

  const user = log.match(
    /RUSTYOS_KERNEL_USER ok=true hello_code=(\d+) concurrent_a=(\d+) concurrent_b=(\d+) output_match=true output_bytes=(\d+) write_calls=(\d+) write_bytes=(\d+) zero_writes=(\d+) bad_pointer=(\d+) bad_fd=(\d+) bad_length=(\d+) bad_number=(\d+) yields=(\d+) sleeps=(\d+) getpids=(\d+) exits=(\d+) pids=(\d+) ring3_calls=(\d+) cr3_matches=(\d+) cr3_mismatches=(\d+) sleep_ticks=(\d+) faults=(\d+) read_vec=(\d+) read_error=(\d+) read_cr2=0x([0-9a-f]+) write_vec=(\d+) write_error=(\d+) write_cr2_ok=true priv_vec=(\d+) priv_error=(\d+) kernel_vec=(\d+) kernel_error=(\d+) kernel_cr2=0x([0-9a-f]+) user_fault_cs=true fault_names=true fault_codes=true frames_before=(\d+) frames_after=(\d+) frame_leak=(\d+) heap_before=(\d+) heap_after=(\d+) heap_leak=(\d+) alive=(\d+) cr3_restored=true invariants=true/,
  );
  if (!user) throw new Error(`${label}: serial log has no valid user mode marker`);
  const userHelloCode = Number(user[1]);
  const userConcurrentA = Number(user[2]);
  const userConcurrentB = Number(user[3]);
  const userOutputBytes = Number(user[4]);
  const userWriteCalls = Number(user[5]);
  const userWriteBytes = Number(user[6]);
  const userZeroWrites = Number(user[7]);
  const userBadPointer = Number(user[8]);
  const userBadFd = Number(user[9]);
  const userBadLength = Number(user[10]);
  const userBadNumber = Number(user[11]);
  const userYields = Number(user[12]);
  const userSleeps = Number(user[13]);
  const userGetpids = Number(user[14]);
  const userExits = Number(user[15]);
  const userPids = Number(user[16]);
  const userRing3Calls = Number(user[17]);
  const userCr3Matches = Number(user[18]);
  const userCr3Mismatches = Number(user[19]);
  const userSleepTicks = Number(user[20]);
  const userFaults = Number(user[21]);
  const userReadVec = Number(user[22]);
  const userReadError = Number(user[23]);
  const userReadCr2 = BigInt(`0x${user[24]}`);
  const userWriteVec = Number(user[25]);
  const userWriteError = Number(user[26]);
  const userPrivVec = Number(user[27]);
  const userPrivError = Number(user[28]);
  const userKernelVec = Number(user[29]);
  const userKernelError = Number(user[30]);
  const userKernelCr2 = BigInt(`0x${user[31]}`);
  const userFramesBefore = Number(user[32]);
  const userFramesAfter = Number(user[33]);
  const userFrameLeak = Number(user[34]);
  const userHeapBefore = Number(user[35]);
  const userHeapAfter = Number(user[36]);
  const userHeapLeak = Number(user[37]);
  const userAlive = Number(user[38]);
  if (
    userHelloCode !== 0x700d ||
    userConcurrentA !== 0x700d ||
    userConcurrentB !== 0x700d ||
    userOutputBytes !== 54 ||
    userWriteCalls !== 15 ||
    userWriteBytes !== 54 ||
    userZeroWrites !== 3 ||
    userBadPointer !== 3 ||
    userBadFd !== 3 ||
    userBadLength !== 3 ||
    userBadNumber !== 3 ||
    userYields !== 3 ||
    userSleeps !== 3 ||
    userGetpids !== 3 ||
    userExits !== 3 ||
    userPids !== 3 ||
    userRing3Calls !== 30 ||
    userCr3Matches !== userRing3Calls ||
    userCr3Mismatches !== 0 ||
    userSleepTicks < 2 ||
    userSleepTicks > 250 ||
    userFaults !== 4 ||
    userReadVec !== 14 ||
    userReadError !== 4 ||
    userReadCr2 !== 0x1000n ||
    userWriteVec !== 14 ||
    userWriteError !== 7 ||
    userPrivVec !== 13 ||
    userPrivError !== 0 ||
    userKernelVec !== 14 ||
    userKernelError !== 5 ||
    userKernelCr2 !== 0xffffffff80000000n ||
    userFramesBefore < 1 ||
    userFramesAfter !== userFramesBefore ||
    userFrameLeak !== 0 ||
    userHeapBefore < 1 ||
    userHeapAfter !== userHeapBefore ||
    userHeapLeak !== 0 ||
    userAlive !== 2
  ) {
    throw new Error(
      `${label}: user mode marker looks invalid: hello=${userHelloCode}/${userConcurrentA}/${userConcurrentB} output=${userOutputBytes} write_calls=${userWriteCalls} yields=${userYields} sleeps=${userSleeps} getpids=${userGetpids} exits=${userExits} pids=${userPids} ring3=${userRing3Calls} cr3=${userCr3Matches}/${userCr3Mismatches} sleep_ticks=${userSleepTicks} faults=${userFaults} read=${userReadVec}/${userReadError}/0x${userReadCr2.toString(16)} write=${userWriteVec}/${userWriteError} priv=${userPrivVec}/${userPrivError} kernel=${userKernelVec}/${userKernelError}/0x${userKernelCr2.toString(16)} frames=${userFramesBefore}->${userFramesAfter} leak=${userFrameLeak} heap=${userHeapBefore}->${userHeapAfter} leak=${userHeapLeak} alive=${userAlive}`,
    );
  }

  const userMem = log.match(
    /RUSTYOS_KERNEL_USER_MEM ok=true mem_code=(\d+) brk_calls=(\d+) brk_ok=(\d+) brk_errors=(\d+) mmap_calls=(\d+) mmap_ok=(\d+) mmap_errors=(\d+) unmap_calls=(\d+) unmap_ok=(\d+) unmap_errors=(\d+) mprotect_calls=(\d+) mprotect_ok=(\d+) mprotect_errors=(\d+) wx_rejected=(\d+) bad_range_rejected=(\d+) invalid_prot_rejected=(\d+) faults=(\d+) unmap_fault_pid=(\d+) unmap_fault_vec=(\d+) unmap_fault_error=(\d+) unmap_cr2_ok=true unmap_code_ok=true mprotect_fault_pid=(\d+) mprotect_fault_vec=(\d+) mprotect_fault_error=(\d+) mprotect_cr2_ok=true mprotect_code_ok=true user_fault_cs=true max_brk_pages=(\d+) max_mmap_pages=(\d+) mmap_base=0x([0-9a-f]+) mmap_limit=0x([0-9a-f]+) image_limit=0x([0-9a-f]+)/,
  );
  if (!userMem) throw new Error(`${label}: serial log has no valid user memory marker`);
  const userMemCode = Number(userMem[1]);
  const userBrkCalls = Number(userMem[2]);
  const userBrkOk = Number(userMem[3]);
  const userBrkErrors = Number(userMem[4]);
  const userMmapCalls = Number(userMem[5]);
  const userMmapOk = Number(userMem[6]);
  const userMmapErrors = Number(userMem[7]);
  const userUnmapCalls = Number(userMem[8]);
  const userUnmapOk = Number(userMem[9]);
  const userUnmapErrors = Number(userMem[10]);
  const userMprotectCalls = Number(userMem[11]);
  const userMprotectOk = Number(userMem[12]);
  const userMprotectErrors = Number(userMem[13]);
  const userWxRejected = Number(userMem[14]);
  const userBadRangeRejected = Number(userMem[15]);
  const userInvalidProtRejected = Number(userMem[16]);
  const userMemFaults = Number(userMem[17]);
  const userUnmapFaultPid = Number(userMem[18]);
  const userUnmapFaultVec = Number(userMem[19]);
  const userUnmapFaultError = BigInt(`0x${userMem[20]}`);
  const userMprotectFaultPid = Number(userMem[21]);
  const userMprotectFaultVec = Number(userMem[22]);
  const userMprotectFaultError = BigInt(`0x${userMem[23]}`);
  const userMaxBrkPages = Number(userMem[24]);
  const userMaxMmapPages = Number(userMem[25]);
  const userMmapBase = BigInt(`0x${userMem[26]}`);
  const userMmapLimit = BigInt(`0x${userMem[27]}`);
  const userImageLimit = BigInt(`0x${userMem[28]}`);
  if (
    userMemCode !== 0x800d ||
    userBrkCalls < 1 ||
    userBrkOk < 4 ||
    userBrkErrors < 2 ||
    userMmapCalls < 1 ||
    userMmapOk < 8 ||
    userMmapErrors < 4 ||
    userUnmapCalls < 1 ||
    userUnmapOk < 6 ||
    userUnmapErrors < 2 ||
    userMprotectCalls < 1 ||
    userMprotectOk < 3 ||
    userMprotectErrors < 4 ||
    userWxRejected < 2 ||
    userBadRangeRejected < 4 ||
    userInvalidProtRejected < 2 ||
    userMemFaults !== 2 ||
    userUnmapFaultPid !== 8 ||
    userUnmapFaultVec !== 14 ||
    userUnmapFaultError !== 0x4n ||
    userMprotectFaultPid !== 9 ||
    userMprotectFaultVec !== 14 ||
    userMprotectFaultError !== 0x7n ||
    userMaxBrkPages !== 1024 ||
    userMaxMmapPages !== 1024 ||
    userMmapBase !== 0x40000000n ||
    userMmapLimit !== 0x50000000n ||
    userImageLimit !== 0x20000000n
  ) {
    throw new Error(
      `${label}: user memory marker looks invalid: code=${userMemCode} brk=${userBrkCalls}/${userBrkOk}/${userBrkErrors} mmap=${userMmapCalls}/${userMmapOk}/${userMmapErrors} unmap=${userUnmapCalls}/${userUnmapOk}/${userUnmapErrors} mprotect=${userMprotectCalls}/${userMprotectOk}/${userMprotectErrors} wx=${userWxRejected} range=${userBadRangeRejected} prot=${userInvalidProtRejected} faults=${userMemFaults} unmap=${userUnmapFaultPid}/${userUnmapFaultVec}/0x${userUnmapFaultError.toString(16)} mprotect=${userMprotectFaultPid}/${userMprotectFaultVec}/0x${userMprotectFaultError.toString(16)} max=${userMaxBrkPages}/${userMaxMmapPages} base=0x${userMmapBase.toString(16)} limit=0x${userMmapLimit.toString(16)} image=0x${userImageLimit.toString(16)}`,
    );
  }

  const userProc = log.match(
    /RUSTYOS_KERNEL_USER_PROC ok=true files=(\d+) files_ok=true fs_lookups=(\d+) fs_hits=(\d+) fs_misses=(\d+) fs_bytes=(\d+) exec_code=(\d+) spawn_code=(\d+) spawn_exec_code=(\d+) exec_calls=(\d+) exec_ok=(\d+) exec_errors=(\d+) exec_freed_frames=(\d+) child_exec_calls=(\d+) child_exec_ok=(\d+) child_exec_freed_frames=(\d+) spawn_calls=(\d+) spawn_ok=(\d+) spawn_errors=(\d+) wait_calls=(\d+) wait_reaped=(\d+) wait_errors=(\d+) wait_blocks=(\d+) orphans_reaped=(\d+) output_match=true output_bytes=(\d+) frames_before=(\d+) frames_after=(\d+) frame_leak=(\d+) heap_before=(\d+) heap_after=(\d+) heap_leak=(\d+) alive=(\d+) cr3_restored=true invariants=true/,
  );
  if (!userProc) throw new Error(`${label}: serial log has no valid user process marker`);
  const userFiles = Number(userProc[1]);
  const userFsLookups = Number(userProc[2]);
  const userFsHits = Number(userProc[3]);
  const userFsMisses = Number(userProc[4]);
  const userFsBytes = Number(userProc[5]);
  const userExecCode = Number(userProc[6]);
  const userSpawnCode = Number(userProc[7]);
  const userSpawnExecCode = Number(userProc[8]);
  const userExecCalls = Number(userProc[9]);
  const userExecOk = Number(userProc[10]);
  const userExecErrors = Number(userProc[11]);
  const userExecFreedFrames = Number(userProc[12]);
  const userChildExecCalls = Number(userProc[13]);
  const userChildExecOk = Number(userProc[14]);
  const userChildExecFreedFrames = Number(userProc[15]);
  const userSpawnCalls = Number(userProc[16]);
  const userSpawnOk = Number(userProc[17]);
  const userSpawnErrors = Number(userProc[18]);
  const userWaitCalls = Number(userProc[19]);
  const userWaitReaped = Number(userProc[20]);
  const userWaitErrors = Number(userProc[21]);
  const userWaitBlocks = Number(userProc[22]);
  const userOrphansReaped = Number(userProc[23]);
  const userProcOutputBytes = Number(userProc[24]);
  const userProcFramesBefore = Number(userProc[25]);
  const userProcFramesAfter = Number(userProc[26]);
  const userProcFrameLeak = Number(userProc[27]);
  const userProcHeapBefore = Number(userProc[28]);
  const userProcHeapAfter = Number(userProc[29]);
  const userProcHeapLeak = Number(userProc[30]);
  const userProcAlive = Number(userProc[31]);
  if (
    userFiles !== 16 ||
    userFsLookups !== 15 ||
    userFsHits !== 12 ||
    userFsMisses !== 3 ||
    userFsLookups !== userFsHits + userFsMisses ||
    userFsBytes < 1 ||
    userExecCode !== 0x810d ||
    userSpawnCode !== 0x8a5e ||
    userSpawnExecCode !== 0x8b0e ||
    userExecCalls !== 3 ||
    userExecOk !== 2 ||
    userExecErrors !== 1 ||
    userExecFreedFrames < 1 ||
    userChildExecCalls !== 1 ||
    userChildExecOk !== 1 ||
    userChildExecFreedFrames < 14 ||
    userSpawnCalls !== 7 ||
    userSpawnOk !== 4 ||
    userSpawnErrors !== 3 ||
    userWaitCalls !== 8 ||
    userWaitReaped !== 3 ||
    userWaitErrors !== 5 ||
    userWaitBlocks !== 2 ||
    userOrphansReaped !== 1 ||
    userProcOutputBytes !== 44 ||
    userProcFramesBefore < 1 ||
    userProcFramesAfter !== userProcFramesBefore ||
    userProcFrameLeak !== 0 ||
    userProcHeapBefore < 1 ||
    userProcHeapAfter !== userProcHeapBefore ||
    userProcHeapLeak !== 0 ||
    userProcAlive !== 2
  ) {
    throw new Error(
      `${label}: user process marker looks invalid: files=${userFiles} fs=${userFsLookups}/${userFsHits}/${userFsMisses}/${userFsBytes} exec=${userExecCode}/${userExecCalls}/${userExecOk}/${userExecErrors}/freed${userExecFreedFrames} childExec=${userChildExecCalls}/${userChildExecOk}/freed${userChildExecFreedFrames} spawn=${userSpawnCode}/${userSpawnCalls}/${userSpawnOk}/${userSpawnErrors} spawnExec=${userSpawnExecCode} wait=${userWaitCalls}/${userWaitReaped}/${userWaitErrors}/blocks${userWaitBlocks} orphans=${userOrphansReaped} output=${userProcOutputBytes} frames=${userProcFramesBefore}->${userProcFramesAfter}/leak${userProcFrameLeak} heap=${userProcHeapBefore}->${userProcHeapAfter}/leak${userProcHeapLeak} alive=${userProcAlive}`,
    );
  }

  const userFs = parseUserFsMarker(log, label);

  const splash = log.match(
    /RUSTYOS_KERNEL_SPLASH ok=true stages=(\d+) progress=(\d+) width=(\d+) height=(\d+) logo=true wordmark=true bar=true footer=true stage="([^"]+)"/,
  );
  if (!splash) throw new Error(`${label}: serial log has no valid splash marker`);
  const splashStages = Number(splash[1]);
  const splashProgress = Number(splash[2]);
  const splashWidth = Number(splash[3]);
  const splashHeight = Number(splash[4]);
  const splashStage = splash[5];
  if (
    splashStages < 9 ||
    splashProgress !== 100 ||
    splashWidth !== width ||
    splashHeight !== height ||
    splashStage !== 'Boot checks passed'
  ) {
    throw new Error(
      `${label}: splash marker looks invalid: stages=${splashStages} progress=${splashProgress} ${splashWidth}x${splashHeight} stage=${JSON.stringify(splashStage)}`,
    );
  }

  const pagingTestIndex = log.indexOf('RUSTYOS_KERNEL_PAGING_TEST ok=true');
  const displayIndex = log.indexOf('RUSTYOS_KERNEL_DISPLAY ok=true');
  const consoleIndex = log.indexOf('RUSTYOS_KERNEL_CONSOLE_TEST ok=true');
  const heapIndex = log.indexOf('RUSTYOS_KERNEL_HEAP ok=true');
  const syncIndex = log.indexOf('RUSTYOS_KERNEL_SYNC ok=true');
  const gdtIndex = log.indexOf('RUSTYOS_KERNEL_GDT_TSS ok=true');
  const syncIrqIndex = log.indexOf('RUSTYOS_KERNEL_SYNC_IRQ ok=true');
  const schedInitIndex = log.indexOf('RUSTYOS_KERNEL_SCHED_INIT ok=true');
  const schedIndex = log.indexOf('RUSTYOS_KERNEL_SCHED ok=true');
  const preemptIndex = log.indexOf('RUSTYOS_KERNEL_SCHED_PREEMPT ok=true');
  const fsIndex = log.indexOf('RUSTYOS_KERNEL_FS ok=true');
  const virtioIndex = log.indexOf('RUSTYOS_KERNEL_VIRTIO_BLK ok=true');
  const volumeIndex = log.indexOf('RUSTYOS_KERNEL_VOLUME ok=true');
  const userInitIndex = log.indexOf('RUSTYOS_KERNEL_USER_INIT ok=true');
  const userElfIndex = log.indexOf('RUSTYOS_KERNEL_USER_ELF ok=true');
  const userFaultIndex = log.indexOf('RUSTYOS_KERNEL_USER_FAULT ok=true');
  const userIndex = log.indexOf('RUSTYOS_KERNEL_USER ok=true');
  const phase8FaultIndex = userIndex >= 0
    ? log.indexOf('RUSTYOS_KERNEL_USER_FAULT ok=true', userIndex + 1)
    : -1;
  const userMemIndex = log.indexOf('RUSTYOS_KERNEL_USER_MEM ok=true');
  const userProcIndex = log.indexOf('RUSTYOS_KERNEL_USER_PROC ok=true');
  const userFsIndex = log.indexOf('RUSTYOS_KERNEL_USER_FS ok=true');
  const splashIndex = log.indexOf('RUSTYOS_KERNEL_SPLASH ok=true');
  const bootIndex = log.indexOf('RUSTYOS_KERNEL_BOOT ok=true');
  const haltIndex = log.indexOf('RUSTYOS_KERNEL_HALT');
  if (
    !(
      pagingTestIndex >= 0 &&
      pagingTestIndex < displayIndex &&
      displayIndex < consoleIndex &&
      consoleIndex < heapIndex &&
      heapIndex < syncIndex &&
      syncIndex < gdtIndex
    )
  ) {
    throw new Error(
      `${label}: paging, display, console, heap, sync, and GDT/TSS markers are out of order`,
    );
  }
  if (
    !(
      exceptionIndex >= 0 &&
      exceptionIndex < registersIndex &&
      registersIndex < faultTestIndex &&
      faultTestIndex < syncIrqIndex &&
      syncIrqIndex < schedInitIndex &&
      schedInitIndex < schedIndex &&
      schedIndex < preemptIndex &&
      preemptIndex < fsIndex &&
      fsIndex < virtioIndex &&
      virtioIndex < volumeIndex &&
      volumeIndex < userInitIndex &&
      userInitIndex < userElfIndex &&
      userElfIndex < userFaultIndex &&
      userFaultIndex < userIndex &&
      userIndex < phase8FaultIndex &&
      phase8FaultIndex < userMemIndex &&
      userMemIndex < userProcIndex &&
      userProcIndex < userFsIndex &&
      userFsIndex < splashIndex &&
      splashIndex < bootIndex &&
      bootIndex < haltIndex
    )
  ) {
    throw new Error(
      `${label}: exception, register, fault, IRQ lock, scheduler, program store, user, user memory, user process, splash, boot, and halt markers are out of order`,
    );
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
    displayPages,
    consoleCols,
    consoleRows,
    splashStages,
    schedCreated,
    schedPreempts,
    preemptCount,
    preemptPTicks,
    preemptQTicks,
    virtio,
    volume,
    userFs,
  };
}

function verifyStoreFailureMarkers(log, label) {
  if (log.includes('RUSTYOS_KERNEL_PANIC')) {
    throw new Error(`${label}: corrupted program store boot hit a kernel panic`);
  }
  if (!log.includes('RUSTYOS_KERNEL_HALT')) {
    throw new Error(`${label}: corrupted program store boot did not halt\n${log.slice(-1600)}`);
  }
  const required = [
    'RUSTYOS_KERNEL_FS ok=false reason=bad-crc',
    'RUSTYOS_KERNEL_VIRTIO_BLK ok=true',
    'RUSTYOS_KERNEL_VOLUME ok=true',
    'RUSTYOS_KERNEL_USER_ELF ok=false reason=fs',
    'RUSTYOS_KERNEL_USER ok=false reason=fs',
    'RUSTYOS_KERNEL_USER_MEM ok=false reason=fs',
    'RUSTYOS_KERNEL_USER_PROC ok=false reason=fs',
    'RUSTYOS_KERNEL_USER_FS ok=false reason=fs',
    'RUSTYOS_KERNEL_BOOT ok=false',
  ];
  parseVirtioBlkMarker(log, `${label} (store failure)`);
  parseVolumeMarker(log, `${label} (store failure)`);
  for (const needle of required) {
    if (!log.includes(needle)) {
      throw new Error(
        `${label}: store failure log does not contain ${JSON.stringify(needle)}\n${log.slice(-1600)}`,
      );
    }
  }
  const splash = log.match(
    /RUSTYOS_KERNEL_SPLASH ok=false stages=9 progress=100 width=(\d+) height=(\d+) logo=true wordmark=true bar=true footer=true stage="Boot checks failed"/,
  );
  if (!splash) throw new Error(`${label}: store failure log has no failed splash marker`);
  for (const forbidden of [
    'RUSTYOS_KERNEL_USER_INIT',
    'RUSTYOS_KERNEL_USER_ELF ok=true',
    'RUSTYOS_KERNEL_USER ok=true',
    'RUSTYOS_KERNEL_USER_MEM ok=true',
    'RUSTYOS_KERNEL_USER_PROC ok=true',
    'RUSTYOS_KERNEL_USER_FS ok=true',
    'RUSTYOS_KERNEL_BOOT ok=true',
    'hello from ring 3',
  ]) {
    if (log.includes(forbidden)) {
      throw new Error(`${label}: store failure log contains ${JSON.stringify(forbidden)}`);
    }
  }
  const fsIndex = log.indexOf('RUSTYOS_KERNEL_FS ok=false reason=bad-crc');
  const virtioIndex = log.indexOf('RUSTYOS_KERNEL_VIRTIO_BLK ok=true');
  const volumeIndex = log.indexOf('RUSTYOS_KERNEL_VOLUME ok=true');
  const userElfIndex = log.indexOf('RUSTYOS_KERNEL_USER_ELF ok=false reason=fs');
  const userProcIndex = log.indexOf('RUSTYOS_KERNEL_USER_PROC ok=false reason=fs');
  const userFsIndex = log.indexOf('RUSTYOS_KERNEL_USER_FS ok=false reason=fs');
  const splashIndex = log.indexOf('RUSTYOS_KERNEL_SPLASH ok=false');
  const bootIndex = log.indexOf('RUSTYOS_KERNEL_BOOT ok=false');
  const haltIndex = log.indexOf('RUSTYOS_KERNEL_HALT');
  if (
    !(
      fsIndex >= 0 &&
      fsIndex < virtioIndex &&
      virtioIndex < volumeIndex &&
      volumeIndex < userElfIndex &&
      userElfIndex < userProcIndex &&
      userProcIndex < userFsIndex &&
      userFsIndex < splashIndex &&
      splashIndex < bootIndex &&
      bootIndex < haltIndex
    )
  ) {
    throw new Error(`${label}: store failure markers are out of order`);
  }
}

// Corrupted real virtio-blk disk: the non-blank disk has no valid superblock,
// so the kernel must reject it without formatting. Phase 8 user checks still
// pass because the read-only program store is intact, but user file-system
// calls fail and the boot check fails.
function verifyVolumeFailureMarkers(log, label) {
  if (log.includes('RUSTYOS_KERNEL_PANIC')) {
    throw new Error(`${label}: custom kernel panic detected`);
  }
  if (!log.includes('RUSTYOS_KERNEL_HALT')) {
    throw new Error(`${label}: timeout waiting for RUSTYOS_KERNEL_HALT\n${log.slice(-1600)}`);
  }
  parseVirtioBlkMarker(log, `${label} (volume failure)`);
  for (const needle of [
    'RUSTYOS_KERNEL_VOLUME ok=false reason=bad-superblock',
    'RUSTYOS_KERNEL_USER_INIT ok=true',
    'RUSTYOS_KERNEL_USER_PROC ok=true',
    'RUSTYOS_KERNEL_USER_FS ok=false reason=fs',
    'RUSTYOS_KERNEL_BOOT ok=false',
  ]) {
    if (!log.includes(needle)) {
      throw new Error(
        `${label}: volume failure log does not contain ${JSON.stringify(needle)}\n${log.slice(-1600)}`,
      );
    }
  }
  for (const forbidden of [
    'RUSTYOS_KERNEL_VOLUME ok=true',
    'RUSTYOS_KERNEL_USER_FS ok=true',
    'RUSTYOS_KERNEL_BOOT ok=true',
    'RUSTYOS_KERNEL_USER_INIT ok=false',
  ]) {
    if (log.includes(forbidden)) {
      throw new Error(`${label}: volume failure log contains ${JSON.stringify(forbidden)}`);
    }
  }
  const splash = log.match(
    /RUSTYOS_KERNEL_SPLASH ok=false stages=9 progress=100 width=(\d+) height=(\d+) logo=true wordmark=true bar=true footer=true stage="Boot checks failed"/,
  );
  if (!splash) throw new Error(`${label}: volume failure log has no failed nine-stage splash marker`);
  const virtioIndex = log.indexOf('RUSTYOS_KERNEL_VIRTIO_BLK ok=true');
  const volumeIndex = log.indexOf('RUSTYOS_KERNEL_VOLUME ok=false reason=bad-superblock');
  const userInitIndex = log.indexOf('RUSTYOS_KERNEL_USER_INIT ok=true');
  const userProcIndex = log.indexOf('RUSTYOS_KERNEL_USER_PROC ok=true');
  const userFsIndex = log.indexOf('RUSTYOS_KERNEL_USER_FS ok=false reason=fs');
  const splashIndex = log.indexOf('RUSTYOS_KERNEL_SPLASH ok=false');
  const bootIndex = log.indexOf('RUSTYOS_KERNEL_BOOT ok=false');
  const haltIndex = log.indexOf('RUSTYOS_KERNEL_HALT');
  if (
    !(
      virtioIndex >= 0 &&
      virtioIndex < volumeIndex &&
      volumeIndex < userInitIndex &&
      userInitIndex < userProcIndex &&
      userProcIndex < userFsIndex &&
      userFsIndex < splashIndex &&
      splashIndex < bootIndex &&
      bootIndex < haltIndex
    )
  ) {
    throw new Error(`${label}: volume failure markers are out of order`);
  }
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
  const display = log.match(/RUSTYOS_KERNEL_DISPLAY ok=true width=(\d+) height=(\d+)/);
  if (!display) throw new Error(`${label}: fatal log has no display marker`);
  const displayWidth = Number(display[1]);
  const displayHeight = Number(display[2]);
  const crash = log.match(
    /RUSTYOS_KERNEL_CRASH_SCREEN ok=true source=exception vector=8 name=double-fault width=(\d+) height=(\d+) title=true details=true registers=true/,
  );
  if (!crash) throw new Error(`${label}: fatal log has no valid crash screen marker`);
  const crashWidth = Number(crash[1]);
  const crashHeight = Number(crash[2]);
  if (
    crashWidth !== displayWidth ||
    crashHeight !== displayHeight ||
    crashWidth < 640 ||
    crashHeight < 480
  ) {
    throw new Error(
      `${label}: crash screen geometry is invalid: ${crashWidth}x${crashHeight} display=${displayWidth}x${displayHeight}`,
    );
  }
  const registersIndex = log.indexOf('RUSTYOS_KERNEL_REGISTERS', Math.max(exceptionIndex, 0));
  const crashIndex = log.indexOf('RUSTYOS_KERNEL_CRASH_SCREEN');
  const panicIndex = log.indexOf('RUSTYOS_KERNEL_PANIC ');
  if (
    !(
      fatalIndex >= 0 &&
      fatalIndex < exceptionIndex &&
      exceptionIndex < registersIndex &&
      registersIndex < crashIndex &&
      crashIndex < panicIndex
    )
  ) {
    throw new Error(`${label}: fatal test, double-fault, register, crash screen, and panic markers are out of order`);
  }
  return { rip: fatalRip, width: crashWidth, height: crashHeight, displayWidth, displayHeight };
}

// Rust panic-handler test build: boot checks and the 100% splash pass, then a
// deliberate panic draws the panic screen with the panic message. There is no
// exception or register dump on this path.
function verifyRustPanicMarkers(log, label) {
  if (log.includes('ok=false')) {
    throw new Error(`${label}: Rust panic kernel reported a failed check\n${log.slice(-1600)}`);
  }
  if (log.includes('RUSTYOS_KERNEL_HALT')) throw new Error(`${label}: Rust panic log has a halt marker`);
  if (log.includes('RUSTYOS_KERNEL_BOOT ')) {
    throw new Error(`${label}: Rust panic log has a normal boot marker`);
  }
  if (log.includes('RUSTYOS_KERNEL_EXCEPTION vector=8') || log.includes('recovered=false')) {
    throw new Error(`${label}: Rust panic log has a fatal CPU exception marker`);
  }
  const display = log.match(/RUSTYOS_KERNEL_DISPLAY ok=true width=(\d+) height=(\d+)/);
  if (!display) throw new Error(`${label}: Rust panic log has no display marker`);
  const displayWidth = Number(display[1]);
  const displayHeight = Number(display[2]);
  const splash = log.match(
    /RUSTYOS_KERNEL_SPLASH ok=true stages=(\d+) progress=100 width=(\d+) height=(\d+) logo=true wordmark=true bar=true footer=true stage="Boot checks passed"/,
  );
  if (!splash) throw new Error(`${label}: Rust panic log has no valid splash marker`);
  if (Number(splash[1]) < 9) throw new Error(`${label}: Rust panic splash has too few stages`);
  const test = log.match(/RUSTYOS_KERNEL_PANIC_TEST armed=true mode=rust-panic/);
  if (!test) throw new Error(`${label}: Rust panic log has no panic test marker`);
  const crash = log.match(
    /RUSTYOS_KERNEL_CRASH_SCREEN ok=true source=panic width=(\d+) height=(\d+) title=true details=true registers=false/,
  );
  if (!crash) throw new Error(`${label}: Rust panic log has no valid crash screen marker`);
  const crashWidth = Number(crash[1]);
  const crashHeight = Number(crash[2]);
  if (
    crashWidth !== displayWidth ||
    crashHeight !== displayHeight ||
    crashWidth < 640 ||
    crashHeight < 480
  ) {
    throw new Error(
      `${label}: Rust panic screen geometry is invalid: ${crashWidth}x${crashHeight} display=${displayWidth}x${displayHeight}`,
    );
  }
  const panic = log.match(/RUSTYOS_KERNEL_PANIC deliberate test panic for the kernel panic screen/);
  if (!panic) throw new Error(`${label}: Rust panic log has no valid panic marker`);
  const splashIndex = log.indexOf('RUSTYOS_KERNEL_SPLASH ok=true');
  const testIndex = log.indexOf('RUSTYOS_KERNEL_PANIC_TEST');
  const crashIndex = log.indexOf('RUSTYOS_KERNEL_CRASH_SCREEN');
  const panicIndex = log.indexOf('RUSTYOS_KERNEL_PANIC ');
  if (
    !(
      splashIndex >= 0 &&
      splashIndex < testIndex &&
      testIndex < crashIndex &&
      crashIndex < panicIndex
    )
  ) {
    throw new Error(`${label}: splash, panic test, crash screen, and panic markers are out of order`);
  }
  return { width: crashWidth, height: crashHeight, displayWidth, displayHeight };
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
  'RUSTYOS_KERNEL_DISPLAY ok=true width=1280 height=800 bpp=32 pitch=5120 bytes=4096000 address=0xffff8000fd000000 pages=1000 mapped=true writable=true nx=true readback=true red_size=8 red_shift=16 green_size=8 green_shift=8 blue_size=8 blue_shift=0 memory_model=1',
  'RUSTYOS_KERNEL_CONSOLE_TEST ok=true cols=105 rows=49 cell_w=12 cell_h=16 glyphs=95 chars=1306 wraps=1 scrolls=8 wrapped=true scrolled=true colored=true cleared=true glyphs_drawn=true',
  'RUSTYOS_KERNEL_HEAP ok=true base=0xffff808000000000 pages=1024 peak_pages=1024 grows=1024 allocs=300 frees=300 failed=4 alignments=13 aligned=true readback=true reuse=true coalesce=true large=true blocks=true boxed=true vec=true string=true zeroed=true realloc=true oom=true integrity=true leak_free=true exhaust=true invalid_probe=true live_allocs=0 live_bytes=0 invalid_frees=2 free_frames=64147 total_frames=65181',
  'RUSTYOS_KERNEL_SYNC ok=true spin=true spin_masked=true spin_restore=true init_once=true init_calls=1 ring_fifo=true ring_wrap=true ring_full=true ring_drop=true ring_capacity=4',
  'RUSTYOS_KERNEL_GDT_TSS ok=true gdt_limit=55 gdt_base=0xffffffff80006000 tss_base=0xffffffff80007000 ist1_top=0xffffffff80008000 cs=0x8 tr=0x18 user_cs=0x2b user_data=0x33',
  'RUSTYOS_KERNEL_IDT ok=true entries=256 handlers=50 limit=4095 base=0xffffffff80002100 cs=0x8 syscall_vector=128 syscall_dpl=3',
  'RUSTYOS_KERNEL_PIC ok=true master_vector=32 slave_vector=40 master_mask=0xfe slave_mask=0xff',
  'RUSTYOS_KERNEL_TIMER_INIT ok=true frequency_hz=100 divisor=11931 vector=32 irq=0',
  'RUSTYOS_KERNEL_TIMER_TEST ok=true ticks=12 target=10 vector=32 interrupts_enabled=true monotonic=true',
  'RUSTYOS_KERNEL_EXCEPTION vector=14 name=page-fault error=0x0 rip=0xffffffff80001234 cs=0x8 rflags=0x246 cr2=0x1000 rsp=0xffff80000fffe000 recovered=true',
  'RUSTYOS_KERNEL_REGISTERS rax=0x1000 rbx=0x0 rcx=0x1869f rdx=0x3f8 rsi=0xffffffff80004c00 rdi=0x65 rbp=0xffff80000fffdf00 rsp=0xffff80000fffe000 r8=0x0 r9=0xffffffff r10=0x0 r11=0x60000020 r12=0x1 r13=0x2 r14=0x1 r15=0xffffffff80004000',
  'RUSTYOS_KERNEL_FAULT_TEST ok=true vector=14 name=page-fault cr2=0x1000 error=0x0 recovered=true cs=0x8 rip=0xffffffff80001234 rflags=0x246 rsp=0xffff80000fffe000',
  'RUSTYOS_KERNEL_SYNC_IRQ ok=true masked=true restored=true quiet=true try_lock=true ticks_advanced=true ticks_before=13 ticks_during=13 ticks_after=14',
  'RUSTYOS_KERNEL_SCHED_INIT ok=true max_threads=16 stack_bytes=16384 stack_align=4096 yield_vector=48 main_slot=0 idle_slot=1 idle_stack=0xffff808000400000 preempt=true',
  'RUSTYOS_KERNEL_SCHED ok=true initialized=true max_threads=16 stack_bytes=16384 created=21 exited=21 joined=21 yields=8 blocks=21 switches=50 sleeps=15 wakes=15 round_robin=true args=true exit_codes=true join_blocked=true join_errors=true sleep_delta=4 sleep_wake=true idle_ran=true capacity=14 capacity_full=true slots_reused=true stacks_aligned=true guards=true guard_probe=true guard_checks=40 reap=true heap_live_before=16384 heap_live_after=16384 alive=2 preempts=0 invariants=true',
  'RUSTYOS_KERNEL_SCHED_PREEMPT ok=true workers=2 target_ticks=4 p_code=24589 q_code=24589 p_ticks=5 q_ticks=4 both_ran=true preempts=5 yields=0 switches=8 ticks_before=120 ticks_after=127 idle_before=9 idle_after=9 idle_quiet=true preempt_enabled=true',
  'RUSTYOS_KERNEL_FS ok=true files=16 total_bytes=131640 directory_bytes=1056 data_bytes=130584 header_size=32 entry_size=64 name_bytes=32 max_name_len=17 crc32=true sorted=true read_only=true elf_headers=true names_ok=true validation_cases=25 validation_rejected=25 synthetic_ok=true read_checks=2 read_ok=2 eof_checks=1 missing_rejected=7 bad_names_rejected=5 lookups=23 lookup_hits=16 lookup_misses=7 bytes_served=130584 reads=5 read_bytes=96 read_errors=2',
  'RUSTYOS_KERNEL_VIRTIO_BLK ok=true pci=00:02.0 io=0xc000 capacity_sectors=8192 blocks=1024 queue_size=256 flush=true features=0x79006e54',
  'RUSTYOS_KERNEL_VOLUME ok=true fresh=true total_blocks=1024 block_size=4096 journal_entries=20 generation=10 files=1 boot_count=1 previous_count=0 persisted=false api_checks=24 api_ok=true crash_cases=104 crash_ok=true corrupt_rejected=6 corrupt_ok=true sync_ok=true',
  'RUSTYOS_KERNEL_USER_INIT ok=true max_processes=14 user_code=0x2b user_data=0x33 syscall_vector=128 stack_pages=4 stack_top=0x7ffffffff000 stack_guard=0x7fffffffa000',
  'RUSTYOS_KERNEL_USER_ELF ok=true entry=0x400000 segments=3 rx_pages=1 ro_pages=1 rw_pages=2 bss_bytes=4108 file_bytes=424 permissions=true stack_mapping=true validation_cases=25 validation_rejected=25 header_ok=true isolation=true tables_freed=true frames_before=65090 frames_after=65090',
  'hello from ring 3',
  'hello from ring 3',
  'hello from ring 3',
  'RUSTYOS_KERNEL_USER_FAULT ok=true pid=4 vector=14 name=page-fault error=0x4 rip=0x400123 cs=0x2b rflags=0x246 cr2=0x1000 rsp=0x7fffffffeff0 code=0xfa00000e',
  'RUSTYOS_KERNEL_USER_FAULT ok=true pid=5 vector=14 name=page-fault error=0x7 rip=0x400160 cs=0x2b rflags=0x246 cr2=0x401000 rsp=0x7fffffffeff0 code=0xfa00000e',
  'RUSTYOS_KERNEL_USER_FAULT ok=true pid=6 vector=13 name=general-protection error=0x0 rip=0x400140 cs=0x2b rflags=0x246 cr2=0x0 rsp=0x7fffffffeff0 code=0xfa00000d',
  'RUSTYOS_KERNEL_USER_FAULT ok=true pid=7 vector=14 name=page-fault error=0x5 rip=0x400150 cs=0x2b rflags=0x246 cr2=0xffffffff80000000 rsp=0x7fffffffeff0 code=0xfa00000e',
  'RUSTYOS_KERNEL_USER ok=true hello_code=28685 concurrent_a=28685 concurrent_b=28685 output_match=true output_bytes=54 write_calls=15 write_bytes=54 zero_writes=3 bad_pointer=3 bad_fd=3 bad_length=3 bad_number=3 yields=3 sleeps=3 getpids=3 exits=3 pids=3 ring3_calls=30 cr3_matches=30 cr3_mismatches=0 sleep_ticks=3 faults=4 read_vec=14 read_error=4 read_cr2=0x1000 write_vec=14 write_error=7 write_cr2_ok=true priv_vec=13 priv_error=0 kernel_vec=14 kernel_error=5 kernel_cr2=0xffffffff80000000 user_fault_cs=true fault_names=true fault_codes=true frames_before=65090 frames_after=65090 frame_leak=0 heap_before=16384 heap_after=16384 heap_leak=0 alive=2 cr3_restored=true invariants=true',
  'RUSTYOS_KERNEL_USER_FAULT ok=true pid=8 vector=14 name=page-fault error=0x4 rip=0x400033 cs=0x2b rflags=0x246 cr2=0x40000000 rsp=0x7fffffffeff0 code=0xfa00000e',
  'RUSTYOS_KERNEL_USER_FAULT ok=true pid=9 vector=14 name=page-fault error=0x7 rip=0x400042 cs=0x2b rflags=0x246 cr2=0x40000000 rsp=0x7fffffffeff0 code=0xfa00000e',
  'exec ok',
  'spawn wait ok',
  'exec ok',
  'spawn exec ok',
  'RUSTYOS_KERNEL_USER_MEM ok=true mem_code=32781 brk_calls=12 brk_ok=5 brk_errors=2 mmap_calls=12 mmap_ok=8 mmap_errors=4 unmap_calls=9 unmap_ok=7 unmap_errors=2 mprotect_calls=7 mprotect_ok=3 mprotect_errors=4 wx_rejected=2 bad_range_rejected=6 invalid_prot_rejected=2 faults=2 unmap_fault_pid=8 unmap_fault_vec=14 unmap_fault_error=4 unmap_cr2_ok=true unmap_code_ok=true mprotect_fault_pid=9 mprotect_fault_vec=14 mprotect_fault_error=7 mprotect_cr2_ok=true mprotect_code_ok=true user_fault_cs=true max_brk_pages=1024 max_mmap_pages=1024 mmap_base=0x40000000 mmap_limit=0x50000000 image_limit=0x20000000',
  'RUSTYOS_KERNEL_USER_PROC ok=true files=16 files_ok=true fs_lookups=15 fs_hits=12 fs_misses=3 fs_bytes=84360 exec_code=33037 spawn_code=35422 spawn_exec_code=35598 exec_calls=3 exec_ok=2 exec_errors=1 exec_freed_frames=36 child_exec_calls=1 child_exec_ok=1 child_exec_freed_frames=18 spawn_calls=7 spawn_ok=4 spawn_errors=3 wait_calls=8 wait_reaped=3 wait_errors=5 wait_blocks=2 orphans_reaped=1 output_match=true output_bytes=44 frames_before=65090 frames_after=65090 frame_leak=0 heap_before=16384 heap_after=16384 heap_leak=0 alive=2 cr3_restored=true invariants=true',
  'RUSTYOS_KERNEL_USER_FS ok=true code=36877 create_calls=3 create_ok=2 create_errors=1 read_calls=7 read_ok=5 read_errors=2 write_calls=6 write_ok=3 write_errors=3 remove_calls=2 remove_ok=1 remove_errors=1 stat_calls=2 stat_ok=1 stat_errors=1 list_calls=4 list_ok=3 list_errors=1 sync_calls=1 sync_ok=1 sync_errors=0 bytes_read=60 bytes_written=37 fault_errors=2 file_ok=true frames_before=65090 frames_after=65090 frame_leak=0 heap_before=16384 heap_after=16384 heap_leak=0 alive=2 cr3_restored=true invariants=true',
  'RUSTYOS_KERNEL_SPLASH ok=true stages=9 progress=100 width=1280 height=800 logo=true wordmark=true bar=true footer=true stage="Boot checks passed"',
  'RUSTYOS_KERNEL_BOOT ok=true',
  'RUSTYOS_KERNEL_HALT',
  '',
].join('\n');

const FATAL_SAMPLE_LOG = [
  'RUSTYOS_KERNEL_DISPLAY ok=true width=1280 height=800 bpp=32 pitch=5120 bytes=4096000 address=0xffff8000fd000000 pages=1000 mapped=true writable=true nx=true readback=true red_size=8 red_shift=16 green_size=8 green_shift=8 blue_size=8 blue_shift=0 memory_model=1',
  'RUSTYOS_KERNEL_FATAL_TEST armed=true mode=double-fault',
  'RUSTYOS_KERNEL_EXCEPTION vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0 cs=0x8 rflags=0x246 cr2=0x0 rsp=0x0 recovered=false',
  'RUSTYOS_KERNEL_REGISTERS rax=0x0 rbx=0x0 rcx=0x0 rdx=0x0 rsi=0x0 rdi=0x0 rbp=0x0 rsp=0x0 r8=0x0 r9=0x0 r10=0x0 r11=0x0 r12=0x0 r13=0x0 r14=0x0 r15=0x0',
  'RUSTYOS_KERNEL_CRASH_SCREEN ok=true source=exception vector=8 name=double-fault width=1280 height=800 title=true details=true registers=true',
  'RUSTYOS_KERNEL_PANIC unhandled exception vector=8 name=double-fault error=0x0 rip=0xffffffff800025c0 cr2=0x0',
  '',
].join('\n');

const VOLUME_FAILURE_SAMPLE_LOG = [
  'RUSTYOS_KERNEL_VIRTIO_BLK ok=true pci=00:02.0 io=0xc000 capacity_sectors=8192 blocks=1024 queue_size=256 flush=true features=0x79006e54',
  'RUSTYOS_KERNEL_VOLUME ok=false reason=bad-superblock',
  'RUSTYOS_KERNEL_USER_INIT ok=true',
  'RUSTYOS_KERNEL_USER_PROC ok=true',
  'RUSTYOS_KERNEL_USER_FS ok=false reason=fs',
  'RUSTYOS_KERNEL_SPLASH ok=false stages=9 progress=100 width=1280 height=800 logo=true wordmark=true bar=true footer=true stage="Boot checks failed"',
  'RUSTYOS_KERNEL_BOOT ok=false',
  'RUSTYOS_KERNEL_HALT',
  '',
].join('\n');

const RUST_PANIC_SAMPLE_LOG = [
  'RUSTYOS_KERNEL_DISPLAY ok=true width=1280 height=800 bpp=32 pitch=5120 bytes=4096000 address=0xffff8000fd000000 pages=1000 mapped=true writable=true nx=true readback=true red_size=8 red_shift=16 green_size=8 green_shift=8 blue_size=8 blue_shift=0 memory_model=1',
  'RUSTYOS_KERNEL_SPLASH ok=true stages=9 progress=100 width=1280 height=800 logo=true wordmark=true bar=true footer=true stage="Boot checks passed"',
  'RUSTYOS_KERNEL_PANIC_TEST armed=true mode=rust-panic',
  'RUSTYOS_KERNEL_CRASH_SCREEN ok=true source=panic width=1280 height=800 title=true details=true registers=false',
  'RUSTYOS_KERNEL_PANIC deliberate test panic for the kernel panic screen',
  '',
].join('\n');

// Summarize a screendump for the splash and panic screen checks.
function analyzeImage(image) {
  const { width, height, rgb } = image;
  const pixels = width * height;
  const topRows = Math.max(1, Math.floor(height / 10));
  let nonBlack = 0;
  let copper = 0;
  let white = 0;
  let ice = 0;
  let red = 0;
  let light = 0;
  let sumRed = 0;
  let sumGreen = 0;
  let sumBlue = 0;
  let topBlue = 0;
  let bottomBlue = 0;
  const distinct = new Set();
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const offset = (y * width + x) * 3;
      const r = rgb[offset];
      const g = rgb[offset + 1];
      const b = rgb[offset + 2];
      sumRed += r;
      sumGreen += g;
      sumBlue += b;
      if (Math.max(r, g, b) > 8) nonBlack += 1;
      if (r >= 150 && g >= 60 && g <= 175 && b <= 135 && r - g >= 35 && g - b >= 10) copper += 1;
      if (Math.min(r, g, b) >= 225) white += 1;
      if (b >= 200 && g >= 160 && r <= 170) ice += 1;
      if (r >= 190 && g <= 100 && b <= 100) red += 1;
      if (Math.min(r, g, b) >= 200) light += 1;
      if (distinct.size < 4096) distinct.add((r << 16) | (g << 8) | b);
      if (y < topRows) topBlue += b;
      if (y >= height - topRows) bottomBlue += b;
    }
  }
  return {
    pixels,
    nonBlackRatio: nonBlack / pixels,
    copperRatio: copper / pixels,
    whiteRatio: white / pixels,
    iceRatio: ice / pixels,
    redRatio: red / pixels,
    lightRatio: light / pixels,
    distinctColors: distinct.size,
    meanRed: sumRed / pixels,
    meanGreen: sumGreen / pixels,
    meanBlue: sumBlue / pixels,
    topBlue: topBlue / (topRows * width),
    bottomBlue: bottomBlue / (topRows * width),
  };
}

function checkSplashImage(image, info, label) {
  if (image.width !== info.width || image.height !== info.height) {
    throw new Error(
      `${label}: splash screenshot is ${image.width}x${image.height}, expected ${info.width}x${info.height}`,
    );
  }
  const stats = analyzeImage(image);
  if (stats.nonBlackRatio < 0.9) {
    throw new Error(`${label}: splash screenshot is mostly black (${(stats.nonBlackRatio * 100).toFixed(1)}% non-black)`);
  }
  if (stats.distinctColors < 64) {
    throw new Error(`${label}: splash screenshot has only ${stats.distinctColors} distinct colors`);
  }
  if (stats.copperRatio < 0.003) {
    throw new Error(`${label}: splash screenshot has too few copper logo pixels (${(stats.copperRatio * 100).toFixed(2)}%)`);
  }
  if (stats.whiteRatio < 0.0015) {
    throw new Error(`${label}: splash screenshot has too few white wordmark pixels (${(stats.whiteRatio * 100).toFixed(2)}%)`);
  }
  if (stats.iceRatio < 0.0008) {
    throw new Error(`${label}: splash screenshot has too few ice accent pixels (${(stats.iceRatio * 100).toFixed(2)}%)`);
  }
  if (!(stats.bottomBlue > stats.topBlue + 5)) {
    throw new Error(
      `${label}: splash screenshot has no dark-to-light vertical gradient (top blue ${stats.topBlue.toFixed(1)}, bottom blue ${stats.bottomBlue.toFixed(1)})`,
    );
  }
  if (!(stats.meanBlue > stats.meanRed)) {
    throw new Error(`${label}: splash screenshot is not blue-dominated (mean red ${stats.meanRed.toFixed(1)}, blue ${stats.meanBlue.toFixed(1)})`);
  }
  return stats;
}

function checkPanicImage(image, info, label) {
  if (image.width !== info.width || image.height !== info.height) {
    throw new Error(
      `${label}: panic screenshot is ${image.width}x${image.height}, expected ${info.width}x${info.height}`,
    );
  }
  const stats = analyzeImage(image);
  if (stats.nonBlackRatio < 0.9) {
    throw new Error(`${label}: panic screenshot is mostly black (${(stats.nonBlackRatio * 100).toFixed(1)}% non-black)`);
  }
  if (stats.distinctColors < 8) {
    throw new Error(`${label}: panic screenshot has only ${stats.distinctColors} distinct colors`);
  }
  if (stats.redRatio < 0.005) {
    throw new Error(`${label}: panic screenshot has too few red banner pixels (${(stats.redRatio * 100).toFixed(2)}%)`);
  }
  if (stats.lightRatio < 0.001) {
    throw new Error(`${label}: panic screenshot has too few light text pixels (${(stats.lightRatio * 100).toFixed(2)}%)`);
  }
  if (!(stats.meanRed > stats.meanBlue + 5)) {
    throw new Error(`${label}: panic screenshot is not red-dominated (mean red ${stats.meanRed.toFixed(1)}, blue ${stats.meanBlue.toFixed(1)})`);
  }
  return stats;
}

function makeSyntheticImage(width, height, paint) {
  const rgb = Buffer.alloc(width * height * 3);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const offset = (y * width + x) * 3;
      const [r, g, b] = paint(x, y);
      rgb[offset] = r;
      rgb[offset + 1] = g;
      rgb[offset + 2] = b;
    }
  }
  return { width, height, rgb };
}

function paintBlock(image, x0, y0, w, h, r, g, b) {
  for (let y = y0; y < y0 + h; y++) {
    for (let x = x0; x < x0 + w; x++) {
      const offset = (y * image.width + x) * 3;
      image.rgb[offset] = r;
      image.rgb[offset + 1] = g;
      image.rgb[offset + 2] = b;
    }
  }
  return image;
}

function syntheticSplash({ copper = true, white = true, ice = true, invert = false } = {}) {
  const width = 320;
  const height = 200;
  const image = makeSyntheticImage(width, height, (x, y) => {
    const t = Math.round((y * 255) / (height - 1));
    if (invert) return [6 + Math.round(10 * (1 - t / 255)), 16 + Math.round(22 * (1 - t / 255)), 29 + Math.round(90 * (1 - t / 255))];
    return [6 + Math.round(10 * t / 255), 16 + Math.round(22 * t / 255), 29 + Math.round(90 * t / 255)];
  });
  if (copper) paintBlock(image, 130, 50, 60, 60, 236, 154, 116);
  if (white) paintBlock(image, 100, 130, 120, 12, 244, 247, 251);
  if (ice) paintBlock(image, 120, 160, 80, 6, 125, 211, 252);
  return image;
}

function syntheticPanic({ banner = true, text = true } = {}) {
  const width = 320;
  const height = 200;
  const image = makeSyntheticImage(width, height, (x, y) => {
    const t = Math.round((y * 255) / (height - 1));
    return [28 + Math.round(-11 * t / 255), 11 + Math.round(-5 * t / 255), 16 + Math.round(-7 * t / 255)];
  });
  if (banner) paintBlock(image, 0, 0, width, Math.floor(height * 0.06), 229, 72, 77);
  if (text) paintBlock(image, 60, 60, 200, 30, 253, 232, 232);
  return image;
}

function selfTest() {
  verifyMarkers(SAMPLE_LOG, 'self-test');
  const displaySample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_DISPLAY '));
  const consoleSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_CONSOLE_TEST '));
  const heapSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_HEAP '));
  const syncSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_SYNC '));
  const syncIrqSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_SYNC_IRQ '));
  const schedInitSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_SCHED_INIT '));
  const schedSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_SCHED '));
  const preemptSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_SCHED_PREEMPT '));
  const userInitSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_USER_INIT '));
  const userElfSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_USER_ELF '));
  const userSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_USER '));
  const userMemSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_USER_MEM '));
  const userProcSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_USER_PROC '));
  const fsSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_FS '));
  const virtioSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_VIRTIO_BLK '));
  const volumeSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_VOLUME '));
  const userFsSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_USER_FS '));
  const mutateFs = (from, to) => SAMPLE_LOG.replace(fsSample, fsSample.replace(from, to));
  const mutateVirtio = (from, to) => SAMPLE_LOG.replace(virtioSample, virtioSample.replace(from, to));
  const mutateVolume = (from, to) => SAMPLE_LOG.replace(volumeSample, volumeSample.replace(from, to));
  const mutateUserFs = (from, to) => SAMPLE_LOG.replace(userFsSample, userFsSample.replace(from, to));
  const mutateMem = (from, to) => SAMPLE_LOG.replace(userMemSample, userMemSample.replace(from, to));
  const mutateProc = (from, to) => SAMPLE_LOG.replace(userProcSample, userProcSample.replace(from, to));
  const userFaultLines = SAMPLE_LOG.split('\n').filter((line) => line.startsWith('RUSTYOS_KERNEL_USER_FAULT '));
  const phase8FaultLines = userFaultLines.filter(
    (line) => line.includes('pid=8 ') || line.includes('pid=9 '),
  );
  const logWithoutPhase8Faults = phase8FaultLines.reduce(
    (text, line) => text.replace(`${line}\n`, ''),
    SAMPLE_LOG,
  );
  const phase8FaultsBeforeUser = logWithoutPhase8Faults.replace(
    `${userSample}\n`,
    `${phase8FaultLines.join('\n')}\n${userSample}\n`,
  );
  const logWithoutUserFaults = userFaultLines.reduce((text, line) => text.replace(`${line}\n`, ''), SAMPLE_LOG);
  const userFaultsAfterUser = logWithoutUserFaults.replace(
    'RUSTYOS_KERNEL_SPLASH',
    `${userFaultLines.join('\n')}\nRUSTYOS_KERNEL_SPLASH`,
  );
  const splashSample = SAMPLE_LOG.split('\n').find((line) => line.startsWith('RUSTYOS_KERNEL_SPLASH '));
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
    ['bad gdt limit', SAMPLE_LOG.replace('gdt_limit=55', 'gdt_limit=0')],
    ['bad gdt tr', SAMPLE_LOG.replace('tr=0x18', 'tr=0x0')],
    ['bad gdt user cs', SAMPLE_LOG.replace('user_cs=0x2b user_data=0x33', 'user_cs=0x2a user_data=0x33')],
    ['bad gdt user data', SAMPLE_LOG.replace('user_cs=0x2b user_data=0x33', 'user_cs=0x2b user_data=0x32')],
    ['missing gdt tss', SAMPLE_LOG.replace('RUSTYOS_KERNEL_GDT_TSS', 'RUSTYOS_KERNEL_OTHER')],
    ['bad idt limit', SAMPLE_LOG.replace('limit=4095', 'limit=0')],
    ['bad idt handler count', SAMPLE_LOG.replace('handlers=50', 'handlers=48')],
    ['bad idt syscall vector', SAMPLE_LOG.replace('cs=0x8 syscall_vector=128 syscall_dpl=3', 'cs=0x8 syscall_vector=127 syscall_dpl=3')],
    ['bad idt syscall dpl', SAMPLE_LOG.replace('cs=0x8 syscall_vector=128 syscall_dpl=3', 'cs=0x8 syscall_vector=128 syscall_dpl=0')],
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
    ['missing display marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_DISPLAY', 'RUSTYOS_KERNEL_OTHER')],
    ['bad display width', SAMPLE_LOG.replace('DISPLAY ok=true width=1280', 'DISPLAY ok=true width=1024')],
    ['bad display bytes', SAMPLE_LOG.replace('bytes=4096000 address', 'bytes=4096001 address')],
    ['bad display pages', SAMPLE_LOG.replace('pages=1000 mapped=true', 'pages=999 mapped=true')],
    ['bad display readback', SAMPLE_LOG.replace('readback=true red_size=8', 'readback=false red_size=8')],
    [
      'bad display mapping',
      SAMPLE_LOG.replace('mapped=true writable=true nx=true', 'mapped=false writable=true nx=true'),
    ],
        [
      'bad display overlapping channels',
      SAMPLE_LOG.replace('blue_shift=0 memory_model=1', 'blue_shift=16 memory_model=1'),
    ],
    [
      'bad display channel shift',
      SAMPLE_LOG.replace('readback=true red_size=8 red_shift=16', 'readback=true red_size=8 red_shift=28'),
    ],
    [
      'display after console test',
      SAMPLE_LOG.replace(`${displaySample}\n`, '').replace(
        'RUSTYOS_KERNEL_GDT_TSS',
        `${displaySample}\nRUSTYOS_KERNEL_GDT_TSS`,
      ),
    ],
    ['missing console test', SAMPLE_LOG.replace('RUSTYOS_KERNEL_CONSOLE_TEST', 'RUSTYOS_KERNEL_OTHER')],
    ['bad console cols', SAMPLE_LOG.replace('cols=105 rows=49', 'cols=51 rows=49')],
    ['bad console glyph count', SAMPLE_LOG.replace('glyphs=95', 'glyphs=94')],
    ['bad console wrap flag', SAMPLE_LOG.replace('wrapped=true scrolled=true', 'wrapped=false scrolled=true')],
    [
      'bad console cleared flag',
      SAMPLE_LOG.replace('cleared=true glyphs_drawn=true', 'cleared=false glyphs_drawn=true'),
    ],
    [
      'console after gdt tss',
      SAMPLE_LOG.replace(`${consoleSample}\n`, '').replace(
        'RUSTYOS_KERNEL_IDT',
        `${consoleSample}\nRUSTYOS_KERNEL_IDT`,
      ),
    ],
    ['missing heap marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_HEAP', 'RUSTYOS_KERNEL_OTHER')],
    ['bad heap alignment flag', SAMPLE_LOG.replace('aligned=true readback=true', 'aligned=false readback=true')],
    ['bad heap reuse flag', SAMPLE_LOG.replace('reuse=true coalesce=true', 'reuse=false coalesce=true')],
    ['bad heap alignment count', SAMPLE_LOG.replace('alignments=13 aligned=true', 'alignments=12 aligned=true')],
    ['bad heap oom flag', SAMPLE_LOG.replace('oom=true integrity=true', 'oom=false integrity=true')],
    ['bad heap leak flag', SAMPLE_LOG.replace('leak_free=true', 'leak_free=false')],
    ['bad heap live allocs', SAMPLE_LOG.replace('live_allocs=0 live_bytes=0', 'live_allocs=1 live_bytes=0')],
    ['bad heap alloc free mismatch', SAMPLE_LOG.replace('allocs=300 frees=300', 'allocs=300 frees=299')],
    [
      'bad heap page count',
      SAMPLE_LOG.replace(
        'base=0xffff808000000000 pages=1024 peak_pages=1024',
        'base=0xffff808000000000 pages=0 peak_pages=1024',
      ),
    ],
    [
      'bad heap pages below cap',
      SAMPLE_LOG.replace('pages=1024 peak_pages=1024', 'pages=1023 peak_pages=1024'),
    ],
    ['bad heap peak pages', SAMPLE_LOG.replace('pages=1024 peak_pages=1024', 'pages=1024 peak_pages=1023')],
    ['bad heap grows count', SAMPLE_LOG.replace('grows=1024 allocs=300', 'grows=1023 allocs=300')],
    ['bad heap low base', SAMPLE_LOG.replace('base=0xffff808000000000', 'base=0x0000000000400000')],
    ['bad heap base alignment', SAMPLE_LOG.replace('base=0xffff808000000000', 'base=0xffff808000000123')],
    ['bad heap failed count', SAMPLE_LOG.replace('failed=4 alignments=13', 'failed=3 alignments=13')],
    [
      'bad heap exhaust flag',
      SAMPLE_LOG.replace('exhaust=true invalid_probe=true', 'exhaust=false invalid_probe=true'),
    ],
    [
      'bad heap invalid probe flag',
      SAMPLE_LOG.replace('exhaust=true invalid_probe=true', 'exhaust=true invalid_probe=false'),
    ],
    ['bad heap invalid frees', SAMPLE_LOG.replace('invalid_frees=2', 'invalid_frees=3')],
    [
      'bad heap free frames',
      SAMPLE_LOG.replace('free_frames=64147 total_frames=65181', 'free_frames=65181 total_frames=65181'),
    ],
    [
      'bad heap total frames',
      SAMPLE_LOG.replace('free_frames=64147 total_frames=65181', 'free_frames=64147 total_frames=65180'),
    ],
    [
      'heap after sync marker',
      SAMPLE_LOG.replace(`${heapSample}\n`, '').replace(
        'RUSTYOS_KERNEL_GDT_TSS',
        `${heapSample}\nRUSTYOS_KERNEL_GDT_TSS`,
      ),
    ],
    ['missing sync marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_SYNC ok', 'RUSTYOS_KERNEL_OTHER ok')],
    ['bad sync spin flag', SAMPLE_LOG.replace('spin=true spin_masked=true', 'spin=false spin_masked=true')],
    ['bad sync spin mask', SAMPLE_LOG.replace('spin_masked=true spin_restore=true', 'spin_masked=false spin_restore=true')],
    ['bad sync init calls', SAMPLE_LOG.replace('init_calls=1', 'init_calls=2')],
    ['bad sync ring fifo', SAMPLE_LOG.replace('ring_fifo=true', 'ring_fifo=false')],
    ['bad sync ring capacity', SAMPLE_LOG.replace('ring_capacity=4', 'ring_capacity=3')],
    [
      'sync after gdt marker',
      SAMPLE_LOG.replace(`${syncSample}\n`, '').replace(
        'RUSTYOS_KERNEL_IDT',
        `${syncSample}\nRUSTYOS_KERNEL_IDT`,
      ),
    ],
    ['missing sync irq marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_SYNC_IRQ', 'RUSTYOS_KERNEL_OTHER')],
    ['bad sync irq mask', SAMPLE_LOG.replace('masked=true restored=true', 'masked=false restored=true')],
    ['bad sync irq quiet', SAMPLE_LOG.replace('quiet=true', 'quiet=false')],
    [
      'bad sync irq ticks during',
      SAMPLE_LOG.replace('ticks_before=13 ticks_during=13', 'ticks_before=13 ticks_during=14'),
    ],
    [
      'bad sync irq ticks after',
      SAMPLE_LOG.replace('ticks_during=13 ticks_after=14', 'ticks_during=13 ticks_after=13'),
    ],
    [
      'sync irq before fault test',
      SAMPLE_LOG.replace(`${syncIrqSample}\n`, '').replace(
        'RUSTYOS_KERNEL_FAULT_TEST',
        `${syncIrqSample}\nRUSTYOS_KERNEL_FAULT_TEST`,
      ),
    ],
    ['missing sched init', SAMPLE_LOG.replace('RUSTYOS_KERNEL_SCHED_INIT', 'RUSTYOS_KERNEL_OTHER')],
    ['bad sched max threads', SAMPLE_LOG.replace('SCHED_INIT ok=true max_threads=16', 'SCHED_INIT ok=true max_threads=15')],
    ['bad sched stack bytes', SAMPLE_LOG.replace('stack_bytes=16384 stack_align=4096', 'stack_bytes=8192 stack_align=4096')],
    ['bad sched stack align', SAMPLE_LOG.replace('stack_align=4096 yield_vector=48', 'stack_align=2048 yield_vector=48')],
    ['bad sched yield vector', SAMPLE_LOG.replace('yield_vector=48 main_slot=0', 'yield_vector=47 main_slot=0')],
    ['bad sched main slot', SAMPLE_LOG.replace('main_slot=0 idle_slot=1', 'main_slot=1 idle_slot=1')],
    ['bad sched idle slot', SAMPLE_LOG.replace('idle_slot=1 idle_stack', 'idle_slot=2 idle_stack')],
    ['bad sched idle stack', SAMPLE_LOG.replace('idle_stack=0xffff808000400000', 'idle_stack=0x0000000000400000')],
    ['bad sched idle stack align', SAMPLE_LOG.replace('idle_stack=0xffff808000400000', 'idle_stack=0xffff808000400123')],
    ['bad sched default preempt', SAMPLE_LOG.replace('preempt=true', 'preempt=false')],
    ['missing sched marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_SCHED ok', 'RUSTYOS_KERNEL_OTHER ok')],
    ['bad sched initialized', SAMPLE_LOG.replace('SCHED ok=true initialized=true', 'SCHED ok=true initialized=false')],
    ['bad sched max threads copy', SAMPLE_LOG.replace('initialized=true max_threads=16 stack_bytes=16384 created', 'initialized=true max_threads=15 stack_bytes=16384 created')],
    ['bad sched stack bytes copy', SAMPLE_LOG.replace('SCHED ok=true initialized=true max_threads=16 stack_bytes=16384 created', 'SCHED ok=true initialized=true max_threads=16 stack_bytes=8192 created')],
    ['bad sched created', SAMPLE_LOG.replace('created=21 exited=21', 'created=20 exited=21')],
    ['bad sched exited', SAMPLE_LOG.replace('exited=21 joined=21', 'exited=20 joined=21')],
    ['bad sched joined', SAMPLE_LOG.replace('joined=21 yields=8', 'joined=20 yields=8')],
    ['bad sched yields low', SAMPLE_LOG.replace('yields=8 blocks=21', 'yields=5 blocks=21')],
    ['bad sched switches low', SAMPLE_LOG.replace('blocks=21 switches=50', 'blocks=21 switches=8')],
    ['bad sched round robin', SAMPLE_LOG.replace('round_robin=true args=true', 'round_robin=false args=true')],
    ['bad sched args', SAMPLE_LOG.replace('args=true exit_codes=true', 'args=false exit_codes=true')],
    ['bad sched exit codes', SAMPLE_LOG.replace('exit_codes=true join_blocked=true', 'exit_codes=false join_blocked=true')],
    ['bad sched join blocked', SAMPLE_LOG.replace('join_blocked=true join_errors=true', 'join_blocked=false join_errors=true')],
    ['bad sched join errors', SAMPLE_LOG.replace('join_errors=true sleep_delta=4', 'join_errors=false sleep_delta=4')],
    ['bad sched sleep delta low', SAMPLE_LOG.replace('sleep_delta=4 sleep_wake', 'sleep_delta=3 sleep_wake')],
    ['bad sched sleep delta high', SAMPLE_LOG.replace('sleep_delta=4 sleep_wake', 'sleep_delta=26 sleep_wake')],
    ['bad sched sleep wake', SAMPLE_LOG.replace('sleep_wake=true idle_ran=true', 'sleep_wake=false idle_ran=true')],
    ['bad sched idle ran', SAMPLE_LOG.replace('idle_ran=true capacity=14', 'idle_ran=false capacity=14')],
    ['bad sched capacity', SAMPLE_LOG.replace('capacity=14 capacity_full=true', 'capacity=13 capacity_full=true')],
    ['bad sched capacity full', SAMPLE_LOG.replace('capacity_full=true slots_reused=true', 'capacity_full=false slots_reused=true')],
    ['bad sched slots reused', SAMPLE_LOG.replace('slots_reused=true stacks_aligned=true', 'slots_reused=false stacks_aligned=true')],
    ['bad sched stacks aligned', SAMPLE_LOG.replace('stacks_aligned=true guards=true', 'stacks_aligned=false guards=true')],
    ['bad sched guards', SAMPLE_LOG.replace('guards=true guard_probe=true', 'guards=false guard_probe=true')],
    ['bad sched guard probe', SAMPLE_LOG.replace('guards=true guard_probe=true', 'guards=true guard_probe=false')],
    ['bad sched guard checks', SAMPLE_LOG.replace('guard_probe=true guard_checks=40 reap=true', 'guard_probe=true guard_checks=0 reap=true')],
    ['bad sched reap', SAMPLE_LOG.replace('reap=true heap_live_before', 'reap=false heap_live_before')],
    ['bad sched heap mismatch', SAMPLE_LOG.replace('heap_live_before=16384 heap_live_after=16384', 'heap_live_before=16384 heap_live_after=32768')],
    ['bad sched heap zero', SAMPLE_LOG.replace('heap_live_before=16384 heap_live_after=16384', 'heap_live_before=0 heap_live_after=0')],
    ['bad sched alive', SAMPLE_LOG.replace('alive=2 preempts=0', 'alive=3 preempts=0')],
    ['bad sched preempts during cooperative', SAMPLE_LOG.replace('alive=2 preempts=0', 'alive=2 preempts=1')],
    ['bad sched invariants', SAMPLE_LOG.replace('preempts=0 invariants=true', 'preempts=0 invariants=false')],
    ['bad sched sleep counts', SAMPLE_LOG.replace('sleeps=15 wakes=15', 'sleeps=15 wakes=14')],
    [
      'sched init after sched marker',
      SAMPLE_LOG.replace(`${schedInitSample}\n`, '').replace(
        'RUSTYOS_KERNEL_SCHED_PREEMPT',
        `${schedInitSample}\nRUSTYOS_KERNEL_SCHED_PREEMPT`,
      ),
    ],
    [
      'sched after preempt marker',
      SAMPLE_LOG.replace(`${schedSample}\n`, '').replace(
        'RUSTYOS_KERNEL_SPLASH',
        `${schedSample}\nRUSTYOS_KERNEL_SPLASH`,
      ),
    ],
    ['missing sched preempt marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_SCHED_PREEMPT', 'RUSTYOS_KERNEL_OTHER')],
    ['bad preempt workers', SAMPLE_LOG.replace('PREEMPT ok=true workers=2', 'PREEMPT ok=true workers=1')],
    ['bad preempt target ticks', SAMPLE_LOG.replace('target_ticks=4', 'target_ticks=3')],
    ['bad preempt p code', SAMPLE_LOG.replace('p_code=24589 q_code=24589', 'p_code=24588 q_code=24589')],
    ['bad preempt q code', SAMPLE_LOG.replace('q_code=24589 p_ticks=5', 'q_code=24588 p_ticks=5')],
    ['bad preempt p ticks', SAMPLE_LOG.replace('p_ticks=5 q_ticks=4', 'p_ticks=3 q_ticks=4')],
    ['bad preempt q ticks', SAMPLE_LOG.replace('q_ticks=4 both_ran=true', 'q_ticks=3 both_ran=true')],
    ['bad preempt both ran', SAMPLE_LOG.replace('both_ran=true preempts=5', 'both_ran=false preempts=5')],
    ['bad preempt count', SAMPLE_LOG.replace('preempts=5 yields=0', 'preempts=3 yields=0')],
    ['bad preempt yields', SAMPLE_LOG.replace('yields=0 switches=8', 'yields=1 switches=8')],
    ['bad preempt switches', SAMPLE_LOG.replace('preempts=5 yields=0 switches=8', 'preempts=5 yields=0 switches=2')],
    ['bad preempt ticks', SAMPLE_LOG.replace('ticks_before=120 ticks_after=127', 'ticks_before=120 ticks_after=120')],
    ['bad preempt idle', SAMPLE_LOG.replace('idle_before=9 idle_after=9', 'idle_before=9 idle_after=10')],
    ['bad preempt enabled', SAMPLE_LOG.replace('preempt_enabled=true', 'preempt_enabled=false')],
    [
      'preempt after splash marker',
      SAMPLE_LOG.replace(`${preemptSample}\n`, '').replace(
        'RUSTYOS_KERNEL_BOOT ok=true',
        `${preemptSample}\nRUSTYOS_KERNEL_BOOT ok=true`,
      ),
    ],
    ['missing splash marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_SPLASH', 'RUSTYOS_KERNEL_OTHER')],
    ['bad splash stages', SAMPLE_LOG.replace('SPLASH ok=true stages=9', 'SPLASH ok=true stages=8')],
    ['bad splash progress', SAMPLE_LOG.replace('progress=100 width=1280', 'progress=99 width=1280')],
    ['bad splash logo flag', SAMPLE_LOG.replace('logo=true wordmark=true', 'logo=false wordmark=true')],
    ['bad splash width', SAMPLE_LOG.replace('progress=100 width=1280 height=800', 'progress=100 width=1024 height=800')],
    [
      'bad splash stage text',
      SAMPLE_LOG.replace('stage="Boot checks passed"', 'stage="Boot checks failed"'),
    ],
    [
      'splash after boot marker',
      SAMPLE_LOG.replace(`${splashSample}\n`, '').replace(
        'RUSTYOS_KERNEL_HALT',
        `${splashSample}\nRUSTYOS_KERNEL_HALT`,
      ),
    ],
    ['missing user init', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_INIT', 'RUSTYOS_KERNEL_OTHER')],
    ['bad user max processes', SAMPLE_LOG.replace('max_processes=14', 'max_processes=13')],
    ['bad user code selector', SAMPLE_LOG.replace('user_code=0x2b', 'user_code=0x2a')],
    ['bad user data selector', SAMPLE_LOG.replace('user_data=0x33', 'user_data=0x32')],
    ['bad user init syscall vector', SAMPLE_LOG.replace('syscall_vector=128 stack_pages=4', 'syscall_vector=127 stack_pages=4')],
    ['bad user stack pages', SAMPLE_LOG.replace('stack_pages=4', 'stack_pages=3')],
    ['bad user stack top', SAMPLE_LOG.replace('stack_top=0x7ffffffff000', 'stack_top=0x7fffffffe000')],
    ['bad user stack guard', SAMPLE_LOG.replace('stack_guard=0x7fffffffa000', 'stack_guard=0x7fffffff9000')],
    [
      'user init after user elf',
      SAMPLE_LOG.replace(`${userInitSample}\n`, '').replace(
        `${userElfSample}\n`,
        `${userElfSample}\n${userInitSample}\n`,
      ),
    ],
    ['missing user elf', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_ELF', 'RUSTYOS_KERNEL_OTHER')],
    ['bad user elf entry', SAMPLE_LOG.replace('entry=0x400000', 'entry=0x10000')],
    ['bad user elf segments', SAMPLE_LOG.replace('segments=3 rx_pages=1', 'segments=2 rx_pages=1')],
    ['bad user elf rx pages', SAMPLE_LOG.replace('rx_pages=1 ro_pages=1', 'rx_pages=0 ro_pages=1')],
    ['bad user elf ro pages', SAMPLE_LOG.replace('ro_pages=1 rw_pages=2', 'ro_pages=0 rw_pages=2')],
    ['bad user elf rw pages', SAMPLE_LOG.replace('rw_pages=2 bss_bytes=4108', 'rw_pages=0 bss_bytes=4108')],
    ['bad user elf bss', SAMPLE_LOG.replace('bss_bytes=4108', 'bss_bytes=0')],
    ['bad user elf file bytes', SAMPLE_LOG.replace('file_bytes=424', 'file_bytes=0')],
    ['bad user elf permissions', SAMPLE_LOG.replace('file_bytes=424 permissions=true', 'file_bytes=424 permissions=false')],
    ['bad user elf stack mapping', SAMPLE_LOG.replace('permissions=true stack_mapping=true', 'permissions=true stack_mapping=false')],
    ['bad user elf validation cases', SAMPLE_LOG.replace('validation_cases=25 validation_rejected=25', 'validation_cases=25 validation_rejected=24')],
    ['bad user elf validation rejected', SAMPLE_LOG.replace('validation_cases=25 validation_rejected=25', 'validation_cases=24 validation_rejected=25')],
    ['bad user elf header accounting', SAMPLE_LOG.replace('header_ok=true isolation=true', 'header_ok=false isolation=true')],
    ['bad user elf tables freed', SAMPLE_LOG.replace('tables_freed=true frames_before=65090 frames_after=65090', 'tables_freed=false frames_before=65090 frames_after=65090')],
    ['bad user elf frames', SAMPLE_LOG.replace('tables_freed=true frames_before=65090 frames_after=65090', 'tables_freed=true frames_before=65090 frames_after=65089')],
    [
      'user elf after user marker',
      SAMPLE_LOG.replace(`${userElfSample}\n`, '').replace(
        'RUSTYOS_KERNEL_SPLASH',
        `${userElfSample}\nRUSTYOS_KERNEL_SPLASH`,
      ),
    ],
    ['missing hello output', SAMPLE_LOG.replace('hello from ring 3\n', '')],
    ['missing user marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER ok=true', 'RUSTYOS_KERNEL_OTHER ok=true')],
    ['bad user hello code', SAMPLE_LOG.replace('hello_code=28685', 'hello_code=28684')],
    ['bad user concurrent a', SAMPLE_LOG.replace('concurrent_a=28685', 'concurrent_a=28684')],
    ['bad user concurrent b', SAMPLE_LOG.replace('concurrent_b=28685', 'concurrent_b=28684')],
    ['bad user output bytes', SAMPLE_LOG.replace('output_bytes=54', 'output_bytes=53')],
    ['bad user write calls', SAMPLE_LOG.replace('write_calls=15', 'write_calls=14')],
    ['bad user write bytes', SAMPLE_LOG.replace('write_bytes=54', 'write_bytes=53')],
    ['bad user zero writes', SAMPLE_LOG.replace('zero_writes=3', 'zero_writes=2')],
    ['bad user bad pointer', SAMPLE_LOG.replace('bad_pointer=3', 'bad_pointer=2')],
    ['bad user bad fd', SAMPLE_LOG.replace('bad_fd=3', 'bad_fd=2')],
    ['bad user bad length', SAMPLE_LOG.replace('bad_length=3', 'bad_length=2')],
    ['bad user bad number', SAMPLE_LOG.replace('bad_number=3', 'bad_number=2')],
    ['bad user yields', SAMPLE_LOG.replace('yields=3 sleeps=3', 'yields=2 sleeps=3')],
    ['bad user sleeps', SAMPLE_LOG.replace('sleeps=3 getpids=3', 'sleeps=2 getpids=3')],
    ['bad user getpids', SAMPLE_LOG.replace('getpids=3 exits=3', 'getpids=2 exits=3')],
    ['bad user exits', SAMPLE_LOG.replace('exits=3 pids=3', 'exits=2 pids=3')],
    ['bad user pids', SAMPLE_LOG.replace('pids=3 ring3_calls=30', 'pids=2 ring3_calls=30')],
    ['bad user ring3 calls', SAMPLE_LOG.replace('ring3_calls=30 cr3_matches=30', 'ring3_calls=29 cr3_matches=30')],
    ['bad user cr3 matches', SAMPLE_LOG.replace('cr3_matches=30 cr3_mismatches=0', 'cr3_matches=29 cr3_mismatches=0')],
    ['bad user cr3 mismatches', SAMPLE_LOG.replace('cr3_mismatches=0 sleep_ticks=3', 'cr3_mismatches=1 sleep_ticks=3')],
    ['bad user sleep ticks low', SAMPLE_LOG.replace('sleep_ticks=3 faults=4', 'sleep_ticks=1 faults=4')],
    ['bad user sleep ticks high', SAMPLE_LOG.replace('sleep_ticks=3 faults=4', 'sleep_ticks=251 faults=4')],
    ['bad user faults count', SAMPLE_LOG.replace('faults=4 read_vec=14', 'faults=3 read_vec=14')],
    ['bad user read vector', SAMPLE_LOG.replace('read_vec=14 read_error=4', 'read_vec=13 read_error=4')],
    ['bad user read error', SAMPLE_LOG.replace('read_error=4 read_cr2=0x1000', 'read_error=5 read_cr2=0x1000')],
    ['bad user read cr2', SAMPLE_LOG.replace('read_cr2=0x1000 write_vec', 'read_cr2=0x2000 write_vec')],
    ['bad user write vector', SAMPLE_LOG.replace('write_vec=14 write_error=7', 'write_vec=13 write_error=7')],
    ['bad user write error', SAMPLE_LOG.replace('write_error=7 write_cr2_ok', 'write_error=6 write_cr2_ok')],
    ['bad user priv vector', SAMPLE_LOG.replace('priv_vec=13 priv_error=0', 'priv_vec=14 priv_error=0')],
    ['bad user priv error', SAMPLE_LOG.replace('priv_error=0 kernel_vec=14', 'priv_error=1 kernel_vec=14')],
    ['bad user kernel vector', SAMPLE_LOG.replace('kernel_vec=14 kernel_error=5', 'kernel_vec=13 kernel_error=5')],
    ['bad user kernel error', SAMPLE_LOG.replace('kernel_error=5 kernel_cr2', 'kernel_error=4 kernel_cr2')],
    ['bad user kernel cr2', SAMPLE_LOG.replace('kernel_cr2=0xffffffff80000000', 'kernel_cr2=0x0')],
    ['bad user frame leak', SAMPLE_LOG.replace('frame_leak=0 heap_before', 'frame_leak=1 heap_before')],
    ['bad user frames mismatch', SAMPLE_LOG.replace('frames_before=65090 frames_after=65090 frame_leak=0', 'frames_before=65090 frames_after=65089 frame_leak=0')],
    ['bad user heap leak', SAMPLE_LOG.replace('heap_leak=0 alive=2', 'heap_leak=1 alive=2')],
    ['bad user heap mismatch', SAMPLE_LOG.replace('heap_before=16384 heap_after=16384 heap_leak=0', 'heap_before=16384 heap_after=32768 heap_leak=0')],
    ['bad user alive', SAMPLE_LOG.replace('alive=2 cr3_restored=true', 'alive=3 cr3_restored=true')],
    ['bad user cr3 restored', SAMPLE_LOG.replace('cr3_restored=true invariants=true', 'cr3_restored=false invariants=true')],
    ['bad user invariants', SAMPLE_LOG.replace('cr3_restored=true invariants=true', 'cr3_restored=true invariants=false')],
    ['missing user fault', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_FAULT ok=true pid=4', 'RUSTYOS_KERNEL_OTHER ok=true pid=4')],
    ['bad user fault pid', SAMPLE_LOG.replace('pid=4 vector=14', 'pid=8 vector=14')],
    ['bad user fault vector', SAMPLE_LOG.replace('pid=4 vector=14 name=page-fault', 'pid=4 vector=13 name=page-fault')],
    ['bad user fault name', SAMPLE_LOG.replace('pid=4 vector=14 name=page-fault', 'pid=4 vector=14 name=general-protection')],
    ['bad user fault error', SAMPLE_LOG.replace('pid=4 vector=14 name=page-fault error=0x4', 'pid=4 vector=14 name=page-fault error=0x5')],
    ['bad user fault rip', SAMPLE_LOG.replace('rip=0x400123', 'rip=0x1000')],
    ['bad user fault cs', SAMPLE_LOG.replace('rip=0x400123 cs=0x2b', 'rip=0x400123 cs=0x33')],
    ['bad user fault rflags', SAMPLE_LOG.replace('cs=0x2b rflags=0x246 cr2=0x1000', 'cs=0x2b rflags=0x0 cr2=0x1000')],
    ['bad user fault cr2', SAMPLE_LOG.replace('cr2=0x1000 rsp=0x7fffffffeff0 code', 'cr2=0x2000 rsp=0x7fffffffeff0 code')],
    ['bad user fault write cr2', SAMPLE_LOG.replace('cr2=0x401000', 'cr2=0x1000')],
    ['bad user fault rsp', SAMPLE_LOG.replace('cr2=0x1000 rsp=0x7fffffffeff0', 'cr2=0x1000 rsp=0x1000')],
    ['bad user fault code', SAMPLE_LOG.replace('cr2=0x1000 rsp=0x7fffffffeff0 code=0xfa00000e', 'cr2=0x1000 rsp=0x7fffffffeff0 code=0xfa00000f')],
    ['bad user fault priv vector', SAMPLE_LOG.replace('vector=13 name=general-protection', 'vector=14 name=general-protection')],
    ['bad user fault kernel cr2', SAMPLE_LOG.replace('cr2=0xffffffff80000000', 'cr2=0x80000000')],
    ['user faults after user marker', userFaultsAfterUser],
    [
      'user marker after splash marker',
      SAMPLE_LOG.replace(`${userSample}\n`, '').replace(
        'RUSTYOS_KERNEL_HALT',
        `${userSample}\nRUSTYOS_KERNEL_HALT`,
      ),
    ],
    ['phase 8 faults before user marker', phase8FaultsBeforeUser],
    ['phase 8 fault bad cr2', SAMPLE_LOG.replace('pid=8 vector=14 name=page-fault error=0x4 rip=0x400033 cs=0x2b rflags=0x246 cr2=0x40000000', 'pid=8 vector=14 name=page-fault error=0x4 rip=0x400033 cs=0x2b rflags=0x246 cr2=0x1000')],
    ['phase 8 fault bad unaligned cr2', SAMPLE_LOG.replace('pid=9 vector=14 name=page-fault error=0x7 rip=0x400042 cs=0x2b rflags=0x246 cr2=0x40000000', 'pid=9 vector=14 name=page-fault error=0x7 rip=0x400042 cs=0x2b rflags=0x246 cr2=0x40000001')],
    ['phase 8 fault bad error', SAMPLE_LOG.replace('pid=8 vector=14 name=page-fault error=0x4', 'pid=8 vector=14 name=page-fault error=0x6')],
    ['missing user mem marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_MEM ok=true', 'RUSTYOS_KERNEL_OTHER ok=true')],
    ['bad user mem code', mutateMem('mem_code=32781', 'mem_code=32780')],
    ['bad user mem brk ok', mutateMem('brk_ok=5', 'brk_ok=3')],
    ['bad user mem brk errors', mutateMem('brk_errors=2', 'brk_errors=1')],
    ['bad user mem mmap ok', mutateMem('mmap_ok=8', 'mmap_ok=7')],
    ['bad user mem mmap errors', mutateMem('mmap_errors=4', 'mmap_errors=3')],
    ['bad user mem unmap ok', mutateMem('unmap_ok=7', 'unmap_ok=5')],
    ['bad user mem unmap errors', mutateMem('unmap_errors=2', 'unmap_errors=1')],
    ['bad user mem mprotect ok', mutateMem('mprotect_ok=3', 'mprotect_ok=2')],
    ['bad user mem mprotect errors', mutateMem('mprotect_errors=4', 'mprotect_errors=3')],
    ['bad user mem wx rejected', mutateMem('wx_rejected=2', 'wx_rejected=1')],
    ['bad user mem bad range rejected', mutateMem('bad_range_rejected=6', 'bad_range_rejected=3')],
    ['bad user mem invalid prot rejected', mutateMem('invalid_prot_rejected=2', 'invalid_prot_rejected=1')],
    ['bad user mem fault count', mutateMem('faults=2', 'faults=1')],
    ['bad user mem unmap pid', mutateMem('unmap_fault_pid=8', 'unmap_fault_pid=7')],
    ['bad user mem unmap vector', mutateMem('unmap_fault_vec=14', 'unmap_fault_vec=13')],
    ['bad user mem unmap error', mutateMem('unmap_fault_error=4', 'unmap_fault_error=5')],
    ['bad user mem unmap cr2 flag', mutateMem('unmap_cr2_ok=true', 'unmap_cr2_ok=false')],
    ['bad user mem mprotect pid', mutateMem('mprotect_fault_pid=9', 'mprotect_fault_pid=8')],
    ['bad user mem mprotect error', mutateMem('mprotect_fault_error=7', 'mprotect_fault_error=5')],
    ['bad user mem user fault cs', mutateMem('user_fault_cs=true', 'user_fault_cs=false')],
    ['bad user mem max brk pages', mutateMem('max_brk_pages=1024', 'max_brk_pages=512')],
    ['bad user mem max mmap pages', mutateMem('max_mmap_pages=1024', 'max_mmap_pages=512')],
    ['bad user mem mmap base', mutateMem('mmap_base=0x40000000', 'mmap_base=0x20000000')],
    ['bad user mem mmap limit', mutateMem('mmap_limit=0x50000000', 'mmap_limit=0x60000000')],
    ['bad user mem image limit', mutateMem('image_limit=0x20000000', 'image_limit=0x10000000')],
    ['missing program store marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_FS ok=true', 'RUSTYOS_KERNEL_OTHER ok=true')],
    ['bad program store files', mutateFs('files=16', 'files=15')],
    ['bad program store total bytes', mutateFs('total_bytes=131640', 'total_bytes=131641')],
    ['bad program store data bytes', mutateFs('data_bytes=130584', 'data_bytes=0')],
    ['bad program store header size', mutateFs('header_size=32', 'header_size=31')],
    ['bad program store entry size', mutateFs('entry_size=64', 'entry_size=63')],
    ['bad program store name bytes', mutateFs('name_bytes=32', 'name_bytes=31')],
    ['bad program store max name', mutateFs('max_name_len=17', 'max_name_len=16')],
    ['bad program store crc flag', mutateFs('crc32=true', 'crc32=false')],
    ['bad program store sorted flag', mutateFs('sorted=true', 'sorted=false')],
    ['bad program store read only flag', mutateFs('read_only=true', 'read_only=false')],
    ['bad program store elf headers', mutateFs('elf_headers=true', 'elf_headers=false')],
    ['bad program store names', mutateFs('names_ok=true', 'names_ok=false')],
    ['bad program store validation cases', mutateFs('validation_cases=25 validation_rejected=25', 'validation_cases=19 validation_rejected=19')],
    ['bad program store validation rejected', mutateFs('validation_cases=25 validation_rejected=25', 'validation_cases=25 validation_rejected=24')],
    ['bad program store synthetic flag', mutateFs('synthetic_ok=true', 'synthetic_ok=false')],
    ['bad program store read ok', mutateFs('read_checks=2 read_ok=2', 'read_checks=2 read_ok=1')],
    ['bad program store eof checks', mutateFs('eof_checks=1', 'eof_checks=0')],
    ['bad program store missing rejected', mutateFs('missing_rejected=7', 'missing_rejected=5')],
    ['bad program store bad names rejected', mutateFs('bad_names_rejected=5', 'bad_names_rejected=3')],
    ['bad program store lookup consistency', mutateFs('lookup_hits=16 lookup_misses=7', 'lookup_hits=16 lookup_misses=6')],
    ['bad program store lookup hits low', mutateFs('lookup_hits=16', 'lookup_hits=15')],
    ['bad program store lookup misses low', mutateFs('lookup_misses=7', 'lookup_misses=5')],
    ['bad program store bytes served', mutateFs('bytes_served=130584', 'bytes_served=0')],
    ['bad program store reads low', mutateFs('reads=5', 'reads=3')],
    ['bad program store read bytes low', mutateFs('read_bytes=96', 'read_bytes=95')],
    ['bad program store read errors low', mutateFs('read_errors=2', 'read_errors=1')],
    [
      'program store after user init marker',
      SAMPLE_LOG.replace(`${fsSample}\n`, '').replace(
        userInitSample,
        `${userInitSample}\n${fsSample}`,
      ),
    ],
    ['missing user proc marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_PROC ok=true', 'RUSTYOS_KERNEL_OTHER ok=true')],
    ['bad user proc files', mutateProc('files=16', 'files=15')],
    ['bad user proc fs lookups', mutateProc('fs_lookups=15', 'fs_lookups=14')],
    ['bad user proc fs hits', mutateProc('fs_hits=12', 'fs_hits=11')],
    ['bad user proc fs misses zero', mutateProc('fs_misses=3', 'fs_misses=0')],
    ['bad user proc fs bytes zero', mutateProc('fs_bytes=84360', 'fs_bytes=0')],
    ['bad user proc exec code', mutateProc('exec_code=33037', 'exec_code=33036')],
    ['bad user proc spawn code', mutateProc('spawn_code=35422', 'spawn_code=35421')],
    ['bad user proc spawn exec code', mutateProc('spawn_exec_code=35598', 'spawn_exec_code=35597')],
    ['bad user proc exec calls', mutateProc('exec_calls=3', 'exec_calls=2')],
    ['bad user proc exec ok', mutateProc('exec_ok=2', 'exec_ok=1')],
    ['bad user proc exec errors', mutateProc('exec_errors=1', 'exec_errors=0')],
    ['bad user proc exec freed frames', mutateProc('exec_freed_frames=36', 'exec_freed_frames=0')],
    ['bad user proc child exec calls', mutateProc('child_exec_calls=1', 'child_exec_calls=0')],
    ['bad user proc child exec ok', mutateProc('child_exec_ok=1', 'child_exec_ok=0')],
    ['bad user proc child exec freed frames', mutateProc('child_exec_freed_frames=18', 'child_exec_freed_frames=0')],
    ['bad user proc spawn calls', mutateProc('spawn_calls=7', 'spawn_calls=6')],
    ['bad user proc spawn ok', mutateProc('spawn_ok=4', 'spawn_ok=3')],
    ['bad user proc spawn errors', mutateProc('spawn_errors=3', 'spawn_errors=2')],
    ['bad user proc wait calls', mutateProc('wait_calls=8', 'wait_calls=7')],
    ['bad user proc wait reaped', mutateProc('wait_reaped=3', 'wait_reaped=2')],
    ['bad user proc wait errors', mutateProc('wait_errors=5', 'wait_errors=4')],
    ['bad user proc wait blocks', mutateProc('wait_blocks=2', 'wait_blocks=0')],
    ['bad user proc orphans reaped', mutateProc('orphans_reaped=1', 'orphans_reaped=0')],
    ['bad user proc output bytes', mutateProc('output_bytes=44', 'output_bytes=43')],
    ['bad user proc frames mismatch', mutateProc('frames_before=65090 frames_after=65090', 'frames_before=65090 frames_after=65089')],
    ['bad user proc frame leak', mutateProc('frame_leak=0', 'frame_leak=1')],
    ['bad user proc heap mismatch', mutateProc('heap_before=16384 heap_after=16384', 'heap_before=16384 heap_after=32768')],
    ['bad user proc heap leak', mutateProc('heap_leak=0', 'heap_leak=1')],
    ['bad user proc alive', mutateProc('alive=2', 'alive=3')],
    ['bad user proc cr3 restored', mutateProc('cr3_restored=true', 'cr3_restored=false')],
    ['bad user proc invariants', mutateProc('invariants=true', 'invariants=false')],
    [
      'user mem after user proc marker',
      SAMPLE_LOG.replace(`${userMemSample}\n`, '').replace(
        'RUSTYOS_KERNEL_SPLASH',
        `${userMemSample}\nRUSTYOS_KERNEL_SPLASH`,
      ),
    ],
    [
      'user proc after splash marker',
      SAMPLE_LOG.replace(`${userProcSample}\n`, '').replace(
        'RUSTYOS_KERNEL_BOOT ok=true',
        `${userProcSample}\nRUSTYOS_KERNEL_BOOT ok=true`,
      ),
    ],
    ['missing virtio-blk marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_VIRTIO_BLK', 'RUSTYOS_KERNEL_OTHER')],
    ['bad virtio pci slot', mutateVirtio('pci=00:02.0', 'pci=00:20.0')],
    ['bad virtio io base', mutateVirtio('io=0xc000', 'io=0x0')],
    ['bad virtio capacity', mutateVirtio('capacity_sectors=8192', 'capacity_sectors=8191')],
    ['bad virtio blocks', mutateVirtio('blocks=1024', 'blocks=1023')],
    ['bad virtio queue size', mutateVirtio('queue_size=256', 'queue_size=8')],
    ['bad virtio flush', mutateVirtio('flush=true', 'flush=false')],
    ['bad virtio features', mutateVirtio('features=0x79006e54', 'features=0x79006c54')],
    [
      'virtio after volume marker',
      SAMPLE_LOG.replace(`${virtioSample}\n`, '').replace(
        `${volumeSample}\n`,
        `${volumeSample}\n${virtioSample}\n`,
      ),
    ],
    ['missing volume marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_VOLUME', 'RUSTYOS_KERNEL_OTHER')],
    ['bad volume fresh', mutateVolume('fresh=true', 'fresh=false')],
    ['bad volume persisted', mutateVolume('persisted=false', 'persisted=true')],
    ['bad volume boot count', mutateVolume('boot_count=1', 'boot_count=2')],
    ['bad volume previous count', mutateVolume('previous_count=0', 'previous_count=1')],
    ['bad volume total blocks', mutateVolume('total_blocks=1024', 'total_blocks=1023')],
    ['bad volume block size', mutateVolume('block_size=4096', 'block_size=512')],
    ['bad volume journal entries', mutateVolume('journal_entries=20', 'journal_entries=19')],
    ['bad volume generation', mutateVolume('generation=10', 'generation=9')],
    ['bad volume files', mutateVolume('files=1 ', 'files=0 ')],
    ['bad volume api checks', mutateVolume('api_checks=24', 'api_checks=23')],
    ['bad volume api flag', mutateVolume('api_ok=true', 'api_ok=false')],
    ['bad volume crash cases', mutateVolume('crash_cases=104', 'crash_cases=103')],
    ['bad volume crash flag', mutateVolume('crash_ok=true', 'crash_ok=false')],
    ['bad volume corrupt rejected', mutateVolume('corrupt_rejected=6', 'corrupt_rejected=5')],
    ['bad volume corrupt flag', mutateVolume('corrupt_ok=true', 'corrupt_ok=false')],
    ['bad volume sync flag', mutateVolume('sync_ok=true', 'sync_ok=false')],
    [
      'volume after user init marker',
      SAMPLE_LOG.replace(`${volumeSample}\n`, '').replace(
        `${userInitSample}\n`,
        `${userInitSample}\n${volumeSample}\n`,
      ),
    ],
    ['missing user fs marker', SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_FS', 'RUSTYOS_KERNEL_OTHER')],
    ['bad user fs code', mutateUserFs('code=36877', 'code=36876')],
    ['bad user fs create calls', mutateUserFs('create_calls=3', 'create_calls=2')],
    ['bad user fs create ok', mutateUserFs('create_ok=2', 'create_ok=1')],
    ['bad user fs create errors', mutateUserFs('create_errors=1', 'create_errors=0')],
    ['bad user fs read calls', mutateUserFs('read_calls=7', 'read_calls=6')],
    ['bad user fs read ok', mutateUserFs('read_ok=5', 'read_ok=4')],
    ['bad user fs read errors', mutateUserFs('read_errors=2', 'read_errors=1')],
    ['bad user fs write calls', mutateUserFs('write_calls=6', 'write_calls=5')],
    ['bad user fs write ok', mutateUserFs('write_ok=3', 'write_ok=2')],
    ['bad user fs write errors', mutateUserFs('write_errors=3', 'write_errors=2')],
    ['bad user fs remove calls', mutateUserFs('remove_calls=2', 'remove_calls=1')],
    ['bad user fs remove ok', mutateUserFs('remove_ok=1', 'remove_ok=0')],
    ['bad user fs remove errors', mutateUserFs('remove_errors=1', 'remove_errors=0')],
    ['bad user fs stat calls', mutateUserFs('stat_calls=2', 'stat_calls=1')],
    ['bad user fs stat ok', mutateUserFs('stat_ok=1', 'stat_ok=0')],
    ['bad user fs stat errors', mutateUserFs('stat_errors=1', 'stat_errors=0')],
    ['bad user fs list calls', mutateUserFs('list_calls=4', 'list_calls=3')],
    ['bad user fs list ok', mutateUserFs('list_ok=3', 'list_ok=2')],
    ['bad user fs list errors', mutateUserFs('list_errors=1', 'list_errors=0')],
    ['bad user fs sync calls', mutateUserFs('sync_calls=1', 'sync_calls=0')],
    ['bad user fs sync ok', mutateUserFs('sync_ok=1', 'sync_ok=0')],
    ['bad user fs sync errors', mutateUserFs('sync_errors=0', 'sync_errors=1')],
    ['bad user fs bytes read', mutateUserFs('bytes_read=60', 'bytes_read=59')],
    ['bad user fs bytes written', mutateUserFs('bytes_written=37', 'bytes_written=36')],
    ['bad user fs fault errors', mutateUserFs('fault_errors=2', 'fault_errors=1')],
    ['bad user fs file flag', mutateUserFs('file_ok=true', 'file_ok=false')],
    ['bad user fs frame leak', mutateUserFs('frame_leak=0', 'frame_leak=1')],
    [
      'bad user fs frame mismatch',
      mutateUserFs('frames_before=65090 frames_after=65090', 'frames_before=65090 frames_after=65089'),
    ],
    ['bad user fs heap leak', mutateUserFs('heap_leak=0', 'heap_leak=1')],
    [
      'bad user fs heap mismatch',
      mutateUserFs('heap_before=16384 heap_after=16384', 'heap_before=16384 heap_after=32768'),
    ],
    ['bad user fs alive', mutateUserFs('alive=2', 'alive=3')],
    ['bad user fs cr3 restored', mutateUserFs('cr3_restored=true', 'cr3_restored=false')],
    ['bad user fs invariants', mutateUserFs('invariants=true', 'invariants=false')],
    [
      'user fs before user proc marker',
      SAMPLE_LOG.replace(`${userFsSample}\n`, '').replace(
        `${userProcSample}\n`,
        `${userFsSample}\n${userProcSample}\n`,
      ),
    ],
    [
      'user fs after splash marker',
      SAMPLE_LOG.replace(`${userFsSample}\n`, '').replace(
        `${splashSample}\n`,
        `${splashSample}\n${userFsSample}\n`,
      ),
    ],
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
  const crashSample = FATAL_SAMPLE_LOG.split('\n').find((line) =>
    line.startsWith('RUSTYOS_KERNEL_CRASH_SCREEN '),
  );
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
    ['fatal missing display marker', FATAL_SAMPLE_LOG.replace('RUSTYOS_KERNEL_DISPLAY', 'RUSTYOS_KERNEL_OTHER')],
    ['fatal missing crash screen', FATAL_SAMPLE_LOG.replace('RUSTYOS_KERNEL_CRASH_SCREEN', 'RUSTYOS_KERNEL_OTHER')],
    [
      'fatal crash screen title false',
      FATAL_SAMPLE_LOG.replace('title=true details=true registers=true', 'title=false details=true registers=true'),
    ],
    [
      'fatal crash screen registers false',
      FATAL_SAMPLE_LOG.replace('title=true details=true registers=true', 'title=true details=true registers=false'),
    ],
    [
      'fatal crash screen wrong source',
      FATAL_SAMPLE_LOG.replace('CRASH_SCREEN ok=true source=exception', 'CRASH_SCREEN ok=true source=panic'),
    ],
    [
      'fatal crash screen wrong vector',
      FATAL_SAMPLE_LOG.replace(
        'CRASH_SCREEN ok=true source=exception vector=8',
        'CRASH_SCREEN ok=true source=exception vector=14',
      ),
    ],
    [
      'fatal crash screen wrong width',
      FATAL_SAMPLE_LOG.replace(
        'CRASH_SCREEN ok=true source=exception vector=8 name=double-fault width=1280',
        'CRASH_SCREEN ok=true source=exception vector=8 name=double-fault width=1024',
      ),
    ],
    [
      'fatal crash screen after panic',
      `${FATAL_SAMPLE_LOG.replace(`${crashSample}\n`, '')}${crashSample}\n`,
    ],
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
  verifyRustPanicMarkers(RUST_PANIC_SAMPLE_LOG, 'self-test rust panic');
  const rustCrashSample = RUST_PANIC_SAMPLE_LOG.split('\n').find((line) =>
    line.startsWith('RUSTYOS_KERNEL_CRASH_SCREEN '),
  );
  const rustPanicBadCases = [
    [
      'rust panic missing test marker',
      RUST_PANIC_SAMPLE_LOG.replace('RUSTYOS_KERNEL_PANIC_TEST', 'RUSTYOS_KERNEL_OTHER'),
    ],
    [
      'rust panic missing panic message',
      RUST_PANIC_SAMPLE_LOG.replace('RUSTYOS_KERNEL_PANIC deliberate', 'RUSTYOS_KERNEL_OTHER deliberate'),
    ],
    [
      'rust panic wrong message',
      RUST_PANIC_SAMPLE_LOG.replace(
        'deliberate test panic for the kernel panic screen',
        'something else',
      ),
    ],
    [
      'rust panic missing crash screen',
      RUST_PANIC_SAMPLE_LOG.replace('RUSTYOS_KERNEL_CRASH_SCREEN', 'RUSTYOS_KERNEL_OTHER'),
    ],
    [
      'rust panic crash source exception',
      RUST_PANIC_SAMPLE_LOG.replace('CRASH_SCREEN ok=true source=panic', 'CRASH_SCREEN ok=true source=exception'),
    ],
    [
      'rust panic crash title false',
      RUST_PANIC_SAMPLE_LOG.replace(
        'title=true details=true registers=false',
        'title=false details=true registers=false',
      ),
    ],
    [
      'rust panic crash registers true',
      RUST_PANIC_SAMPLE_LOG.replace(
        'title=true details=true registers=false',
        'title=true details=true registers=true',
      ),
    ],
    [
      'rust panic crash wrong width',
      RUST_PANIC_SAMPLE_LOG.replace(
        'CRASH_SCREEN ok=true source=panic width=1280',
        'CRASH_SCREEN ok=true source=panic width=1024',
      ),
    ],
    [
      'rust panic missing splash',
      RUST_PANIC_SAMPLE_LOG.replace('RUSTYOS_KERNEL_SPLASH', 'RUSTYOS_KERNEL_OTHER'),
    ],
    ['rust panic extra halt', `${RUST_PANIC_SAMPLE_LOG}RUSTYOS_KERNEL_HALT\n`],
    [
      'rust panic normal boot marker',
      RUST_PANIC_SAMPLE_LOG.replace('RUSTYOS_KERNEL_PANIC_TEST', 'RUSTYOS_KERNEL_BOOT ok=true\nRUSTYOS_KERNEL_PANIC_TEST'),
    ],
    [
      'rust panic with fatal exception',
      RUST_PANIC_SAMPLE_LOG.replace(
        'RUSTYOS_KERNEL_PANIC_TEST',
        'RUSTYOS_KERNEL_EXCEPTION vector=8 name=double-fault recovered=false\nRUSTYOS_KERNEL_PANIC_TEST',
      ),
    ],
    [
      'rust panic crash screen after panic',
      `${RUST_PANIC_SAMPLE_LOG.replace(`${rustCrashSample}\n`, '')}${rustCrashSample}\n`,
    ],
  ];
  for (const [name, log] of rustPanicBadCases) {
    let rejected = false;
    try {
      verifyRustPanicMarkers(log, name);
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error(`self-test case '${name}' was accepted`);
  }
  let crossRejected = false;
  try {
    verifyRustPanicMarkers(FATAL_SAMPLE_LOG, 'x');
  } catch {
    crossRejected = true;
  }
  if (!crossRejected) throw new Error('self-test: double-fault log was accepted as a Rust panic');
  crossRejected = false;
  try {
    verifyFatalMarkers(RUST_PANIC_SAMPLE_LOG, 'x');
  } catch {
    crossRejected = true;
  }
  if (!crossRejected) throw new Error('self-test: Rust panic log was accepted as a double fault');
  verifyVolumeFailureMarkers(VOLUME_FAILURE_SAMPLE_LOG, 'self-test volume failure');
  const volumeFailureBadCases = [
    ['volume failure ok', VOLUME_FAILURE_SAMPLE_LOG.replace('VOLUME ok=false reason=bad-superblock', 'VOLUME ok=true')],
    ['volume failure missing reason', VOLUME_FAILURE_SAMPLE_LOG.replace('VOLUME ok=false reason=bad-superblock', 'VOLUME ok=false')],
    ['volume failure user fs ok', VOLUME_FAILURE_SAMPLE_LOG.replace('USER_FS ok=false reason=fs', 'USER_FS ok=true')],
    ['volume failure user proc failed', VOLUME_FAILURE_SAMPLE_LOG.replace('USER_PROC ok=true', 'USER_PROC ok=false')],
    ['volume failure bad stages', VOLUME_FAILURE_SAMPLE_LOG.replace('stages=9', 'stages=8')],
    ['volume failure boot ok', VOLUME_FAILURE_SAMPLE_LOG.replace('BOOT ok=false', 'BOOT ok=true')],
    ['volume failure panic', `${VOLUME_FAILURE_SAMPLE_LOG}RUSTYOS_KERNEL_PANIC test\n`],
    [
      'volume failure user fs before user proc',
      VOLUME_FAILURE_SAMPLE_LOG.replace('RUSTYOS_KERNEL_USER_FS ok=false reason=fs\n', '').replace(
        'RUSTYOS_KERNEL_USER_PROC ok=true\n',
        'RUSTYOS_KERNEL_USER_FS ok=false reason=fs\nRUSTYOS_KERNEL_USER_PROC ok=true\n',
      ),
    ],
  ];
  for (const [name, log] of volumeFailureBadCases) {
    let rejected = false;
    try {
      verifyVolumeFailureMarkers(log, name);
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error(`self-test case '${name}' was accepted`);
  }
  console.log('PASS: kernel marker self-test');

  const imageInfo = { width: 320, height: 200 };
  checkSplashImage(syntheticSplash(), imageInfo, 'self-test splash');
  checkPanicImage(syntheticPanic(), imageInfo, 'self-test panic');
  const badScreenshots = [
    ['splash wrong size', () => checkSplashImage(syntheticSplash(), { width: 640, height: 400 }, 'x')],
    ['splash black', () => checkSplashImage(makeSyntheticImage(320, 200, () => [0, 0, 0]), imageInfo, 'x')],
    ['splash uniform', () => checkSplashImage(makeSyntheticImage(320, 200, () => [16, 38, 60]), imageInfo, 'x')],
    ['splash missing copper', () => checkSplashImage(syntheticSplash({ copper: false }), imageInfo, 'x')],
    ['splash missing white', () => checkSplashImage(syntheticSplash({ white: false }), imageInfo, 'x')],
    ['splash missing ice', () => checkSplashImage(syntheticSplash({ ice: false }), imageInfo, 'x')],
    ['splash inverted gradient', () => checkSplashImage(syntheticSplash({ invert: true }), imageInfo, 'x')],
    ['splash given panic image', () => checkSplashImage(syntheticPanic(), imageInfo, 'x')],
    ['panic wrong size', () => checkPanicImage(syntheticPanic(), { width: 640, height: 400 }, 'x')],
    ['panic black', () => checkPanicImage(makeSyntheticImage(320, 200, () => [0, 0, 0]), imageInfo, 'x')],
    ['panic uniform blue', () => checkPanicImage(makeSyntheticImage(320, 200, () => [10, 20, 60]), imageInfo, 'x')],
    ['panic missing banner', () => checkPanicImage(syntheticPanic({ banner: false }), imageInfo, 'x')],
    ['panic missing text', () => checkPanicImage(syntheticPanic({ text: false }), imageInfo, 'x')],
    ['panic given splash image', () => checkPanicImage(syntheticSplash(), imageInfo, 'x')],
  ];
  for (const [name, runCase] of badScreenshots) {
    let rejected = false;
    try {
      runCase();
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error(`self-test screenshot case '${name}' was accepted`);
  }
  console.log('PASS: kernel screenshot self-test');
}

const DISK_BYTES = 4 * 1024 * 1024;

function createBlankDisk(tempDir, name) {
  const diskPath = path.join(tempDir, name);
  const bytes = Buffer.alloc(DISK_BYTES, 0);
  fs.writeFileSync(diskPath, bytes);
  return diskPath;
}

// Read RustyFS v2 superblocks and boot_count directly from the raw disk image
// to prove the data is really on the virtual block device.
function verifyDiskVolume(diskPath, expected, label) {
  const bytes = fs.readFileSync(diskPath);
  if (bytes.length !== DISK_BYTES) {
    throw new Error(`${label}: disk image is ${bytes.length} bytes, expected ${DISK_BYTES}`);
  }
  const parseSuperblock = (slot) => {
    const block = bytes.subarray(slot * 4096, slot * 4096 + 4096);
    if (block.subarray(0, 8).toString('latin1') !== 'RUSTYFS2') return null;
    if (block.readUInt32LE(8) !== 2 || block.readUInt32LE(12) !== 4096) {
      throw new Error(`${label}: superblock ${slot} has a bad version or block size`);
    }
    for (let i = 40; i < 60; i++) {
      if (block[i] !== 0) throw new Error(`${label}: superblock ${slot} reserved bytes are not zero`);
    }
    for (let i = 64; i < 4096; i++) {
      if (block[i] !== 0) throw new Error(`${label}: superblock ${slot} header tail is not zero`);
    }
    const storedCrc = block.readUInt32LE(60);
    if (crc32(block.subarray(0, 60)) !== storedCrc) {
      throw new Error(`${label}: superblock ${slot} CRC does not match`);
    }
    return {
      slot,
      generation: Number(block.readBigUInt64LE(16)),
      totalBlocks: Number(block.readBigUInt64LE(24)),
      dirCrc: block.readUInt32LE(32),
      bitmapCrc: block.readUInt32LE(36),
    };
  };
  const slots = [parseSuperblock(0), parseSuperblock(1)];
  if (!slots[0] || !slots[1]) {
    throw new Error(`${label}: disk is missing a valid RustyFS superblock copy`);
  }
  for (const slot of slots) {
    if (slot.totalBlocks !== 1024) {
      throw new Error(`${label}: superblock ${slot.slot} total_blocks=${slot.totalBlocks}, expected 1024`);
    }
  }
  const newest = slots[0].generation > slots[1].generation ? slots[0] : slots[1];
  const older = newest === slots[0] ? slots[1] : slots[0];
  if (newest.slot !== (newest.generation % 2 === 1 ? 0 : 1)) {
    throw new Error(`${label}: superblock slot ${newest.slot} does not match generation ${newest.generation}`);
  }
  if (newest.generation !== expected.generation || older.generation !== expected.previousGeneration) {
    throw new Error(
      `${label}: disk generations ${slots[0].generation}/${slots[1].generation}, expected newest=${expected.generation} older=${expected.previousGeneration}`,
    );
  }
  const block = (index) => bytes.subarray(index * 4096, index * 4096 + 4096);
  if (crc32(block(2)) !== newest.dirCrc || crc32(block(3)) !== newest.bitmapCrc) {
    throw new Error(`${label}: disk directory or bitmap CRC does not match the newest superblock`);
  }
  const directory = block(2);
  const files = [];
  for (let index = 0; index < 64; index++) {
    const entry = directory.subarray(index * 64, index * 64 + 64);
    if (entry[0] === 0) break;
    const nameEnd = entry.indexOf(0);
    if (nameEnd <= 0 || nameEnd >= 32) throw new Error(`${label}: disk has an invalid file name`);
    files.push({
      name: entry.subarray(0, nameEnd).toString('latin1'),
      size: entry.readUInt32LE(32),
      firstBlock: entry.readUInt32LE(36),
      kind: entry.readUInt32LE(40),
      crc: entry.readUInt32LE(44),
    });
  }
  const byName = new Map(files.map((file) => [file.name, file]));
  const bootCount = byName.get('boot_count');
  const note = byName.get('syscall_note');
  if (!bootCount || !note) {
    throw new Error(`${label}: disk directory is missing boot_count or syscall_note: ${files.map((file) => file.name).join(',')}`);
  }
  const readFile = (file) => {
    const out = Buffer.alloc(file.size);
    let copied = 0;
    let blockIndex = 0;
    while (copied < file.size) {
      const count = Math.min(4096, file.size - copied);
      bytes.copy(out, copied, (file.firstBlock + blockIndex) * 4096, (file.firstBlock + blockIndex) * 4096 + count);
      copied += count;
      blockIndex += 1;
    }
    if (crc32(out) !== file.crc) throw new Error(`${label}: disk file ${file.name} CRC does not match`);
    return out;
  };
  const bootText = readFile(bootCount).toString('latin1');
  const noteText = readFile(note).toString('latin1');
  if (bootText !== String(expected.bootCount)) {
    throw new Error(`${label}: disk boot_count is ${JSON.stringify(bootText)}, expected ${expected.bootCount}`);
  }
  if (noteText !== 'written by ring 3\n') {
    throw new Error(`${label}: disk syscall_note is ${JSON.stringify(noteText)}`);
  }
  return { newest: newest.generation, older: older.generation, files: files.map((file) => file.name) };
}

async function bootMode({
  label,
  firmware,
  iso,
  tempDir,
  ovmfCode,
  ovmfVars,
  expectPanic = false,
  panicKind = 'exception',
  expectStoreFailure = false,
  expectVolumeFailure = false,
  serialKey = firmware,
  diskFile,
  expectedVolume = DEFAULT_VOLUME_EXPECTATION,
  expectedDisk = null,
}) {
  const serialFile = path.join(tempDir, `serial-${serialKey}.log`);
  const monitorPort = await getFreePort();
  const args = [
    '-machine', 'q35', ...tcgCpuArgs(qemuAccel), '-m', '256', '-smp', '1', '-nic', 'none',
    '-display', 'none', '-no-reboot',
    '-serial', `file:${serialFile.replace(/\\/g, '/')}`,
    '-monitor', `tcp:127.0.0.1:${monitorPort},server=on,wait=off`,
    '-cdrom', iso,
    '-drive', `file=${diskFile.replace(/\\/g, '/')},if=none,id=blk0,format=raw`,
    '-device', 'virtio-blk-pci,drive=blk0',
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
  let monitorSocket = null;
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
      if (log.includes('RUSTYOS_KERNEL_PANIC ')) {
        panickedAt = Date.now();
        break;
      }
      if (spawnError) fail(`${label}: cannot start QEMU (${qemuBin}): ${spawnError.message}`);
      if (exited) fail(`${label}: QEMU exited early (code ${exited.code}, signal ${exited.signal})`);
      await sleep(50);
    }
    const log = readSerial();
    let info = null;
    let fatalInfo = null;
    if (expectPanic) {
      if (!panickedAt) fail(`${label}: timeout waiting for RUSTYOS_KERNEL_PANIC\n${log.slice(-1600)}`);
      fatalInfo = panicKind === 'rust'
        ? verifyRustPanicMarkers(log, label)
        : verifyFatalMarkers(log, label);
    } else if (expectStoreFailure) {
      if (panickedAt) fail(`${label}: custom kernel panic detected\n${log.slice(-1600)}`);
      if (!haltedAt) fail(`${label}: store failure boot did not complete in time`);
      verifyStoreFailureMarkers(log, label);
      console.log(`${label} rejected the corrupted program store after ${haltedAt - start} ms`);
    } else if (expectVolumeFailure) {
      if (panickedAt) fail(`${label}: custom kernel panic detected\n${log.slice(-1600)}`);
      if (!haltedAt) fail(`${label}: volume failure boot did not complete in time`);
      verifyVolumeFailureMarkers(log, label);
      console.log(`${label} rejected the corrupted volume after ${haltedAt - start} ms`);
    } else {
      if (panickedAt) fail(`${label}: custom kernel panic detected\n${log.slice(-1600)}`);
      info = verifyMarkers(log, label, expectedVolume);
      if (!haltedAt) fail(`${label}: boot did not complete in time`);
      console.log(
        `${label} booted in ${haltedAt - start} ms: Limine, ${info.width}x${info.height} ${info.bpp}bpp framebuffer, ${info.entries} memory map entries, ${Math.round(info.usableBytes / (1024 * 1024))} MiB usable, ${info.totalFrames} frames, ${info.regions} HHDM regions (${info.mapped2m}x2MiB + ${info.mapped4k}x4KiB), CR3 switch and paging test passed, ${info.displayPages} display pages, ${info.consoleCols}x${info.consoleRows} console cells, ${info.timerTicks} timer ticks, GDT/TSS/IST1 and IDT loaded, page-fault diagnostics recovered, ${info.schedCreated} threads created, ${info.preemptCount} timer preemptions across 2 workers (${info.preemptPTicks}/${info.preemptQTicks} ticks), splash drawn (${info.splashStages} stages)`,
      );
    }

    if (!expectStoreFailure && !expectVolumeFailure) {
      const expected = expectPanic
        ? { width: fatalInfo.width, height: fatalInfo.height }
        : { width: info.width, height: info.height };
      await sleep(200);
      monitorSocket = await connectTcp(monitorPort);
      monitorSocket.on('data', () => {});
      const ppmFile = path.join(tempDir, `screen-${serialKey}.ppm`);
      monitorSocket.write(`screendump "${ppmFile.replace(/\\/g, '/')}"\n`);
      const shotDeadline = Date.now() + 10000;
      while (Date.now() < shotDeadline && !ppmFileReady(ppmFile)) {
        await sleep(50);
      }
      if (!ppmFileReady(ppmFile)) {
        fail(`${label}: monitor screendump did not produce a complete image`);
      }
      const image = parsePpm(fs.readFileSync(ppmFile));
      const stats = expectPanic
        ? checkPanicImage(image, expected, label)
        : checkSplashImage(image, expected, label);
      const kind = expectPanic ? 'panic' : 'splash';
      const pngFile = path.join(artifactsDir, `kernel-${serialKey}-${kind}.png`);
      fs.writeFileSync(pngFile, image.png);
      console.log(
        `${label} ${kind} screenshot: ${path.relative(repo, pngFile)} (${image.width}x${image.height}, ${(stats.nonBlackRatio * 100).toFixed(1)}% non-black, ${stats.distinctColors} colors, mean rgb ${stats.meanRed.toFixed(1)}/${stats.meanGreen.toFixed(1)}/${stats.meanBlue.toFixed(1)}${expectPanic ? `, red ${(stats.redRatio * 100).toFixed(2)}%, light ${(stats.lightRatio * 100).toFixed(2)}%` : `, copper ${(stats.copperRatio * 100).toFixed(2)}%, white ${(stats.whiteRatio * 100).toFixed(2)}%, ice ${(stats.iceRatio * 100).toFixed(2)}%`})`,
      );

    }

    try { monitorSocket.destroy(); } catch {}
    try { child.kill(); } catch {}
    const killDeadline = Date.now() + 5000;
    while (!exited && Date.now() < killDeadline) await sleep(50);

    if (expectPanic) {
      const kindText = panicKind === 'rust' ? 'Rust panic' : 'double fault';
      const checkedText = panicKind === 'rust'
        ? 'boot checks, splash, Rust panic screen, crash screen, and panic marker verified'
        : 'IST1 stack, diagnostics, register dump, crash screen, and panic marker verified';
      console.log(`${label} hit a fatal ${kindText} after ${panickedAt - start} ms: ${checkedText}`);
    }
    if (expectedDisk) {
      const diskInfo = verifyDiskVolume(diskFile, expectedDisk, label);
      console.log(
        `${label} disk image verified: generation ${diskInfo.newest} (older ${diskInfo.older}), files ${diskInfo.files.join(',')}`,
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
    try { if (monitorSocket) monitorSocket.destroy(); } catch {}
    try { if (child && !exited) child.kill(); } catch {}
    if (child) {
      const killDeadline = Date.now() + 5000;
      while (!exited && Date.now() < killDeadline) await sleep(50);
    }
  }
}

function buildKernelIso(label, kernelBin, iso, workDir, modulePath) {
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
    '--module',
    modulePath,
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
  const storePath = path.join(kernelOutDir, 'programs.rfs');
  if (!fs.existsSync(storePath)) fail(`program store was not produced at ${storePath}`);
  const fatalKernelOutDir = path.join(fatalTargetDir, 'x86_64-unknown-none', 'release');
  const fatalKernelBin = [
    path.join(fatalKernelOutDir, 'rustyos-kernel'),
    path.join(fatalKernelOutDir, 'rustyos-kernel.exe'),
  ].find((candidate) => fs.existsSync(candidate));
  if (!fatalKernelBin) fail(`fatal kernel binary was not produced in ${fatalKernelOutDir}`);
  const fatalStorePath = path.join(fatalKernelOutDir, 'programs.rfs');
  if (!fs.existsSync(fatalStorePath)) fail(`fatal program store was not produced at ${fatalStorePath}`);

  const rustPanicTargetDir = path.join(targetDir, 'kernel-rust-panic-test');
  const rustPanicBuildEnv = {
    ...process.env,
    CARGO_TARGET_DIR: rustPanicTargetDir,
    RUSTYOS_KERNEL_FAULT_TEST: 'panic',
  };
  run('Rust panic kernel build', 'cargo', kernelBuildArgs, { env: rustPanicBuildEnv });
  const rustPanicKernelOutDir = path.join(rustPanicTargetDir, 'x86_64-unknown-none', 'release');
  const rustPanicKernelBin = [
    path.join(rustPanicKernelOutDir, 'rustyos-kernel'),
    path.join(rustPanicKernelOutDir, 'rustyos-kernel.exe'),
  ].find((candidate) => fs.existsSync(candidate));
  if (!rustPanicKernelBin) {
    fail(`Rust panic kernel binary was not produced in ${rustPanicKernelOutDir}`);
  }
  const rustPanicStorePath = path.join(rustPanicKernelOutDir, 'programs.rfs');
  if (!fs.existsSync(rustPanicStorePath)) {
    fail(`Rust panic program store was not produced at ${rustPanicStorePath}`);
  }

  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-kernel-'));
  try {
    const iso = path.join(tempDir, 'rustyos-kernel.iso');
    const isoResult = buildKernelIso(
      'kernel ISO build',
      kernelBin,
      iso,
      path.join(tempDir, 'work'),
      storePath,
    );
    const fatalIso = path.join(tempDir, 'rustyos-kernel-fatal.iso');
    const fatalIsoResult = buildKernelIso(
      'fatal kernel ISO build',
      fatalKernelBin,
      fatalIso,
      path.join(tempDir, 'work-fatal'),
      fatalStorePath,
    );
    const rustPanicIso = path.join(tempDir, 'rustyos-kernel-rust-panic.iso');
    const rustPanicIsoResult = buildKernelIso(
      'Rust panic kernel ISO build',
      rustPanicKernelBin,
      rustPanicIso,
      path.join(tempDir, 'work-rust-panic'),
      rustPanicStorePath,
    );
    const corruptStoreDir = path.join(tempDir, 'corrupt-store');
    fs.mkdirSync(corruptStoreDir, { recursive: true });
    const corruptStorePath = path.join(corruptStoreDir, 'programs.rfs');
    const corruptBytes = Buffer.from(fs.readFileSync(storePath));
    corruptBytes[corruptBytes.length - 1] ^= 0xff;
    fs.writeFileSync(corruptStorePath, corruptBytes);
    const corruptIso = path.join(tempDir, 'rustyos-kernel-corrupt-store.iso');
    const corruptIsoResult = buildKernelIso(
      'corrupt store kernel ISO build',
      kernelBin,
      corruptIso,
      path.join(tempDir, 'work-corrupt'),
      corruptStorePath,
    );

    const { code: ovmfCode, vars: ovmfVars } = findOvmf();
    const persistenceDisk = createBlankDisk(tempDir, 'persistence-volume.img');
    const uefiDisk = createBlankDisk(tempDir, 'uefi-volume.img');
    const corruptDisk = createBlankDisk(tempDir, 'corrupt-volume.img');
    const fatalDisk = createBlankDisk(tempDir, 'fatal-volume.img');
    const rustDisk = createBlankDisk(tempDir, 'rust-volume.img');
    const brokenVolumeDisk = path.join(tempDir, 'broken-volume.img');
    const brokenVolumeBytes = Buffer.alloc(DISK_BYTES, 0);
    brokenVolumeBytes.fill(0xa5, 0, 4096);
    brokenVolumeBytes.fill(0x5a, 4096, 8192);
    fs.writeFileSync(brokenVolumeDisk, brokenVolumeBytes);

    const biosLog = await bootMode({
      label: 'legacy BIOS',
      firmware: 'bios',
      iso,
      tempDir,
      diskFile: persistenceDisk,
      expectedDisk: { generation: 16, previousGeneration: 15, bootCount: 1 },
    });
    const persistLog = await bootMode({
      label: 'legacy BIOS persistent reboot',
      firmware: 'bios',
      iso,
      tempDir,
      serialKey: 'bios-persist',
      diskFile: persistenceDisk,
      expectedVolume: { fresh: false, bootCount: 2, previousCount: 1, persisted: true, generation: 24, files: 2 },
      expectedDisk: { generation: 31, previousGeneration: 30, bootCount: 2 },
    });
    const uefiLog = await bootMode({
      label: 'UEFI',
      firmware: 'uefi',
      iso,
      tempDir,
      ovmfCode,
      ovmfVars,
      diskFile: uefiDisk,
      expectedDisk: { generation: 16, previousGeneration: 15, bootCount: 1 },
    });
    const volumeFailureLog = await bootMode({
      label: 'legacy BIOS corrupt volume disk',
      firmware: 'bios',
      iso,
      tempDir,
      serialKey: 'volume-failure',
      expectVolumeFailure: true,
      diskFile: brokenVolumeDisk,
    });
    if (!fs.readFileSync(brokenVolumeDisk).equals(brokenVolumeBytes)) {
      fail('corrupt volume disk was modified by the rejected boot');
    }
    console.log('corrupt volume disk image verified unchanged: no auto-format');
    const corruptLog = await bootMode({
      label: 'legacy BIOS corrupt program store',
      firmware: 'bios',
      iso: corruptIso,
      tempDir,
      serialKey: 'store-failure',
      expectStoreFailure: true,
      diskFile: corruptDisk,
    });
    const fatalLog = await bootMode({
      label: 'legacy BIOS fatal double-fault',
      firmware: 'bios',
      iso: fatalIso,
      tempDir,
      expectPanic: true,
      serialKey: 'fatal',
      diskFile: fatalDisk,
      expectedDisk: { generation: 16, previousGeneration: 15, bootCount: 1 },
    });
    const rustPanicLog = await bootMode({
      label: 'legacy BIOS Rust panic screen',
      firmware: 'bios',
      iso: rustPanicIso,
      tempDir,
      expectPanic: true,
      panicKind: 'rust',
      serialKey: 'rust',
      diskFile: rustDisk,
      expectedDisk: { generation: 16, previousGeneration: 15, bootCount: 1 },
    });
    fs.writeFileSync(
      path.join(artifactsDir, 'qemu-kernel-boot.log'),
      `=== legacy BIOS ===\n${biosLog}\n=== legacy BIOS persistent reboot ===\n${persistLog}\n=== UEFI ===\n${uefiLog}\n=== legacy BIOS corrupt volume disk ===\n${volumeFailureLog}\n=== legacy BIOS corrupt program store ===\n${corruptLog}\n=== legacy BIOS fatal double-fault ===\n${fatalLog}\n=== legacy BIOS Rust panic screen ===\n${rustPanicLog}\n`,
    );
    console.log(
      `kernel ISO: ${isoResult.iso_bytes} bytes, kernel ${isoResult.kernel_bytes} bytes, store ${isoResult.module_bytes} bytes; corrupt store ISO ${corruptIsoResult.iso_bytes} bytes; fatal kernel ${fatalIsoResult.kernel_bytes} bytes; Rust panic kernel ${rustPanicIsoResult.kernel_bytes} bytes`,
    );
    console.log('PASS: QEMU custom kernel boot test (BIOS, persistent reboot, UEFI, corrupt volume disk, corrupt program store, fatal double-fault, Rust panic screen; disk, splash, and panic screenshots)');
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
