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
    idtHandlers !== 49 ||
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
    splashStages < 5 ||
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
      preemptIndex < splashIndex &&
      splashIndex < bootIndex &&
      bootIndex < haltIndex
    )
  ) {
    throw new Error(
      `${label}: exception, register, fault, IRQ lock, scheduler, splash, boot, and halt markers are out of order`,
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
  'RUSTYOS_KERNEL_GDT_TSS ok=true gdt_limit=39 gdt_base=0xffffffff80006000 tss_base=0xffffffff80007000 ist1_top=0xffffffff80008000 cs=0x8 tr=0x18',
  'RUSTYOS_KERNEL_IDT ok=true entries=256 handlers=49 limit=4095 base=0xffffffff80002100 cs=0x8',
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
  'RUSTYOS_KERNEL_SPLASH ok=true stages=5 progress=100 width=1280 height=800 logo=true wordmark=true bar=true footer=true stage="Boot checks passed"',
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

const RUST_PANIC_SAMPLE_LOG = [
  'RUSTYOS_KERNEL_DISPLAY ok=true width=1280 height=800 bpp=32 pitch=5120 bytes=4096000 address=0xffff8000fd000000 pages=1000 mapped=true writable=true nx=true readback=true red_size=8 red_shift=16 green_size=8 green_shift=8 blue_size=8 blue_shift=0 memory_model=1',
  'RUSTYOS_KERNEL_SPLASH ok=true stages=5 progress=100 width=1280 height=800 logo=true wordmark=true bar=true footer=true stage="Boot checks passed"',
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
    ['bad gdt limit', SAMPLE_LOG.replace('gdt_limit=39', 'gdt_limit=0')],
    ['bad gdt tr', SAMPLE_LOG.replace('tr=0x18', 'tr=0x0')],
    ['missing gdt tss', SAMPLE_LOG.replace('RUSTYOS_KERNEL_GDT_TSS', 'RUSTYOS_KERNEL_OTHER')],
    ['bad idt limit', SAMPLE_LOG.replace('limit=4095', 'limit=0')],
    ['bad idt handler count', SAMPLE_LOG.replace('handlers=49', 'handlers=48')],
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
    ['bad splash stages', SAMPLE_LOG.replace('SPLASH ok=true stages=5', 'SPLASH ok=true stages=4')],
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

async function bootMode({
  label,
  firmware,
  iso,
  tempDir,
  ovmfCode,
  ovmfVars,
  expectPanic = false,
  panicKind = 'exception',
  serialKey = firmware,
}) {
  const serialFile = path.join(tempDir, `serial-${serialKey}.log`);
  const monitorPort = await getFreePort();
  const args = [
    '-machine', 'q35', ...tcgCpuArgs(qemuAccel), '-m', '256', '-smp', '1', '-nic', 'none',
    '-display', 'none', '-no-reboot',
    '-serial', `file:${serialFile.replace(/\\/g, '/')}`,
    '-monitor', `tcp:127.0.0.1:${monitorPort},server=on,wait=off`,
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
    } else {
      if (panickedAt) fail(`${label}: custom kernel panic detected\n${log.slice(-1600)}`);
      info = verifyMarkers(log, label);
      if (!haltedAt) fail(`${label}: boot did not complete in time`);
      console.log(
        `${label} booted in ${haltedAt - start} ms: Limine, ${info.width}x${info.height} ${info.bpp}bpp framebuffer, ${info.entries} memory map entries, ${Math.round(info.usableBytes / (1024 * 1024))} MiB usable, ${info.totalFrames} frames, ${info.regions} HHDM regions (${info.mapped2m}x2MiB + ${info.mapped4k}x4KiB), CR3 switch and paging test passed, ${info.displayPages} display pages, ${info.consoleCols}x${info.consoleRows} console cells, ${info.timerTicks} timer ticks, GDT/TSS/IST1 and IDT loaded, page-fault diagnostics recovered, ${info.schedCreated} threads created, ${info.preemptCount} timer preemptions across 2 workers (${info.preemptPTicks}/${info.preemptQTicks} ticks), splash drawn (${info.splashStages} stages)`,
      );
    }

    const expected = expectPanic
      ? { width: fatalInfo.width, height: fatalInfo.height }
      : { width: info.width, height: info.height };
    await sleep(200);
    monitorSocket = await connectTcp(monitorPort);
    monitorSocket.on('data', () => {});
    const ppmFile = path.join(tempDir, `screen-${serialKey}.ppm`);
    monitorSocket.write(`screendump "${ppmFile.replace(/\\/g, '/')}"\n`);
    const shotDeadline = Date.now() + 10000;
    while (
      Date.now() < shotDeadline
      && !(fs.existsSync(ppmFile) && fs.statSync(ppmFile).size > 1000)
    ) {
      await sleep(50);
    }
    if (!fs.existsSync(ppmFile) || fs.statSync(ppmFile).size <= 1000) {
      fail(`${label}: monitor screendump did not produce an image`);
    }
    await sleep(40);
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
    const rustPanicIso = path.join(tempDir, 'rustyos-kernel-rust-panic.iso');
    const rustPanicIsoResult = buildKernelIso(
      'Rust panic kernel ISO build',
      rustPanicKernelBin,
      rustPanicIso,
      path.join(tempDir, 'work-rust-panic'),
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
    const rustPanicLog = await bootMode({
      label: 'legacy BIOS Rust panic screen',
      firmware: 'bios',
      iso: rustPanicIso,
      tempDir,
      expectPanic: true,
      panicKind: 'rust',
      serialKey: 'rust',
    });
    fs.writeFileSync(
      path.join(artifactsDir, 'qemu-kernel-boot.log'),
      `=== legacy BIOS ===\n${biosLog}\n=== UEFI ===\n${uefiLog}\n=== legacy BIOS fatal double-fault ===\n${fatalLog}\n=== legacy BIOS Rust panic screen ===\n${rustPanicLog}\n`,
    );
    console.log(`kernel ISO: ${isoResult.iso_bytes} bytes, kernel ${isoResult.kernel_bytes} bytes; fatal kernel ${fatalIsoResult.kernel_bytes} bytes; Rust panic kernel ${rustPanicIsoResult.kernel_bytes} bytes`);
    console.log('PASS: QEMU custom kernel boot test (BIOS, UEFI, fatal double-fault, Rust panic screen; splash and panic screenshots)');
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
