#!/usr/bin/env node
// RustyOS legacy-BIOS QEMU boot check.
//
// Boots the ISO with QEMU's default firmware (SeaBIOS, no OVMF/pflash) and
// default VGA / PS/2 input (no virtio-gpu) to verify both the BIOS El Torito
// entry and the standard-VGA display fallback reach the desktop. Also takes a
// monitor screendump after desktop-ready, asserts the scanout is 1280x800 and
// non-black, and saves artifacts/vm-bios-boot.png. Uses a temporary copy of
// rustyos-data.img and no special firmware setup.
//
// Environment overrides:
//   QEMU_BIN    QEMU binary (default: qemu-system-x86_64)
//   QEMU_L      QEMU firmware search dir (adds -L <dir>)
//   QEMU_ACCEL  accelerator, for example "kvm" or "tcg,thread=multi"
//   ISO         ISO path (default: test.iso)
//   TIMEOUT_MS  boot timeout (default: 180000)
//
// Requires Node.js 18+ (no npm packages).

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
import { tcgCpuArgs } from './qemu-args.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const iso = path.resolve(process.env.ISO || path.join(repo, 'test.iso'));
const qemuBin = process.env.QEMU_BIN || 'qemu-system-x86_64';
const qemuL = process.env.QEMU_L || '';
const qemuAccel = (process.env.QEMU_ACCEL || '').trim();
const timeoutMs = Number(process.env.TIMEOUT_MS || 180000);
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

const cleanText = (text) =>
  text.replace(/\x1b\[[0-9;?=]*[A-Za-z]/g, '').replace(/\x1b./g, '').replace(/\r/g, '\n');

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

// Parse a binary PPM (P6) screendump and encode it as an 8-bit RGB PNG.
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

async function main() {
  if (!fs.existsSync(iso)) fail(`ISO not found at ${iso}; run: bash image/build-iso.sh`);
  const dataSource = path.join(repo, 'rustyos-data.img');
  if (!fs.existsSync(dataSource)) {
    fail(`persistent data image not found at ${dataSource}; run: bash image/build-iso.sh`);
  }
  fs.mkdirSync(artifactsDir, { recursive: true });
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-bios-'));
  const dataImage = path.join(tempDir, 'rustyos-data.img');
  fs.copyFileSync(dataSource, dataImage);
  const serialPort = await getFreePort();
  const monitorPort = await getFreePort();
  // No pflash drive and no -vga/-device overrides: QEMU uses its default
  // legacy BIOS (SeaBIOS), standard VGA adapter, and PS/2 keyboard/mouse.
  const args = [
    '-machine', 'q35', ...tcgCpuArgs(qemuAccel), '-m', '1024', '-smp', '2', '-nic', 'none',
    '-display', 'none', '-no-reboot', '-boot', 'd',
    '-serial', `tcp:127.0.0.1:${serialPort},server=on,wait=off`,
    '-monitor', `tcp:127.0.0.1:${monitorPort},server=on,wait=off`,
    '-drive', `if=virtio,format=raw,file=${dataImage}`,
    '-cdrom', iso,
  ];
  if (qemuL) args.unshift('-L', qemuL);
  if (qemuAccel) args.unshift('-accel', qemuAccel);

  const start = Date.now();
  const child = spawn(qemuBin, args, { cwd: tempDir, stdio: ['ignore', 'ignore', 'pipe'] });
  let qemuStderr = '';
  let exited = null;
  let spawnError = null;
  child.on('error', (error) => { spawnError = error; });
  child.on('exit', (code, signal) => { exited = { code, signal }; });
  child.stderr.on('data', (chunk) => { qemuStderr += chunk.toString(); });

  let serialText = '';
  let serialSocket = null;
  let monitorSocket = null;
  try {
    try {
      serialSocket = await connectTcp(serialPort);
    } catch (error) {
      const detail = spawnError
        ? `cannot start QEMU (${qemuBin}): ${spawnError.message}`
        : error.message;
      fail(`serial port did not open: ${detail}\n${qemuStderr.slice(0, 800)}`);
    }
    serialSocket.on('data', (chunk) => { serialText += chunk.toString('latin1'); });

    let readyAt = 0;
    const deadline = start + timeoutMs;
    while (Date.now() < deadline) {
      if (serialText.includes('Kernel panic')) break;
      if (serialText.includes('RUSTYOS_DESKTOP_READY')) {
        readyAt = Date.now();
        break;
      }
      if (spawnError) fail(`cannot start QEMU (${qemuBin}): ${spawnError.message}`);
      if (exited) fail(`QEMU exited early (code ${exited.code}, signal ${exited.signal})`);
      await sleep(50);
    }
    const log = cleanText(serialText);
    if (log.includes('Kernel panic')) fail('kernel panic detected during legacy BIOS boot');
    if (!readyAt) fail(`timeout waiting for RUSTYOS_DESKTOP_READY\n${log.slice(-1600)}`);
    for (const needle of [
      'RUSTYOS_INIT_START',
      'gpu modules: loaded',
      'splash framebuffer: 1280x800',
      'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat',
      'RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip',
      'RUSTYOS_INPUT_READY',
      'RUSTYOS_DESKTOP_READY width=1280 height=800',
    ]) {
      if (!log.includes(needle)) fail(`serial log does not contain ${JSON.stringify(needle)}`);
    }
    console.log(`desktop ready at ${readyAt - start} ms (wall clock, legacy BIOS/SeaBIOS, default VGA, QEMU launch to marker)`);
    fs.writeFileSync(path.join(artifactsDir, 'qemu-bios-boot.log'), log);

    monitorSocket = await connectTcp(monitorPort);
    monitorSocket.on('data', () => {});
    await sleep(200);
    const ppmFile = path.join(tempDir, 'bios-boot.ppm');
    monitorSocket.write(`screendump ${ppmFile}\n`);
    const shotDeadline = Date.now() + 10000;
    while (
      Date.now() < shotDeadline
      && !(fs.existsSync(ppmFile) && fs.statSync(ppmFile).size > 1000)
    ) {
      await sleep(50);
    }
    if (!fs.existsSync(ppmFile) || fs.statSync(ppmFile).size <= 1000) {
      fail('default-VGA screendump did not produce a framebuffer image');
    }
    await sleep(40);
    const image = parsePpm(fs.readFileSync(ppmFile));
    if (image.width !== 1280 || image.height !== 800) {
      fail(`default-VGA screendump is ${image.width}x${image.height}, expected 1280x800`);
    }
    // Sample the whole frame and reject a black or uniform scanout.
    let sampled = 0;
    let nonBlack = 0;
    const colors = new Set();
    for (let y = 0; y < image.height; y += 8) {
      for (let x = 0; x < image.width; x += 8) {
        const offset = (y * image.width + x) * 3;
        const r = image.rgb[offset];
        const g = image.rgb[offset + 1];
        const b = image.rgb[offset + 2];
        sampled += 1;
        if (Math.max(r, g, b) > 8) nonBlack += 1;
        colors.add((r << 16) | (g << 8) | b);
      }
    }
    const nonBlackRatio = nonBlack / sampled;
    if (nonBlackRatio < 0.05) {
      fail(`default-VGA scanout is nearly black (${(nonBlackRatio * 100).toFixed(1)}% non-black pixels)`);
    }
    if (colors.size < 16) {
      fail(`default-VGA scanout has only ${colors.size} distinct sampled colors`);
    }
    const pngFile = path.join(artifactsDir, 'vm-bios-boot.png');
    fs.writeFileSync(pngFile, image.png);
    console.log(`screenshot: ${path.relative(repo, pngFile)} (${image.width}x${image.height}, ${(nonBlackRatio * 100).toFixed(1)}% non-black pixels)`);

    monitorSocket.write('quit\n');
    const exitDeadline = Date.now() + 12000;
    while (Date.now() < exitDeadline && !exited) await sleep(50);
    if (!exited) fail('QEMU did not exit after monitor quit');
    if (exited.code !== 0) fail(`QEMU exited with code ${exited.code}, signal ${exited.signal}`);
    console.log('PASS: QEMU legacy BIOS boot test');
  } catch (error) {
    const log = cleanText(serialText);
    fs.writeFileSync(path.join(artifactsDir, 'qemu-bios-boot-failed.log'), log);
    if (qemuStderr.trim()) console.error(`--- qemu stderr ---\n${qemuStderr.slice(-800)}`);
    if (log) console.error(`--- serial tail ---\n${log.slice(-1600)}`);
    throw error;
  } finally {
    try { if (serialSocket) serialSocket.destroy(); } catch {}
    try { if (monitorSocket) monitorSocket.destroy(); } catch {}
    try { if (!exited) child.kill(); } catch {}
    const killDeadline = Date.now() + 5000;
    while (!exited && Date.now() < killDeadline) await sleep(50);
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

main().catch((error) => {
  if (!process.exitCode) process.exitCode = 1;
  if (error && error.message && !`${error.message}`.startsWith('FAIL:')) {
    console.error(`FAIL: ${error.message}`);
  }
});
