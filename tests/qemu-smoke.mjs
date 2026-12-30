#!/usr/bin/env node
// RustyOS desktop QEMU smoke test.
//
// Boots test.iso in QEMU (UEFI + virtio-gpu-pci + virtio-keyboard-pci +
// virtio-tablet-pci + a fresh copy of rustyos-data.img on virtio-blk), waits
// for the desktop, drives it with real QMP input events, saves screenshots
// from the VM framebuffer, checks serial markers, shuts down through the
// desktop confirmation dialog, then boots a second time on the same data disk
// to verify that settings and notes persist across a reboot.
//
// Environment overrides:
//   QEMU_BIN    QEMU binary (default: qemu-system-x86_64)
//   QEMU_L      QEMU firmware search dir (adds -L <dir>)
//   QEMU_ACCEL  accelerator, for example "kvm" or "tcg,thread=multi"
//   OVMF_CODE   UEFI firmware code image (auto-detected when omitted)
//   OVMF_VARS   optional UEFI variable store template (copied to temp)
//   ISO         ISO path (default: test.iso)
//   TIMEOUT_MS  total boot timeout (default: 360000)
//
// Requires Node.js 18+ (no npm packages).

import { execFileSync, spawn } from 'node:child_process';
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
const timeoutMs = Number(process.env.TIMEOUT_MS || 360000);
const artifactsDir = path.join(repo, 'artifacts');
const WIDTH = 1280;
const HEIGHT = 800;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function fail(message) {
  console.error(`FAIL: ${message}`);
  process.exitCode = 1;
  throw new Error(message);
}

function findOvmfCode() {
  const candidates = [
    process.env.OVMF_CODE,
    qemuL ? path.join(qemuL, 'edk2-x86_64-code.fd') : '',
    '/usr/share/OVMF/OVMF_CODE_4M.fd',
    '/usr/share/OVMF/OVMF_CODE.fd',
    '/usr/share/edk2/x64/OVMF_CODE.4m.fd',
    '/usr/share/edk2-ovmf/x64/OVMF_CODE.fd',
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  fail(`UEFI firmware code image not found. Set OVMF_CODE. Tried: ${candidates.join(', ')}`);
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

function connectTcp(port, timeoutMs = 10000) {
  const start = Date.now();
  return new Promise((resolve, reject) => {
    const attempt = () => {
      const socket = net.connect(port, '127.0.0.1');
      socket.once('connect', () => resolve(socket));
      socket.once('error', () => {
        socket.destroy();
        if (Date.now() - start > timeoutMs) {
          reject(new Error(`TCP connect to 127.0.0.1:${port} timed out`));
        } else {
          setTimeout(attempt, 50);
        }
      });
    };
    attempt();
  });
}

// Minimal QMP client used for the second boot's persistence check.
async function openQmp(port) {
  const socket = await connectTcp(port, 15000);
  let buffer = '';
  let nextId = 1;
  const pending = new Map();
  socket.on('data', (chunk) => {
    buffer += chunk.toString();
    let idx;
    while ((idx = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, idx).trim();
      buffer = buffer.slice(idx + 1);
      if (!line) continue;
      const msg = JSON.parse(line);
      if (msg.id && pending.has(msg.id)) {
        const { resolve, reject } = pending.get(msg.id);
        pending.delete(msg.id);
        if (msg.error) reject(new Error(JSON.stringify(msg.error)));
        else resolve(msg.return);
      }
    }
  });
  const cmd = (execute, args = {}) => new Promise((resolve, reject) => {
    const id = String(nextId++);
    pending.set(id, { resolve, reject });
    socket.write(JSON.stringify({ execute, arguments: args, id }) + '\n');
    setTimeout(() => {
      if (pending.has(id)) {
        pending.delete(id);
        reject(new Error(`QMP timeout: ${execute}`));
      }
    }, 15000);
  });
  await sleep(250);
  await cmd('qmp_capabilities');
  return { cmd, close: () => socket.destroy() };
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

// Convert a binary PPM (P6) screendump to an 8-bit RGB PNG.
function ppmToPng(buf) {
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
    png: Buffer.concat([
      Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
      pngChunk('IHDR', ihdr),
      pngChunk('IDAT', zlib.deflateSync(raw)),
      pngChunk('IEND', Buffer.alloc(0)),
    ]),
  };
}

const cleanText = (text) =>
  text.replace(/\x1b\[[0-9;?=]*[A-Za-z]/g, '').replace(/\x1b./g, '').replace(/\r/g, '\n');

function ppmPixel(buf, x, y) {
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
  const width = Number(header[1]);
  const offset = i + (y * width + x) * 3;
  return [buf[offset], buf[offset + 1], buf[offset + 2]];
}

// ---------- Layout helpers (mirror crates/shell/src/layout.rs at 1280x800) ----------

const MENU_BAR_H = 28;
const TOOLBAR_H = 52;
const DOCK_HEIGHT = 70;
const DOCK_BOTTOM_MARGIN = 16;
const DOCK_ICON = 48;
const DOCK_GAP = 10;
const DOCK_PADDING_X = 14;

function workspace() {
  const top = MENU_BAR_H + 6;
  const bottom = HEIGHT - DOCK_HEIGHT - DOCK_BOTTOM_MARGIN - 10;
  return { x: 10, y: top, w: WIDTH - 20, h: bottom - top };
}

const DOCK_APP_COUNT = 12;

function dockCenter(index) {
  // Twelve apps plus Trash: 13 icons, 11 gaps between app icons, divider zone.
  const dockW = DOCK_PADDING_X * 2 + DOCK_ICON * (DOCK_APP_COUNT + 1) + DOCK_GAP * (DOCK_APP_COUNT - 1) + 16;
  const dockX = (WIDTH - dockW) / 2;
  const dockY = HEIGHT - DOCK_BOTTOM_MARGIN - DOCK_HEIGHT;
  if (index >= DOCK_APP_COUNT) return { x: dockX + dockW - DOCK_PADDING_X - DOCK_ICON / 2, y: dockY + 31 };
  return { x: dockX + DOCK_PADDING_X + DOCK_ICON / 2 + index * (DOCK_ICON + DOCK_GAP), y: dockY + 31 };
}

// Window rectangles produced by Desktop::next_rect for the Nth opened app.
function nextWindowRect(kind, cascade) {
  const sizes = {
    files: [720, 480],
    terminal: [640, 420],
    notes: [600, 460],
    calculator: [600, 500],
    settings: [760, 620],
    gallery: [760, 580],
    calendar: [760, 600],
    activity: [760, 560],
    installer: [860, 600],
    reminders: [620, 560],
    clock: [620, 560],
    preview: [760, 600],
  };
  const [w, h] = sizes[kind];
  const ws = workspace();
  const step = (cascade % 6) * 26;
  const x = Math.max(ws.x, Math.min(ws.x + (ws.w - w) * 0.5 - 50 + step, ws.x + ws.w - w));
  const y = Math.max(ws.y, Math.min(ws.y + 8 + step * 0.55, ws.y + ws.h - h));
  return { x, y, w, h };
}

const content = (rect) => ({ x: rect.x, y: rect.y + TOOLBAR_H, w: rect.w, h: rect.h - TOOLBAR_H });
const center = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });

function settingsControls(rect) {
  const inner = content(rect);
  const card = { x: inner.x + 20, y: inner.y + 68, w: inner.w - 40, h: 312 };
  const innerW = card.w - 36;
  const gap = 10;
  const buttonW = (innerW - gap * 2) / 3;
  const themeButtons = [0, 1, 2].map((i) => ({
    x: card.x + 18 + i * (buttonW + gap),
    y: card.y + 44,
    w: buttonW,
    h: 32,
  }));
  const cardW = (innerW - gap * 3) / 4;
  const wallpaperCards = [0, 1, 2, 3].map((i) => ({
    x: card.x + 18 + i * (cardW + gap),
    y: card.y + 214,
    w: cardW,
    h: 82,
  }));
  return { card, themeButtons, wallpaperCards };
}

function galleryCards(rect) {
  const inner = content(rect);
  const pad = 20;
  const gap = 14;
  const top = inner.y + 62;
  const cellW = (inner.w - 2 * pad - gap) / 2;
  const cellH = (inner.y + inner.h - 16 - top - gap) / 2;
  return [0, 1, 2, 3].map((i) => ({
    x: inner.x + pad + (i % 2) * (cellW + gap),
    y: top + Math.floor(i / 2) * (cellH + gap),
    w: cellW,
    h: cellH,
  }));
}

function installerLayout(rect) {
  const inner = content(rect);
  const pad = 20;
  const tabs = [0, 1, 2].map((i) => ({ x: inner.x + pad + i * 110, y: inner.y + 16, w: 110, h: 34 }));
  const refresh = { x: inner.x + inner.w - pad - 88, y: inner.y + 17, w: 88, h: 32 };
  const top = inner.y + 66;
  const status = { x: inner.x + pad, y: inner.y + inner.h - 52, w: inner.w - 2 * pad, h: 36 };
  const mainW = inner.w - 2 * pad;
  const mainH = Math.max(100, status.y - 12 - top);
  const leftW = Math.min(Math.max(mainW * 0.38, 230), 320, Math.max(80, mainW - 180));
  const list = { x: inner.x + pad, y: top, w: leftW, h: mainH };
  const detailsX = list.x + leftW + 16;
  const details = { x: detailsX, y: top, w: inner.x + inner.w - pad - detailsX, h: mainH };
  const primary = { x: details.x + 16, y: details.y + details.h - 46, w: 112, h: 34 };
  const secondary = { x: primary.x + 122, y: primary.y, w: 118, h: 34 };
  const rowCenter = (i) => ({ x: list.x + 60, y: list.y + 4 + i * 50 + 23 });
  return { tabs, refresh, list, details, primary, secondary, status, rowCenter };
}

function remindersLayout(rect) {
  const inner = content(rect);
  const pad = 20;
  const input = { x: inner.x + pad, y: inner.y + 70, w: Math.max(60, inner.w - 2 * pad - 80), h: 32 };
  const add = { x: input.x + input.w + 8, y: input.y, w: 72, h: 32 };
  const status = { x: inner.x + pad, y: inner.y + inner.h - 34, w: Math.max(40, inner.w - 2 * pad), h: 24 };
  const listTop = input.y + input.h + 14;
  const list = { x: inner.x + pad, y: listTop, w: Math.max(80, inner.w - 2 * pad), h: Math.max(60, status.y - 10 - listTop) };
  const rowCenter = (i) => ({ x: list.x + 6 + (list.w - 12) / 2, y: list.y + 4 + i * 44 + 20 });
  const deleteCenter = (i) => ({ x: list.x + 6 + (list.w - 12) - 34 + 14, y: list.y + 4 + i * 44 + 20 });
  return { input, add, list, status, rowCenter, deleteCenter };
}

function calcHistoryLayout(rect) {
  const inner = content(rect);
  const pad = 18;
  const historyW = Math.min(Math.max(inner.w * 0.32, 128), 190);
  const keypadW = Math.max(inner.w - 2 * pad - 12 - historyW, 180);
  const historyX = inner.x + pad + keypadW + 12;
  const history = {
    x: historyX,
    y: inner.y + 14,
    w: Math.max(inner.x + inner.w - pad - historyX, 80),
  };
  const rowsTop = history.y + 44;
  return {
    history,
    rowCenter: (i) => ({
      x: history.x + 8 + (Math.max(history.w - 16, 20)) / 2,
      y: rowsTop + i * 40 + 18,
    }),
  };
}

function clockLayout(rect) {
  const inner = content(rect);
  const pad = 20;
  const statusY = inner.y + inner.h - 32;
  const top = inner.y + 122;
  const bottom = Math.min(Math.max(statusY - 12, top + 140), inner.y + inner.h - 4);
  const gap = 14;
  const cardW = Math.max((inner.w - 2 * pad - gap) / 2, 120);
  const cardH = Math.max(bottom - top, 100);
  const sw = { x: inner.x + pad, y: top, w: cardW, h: cardH };
  const tm = { x: sw.x + cardW + gap, y: top, w: cardW, h: cardH };
  const btnH = 34;
  const btnGap = 10;
  const btnW = Math.max((cardW - 28 - btnGap) / 2, 44);
  const rowY = sw.y + cardH - 14 - btnH;
  const stopwatchToggle = { x: sw.x + 14, y: rowY, w: btnW, h: btnH };
  const stopwatchReset = { x: stopwatchToggle.x + btnW + btnGap, y: rowY, w: btnW, h: btnH };
  const timerToggle = { x: tm.x + 14, y: rowY, w: btnW, h: btnH };
  const timerReset = { x: timerToggle.x + btnW + btnGap, y: rowY, w: btnW, h: btnH };
  const adjustY = rowY - 8 - 30;
  const timerMinus = { x: tm.x + 14, y: adjustY, w: btnW, h: 30 };
  const timerPlus = { x: timerMinus.x + btnW + btnGap, y: adjustY, w: btnW, h: 30 };
  const mid = (r) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
  return {
    stopwatchToggle: mid(stopwatchToggle),
    stopwatchReset: mid(stopwatchReset),
    timerMinus: mid(timerMinus),
    timerPlus: mid(timerPlus),
    timerToggle: mid(timerToggle),
    timerReset: mid(timerReset),
  };
}

function filesControls(rect) {
  const inner = content(rect);
  const up = { x: inner.x + 12, y: inner.y + 8, w: 46, h: 26 };
  const newFolder = { x: inner.x + inner.w - 12 - 92, y: inner.y + 8, w: 92, h: 26 };
  const root = { x: newFolder.x - 6 - 42, y: inner.y + 8, w: 42, h: 26 };
  const documents = { x: root.x - 6 - 78, y: inner.y + 8, w: 78, h: 26 };
  const list = { x: inner.x + 10, y: inner.y + 48, w: inner.w - 20, h: inner.h - 48 - 26 };
  const actionY = inner.y + inner.h - 25;
  const newFile = { x: inner.x + 10, y: actionY, w: 70, h: 22 };
  const rename = { x: newFile.x + 70 + 6, y: actionY, w: 64, h: 22 };
  const trash = { x: rename.x + 64 + 6, y: actionY, w: 58, h: 22 };
  const copy = { x: trash.x + 58 + 6, y: actionY, w: 46, h: 22 };
  const cut = { x: copy.x + 46 + 6, y: actionY, w: 40, h: 22 };
  const paste = { x: cut.x + 40 + 6, y: actionY, w: 50, h: 22 };
  return {
    documents, newFolder, list, up, rowHeight: 30,
    rowCenter: (i) => ({ x: list.x + 60, y: list.y + i * 30 + 15 }),
    newFile: center(newFile), rename: center(rename), trash: center(trash),
    copy: center(copy), cut: center(cut), paste: center(paste),
  };
}

function previewControls(rect) {
  const inner = content(rect);
  const pad = 18;
  const btnH = 30;
  const zoomIn = { x: inner.x + inner.w - pad - 36, y: inner.y + 14, w: 36, h: btnH };
  const fit = { x: zoomIn.x - 8 - 54, y: inner.y + 14, w: 54, h: btnH };
  const zoomOut = { x: fit.x - 8 - 36, y: inner.y + 14, w: 36, h: btnH };
  const slideshow = { x: zoomOut.x - 10 - 76, y: inner.y + 14, w: 76, h: btnH };
  const rotate = { x: slideshow.x - 6 - 52, y: inner.y + 14, w: 52, h: btnH };
  return {
    zoomOut: center(zoomOut), fit: center(fit), zoomIn: center(zoomIn),
    slideshow: center(slideshow), rotate: center(rotate),
  };
}

function notificationsControls() {
  const panel = { x: WIDTH - 330 - 10, y: 28 + 6, w: 330, h: 318 };
  const dnd = { x: panel.x + panel.w - 16 - 40, y: panel.y + 14, w: 40, h: 22 };
  const clear = { x: panel.x + panel.w - 16 - 52, y: panel.y + 44, w: 52, h: 24 };
  return { dnd: center(dnd), clear: center(clear) };
}

function readProcessCpuMs(pid) {
  try {
    if (process.platform === 'linux') {
      const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
      const fields = stat.slice(stat.lastIndexOf(')') + 2).split(' ');
      const ticks = Number(fields[11]) + Number(fields[12]);
      return Number.isFinite(ticks) ? ticks * 10 : null; // USER_HZ is 100 on Linux
    }
    if (process.platform === 'win32') {
      const script = `(Get-Process -Id ${pid}).TotalProcessorTime.TotalMilliseconds`;
      const out = execFileSync(
        'powershell.exe',
        ['-NoProfile', '-NonInteractive', '-Command', script],
        { encoding: 'utf8', timeout: 15000 },
      );
      const ms = Number(out.trim().replace(',', '.'));
      return Number.isFinite(ms) ? ms : null;
    }
  } catch {
    return null;
  }
  return null;
}

const QCODES = {
  a: 'a', b: 'b', c: 'c', d: 'd', e: 'e', f: 'f', g: 'g', h: 'h', i: 'i', j: 'j',
  k: 'k', l: 'l', m: 'm', n: 'n', o: 'o', p: 'p', q: 'q', r: 'r', s: 's', t: 't',
  u: 'u', v: 'v', w: 'w', x: 'x', y: 'y', z: 'z',
  0: '0', 1: '1', 2: '2', 3: '3', 4: '4', 5: '5', 6: '6', 7: '7', 8: '8', 9: '9',
  ' ': 'spc', '-': 'minus', '.': 'dot', '/': 'slash', '=': 'equal', '+': ['shift', 'equal'],
  '>': ['shift', 'dot'], '<': ['shift', 'comma'],
  '*': ['shift', '8'], '(': ['shift', '9'], ')': ['shift', '0'], ':': ['shift', 'semicolon'],
  '_': ['shift', 'minus'],
};

async function main() {
  if (!fs.existsSync(iso)) fail(`ISO not found at ${iso}; run: bash image/build-iso.sh`);
  const dataSource = path.join(repo, 'rustyos-data.img');
  if (!fs.existsSync(dataSource)) {
    fail(`persistent data image not found at ${dataSource}; run: bash image/build-iso.sh`);
  }
  const ovmfCode = findOvmfCode();
  fs.mkdirSync(artifactsDir, { recursive: true });
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-smoke-'));
  const dataImage = path.join(tempDir, 'rustyos-data.img');
  fs.copyFileSync(dataSource, dataImage);
  const serialPort = await getFreePort();
  const qmpPort = await getFreePort();
  const monitorPort = await getFreePort();

  const makeArgs = (serialPort, qmpPort, monitorPort) => {
    const args = [
      '-machine', 'q35', ...tcgCpuArgs(qemuAccel), '-m', '1024', '-smp', '2', '-nic', 'none', '-vga', 'none',
      '-display', 'none', '-no-reboot',
      '-serial', `tcp:127.0.0.1:${serialPort},server=on,wait=off`,
      '-qmp', `tcp:127.0.0.1:${qmpPort},server=on,wait=off`,
      '-monitor', `tcp:127.0.0.1:${monitorPort},server=on,wait=off`,
      '-drive', `if=pflash,format=raw,readonly=on,unit=0,file=${ovmfCode}`,
      '-device', 'virtio-gpu-pci', '-device', 'virtio-keyboard-pci', '-device', 'virtio-tablet-pci',
      '-drive', `if=virtio,format=raw,file=${dataImage}`,
      '-cdrom', iso,
    ];
    if (qemuL) args.unshift('-L', qemuL);
    if (qemuAccel) args.unshift('-accel', qemuAccel);
    if (process.env.OVMF_VARS) {
      if (!fs.existsSync(process.env.OVMF_VARS)) fail(`OVMF_VARS not found: ${process.env.OVMF_VARS}`);
      const varsCopy = path.join(tempDir, `vars-${serialPort}.fd`);
      fs.copyFileSync(process.env.OVMF_VARS, varsCopy);
      args.push('-drive', `if=pflash,format=raw,unit=1,file=${varsCopy}`);
    }
    return args;
  };
  const args = makeArgs(serialPort, qmpPort, monitorPort);

  const start = Date.now();
  const child = spawn(qemuBin, args, { cwd: tempDir, stdio: ['ignore', 'ignore', 'pipe'] });
  let qemuStderr = '';
  let exited = null;
  let spawnError = null;
  child.on('error', (error) => { spawnError = error; });
  child.on('exit', (code, signal) => { exited = { code, signal }; });
  child.stderr.on('data', (chunk) => { qemuStderr += chunk.toString(); });

  let serialText = '';
  let serialSocket;
  try {
    serialSocket = await connectTcp(serialPort);
  } catch (error) {
    child.kill();
    const detail = spawnError
      ? `cannot start QEMU (${qemuBin}): ${spawnError.message}`
      : error.message;
    fail(`serial port did not open: ${detail}\n${qemuStderr.slice(0, 800)}`);
  }
  serialSocket.on('data', (chunk) => { serialText += chunk.toString('latin1'); });

  const markers = [
    'RUSTYOS_INIT_START', 'RUSTYOS_SPLASH_READY', 'RUSTYOS_MODULES_READY',
    'RUSTYOS_HOME', 'RUSTYOS_INPUT_READY', 'RUSTYOS_FRAME_PRESENTED',
    'RUSTYOS_DESKTOP_READY', 'Kernel panic',
  ];
  const seen = new Map();
  let markersDone = false;
  const markerPoll = setInterval(() => {
    if (markersDone) return;
    for (const marker of markers) {
      if (!seen.has(marker) && serialText.includes(marker)) {
        seen.set(marker, Date.now() - start);
      }
    }
  }, 10);

  const waitUntil = async (predicate, timeout, label) => {
    const deadline = Date.now() + timeout;
    while (!predicate()) {
      if (spawnError) fail(`cannot start QEMU (${qemuBin}): ${spawnError.message}`);
      if (exited) fail(`${label}: QEMU exited early (code ${exited.code}, signal ${exited.signal})`);
      if (Date.now() > deadline) fail(`timeout waiting for ${label}`);
      await sleep(20);
    }
  };
  const waitMarker = async (marker, timeout = timeoutMs) => {
    await waitUntil(() => {
      if (serialText.includes('Kernel panic')) fail(`kernel panic detected while waiting for ${marker}`);
      return serialText.includes(marker);
    }, timeout, marker);
  };
  const cleanSerial = () => cleanText(serialText);
  // The guest is CPU-rendered under TCG, so frames take ~0.1-0.5 s. Sleep
  // after each action to let the resulting frame reach the framebuffer.
  const settle = (ms = 900) => sleep(ms);

  // HMP monitor connection for screendump.
  let monitorSocket = null;
  let monitorReady = false;
  const connectMonitor = async () => {
    if (monitorSocket) return;
    monitorSocket = await connectTcp(monitorPort);
    monitorSocket.on('data', () => {});
    await sleep(200);
    monitorReady = true;
  };
  let screenshotIndex = 0;
  const takeShot = async () => {
    await connectMonitor();
    const ppmName = `shot-${screenshotIndex++}.ppm`;
    const ppmFile = path.join(tempDir, ppmName);
    monitorSocket.write(`screendump ${ppmFile}\n`);
    await waitUntil(
      () => fs.existsSync(ppmFile) && fs.statSync(ppmFile).size > 1000,
      10000,
      `screendump ${ppmName}`,
    );
    await sleep(40);
    return fs.readFileSync(ppmFile);
  };
  const saveShot = (name, ppm) => {
    const image = ppmToPng(ppm);
    const pngFile = path.join(artifactsDir, name.endsWith('.png') ? name : `${name}.png`);
    fs.writeFileSync(pngFile, image.png);
    if (image.width !== WIDTH || image.height !== HEIGHT) {
      fail(`${name}: screenshot is ${image.width}x${image.height}, expected ${WIDTH}x${HEIGHT}`);
    }
    console.log(`screenshot: ${path.relative(repo, pngFile)} (${image.width}x${image.height})`);
    return { pngFile, width: image.width, height: image.height };
  };
  // Capture one immediate frame (used for the splash, which lasts under a second).
  const screendump = async (name) => saveShot(name, await takeShot());
  // Poll the framebuffer until a pixel proves the expected UI state is on
  // screen. Under TCG a full redraw with many glass windows can take seconds.
  const waitPixel = async (x, y, predicate, label, timeout = 30000) => {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      const shot = await takeShot();
      if (predicate(...ppmPixel(shot, x, y))) return shot;
      await sleep(450);
    }
    fail(`timeout waiting for ${label} (pixel ${x},${y})`);
  };

  // QMP connection for input events.
  let qmpSocket = null;
  let qmpCmd = null;
  const connectQmp = async () => {
    if (qmpSocket) return;
    qmpSocket = await connectTcp(qmpPort);
    let qmpBuf = '';
    let nextId = 1;
    const pending = new Map();
    qmpSocket.on('data', (chunk) => {
      qmpBuf += chunk.toString();
      let idx;
      while ((idx = qmpBuf.indexOf('\n')) >= 0) {
        const line = qmpBuf.slice(0, idx).trim();
        qmpBuf = qmpBuf.slice(idx + 1);
        if (!line) continue;
        const msg = JSON.parse(line);
        if (msg.id && pending.has(msg.id)) {
          const { resolve, reject } = pending.get(msg.id);
          pending.delete(msg.id);
          if (msg.error) reject(new Error(JSON.stringify(msg.error)));
          else resolve(msg.return);
        }
      }
    });
    qmpCmd = (execute, args = {}) => new Promise((resolve, reject) => {
      const id = String(nextId++);
      pending.set(id, { resolve, reject });
      qmpSocket.write(JSON.stringify({ execute, arguments: args, id }) + '\n');
      setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`QMP timeout: ${execute}`));
        }
      }, 15000);
    });
    await sleep(250);
    await qmpCmd('qmp_capabilities');
  };

  const toAbs = (value, total) => Math.max(0, Math.min(32767, Math.round((value / total) * 32767)));
  const movePointer = async (x, y, settle = 260) => {
    await qmpCmd('input-send-event', {
      events: [
        { type: 'abs', data: { axis: 'x', value: toAbs(x, WIDTH) } },
        { type: 'abs', data: { axis: 'y', value: toAbs(y, HEIGHT) } },
      ],
    });
    await sleep(settle);
  };
  const mouseButton = async (down) => {
    await qmpCmd('input-send-event', {
      events: [{ type: 'btn', data: { button: 'left', down } }],
    });
  };
  const click = async (x, y, settle = 350) => {
    await movePointer(x, y, 320);
    await mouseButton(true);
    await sleep(110);
    await mouseButton(false);
    await sleep(settle);
  };
  const drag = async (x1, y1, x2, y2, steps = 4) => {
    await movePointer(x1, y1, 300);
    await mouseButton(true);
    await sleep(150);
    for (let i = 1; i <= steps; i++) {
      await movePointer(x1 + ((x2 - x1) * i) / steps, y1 + ((y2 - y1) * i) / steps, 160);
    }
    await sleep(150);
    await mouseButton(false);
    await sleep(350);
  };
  const sendKey = async (codes, holdTime = 15) => {
    await qmpCmd('send-key', {
      keys: codes.map((code) => ({ type: 'qcode', data: code })),
      'hold-time': holdTime,
    });
  };
  const typeText = async (text) => {
    for (const ch of text) {
      let codes;
      if (ch >= 'A' && ch <= 'Z') {
        codes = ['shift', QCODES[ch.toLowerCase()]];
      } else {
        codes = QCODES[ch];
      }
      if (!codes) fail(`no qcode mapping for character ${JSON.stringify(ch)}`);
      await sendKey(Array.isArray(codes) ? codes : [codes]);
      await sleep(40);
    }
  };

  try {
    // ---------- Boot ----------
    await waitMarker('RUSTYOS_INIT_START');
    await waitMarker('RUSTYOS_SPLASH_READY');
    await screendump('vm-splash');
    await waitMarker('RUSTYOS_DESKTOP_READY');
    console.log(`desktop ready at ${Date.now() - start} ms (wall clock, QEMU launch to marker)`);

    const bootLog = cleanSerial();
    if (!bootLog.includes('RUSTYOS_DESKTOP_READY width=1280 height=800')) {
      fail('desktop did not report 1280x800');
    }
    if (!bootLog.includes('RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat')) {
      fail('persistent data disk partition /dev/vda1 was not mounted as /home');
    }
    if (!bootLog.includes('RUSTYOS_SESSION_START user=rusty uid=1000')) {
      fail('desktop session did not start as non-root uid 1000');
    }
    if (!bootLog.includes('backend=drm')) {
      fail('display did not come up on the DRM/KMS backend');
    }
    if (!/RUSTYOS_BROKER_FRAME frames=1 checksum=[0-9a-f]+ sync=page-flip uptime_ms=\d+/.test(bootLog)) {
      fail('broker did not complete frame 1 with a DRM page flip');
    }
    if (!/RUSTYOS_SANDBOX applied=landlock\+seccomp landlock_abi=\d+ no_new_privs=1 seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked/.test(bootLog)) {
      fail('desktop session did not apply Landlock + seccomp and pass both sandbox probes');
    }
    const menuBar = bootLog.match(/RUSTYOS_MENU_BAR search_x=([0-9.]+) control_x=([0-9.]+) app_x=([0-9.]+) clock_x=([0-9.]+)/);
    if (!menuBar) fail('menu bar layout was not reported');
    const searchX = Number(menuBar[1]);
    const controlX = Number(menuBar[2]);
    const appX = Number(menuBar[3]);
    const clockX = Number(menuBar[4]);
    const inputReady = bootLog.match(/RUSTYOS_INPUT_READY devices=(\d+)/);
    if (!inputReady || Number(inputReady[1]) < 3) {
      fail(`expected at least 3 input devices, got: ${inputReady ? inputReady[0] : 'no RUSTYOS_INPUT_READY'}`);
    }
    if (!/RUSTYOS_INPUT_DEVICE .*kind=keyboard/.test(bootLog)) fail('no keyboard evdev device found');
    if (!/RUSTYOS_INPUT_DEVICE .*kind=tablet/.test(bootLog)) fail('no tablet evdev device found');
    const firstFrame = bootLog.match(
      /RUSTYOS_FRAME_PRESENTED frames=\d+ render_ms=([0-9.]+) present_ms=([0-9.]+)/,
    );
    if (!firstFrame) fail('first frame timing not reported');
    console.log(`input devices: ${inputReady[1]}; first frame render ${firstFrame[1]} ms, present ${firstFrame[2]} ms`);

    if (!bootLog.includes('RUSTYOS_LOCK_SCREEN shown=true')) {
      fail('lock screen was not shown before the desktop');
    }
    await waitMarker('RUSTYOS_LOCK_SCREEN shown=true', 10000);
    await sleep(800);
    await screendump('vm-lock-screen');
    await sleep(500);

    // Idle check: with no input and no animation, QEMU (guest included) must
    // use almost no CPU. The guest blocks in recv_timeout until the next minute.
    const cpuBefore = readProcessCpuMs(child.pid);
    await sleep(4000);
    const cpuAfter = readProcessCpuMs(child.pid);
    if (cpuBefore !== null && cpuAfter !== null) {
      const cpuDelta = Math.round(cpuAfter - cpuBefore);
      console.log(`idle 4 s: QEMU CPU time +${cpuDelta} ms`);
      if (cpuDelta > 1000) fail(`QEMU used ${cpuDelta} ms CPU in 4 s idle (expected under 1000 ms)`);
    } else {
      console.log('idle 4 s: CPU time not available on this host; skipping CPU assertion');
    }

    await connectQmp();
    // Lock screen: reject a wrong password, then unlock with the default one.
    await typeText('wrong');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_LOCK_DENIED', 10000);
    if (cleanSerial().includes('RUSTYOS_LOCK_UNLOCKED')) {
      fail('lock screen unlocked with a wrong password');
    }
    await typeText('rusty');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_LOCK_UNLOCKED', 10000);
    await sleep(2200);
    await screendump('vm-desktop');
    const dock = (index) => dockCenter(index);
    const dockFiles = dock(0);
    const dockTerminal = dock(1);
    const dockNotes = dock(2);
    const dockCalculator = dock(3);
    const dockSettings = dock(4);
    const dockGallery = dock(5);
    const dockCalendar = dock(6);
    const dockActivity = dock(7);
    const dockInstaller = dock(8);
    const dockReminders = dock(9);
    const dockClock = dock(10);
    const dockPreview = dock(11);

    // The guest renders in software under TCG, so a full redraw with several
    // open windows can take a couple of seconds. Wait for each state to reach
    // the framebuffer before taking its screenshot or sending the next input.
    const FRAME_SETTLE_MS = 3500;

    // ---------- Terminal: open, type, run, move and resize ----------
    await click(dockTerminal.x, dockTerminal.y);
    await waitMarker('RUSTYOS_APP_OPEN app=terminal', 15000);
    await typeText('echo vm-42');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=0 cmd="echo vm-42"', 10000);
    await waitMarker('RUSTYOS_TERMINAL_EXEC user=rusty mode=direct', 10000);
    await waitMarker('RUSTYOS_APP_SANDBOX app=terminal', 10000);
    if (!/RUSTYOS_APP_SANDBOX app=terminal landlock_abi=\d+ probe=\/dev\/zero:blocked/.test(cleanSerial())) {
      fail('Terminal did not apply its stricter per-app Landlock layer');
    }
    // Terminal commands run as the non-root user rusty: /etc/passwd is not
    // writable, while the home directory is writable.
    await typeText('test -w /etc/passwd');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=1 cmd="test -w /etc/passwd"', 10000);
    await typeText('test -w /home/rusty');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=0 cmd="test -w /home/rusty"', 10000);
    // Landlock grants the session read-only access to /proc; writing to the
    // process-owned /proc/self/comm (allowed by DAC) must fail inside Terminal.
    await typeText('echo x > /proc/self/comm');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=1 cmd="echo x > /proc/self/comm"', 10000);
    // The per-app layer denies raw device nodes that the session can read:
    // shell redirection fails before `true` runs, so the exit code is nonzero.
    await typeText('true </dev/zero');
    await sendKey(['ret']);
    await waitUntil(
      () => /RUSTYOS_TERMINAL_EXIT code=[1-9]\d* cmd="true <\/dev\/zero"/.test(cleanSerial()),
      10000,
      'Terminal app sandbox denies /dev/zero',
    );
    await typeText('true </dev/dri/card0');
    await sendKey(['ret']);
    await waitUntil(
      () => /RUSTYOS_TERMINAL_EXIT code=[1-9]\d* cmd="true <\/dev\/dri\/card0"/.test(cleanSerial()),
      10000,
      'Terminal app sandbox denies /dev/dri/card0',
    );
    await typeText('true </dev/null');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=0 cmd="true </dev/null"', 10000);
    await typeText('echo ok >/dev/null');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=0 cmd="echo ok >/dev/null"', 10000);
    // Terminal's app layer must still execute the restore command (/init).
    await typeText('rustyos-restore list');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_TERMINAL_EXIT code=0 cmd="rustyos-restore list"', 10000);
    // rustyos-run CLI: detect, install, launch, list, and remove every seeded
    // package format, then check negative and staged-runtime paths with the
    // fixtures in ~/Documents/.rustyos-test.
    // Count exit markers for one exact command. The count lets a retried or
    // repeated command wait for its own new marker instead of matching an
    // older marker already in the serial log.
    const terminalExitCodes = (command) => {
      const escaped = command.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const pattern = new RegExp(
        `RUSTYOS_TERMINAL_EXIT code=(\\S+) cmd="${escaped}"`,
        'g',
      );
      return [...cleanSerial().matchAll(pattern)].map((match) => match[1]);
    };
    const terminalCommand = async (
      command,
      timeout = 10000,
      expectedCode = 0,
      { retries = 0, retryDelayMs = 1000 } = {},
    ) => {
      const attempts = retries + 1;
      for (let attempt = 1; attempt <= attempts; attempt++) {
        const seenBefore = terminalExitCodes(command).length;
        const serialStart = serialText.length;
        await typeText(command);
        await sendKey(['ret']);
        const started = Date.now();
        await waitUntil(
          () => {
            if (serialText.includes('Kernel panic')) {
              fail(`kernel panic detected while waiting for ${command}`);
            }
            return terminalExitCodes(command).length > seenBefore;
          },
          timeout,
          `terminal command to finish (expected exit ${expectedCode}, attempt ${attempt}/${attempts}): ${command}`,
        );
        const observedCode = terminalExitCodes(command).at(-1);
        const elapsedMs = Date.now() - started;
        if (observedCode === String(expectedCode)) {
          if (attempt > 1) {
            console.log(
              `terminal command passed on attempt ${attempt}/${attempts} ` +
              `after ${elapsedMs} ms: ${command}`,
            );
          }
          await sleep(120);
          return { attempts: attempt, elapsedMs, serialStart };
        }
        if (attempt < attempts) {
          console.log(
            `terminal command exited ${observedCode}, expected ${expectedCode} ` +
            `after ${elapsedMs} ms; retrying (attempt ${attempt + 1}/${attempts}): ${command}`,
          );
          await sleep(retryDelayMs);
          continue;
        }
        fail(
          `terminal command exited ${observedCode}, expected ${expectedCode} ` +
          `after ${elapsedMs} ms (attempt ${attempt}/${attempts}): ${command}`,
        );
      }
    };
    const sample = '/home/rusty/*/*.tar.gz';
    await terminalCommand(`rustyos-run info ${sample}`);
    await terminalCommand('rustyos-run scan');
    await terminalCommand(`rustyos-run install ${sample}`, 15000);
    await terminalCommand('rustyos-run run hello-rustyos', 20000);
    await terminalCommand('rustyos-run list');
    await terminalCommand('rustyos-run remove hello-rustyos');
    await terminalCommand('/init compat runtimes');
    // Every other seeded format: install and run through the CLI, and remove
    // the native formats there. The UI flow below removes hello-windows.
    const cliPackages = [
      ['Hello-RustyOS-XZ-1.0-linux.deb', 'hello-rustyos-xz'],
      ['Hello-RustyOS-ZSTD-1.0-linux.deb', 'hello-rustyos-zstd'],
      ['Hello-RustyOS-RPM-1.0-1.x86_64.rpm', 'hello-rustyos-rpm'],
      ['Hello-RustyOS-Alpine-1.0-r0.apk', 'hello-rustyos-alpine'],
      ['Hello-Windows.exe', 'hello-windows'],
    ];
    let helloWindowsSerialStart = 0;
    for (const [file, id] of cliPackages) {
      await terminalCommand(`rustyos-run install /home/rusty/Downloads/${file}`, 20000);
      // The Wine CLI launch exited 1 once on CI. Retry that run up to two
      // times; a retry reuses the installed app and its Wine prefix. Native
      // formats keep the single attempt.
      const run = await terminalCommand(
        `rustyos-run run ${id}`,
        id === 'hello-windows' ? 180000 : 25000,
        0,
        id === 'hello-windows' ? { retries: 2, retryDelayMs: 2000 } : {},
      );
      if (id === 'hello-windows') helloWindowsSerialStart = run.serialStart;
      // Keep hello-windows installed so the App Installer UI flow can reuse
      // its Wine prefix; that flow removes the app after the screenshot.
      if (id !== 'hello-windows') {
        await terminalCommand(`rustyos-run remove ${id}`, 15000);
      }
    }
    // Check the helper output from the attempt that exited 0, not from an
    // earlier failed attempt.
    const helloWindowsLog = cleanText(serialText.slice(helloWindowsSerialStart));
    if (!/RUSTYOS_APP_SANDBOX app=hello-windows profile=installed landlock_abi=\d+ probe=\/dev\/zero:blocked write=blocked seccomp=socket-unix signals=blocked metadata=blocked approved=0/.test(helloWindowsLog)) {
      fail('Wine app did not report blocked signal/metadata syscall probes');
    }
    const testDir = '/home/rusty/Documents/.rustyos-test';
    // AppImage is detected but not installable.
    await terminalCommand(
      `rustyos-run install ${testDir}/bad-appimage.appimage`,
      15000,
      1,
    );
    // macOS and Android packages stage, then fail launch without a runtime.
    await terminalCommand(`rustyos-run install ${testDir}/Test-Darwin.dmg`, 15000);
    await terminalCommand('rustyos-run run test-darwin', 15000, 1);
    await terminalCommand('rustyos-run remove test-darwin', 15000);
    await terminalCommand(`rustyos-run install ${testDir}/HelloDroid.apk`, 15000);
    await terminalCommand('rustyos-run run hello-droid', 15000, 1);
    await terminalCommand('rustyos-run remove hello-droid', 15000);
    // MSI packages stage for Wine, but launch is disabled: `wine msiexec /i`
    // on the stub ended the desktop session during testing. Run must fail
    // cleanly with exit 1 and keep the desktop session alive.
    await terminalCommand(`rustyos-run install ${testDir}/Test-MSI.msi`, 15000);
    await terminalCommand('rustyos-run run test-msi', 15000, 1);
    await terminalCommand('rustyos-run remove test-msi', 15000);
    // Installed-app isolation: the probe app exits 0 only when it can write
    // its own folder and private TMPDIR, cannot read/write other home files,
    // cannot change their metadata, and can read an approved file only after
    // approval (read-only). All commands stay within the smoke keyboard map.
    await terminalCommand(
      'echo secret-data > /home/rusty/Documents/rustyos-sandbox-secret.txt',
    );
    await terminalCommand(`rustyos-run install ${testDir}/SandboxProbe-1.0-linux.tar.gz`, 15000);
    await terminalCommand('rustyos-run run sandbox-probe', 20000);
    if (!/RUSTYOS_APP_SANDBOX app=sandbox-probe profile=installed landlock_abi=\d+ probe=\/dev\/zero:blocked write=blocked seccomp=strict signals=blocked metadata=blocked approved=0/.test(cleanSerial())) {
      fail('native installed app did not report blocked signal/metadata syscall probes');
    }
    await terminalCommand(
      'test -e /home/rusty/Documents/rustyos-sandbox-write.txt',
      10000,
      1,
    );
    await terminalCommand(
      'echo approved-ok > /home/rusty/Documents/rustyos-approved.txt',
    );
    await terminalCommand('rustyos-run run sandbox-probe', 15000, 1);
    await terminalCommand(
      'rustyos-run approve sandbox-probe /home/rusty/Documents/rustyos-approved.txt',
      10000,
    );
    await terminalCommand('rustyos-run run sandbox-probe', 20000);
    await terminalCommand(
      'rustyos-run revoke sandbox-probe /home/rusty/Documents/rustyos-approved.txt',
      10000,
    );
    await terminalCommand('rustyos-run run sandbox-probe', 15000, 1);
    await terminalCommand('rustyos-run remove sandbox-probe', 15000);
    await terminalCommand(
      'rm -f /home/rusty/Documents/rustyos-sandbox-secret.txt /home/rusty/Documents/rustyos-approved.txt',
    );
    // Copy the invalid AppImage and the sleeping Windows app to Downloads for
    // the App Installer UI checks below.
    await terminalCommand(`cp ${testDir}/bad-appimage.appimage /home/rusty/Downloads/`, 10000);
    await terminalCommand(`cp ${testDir}/Sleep-Windows.exe /home/rusty/Downloads/`, 10000);
    console.log('session: uid=1000; lock screen unlock; Landlock+seccomp active; Terminal app layer denies /dev/zero and /dev/dri/card0; terminal writes /home/rusty and /dev/null, not /etc or /proc/self/comm; rustyos-restore list and rustyos-run CLI cover every seeded format, the invalid AppImage, staged DMG/Android/MSI packages, the missing-runtime failures for DMG/Android, and the disabled MSI launch error; installed-app sandbox probe cannot read, write, or chmod other home files, reads only an approved file, and loses access after revoke');
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-terminal');

    // Drag the Terminal window by its title bar, then resize by its grip.
    const terminalRect = nextWindowRect('terminal', 0);
    await drag(terminalRect.x + 340, terminalRect.y + 24, terminalRect.x + 400, terminalRect.y + 84);
    const moved = {
      x: terminalRect.x + 60,
      y: terminalRect.y + 60,
      w: terminalRect.w,
      h: terminalRect.h,
    };
    // Drag-only check: the moved window's dark content now covers (940,200),
    // which was brighter wallpaper before the move. This catches a stale
    // cached window layer that a following resize would otherwise hide.
    const movedShot = await waitPixel(
      940, 200,
      (r, g, b) => r + g + b < 75,
      'Terminal window moved by drag',
    );
    saveShot('vm-terminal-moved', movedShot);
    await drag(
      moved.x + moved.w - 11,
      moved.y + moved.h - 11,
      moved.x + moved.w + 49,
      moved.y + moved.h + 29,
      3,
    );
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-terminal-moved-resized');

    // ---------- Notes: open, type, save with Ctrl+S ----------
    await click(dockNotes.x, dockNotes.y);
    await waitMarker('RUSTYOS_APP_OPEN app=notes', 15000);
    await typeText('hello vm notes');
    await sendKey(['ctrl', 's'], 30);
    await waitMarker('RUSTYOS_NOTE_SAVED path=/home/rusty/Documents/Untitled.txt', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-notes-saved');

    // ---------- Calculator: evaluate twice, then recall a history row ----------
    await click(dockCalculator.x, dockCalculator.y);
    await waitMarker('RUSTYOS_APP_OPEN app=calculator', 15000);
    await typeText('6*7');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_CALC_EVAL expr=6*7 result=42', 10000);
    await typeText('9+3');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_CALC_EVAL expr=9+3 result=12', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-calculator');
    const calcHistory = calcHistoryLayout(nextWindowRect('calculator', 2));
    const historyRow = calcHistory.rowCenter(0);
    await click(historyRow.x, historyRow.y);
    await waitMarker('RUSTYOS_CALC_HISTORY_RECALL index=0 value=12 count=2', 10000);
    await sendKey(['ctrl', 'c'], 30);
    await waitMarker('RUSTYOS_CLIPBOARD_COPY app=calculator text=12', 10000);
    await settle(FRAME_SETTLE_MS);
    console.log('calculator: evaluated 6*7 and 9+3, history shows both, clicking the newest row recalled 12, and Ctrl+C copied it to the clipboard');

    // ---------- Settings: light theme ----------
    await click(dockSettings.x, dockSettings.y);
    await waitMarker('RUSTYOS_APP_OPEN app=settings', 15000);
    const settingsRect = nextWindowRect('settings', 3);
    const settings = settingsControls(settingsRect);
    const lightButton = center(settings.themeButtons[1]);
    await click(lightButton.x, lightButton.y);
    await waitMarker('RUSTYOS_SETTINGS_SAVED path=/home/rusty/.config/rustyos/settings.toml theme=light-glass', 10000);
    // Settings window padding turns bright once the Light Glass frame lands.
    const lightShot = await waitPixel(300, 150, (r, g, b) => r + g + b > 450, 'Light Glass theme frame');
    saveShot('vm-settings-light', lightShot);

    // ---------- Gallery: pick the fourth wallpaper (Orchid) ----------
    await click(dockGallery.x, dockGallery.y);
    await waitMarker('RUSTYOS_APP_OPEN app=gallery', 15000);
    const galleryRect = nextWindowRect('gallery', 4);
    const cards = galleryCards(galleryRect);
    const card4 = center(cards[3]);
    await click(card4.x, card4.y);
    await waitMarker('RUSTYOS_SETTINGS_SAVED', 10000);
    await waitUntil(() => /wallpaper=orchid/.test(cleanSerial()), 10000, 'gallery wallpaper=orchid');
    const gallerySaved = cleanSerial().match(/RUSTYOS_SETTINGS_SAVED .*wallpaper=([a-z-]+)/g).pop();
    console.log(`gallery change: ${gallerySaved}`);
    // The selected-card check mark is accent blue at the card's top-right.
    const orchidShot = await waitPixel(
      1037, 462,
      (r, g, b) => b > 140 && b > r + 60 && g > 60,
      'Orchid wallpaper selected',
    );
    saveShot('vm-gallery-wallpaper', orchidShot);

    // ---------- Launcher: search "fil", open Files ----------
    // Use the menu-bar search center reported by the shell. The shell logs
    // RUSTYOS_LAUNCHER_OPEN when its state opens, so a retry only happens
    // when the click was really lost; clicking again after open would close it.
    let launcherOpen = false;
    // The Gallery selection triggers a full redraw under TCG. Let that frame
    // finish before clicking the menu bar, and allow enough time for the
    // serial marker to arrive before retrying (a retry toggles the overlay).
    await sleep(800);
    for (let attempt = 0; attempt < 4 && !launcherOpen; attempt++) {
      await click(searchX, 14, 400);
      const deadline = Date.now() + 15000;
      while (Date.now() < deadline) {
        if (exited) fail('QEMU exited while opening the Launcher');
        if (cleanSerial().includes('RUSTYOS_LAUNCHER_OPEN')) {
          launcherOpen = true;
          break;
        }
        await sleep(100);
      }
    }
    if (!launcherOpen) fail('Launcher overlay did not open');
    // In the light theme the search field is bright; sample it away from text
    // so the check does not depend on how many tiles fill the panel.
    await waitPixel(900, 190, (r, g, b) => r + g + b > 600, 'Launcher overlay panel');
    await typeText('fil');
    await settle(FRAME_SETTLE_MS);
    // The launcher search field is white over the dark Gallery window.
    const launcherShot = await waitPixel(
      500, 198,
      (r, g, b) => r + g + b > 650,
      'Launcher overlay with search field',
    );
    saveShot('vm-launcher', launcherShot);
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_APP_OPEN app=files', 15000);

    // Open Documents, then open the saved note from the list.
    const filesRect = nextWindowRect('files', 5);
    const files = filesControls(filesRect);
    // The Files "New Folder" button is light and lies outside the Launcher
    // overlay; wait for it so the screenshot is not a stale Launcher frame.
    const filesShot = await waitPixel(
      Math.round(files.newFolder.x + 12), Math.round(files.newFolder.y + 6),
      (r, g, b) => r + g + b > 600,
      'Files window home view',
    );
    saveShot('vm-files', filesShot);
    const docsButton = center(files.documents);
    await click(docsButton.x, docsButton.y, 350);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-files-documents');
    const noteRow = files.rowCenter(1); // ideas.txt, Untitled.txt, Welcome.txt
    const notesOpensBefore = (cleanSerial().match(/RUSTYOS_APP_OPEN app=notes/g) || []).length;
    await click(noteRow.x, noteRow.y, 350);
    await waitUntil(
      () => (cleanSerial().match(/RUSTYOS_APP_OPEN app=notes/g) || []).length > notesOpensBefore,
      12000,
      'opening saved note from Files',
    );
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-files-open-note');

    // ---------- Calendar and Activity Monitor: open from the Dock ----------
    await click(dockCalendar.x, dockCalendar.y);
    await waitMarker('RUSTYOS_APP_OPEN app=calendar', 15000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-calendar');
    await click(dockActivity.x, dockActivity.y);
    await waitMarker('RUSTYOS_APP_OPEN app=activity', 15000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-activity');

    // ---------- App Installer: refresh, invalid package, seeded packages, Wine timeout ----------
    await click(dockInstaller.x, dockInstaller.y);
    await waitMarker('RUSTYOS_APP_OPEN app=installer', 15000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-installer-available');
    const installerRect = nextWindowRect('installer', 8);
    const installer = installerLayout(installerRect);
    let installerButton = center(installer.primary);
    const removeInstalled = async (id) => {
      // Remove asks for a second click to confirm.
      installerButton = center(installer.secondary);
      await click(installerButton.x, installerButton.y, 350);
      await sleep(1200);
      await click(installerButton.x, installerButton.y, 350);
      await waitMarker(`RUSTYOS_INSTALLER_REMOVE id=${id} ok=true`, 15000);
      await settle(FRAME_SETTLE_MS);
    };
    const availableTab = center(installer.tabs[0]);
    const clickAvailableTab = async () => {
      await click(availableTab.x, availableTab.y, 350);
    };
    // Refresh rescans ~/Downloads. The smoke run copied two test files there
    // from ~/Documents/.rustyos-test: bad-appimage.appimage (row 0, sorted
    // first) and Sleep-Windows.exe (row 7, sorted last).
    const refreshButton = center(installer.refresh);
    await click(refreshButton.x, refreshButton.y, 350);
    await waitMarker('RUSTYOS_INSTALLER action=refresh', 15000);
    await settle(FRAME_SETTLE_MS);
    // Row 0: AppImage is detected but rejected; the UI reports the error and
    // stays on the Available tab.
    await clickAvailableTab();
    let row = installer.rowCenter(0);
    await click(row.x, row.y, 350);
    installerButton = center(installer.primary);
    await click(installerButton.x, installerButton.y, 350);
    await waitMarker(
      'RUSTYOS_INSTALLER action=install file="bad-appimage.appimage" ok=false error="AppImage is detected but not supported',
      15000,
    );
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-installer-invalid');
    const installAvailable = async ({ rowIndex, file, id }) => {
      await clickAvailableTab();
      const point = installer.rowCenter(rowIndex);
      await click(point.x, point.y, 350);
      installerButton = center(installer.primary);
      await click(installerButton.x, installerButton.y, 350);
      await waitMarker(
        `RUSTYOS_INSTALLER action=install file="${file}" ok=true id=${id}`,
        25000,
      );
      await settle(FRAME_SETTLE_MS);
    };
    const runInstalled = async ({ id, backend = 'native', output, timeout = 30000, fullMarker }) => {
      const marker = fullMarker || `RUSTYOS_INSTALLER_RUN id=${id} backend=${backend} exit=0 ok=true`;
      // A Wine run can exit 1 transiently; retry it up to two times. Other
      // backends keep the single attempt but fail as soon as ok=false appears
      // instead of waiting out the timeout.
      const attempts = backend === 'wine' ? 3 : 1;
      const failurePattern = new RegExp(
        `RUSTYOS_INSTALLER_RUN id=${id} backend=${backend} [^\\n]*ok=false[^\\n]*`,
      );
      for (let attempt = 1; attempt <= attempts; attempt++) {
        const serialStart = serialText.length;
        await click(installerButton.x, installerButton.y, 350);
        const started = Date.now();
        let failureLine = null;
        await waitUntil(
          () => {
            if (serialText.includes('Kernel panic')) {
              fail(`kernel panic detected while waiting for App Installer to run ${id}`);
            }
            const launched = cleanText(serialText.slice(serialStart));
            if (launched.includes(marker)) return true;
            const failed = launched.match(failurePattern);
            if (failed) {
              failureLine = failed[0];
              return true;
            }
            return false;
          },
          timeout,
          `App Installer run for ${id} (attempt ${attempt}/${attempts})`,
        );
        if (failureLine === null) {
          const launched = cleanText(serialText.slice(serialStart));
          if (output && !launched.includes(`output="${output}"`)) {
            fail(`App Installer did not capture output from ${id}`);
          }
          if (attempt > 1) {
            console.log(
              `App Installer Wine run passed on attempt ${attempt}/${attempts} ` +
              `after ${Date.now() - started} ms: ${id}`,
            );
          }
          await settle(FRAME_SETTLE_MS);
          return { attempts: attempt, serialStart };
        }
        if (attempt < attempts) {
          console.log(
            `App Installer run failed after ${Date.now() - started} ms; retrying ` +
            `(attempt ${attempt + 1}/${attempts}): ${failureLine}`,
          );
          await sleep(2000);
          continue;
        }
        fail(`App Installer run failed for ${id} (attempt ${attempt}/${attempts}): ${failureLine}`);
      }
    };
    const flows = [
      {
        rowIndex: 1,
        file: 'Hello-RustyOS-1.0-linux.tar.gz',
        id: 'hello-rustyos',
        output: 'Hello from RustyOS!',
        installedShot: 'vm-installer-installed',
        shot: 'vm-installer-run',
        remove: false,
      },
      {
        rowIndex: 2,
        file: 'Hello-RustyOS-Alpine-1.0-r0.apk',
        id: 'hello-rustyos-alpine',
        output: 'Hello from RustyOS Alpine!',
        shot: 'vm-installer-apk-run',
      },
      {
        rowIndex: 3,
        file: 'Hello-RustyOS-RPM-1.0-1.x86_64.rpm',
        id: 'hello-rustyos-rpm',
        output: 'Hello from RustyOS RPM!',
        shot: 'vm-installer-rpm-run',
      },
      {
        rowIndex: 4,
        file: 'Hello-RustyOS-XZ-1.0-linux.deb',
        id: 'hello-rustyos-xz',
        output: 'Hello from RustyOS XZ!',
        shot: 'vm-installer-xz-run',
      },
      {
        rowIndex: 5,
        file: 'Hello-RustyOS-ZSTD-1.0-linux.deb',
        id: 'hello-rustyos-zstd',
        output: 'Hello from RustyOS ZSTD!',
        shot: 'vm-installer-zstd-run',
      },
      {
        rowIndex: 6,
        file: 'Hello-Windows.exe',
        id: 'hello-windows',
        backend: 'wine',
        output: 'Hello from Windows on Wine!',
        shot: 'vm-installer-wine-run',
        fullMarker:
          'RUSTYOS_INSTALLER_RUN id=hello-windows backend=wine exit=0 ok=true timed_out=false output="Hello from Windows on Wine!"',
        wineRemovedShot: 'vm-installer-wine-removed',
      },
    ];
    for (const flow of flows) {
      await installAvailable(flow);
      if (flow.installedShot) await screendump(flow.installedShot);
      const run = await runInstalled({
        id: flow.id,
        backend: flow.backend,
        output: flow.output,
        timeout: flow.backend === 'wine' ? 180000 : 30000,
        fullMarker: flow.fullMarker,
      });
      // Check only serial output from the attempt that exited 0; the same
      // marker already appeared earlier for CLI launches and failed attempts.
      const launchedSerial = cleanText(serialText.slice(run.serialStart));
      if (flow.id === 'hello-rustyos') {
        if (!/RUSTYOS_APP_SANDBOX app=hello-rustyos profile=installed landlock_abi=\d+ probe=\/dev\/zero:blocked write=blocked seccomp=strict signals=blocked metadata=blocked approved=0/.test(launchedSerial)) {
          fail('UI-launched app did not report the installed-app sandbox profile');
        }
      }
      if (flow.id === 'hello-windows') {
        if (!/RUSTYOS_APP_SANDBOX app=hello-windows profile=installed landlock_abi=\d+ probe=\/dev\/zero:blocked write=blocked seccomp=socket-unix signals=blocked metadata=blocked approved=0/.test(launchedSerial)) {
          fail('UI-launched Wine app did not report blocked signal/metadata syscall probes');
        }
      }
      await screendump(flow.shot);
      if (flow.remove !== false) {
        await removeInstalled(flow.id);
        if (flow.wineRemovedShot) await screendump(flow.wineRemovedShot);
      }
    }
    // Row 7: Sleep-Windows.exe sleeps for 10 minutes. The 120 s Wine launch
    // timeout must stop it and report timed_out=true.
    await installAvailable({
      rowIndex: 7,
      file: 'Sleep-Windows.exe',
      id: 'sleep-windows',
    });
    installerButton = center(installer.primary);
    await click(installerButton.x, installerButton.y, 350);
    await waitUntil(
      () => /RUSTYOS_INSTALLER_RUN id=sleep-windows backend=wine exit=\S+ ok=false timed_out=true/.test(cleanSerial()),
      190000,
      'Sleep-Windows.exe Wine timeout',
    );
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-installer-wine-timeout');
    await removeInstalled('sleep-windows');
    console.log('installer: refreshed the package list, rejected the invalid AppImage, installed, ran, and removed the seeded Linux app (kept for the reboot check), Alpine .apk, RPM, xz and zstd Debian packages, the Windows .exe, and timed out Sleep-Windows.exe with Wine');
    console.log('new apps: Calendar, Activity Monitor, and App Installer opened from the Dock');

    // ---------- Wine API probe under the stricter filter ----------
    // Run after the UI removed hello-windows so only one Wine prefix exists at
    // a time. Focus Terminal, run the probe, and capture its output to a file.
    // Under the filter SetFileTime and SetFileAttributesW fail with error 5
    // (access denied), while CreateProcessW + TerminateProcess still stop the
    // live child process with exit code 7. Use grep exit codes because CLI
    // output is not in serial.
    await click(dockTerminal.x, dockTerminal.y, 350);
    await settle(FRAME_SETTLE_MS);
    await terminalCommand(
      `rustyos-run install ${testDir}/Wine-Api-Probe.exe`,
      15000,
    );
    const wineProbeCmd = 'rustyos-run run wine-api-probe > /home/rusty/Documents/wine-probe.txt';
    await typeText(wineProbeCmd);
    await sendKey(['ret']);
    await waitUntil(
      () =>
        cleanSerial().includes(`RUSTYOS_TERMINAL_EXIT code=0 cmd="${wineProbeCmd}"`) ||
        cleanSerial().includes(`RUSTYOS_TERMINAL_EXIT code=1 cmd="${wineProbeCmd}"`),
      180000,
      'Wine API probe run finished',
    );
    if (!cleanSerial().includes(`RUSTYOS_TERMINAL_EXIT code=0 cmd="${wineProbeCmd}"`)) {
      fail(`Wine API probe run failed with exit 1: ${wineProbeCmd}`);
    }
    if (!/RUSTYOS_APP_SANDBOX app=wine-api-probe profile=installed landlock_abi=\d+ probe=\/dev\/zero:blocked write=blocked seccomp=socket-unix signals=blocked metadata=blocked approved=0/.test(cleanSerial())) {
      fail('Wine API probe did not report the stricter Wine sandbox profile');
    }
    for (const pattern of [
      'filetime=fail:err=5',
      'attr=fail:err=5',
      'signal=terminate-ok:pre=258:wait=0:exit=7',
      'wine-api-probe=done',
    ]) {
      await terminalCommand(
        `grep -q ${pattern} /home/rusty/Documents/wine-probe.txt`,
      );
    }
    await terminalCommand('rustyos-run remove wine-api-probe', 15000);
    await terminalCommand('rm -f /home/rusty/Documents/wine-probe.txt');
    console.log('wine probe: SetFileTime and SetFileAttributesW failed with error 5; TerminateProcess stopped the live child (pre=258, wait=0, exit=7); Wine helper reported signals=blocked metadata=blocked');

    // ---------- Reminders: add and complete a reminder ----------
    // Reminders is the tenth new window in this flow, so it uses cascade 9.
    await click(dockReminders.x, dockReminders.y, 350);
    await waitMarker('RUSTYOS_APP_OPEN app=reminders', 15000);
    await typeText('Review RustyOS');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_REMINDER_ADDED saved=true count=1 open=1 done=0', 15000);
    const remindersRect = nextWindowRect('reminders', 9);
    const reminders = remindersLayout(remindersRect);
    const reminderRow = reminders.rowCenter(0);
    await click(reminderRow.x, reminderRow.y, 350);
    await waitMarker('RUSTYOS_REMINDER_TOGGLED index=0 done=true saved=true open=0 done_count=1', 15000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-reminders');
    console.log('reminders: added and completed a reminder saved to ~/.config/rustyos/reminders.txt');

    // ---------- Clock: stopwatch start/pause and timer adjust/start/reset ----------
    await click(dockClock.x, dockClock.y, 350);
    await waitMarker('RUSTYOS_APP_OPEN app=clock', 15000);
    const clockL = clockLayout(nextWindowRect('clock', 10));
    await click(clockL.stopwatchToggle.x, clockL.stopwatchToggle.y);
    await waitMarker('RUSTYOS_CLOCK_STOPWATCH state=started', 10000);
    await sleep(1400);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-clock-running');
    await click(clockL.stopwatchToggle.x, clockL.stopwatchToggle.y);
    await waitUntil(
      () => /RUSTYOS_CLOCK_STOPWATCH state=paused elapsed_ms=[1-9]\d*/.test(cleanSerial()),
      10000,
      'clock stopwatch pauses with elapsed time',
    );
    await click(clockL.stopwatchReset.x, clockL.stopwatchReset.y);
    await waitMarker('RUSTYOS_CLOCK_STOPWATCH state=reset elapsed_ms=0', 10000);
    await click(clockL.timerPlus.x, clockL.timerPlus.y);
    await waitMarker('RUSTYOS_CLOCK_TIMER action=adjust duration_s=360', 10000);
    await click(clockL.timerToggle.x, clockL.timerToggle.y);
    await waitMarker('RUSTYOS_CLOCK_TIMER state=started duration_s=360', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-clock-timer');
    await click(clockL.timerReset.x, clockL.timerReset.y);
    await waitMarker('RUSTYOS_CLOCK_TIMER state=reset duration_s=360', 10000);
    console.log('clock: stopwatch started, ticked, paused with elapsed time, and reset; timer adjusted to 6 minutes, started, and reset');

    // ---------- Alt+Tab: switch focus to the next open window ----------
    // Clock is focused; Alt+Tab goes to the previously focused window (Reminders).
    await sendKey(['alt', 'tab'], 30);
    await waitMarker('RUSTYOS_WINDOW_SWITCH app=reminders', 10000);
    await screendump('vm-alt-tab');
    console.log('window switch: Alt+Tab focused the previous window (Reminders) with the switcher overlay');

    // ---------- Preview: open the PNG viewer from the Dock ----------
    await click(dockPreview.x, dockPreview.y, 350);
    await waitMarker('RUSTYOS_APP_OPEN app=preview', 15000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-preview');
    console.log('preview: opened the PNG viewer');

    // ---------- Control Center: toggle Reduce Transparency ----------
    // Use the menu-bar control center reported by the shell; toggle center is
    // (1236, 207).
    await click(controlX, 14, 350);
    // With the panel open the toggle's middle is light grey instead of wallpaper.
    const ccOpen = await waitPixel(1236, 207, (r, g, b) => r + g + b > 420, 'Control Center panel');
    saveShot('vm-control-center', ccOpen);
    await click(1236, 207, 350);
    await waitMarker('reduce_transparency=true', 10000);
    console.log('control center: reduce transparency on');
    // The toggle closes the panel after changing the setting; reopen it so the
    // screenshot shows the switch in its ON state (blue track, knob on right).
    await click(controlX, 14, 350);
    const ccOn = await waitPixel(
      1222, 207,
      (r, g, b) => b > 140 && b > r + 60,
      'Control Center toggle ON',
    );
    saveShot('vm-control-center-toggled', ccOn);

    // Screenshot button center: (1120, 295) from control_center_layout().
    await click(1120, 295, 350);
    await waitMarker('RUSTYOS_SCREENSHOT_SAVED path=/home/rusty/Pictures/Screenshot-', 20000);
    await settle(FRAME_SETTLE_MS);
    console.log('control center: screenshot saved to /home/rusty/Pictures');

    // ---------- Notifications: screenshot entry, Do Not Disturb, Clear ----------
    await waitMarker('RUSTYOS_NOTIFICATION kind=screenshot title="Screenshot saved"', 10000);
    await click(clockX, 14, 350);
    await waitMarker('RUSTYOS_NOTIFICATIONS_OPEN shown=true', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-notifications');
    const notif = notificationsControls();
    await click(notif.dnd.x, notif.dnd.y, 350);
    await waitMarker('RUSTYOS_NOTIFICATIONS_DND enabled=true', 10000);
    await click(notif.clear.x, notif.clear.y, 350);
    await waitMarker('RUSTYOS_NOTIFICATIONS_CLEARED', 10000);
    await click(notif.dnd.x, notif.dnd.y, 350);
    await waitMarker('RUSTYOS_NOTIFICATIONS_DND enabled=false', 10000);
    await sendKey(['esc']);
    await sleep(600);
    console.log('notifications: screenshot entry recorded, notification center opened, Do Not Disturb toggled, and Clear emptied the list');

    // ---------- Files -> Pictures -> screenshot PNG opens in Preview ----------
    await click(dockFiles.x, dockFiles.y, 350);
    await settle(FRAME_SETTLE_MS);
    const filesUp = center(files.up);
    await click(filesUp.x, filesUp.y, 350);
    await settle(FRAME_SETTLE_MS);
    const picturesRow = files.rowCenter(4); // Applications, Documents, Downloads, Music, Pictures, Projects, README.txt
    await click(picturesRow.x, picturesRow.y, 350);
    await settle(FRAME_SETTLE_MS);
    const screenshotRow = files.rowCenter(0);
    const previewOpensBefore = (cleanSerial().match(/RUSTYOS_PREVIEW_OPEN /g) || []).length;
    await click(screenshotRow.x, screenshotRow.y, 350);
    await waitUntil(
      () =>
        (cleanSerial().match(/RUSTYOS_PREVIEW_OPEN /g) || []).length > previewOpensBefore &&
        /RUSTYOS_PREVIEW_OPEN path=\/home\/rusty\/Pictures\/Screenshot-\d+\.png width=1280 height=800 zoom=fit/.test(cleanSerial()),
      15000,
      'opening screenshot PNG from Files in Preview',
    );
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-preview-image');
    const previewCtl = previewControls(nextWindowRect('preview', 11));
    await click(previewCtl.zoomIn.x, previewCtl.zoomIn.y, 350);
    await waitMarker('RUSTYOS_PREVIEW_ZOOM zoom=100', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-preview-zoom');
    console.log('preview: opened the saved screenshot PNG from Files (1280 x 800, Fit) and zoomed to 100%');

    // ---------- Preview polish: second image, rotate, slideshow ----------
    await click(dockTerminal.x, dockTerminal.y, 350);
    await terminalCommand('cp /home/rusty/Pictures/Screenshot-*.png /home/rusty/Pictures/Slide2.png', 10000);
    await click(dockFiles.x, dockFiles.y, 350);
    await settle(FRAME_SETTLE_MS);
    const previewOpensBefore2 = (cleanSerial().match(/RUSTYOS_PREVIEW_OPEN /g) || []).length;
    await click(screenshotRow.x, screenshotRow.y, 350);
    await waitUntil(
      () => (cleanSerial().match(/RUSTYOS_PREVIEW_OPEN /g) || []).length > previewOpensBefore2,
      15000,
      'reopening screenshot with two slides',
    );
    await settle(FRAME_SETTLE_MS);
    const previewCtl2 = previewControls(nextWindowRect('preview', 11));
    await click(previewCtl2.rotate.x, previewCtl2.rotate.y, 350);
    await waitMarker('RUSTYOS_PREVIEW_ROTATE degrees=90', 10000);
    await click(previewCtl2.slideshow.x, previewCtl2.slideshow.y, 350);
    await waitMarker('RUSTYOS_PREVIEW_SLIDESHOW state=started', 10000);
    await waitUntil(
      () => /RUSTYOS_PREVIEW_SLIDE index=1 path=\/home\/rusty\/Pictures\/Slide2\.png/.test(cleanSerial()),
      15000,
      'Preview slideshow advanced to Slide2.png',
    );
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-preview-slide');
    await click(previewCtl2.slideshow.x, previewCtl2.slideshow.y, 350);
    await waitMarker('RUSTYOS_PREVIEW_SLIDESHOW state=stopped', 15000);
    console.log('preview: added a second image, rotated 90 degrees, started the slideshow, advanced to Slide2.png, and stopped');

    // ---------- Files: copy/cut/paste buttons and Full Screen ----------
    await click(dockFiles.x, dockFiles.y, 350);
    await settle(FRAME_SETTLE_MS);
    const filesUp2 = center(files.up);
    await click(filesUp2.x, filesUp2.y, 350);
    await settle(FRAME_SETTLE_MS);
    const newFolder2 = center(files.newFolder);
    await click(newFolder2.x, newFolder2.y, 350);
    await click(files.copy.x, files.copy.y, 350);
    await waitMarker('RUSTYOS_FILE_COPIED name=New Folder', 10000);
    const docs2 = center(files.documents);
    await click(docs2.x, docs2.y, 350);
    await settle(FRAME_SETTLE_MS);
    await click(files.paste.x, files.paste.y, 350);
    await waitMarker('RUSTYOS_FILE_PASTED name=New Folder', 10000);
    await click(files.newFile.x, files.newFile.y, 350);
    await typeText('move-me.txt');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_FILE_NAME_OK op=new-file name=move-me.txt', 10000);
    await click(files.cut.x, files.cut.y, 350);
    await waitMarker('RUSTYOS_FILE_CUT name=move-me.txt', 10000);
    const up3 = center(files.up);
    await click(up3.x, up3.y, 350);
    await settle(FRAME_SETTLE_MS);
    await click(files.paste.x, files.paste.y, 350);
    await waitMarker('RUSTYOS_FILE_PASTED name=move-me.txt', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-files-clipboard');
    console.log('files: copied New Folder to Documents, then cut move-me.txt from Documents and pasted it in Home');

    await click(appX, 14, 350);
    await click(160, 192, 350);
    await waitMarker('RUSTYOS_WINDOW_FULLSCREEN app=files state=fullscreen', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-fullscreen');
    await click(appX, 14, 350);
    await click(160, 192, 350);
    await waitMarker('RUSTYOS_WINDOW_FULLSCREEN app=files state=restored', 10000);
    console.log('window: Full Screen filled the workspace for Files and restored its old size');

    // ---------- Launcher global search: Settings page and home file ----------
    let launcherCount = (cleanSerial().match(/RUSTYOS_LAUNCHER_OPEN/g) || []).length;
    await click(searchX, 14, 350);
    await waitUntil(
      () => (cleanSerial().match(/RUSTYOS_LAUNCHER_OPEN/g) || []).length > launcherCount,
      10000,
      'reopening Launcher for Settings search',
    );
    await typeText('display');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_SEARCH_OPEN kind=setting title="Display"', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-launcher-search-setting');
    console.log('launcher: search for "display" opened the Settings Display page');
    launcherCount = (cleanSerial().match(/RUSTYOS_LAUNCHER_OPEN/g) || []).length;
    await click(searchX, 14, 350);
    await waitUntil(
      () => (cleanSerial().match(/RUSTYOS_LAUNCHER_OPEN/g) || []).length > launcherCount,
      10000,
      'reopening Launcher for file search',
    );
    await typeText('ideas');
    await sendKey(['ret']);
    await waitMarker('RUSTYOS_SEARCH_OPEN kind=file title="ideas.txt"', 10000);
    await settle(FRAME_SETTLE_MS);
    await screendump('vm-launcher-search-file');
    console.log('launcher: search for "ideas" opened Documents/ideas.txt in Notes');

    // ---------- System menu -> Shut Down -> confirmation -> poweroff ----------
    // Clicking outside an open Control Center only closes it, so dismiss the
    // panel with Escape first, then open the system menu from the menu bar.
    await sendKey(['esc']);
    await sleep(1200);
    // Menu bar system button (40, 14) opens the panel at (10, 34).
    await click(40, 14, 350);
    // Pixel (120, 50) is wallpaper until the light popover panel covers it.
    const menuShot = await waitPixel(120, 50, (r, g, b) => r + g + b > 600, 'system menu panel');
    saveShot('vm-system-menu', menuShot);
    // Shut Down item center: (132, 240) from system_menu_layout().
    await click(132, 240, 350);
    // The confirm button is accent blue only while the dialog is open.
    const confirmShot = await waitPixel(
      712, 467,
      (r, g, b) => b > 180 && b > r + 60,
      'shutdown confirmation dialog',
    );
    saveShot('vm-shutdown-confirm', confirmShot);
    // Confirm button center: (712, 467) from confirm_dialog_rects().
    await click(712, 467, 300);
    await waitMarker('RUSTYOS_POWEROFF_CONFIRMED', 10000);

    // Expect QEMU to exit cleanly after the desktop powers the VM off. The
    // kernel can power down before the final userspace log line is flushed,
    // so wait for the exit and then check the captured serial log.
    const exitDeadline = Date.now() + 12000;
    while (Date.now() < exitDeadline && !exited) await sleep(50);
    await sleep(250);
    if (!exited) {
      try { if (qmpCmd) await qmpCmd('quit'); } catch {}
      await sleep(300);
      fail('QEMU did not exit after desktop shutdown');
    }
    if (exited.code !== 0) {
      fail(`QEMU exited with code ${exited.code}, signal ${exited.signal}`);
    }
    if (!cleanSerial().includes('RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff')) {
      fail('desktop did not request PowerOff before QEMU exited');
    }

    markersDone = true;
    clearInterval(markerPoll);
    const finalLog = cleanSerial();
    if (finalLog.includes('Kernel panic')) fail('kernel panic detected in serial log');
    fs.writeFileSync(path.join(artifactsDir, 'qemu-desktop.log'), finalLog);

    // Confirm the note and settings reached the virtual disk before rebooting.
    const diskBytes = fs.readFileSync(dataImage);
    if (!diskBytes.includes(Buffer.from('hello vm notes'))) {
      fail('saved note text was not written to rustyos-data.img');
    }
    if (!diskBytes.includes(Buffer.from('light-glass'))) {
      fail('saved settings were not written to rustyos-data.img');
    }
    if (
      !diskBytes.includes(Buffer.from('id=hello-rustyos'))
      || !diskBytes.includes(Buffer.from('exec=usr/bin/hello-rustyos'))
    ) {
      fail('installed app manifest was not written to rustyos-data.img');
    }
    if (!diskBytes.includes(Buffer.from('[x] Review RustyOS'))) {
      fail('saved reminder was not written to rustyos-data.img');
    }
    console.log('persistence: note text, light-glass settings, installed app manifest, and completed reminder are on the data disk');

    // ---------- Second boot: same data disk, verify restored settings ----------
    const serialPort2 = await getFreePort();
    const qmpPort2 = await getFreePort();
    const monitorPort2 = await getFreePort();
    const args2 = makeArgs(serialPort2, qmpPort2, monitorPort2);
    const boot2Start = Date.now();
    const child2 = spawn(qemuBin, args2, { cwd: tempDir, stdio: ['ignore', 'ignore', 'pipe'] });
    let serial2 = '';
    let exited2 = null;
    let spawnError2 = null;
    let stderr2 = '';
    child2.on('error', (error) => { spawnError2 = error; });
    child2.on('exit', (code, signal) => { exited2 = { code, signal }; });
    child2.stderr.on('data', (chunk) => { stderr2 += chunk.toString(); });
    let serial2Socket = null;
    let monitor2 = null;
    try {
      try {
        serial2Socket = await connectTcp(serialPort2, 15000);
      } catch (error) {
        const detail = spawnError2 ? spawnError2.message : error.message;
        fail(`persistence reboot serial port did not open: ${detail}\n${stderr2.slice(-800)}`);
      }
      serial2Socket.on('data', (chunk) => { serial2 += chunk.toString('latin1'); });
      const deadline2 = Date.now() + timeoutMs;
      const wait2 = async (needle, label) => {
        while (!serial2.includes(needle)) {
          if (exited2) fail(`persistence reboot exited early (code ${exited2.code}, signal ${exited2.signal}) while waiting for ${label}`);
          if (Date.now() > deadline2) fail(`timeout waiting for ${label} on persistence reboot`);
          await sleep(50);
        }
      };
      await wait2('RUSTYOS_HOME mode=disk', 'data disk mount after reboot');
      await wait2('RUSTYOS_DESKTOP_READY width=1280 height=800', 'desktop ready after reboot');
      const restored = 'RUSTYOS_SETTINGS_LOADED path=/home/rusty/.config/rustyos/settings.toml theme=light-glass accent=blue wallpaper=orchid reduce_transparency=true';
      await wait2(restored, 'restored settings from data disk');
      console.log(`persistence reboot: desktop ready at ${Date.now() - boot2Start} ms; light-glass/orchid/reduce_transparency restored from disk`);
      // Unlock, open the App Installer, and run the app that was left
      // installed before shutdown to prove it survives a reboot.
      const qmp2 = await openQmp(qmpPort2);
      try {
        const qmp2Key = async (codes) => {
          await qmp2.cmd('send-key', {
            keys: codes.map((code) => ({ type: 'qcode', data: code })),
            'hold-time': 15,
          });
        };
        const qmp2Type = async (text) => {
          for (const ch of text) {
            const codes = QCODES[ch];
            if (!codes) fail(`no qcode mapping for character ${JSON.stringify(ch)}`);
            await qmp2Key(Array.isArray(codes) ? codes : [codes]);
            await sleep(40);
          }
        };
        const qmp2Click = async (x, y, settleMs = 350) => {
          await qmp2.cmd('input-send-event', {
            events: [
              { type: 'abs', data: { axis: 'x', value: toAbs(x, WIDTH) } },
              { type: 'abs', data: { axis: 'y', value: toAbs(y, HEIGHT) } },
            ],
          });
          await sleep(320);
          await qmp2.cmd('input-send-event', {
            events: [{ type: 'btn', data: { button: 'left', down: true } }],
          });
          await sleep(110);
          await qmp2.cmd('input-send-event', {
            events: [{ type: 'btn', data: { button: 'left', down: false } }],
          });
          await sleep(settleMs);
        };
        await sleep(800);
        await qmp2Type('rusty');
        await qmp2Key(['ret']);
        await wait2('RUSTYOS_LOCK_UNLOCKED', 'unlock after reboot');
        await sleep(2200);
        const dock2 = dockCenter(8);
        await qmp2Click(dock2.x, dock2.y, 350);
        await wait2('RUSTYOS_APP_OPEN app=installer', 'App Installer open after reboot');
        await sleep(1000);
        const installedRect2 = nextWindowRect('installer', 0);
        const installedLayout2 = installerLayout(installedRect2);
        const installedTab2 = center(installedLayout2.tabs[1]);
        await qmp2Click(installedTab2.x, installedTab2.y, 350);
        const installedRow2 = installedLayout2.rowCenter(0);
        await qmp2Click(installedRow2.x, installedRow2.y, 350);
        const runButton2 = center(installedLayout2.primary);
        await qmp2Click(runButton2.x, runButton2.y, 350);
        await wait2(
          'RUSTYOS_INSTALLER_RUN id=hello-rustyos backend=native exit=0 ok=true timed_out=false output="Hello from RustyOS!"',
          'installed app run after reboot',
        );
        console.log('persistence reboot: hello-rustyos was still installed and ran from ~/Applications');
        const dockReminders2 = dockCenter(9);
        await qmp2Click(dockReminders2.x, dockReminders2.y, 350);
        await wait2('RUSTYOS_APP_OPEN app=reminders', 'Reminders open after reboot');
        await sleep(1000);
        const remindersRect2 = nextWindowRect('reminders', 1);
        const reminders2 = remindersLayout(remindersRect2);
        const reminderRow2 = reminders2.rowCenter(0);
        await qmp2Click(reminderRow2.x, reminderRow2.y, 350);
        await wait2(
          'RUSTYOS_REMINDER_TOGGLED index=0 done=false saved=true open=1 done_count=0',
          'restored reminder toggled after reboot',
        );
        console.log('persistence reboot: restored reminder loaded its done state and toggled back');
      } finally {
        qmp2.close();
      }
      monitor2 = await connectTcp(monitorPort2);
      monitor2.on('data', () => {});
      await sleep(200);
      monitor2.write('quit\n');
      const exitDeadline2 = Date.now() + 12000;
      while (Date.now() < exitDeadline2 && !exited2) await sleep(50);
      if (!exited2) fail('persistence reboot QEMU did not exit after monitor quit');
      if (exited2.code !== 0) fail(`persistence reboot QEMU exited with code ${exited2.code}`);
      fs.writeFileSync(path.join(artifactsDir, 'qemu-persistence.log'), cleanText(serial2));
      console.log('PASS: persistence across reboot (note, settings, and installed app restored from rustyos-data.img)');
    } finally {
      try { if (monitor2) monitor2.destroy(); } catch {}
      try { if (serial2Socket) serial2Socket.destroy(); } catch {}
      try { if (!exited2) child2.kill(); } catch {}
      const killDeadline2 = Date.now() + 5000;
      while (!exited2 && Date.now() < killDeadline2) await sleep(50);
    }

    const framesSeen = [...finalLog.matchAll(
      /RUSTYOS_FRAME_PRESENTED frames=(\d+) render_ms=([0-9.]+) present_ms=([0-9.]+)/g,
    )].map((m) => ({ frames: Number(m[1]), render: Number(m[2]), present: Number(m[3]) }));
    const durationsMs = finalLog.match(/RUSTYOS_SHUTDOWN_REQUESTED action=\w+ uptime_ms=(\d+)/);

    console.log('boot markers (wall ms from QEMU launch):');
    for (const marker of ['RUSTYOS_INIT_START', 'RUSTYOS_SPLASH_READY', 'RUSTYOS_MODULES_READY', 'RUSTYOS_HOME', 'RUSTYOS_INPUT_READY', 'RUSTYOS_FRAME_PRESENTED', 'RUSTYOS_DESKTOP_READY']) {
      console.log(`  ${String(seen.get(marker) ?? '?').padStart(6)} ms  ${marker}`);
    }
    if (durationsMs) console.log(`guest uptime at shutdown request: ${durationsMs[1]} ms`);
    if (framesSeen.length) {
      const maxRender = Math.max(...framesSeen.map((f) => f.render));
      const maxPresent = Math.max(...framesSeen.map((f) => f.present));
      console.log(`frames presented: ${framesSeen.length} (max render ${maxRender} ms, max present ${maxPresent} ms)`);
    }
    console.log('desktop flow: lock screen rejected wrong password and unlocked, terminal typed+ran as non-root with per-app sandbox and ran every seeded format through the CLI, installed-app sandbox probe blocked other home reads/writes/chmod and allowed only an approved file, window moved+resized, notes saved, calculator typed, settings light theme, gallery wallpaper, launcher search opened Files, Files opened saved note, Calendar and Activity Monitor opened, App Installer refreshed, rejected the invalid AppImage, installed and ran every seeded package through the installed-app sandbox profile, timed out Sleep-Windows.exe with Wine, Reminders added and completed a saved task, Calculator history recalled a result, Clock stopwatch and timer ran, Alt+Tab switched windows, Preview opened and showed the saved screenshot at 100% zoom, control center toggle, screenshot saved, shutdown confirm, installed app and reminder restored after reboot');
    console.log('PASS: QEMU desktop smoke test');
  } catch (error) {
    markersDone = true;
    clearInterval(markerPoll);
    const clean = cleanSerial();
    fs.writeFileSync(path.join(artifactsDir, 'qemu-desktop.log'), clean);
    const terminalExits = clean.match(/RUSTYOS_TERMINAL_EXIT code=\S+ cmd="[^"]*"/g) || [];
    if (terminalExits.length) {
      console.error(`--- last terminal exits ---\n${terminalExits.slice(-5).join('\n')}`);
    }
    if (queryTail(clean)) console.error(`--- serial tail ---\n${queryTail(clean)}`);
    if (qemuStderr.trim()) console.error(`--- qemu stderr ---\n${qemuStderr.slice(-800)}`);
    // Keep a screenshot of the failed state (the terminal shows command
    // output that does not go to serial) so the cause is visible in artifacts.
    // Use the monitor directly so a screenshot problem cannot print a second
    // FAIL or replace the original error.
    try {
      if (!exited && !spawnError) {
        await connectMonitor();
        const ppmFile = path.join(tempDir, 'vm-failure.ppm');
        monitorSocket.write(`screendump ${ppmFile}\n`);
        let ready = false;
        const shotDeadline = Date.now() + 10000;
        while (Date.now() < shotDeadline && !exited) {
          if (fs.existsSync(ppmFile) && fs.statSync(ppmFile).size > 1000) {
            ready = true;
            break;
          }
          await sleep(50);
        }
        if (ready) {
          const image = ppmToPng(fs.readFileSync(ppmFile));
          const pngFile = path.join(artifactsDir, 'vm-failure.png');
          fs.writeFileSync(pngFile, image.png);
          console.log(`screenshot: ${path.relative(repo, pngFile)} (${image.width}x${image.height}, failure state)`);
        } else {
          console.error('could not save failure screenshot: screendump timed out');
        }
      }
    } catch (shotError) {
      console.error(`could not save failure screenshot: ${shotError.message || shotError}`);
    }
    throw error;
  } finally {
    markersDone = true;
    clearInterval(markerPoll);
    try { if (serialSocket) serialSocket.destroy(); } catch {}
    try { if (qmpSocket) qmpSocket.destroy(); } catch {}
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

const queryTail = (text) => text.slice(-1600);

main().catch((error) => {
  if (!process.exitCode) process.exitCode = 1;
  if (error && error.message && !`${error.message}`.startsWith('FAIL:')) {
    console.error(`FAIL: ${error.message}`);
  }
});
