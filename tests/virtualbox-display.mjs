#!/usr/bin/env node
// RustyOS VirtualBox display check (VMSVGA and VBoxSVGA).
//
// Creates temporary headless VirtualBox VMs (1024 MB RAM, 2 vCPUs, SATA
// CD-ROM, no data disk, serial log file) and boots the ISO with both VMSVGA
// and VBoxSVGA under legacy BIOS and UEFI firmware by default. For each VM it
// waits for the DRM page-flip desktop markers, checks that the expected
// controller resolution came up, takes a lock-screen PNG, unlocks with
// "rusty", takes an unlocked-desktop PNG, and rejects screenshots that are
// nearly black or have too few distinct colors. Temporary VMs and their
// folders are removed after each run.
//
// Outputs (under ARTIFACTS_DIR, default artifacts/):
//   vbox-vmsvga-{lock.png,desktop.png,serial.log,VBox-excerpt.log} (BIOS)
//   vbox-uefi-vmsvga-{lock.png,desktop.png,serial.log,VBox-excerpt.log}
//   vbox-vboxsvga-{lock.png,desktop.png,serial.log,VBox-excerpt.log} (BIOS)
//   vbox-uefi-vboxsvga-{lock.png,desktop.png,serial.log,VBox-excerpt.log}
// A custom VBOX_ARTIFACT_PREFIX replaces the leading "vbox".
//
// Environment overrides:
//   VBOXMANAGE_BIN       VBoxManage binary (auto-detected when omitted)
//   ISO                  ISO path (default: test.iso)
//   TIMEOUT_MS           per-VM boot/serial timeout (default: 180000)
//   VBOX_FIRMWARE        bios, uefi, or both (default: both)
//   VBOX_CONTROLLERS     comma list of vmsvga,vboxsvga (default: both)
//   VBOX_VRAM_MB         video memory in MB (default: 64)
//   VBOX_ACCELERATE_3D   on or off (default: off)
//   VBOX_ARTIFACT_PREFIX artifact filename prefix (default: vbox)
//   ARTIFACTS_DIR        output directory (default: artifacts)
//
// Requires Node.js 18+ (no npm packages) and VirtualBox with VBoxManage.
// Run `bash image/build-iso.sh` first.
//
// Examples:
//   node tests/virtualbox-display.mjs
//   VBOX_FIRMWARE=bios VBOX_CONTROLLERS=vboxsvga node tests/virtualbox-display.mjs
//   VBOX_FIRMWARE=bios VBOX_VRAM_MB=16 VBOX_ACCELERATE_3D=on \
//     VBOX_ARTIFACT_PREFIX=vbox-default node tests/virtualbox-display.mjs

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const iso = path.resolve(process.env.ISO || path.join(repo, 'test.iso'));
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const EXPECTED_RESOLUTION = {
  vmsvga: { width: 1280, height: 800 },
  vboxsvga: { width: 1024, height: 768 },
};

let vboxBin = 'VBoxManage';
let vboxVersion = '';
let vmCounter = 0;
let config = null;

function fail(message) {
  const text = `FAIL: ${message}`;
  console.error(text);
  process.exitCode = 1;
  throw new Error(text);
}

function parsePositiveInt(name, value, fallback) {
  if (value === undefined || value === '') return fallback;
  if (!/^\d+$/.test(value.trim()) || Number(value) <= 0) {
    fail(`${name} must be a positive integer, got ${JSON.stringify(value)}`);
  }
  return Number(value);
}

function parseOnOff(name, value, fallback) {
  if (value === undefined || value === '') return fallback;
  const normalized = value.trim().toLowerCase();
  if (normalized !== 'on' && normalized !== 'off') {
    fail(`${name} must be "on" or "off", got ${JSON.stringify(value)}`);
  }
  return normalized;
}

function parseArtifactPrefix(value) {
  const prefix = value.trim();
  if (!prefix || !/^[A-Za-z0-9._-]+$/.test(prefix)) {
    fail(`VBOX_ARTIFACT_PREFIX must use letters, digits, dot, dash, or underscore, got ${JSON.stringify(value)}`);
  }
  return prefix;
}

function parseList(name, value, fallback, allowed) {
  const raw = (value || fallback).trim().toLowerCase();
  const list = [...new Set(raw.split(',').map((item) => item.trim()).filter(Boolean))];
  if (!list.length) fail(`${name} must not be empty`);
  for (const item of list) {
    if (!allowed.includes(item)) {
      fail(`${name} must list ${allowed.join(' and/or ')}, got ${JSON.stringify(value)}`);
    }
  }
  return list;
}

function parseFirmware(value) {
  const raw = (value || 'both').trim().toLowerCase();
  if (raw === 'both' || raw === 'all') return ['bios', 'uefi'];
  return parseList('VBOX_FIRMWARE', value, 'both', ['bios', 'uefi']);
}

function parseControllers(value) {
  return parseList('VBOX_CONTROLLERS', value, 'vmsvga,vboxsvga', ['vmsvga', 'vboxsvga']);
}

function readConfig() {
  return {
    timeoutMs: parsePositiveInt('TIMEOUT_MS', process.env.TIMEOUT_MS, 180000),
    vramMb: parsePositiveInt('VBOX_VRAM_MB', process.env.VBOX_VRAM_MB, 64),
    accelerate3d: parseOnOff('VBOX_ACCELERATE_3D', process.env.VBOX_ACCELERATE_3D, 'off'),
    artifactPrefix: parseArtifactPrefix(process.env.VBOX_ARTIFACT_PREFIX || 'vbox'),
    artifactsDir: path.resolve(process.env.ARTIFACTS_DIR || path.join(repo, 'artifacts')),
    firmwareList: parseFirmware(process.env.VBOX_FIRMWARE),
    controllerList: parseControllers(process.env.VBOX_CONTROLLERS),
  };
}

function findOnPath(names) {
  const finder = process.platform === 'win32' ? 'where' : 'which';
  for (const name of names) {
    const result = spawnSync(finder, [name], { encoding: 'utf8' });
    if (result.status === 0) {
      const first = result.stdout.split(/\r?\n/).map((line) => line.trim()).find(Boolean);
      if (first) return first;
    }
  }
  return '';
}

function findVBoxManage() {
  if (process.env.VBOXMANAGE_BIN) {
    const configured = process.env.VBOXMANAGE_BIN.trim();
    if (fs.existsSync(configured)) return configured;
    if (!configured.includes('/') && !configured.includes('\\')) {
      const onPath = findOnPath([configured]);
      if (onPath) return onPath;
    }
    fail(`VBOXMANAGE_BIN not found: ${configured}`);
  }
  const candidates = [
    'C:/Program Files/Oracle/VirtualBox/VBoxManage.exe',
    '/usr/bin/VBoxManage',
    '/usr/local/bin/VBoxManage',
    '/Applications/VirtualBox.app/Contents/MacOS/VBoxManage',
  ];
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  const onPath = findOnPath(
    process.platform === 'win32' ? ['VBoxManage.exe', 'VBoxManage'] : ['VBoxManage', 'vboxmanage'],
  );
  if (onPath) return onPath;
  fail('VBoxManage not found. Install VirtualBox or set VBOXMANAGE_BIN.');
}

function runVBoxResult(args, timeout = 60000) {
  const result = spawnSync(vboxBin, args, {
    encoding: 'utf8',
    timeout,
    maxBuffer: 16 * 1024 * 1024,
    windowsHide: true,
  });
  return {
    status: result.status ?? 1,
    stdout: result.stdout ?? '',
    stderr: result.stderr ?? '',
    error: result.error || null,
  };
}

function runVBox(args, timeout = 60000) {
  const result = runVBoxResult(args, timeout);
  if (result.error) {
    fail(`cannot run VBoxManage (${vboxBin}): ${result.error.message}`);
  }
  if (result.status !== 0) {
    const detail = `${result.stderr}\n${result.stdout}`.trim().slice(0, 1200);
    fail(`VBoxManage ${args[0]} failed (exit ${result.status}): ${detail}`);
  }
  return result.stdout;
}

const cleanText = (text) =>
  text
    .replace(/\x1b\[[0-9;?=]*[A-Za-z]/g, '')
    .replace(/\x1b./g, '')
    .replace(/\r\n/g, '\n')
    .replace(/\r/g, '\n');

const displayPath = (file) => {
  const relative = path.relative(repo, file);
  return relative.startsWith('..') ? file : relative;
};

function readSerialFile(file) {
  try {
    return fs.readFileSync(file, 'latin1');
  } catch {
    return '';
  }
}

// Decode an 8-bit non-interlaced RGB/RGBA PNG from VBoxManage screenshotpng.
function decodePng(file) {
  const buf = fs.readFileSync(file);
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  if (buf.length < 33 || !buf.subarray(0, 8).equals(signature)) {
    fail(`screenshot is not a PNG file: ${file}`);
  }
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  let compression = 0;
  let filterMethod = 0;
  let interlace = 0;
  const idat = [];
  let offset = 8;
  let sawIend = false;
  while (offset + 8 <= buf.length) {
    const length = buf.readUInt32BE(offset);
    if (offset + 12 + length > buf.length) fail(`truncated PNG chunk in ${file}`);
    const type = buf.toString('latin1', offset + 4, offset + 8);
    const data = buf.subarray(offset + 8, offset + 8 + length);
    if (type === 'IHDR') {
      if (data.length < 13) fail(`invalid PNG IHDR in ${file}`);
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
      compression = data[10];
      filterMethod = data[11];
      interlace = data[12];
    } else if (type === 'IDAT') {
      idat.push(data);
    } else if (type === 'IEND') {
      sawIend = true;
      break;
    }
    offset += 12 + length;
  }
  if (!width || !height || !idat.length || !sawIend) fail(`incomplete PNG screenshot: ${file}`);
  if (bitDepth !== 8 || (colorType !== 2 && colorType !== 6)
      || compression !== 0 || filterMethod !== 0 || interlace !== 0) {
    fail(`unsupported PNG format (depth ${bitDepth}, color type ${colorType}, interlace ${interlace}) in ${file}`);
  }
  let inflated;
  try {
    inflated = zlib.inflateSync(Buffer.concat(idat));
  } catch (error) {
    fail(`cannot decompress PNG screenshot ${file}: ${error.message}`);
  }
  const bpp = colorType === 6 ? 4 : 3;
  const stride = width * bpp;
  const required = (stride + 1) * height;
  if (inflated.length < required) fail(`truncated PNG pixel data in ${file}`);
  const rgb = Buffer.alloc(width * height * 3);
  let previous = Buffer.alloc(stride);
  let current = Buffer.alloc(stride);
  const paeth = (a, b, c) => {
    const p = a + b - c;
    const pa = Math.abs(p - a);
    const pb = Math.abs(p - b);
    const pc = Math.abs(p - c);
    if (pa <= pb && pa <= pc) return a;
    return pb <= pc ? b : c;
  };
  for (let y = 0; y < height; y++) {
    const rowStart = y * (stride + 1);
    const filter = inflated[rowStart];
    for (let x = 0; x < stride; x++) {
      const left = x >= bpp ? current[x - bpp] : 0;
      const up = previous[x];
      const upLeft = x >= bpp ? previous[x - bpp] : 0;
      let predictor;
      switch (filter) {
        case 0: predictor = 0; break;
        case 1: predictor = left; break;
        case 2: predictor = up; break;
        case 3: predictor = (left + up) >> 1; break;
        case 4: predictor = paeth(left, up, upLeft); break;
        default: fail(`unsupported PNG filter ${filter} in ${file}`);
      }
      current[x] = (inflated[rowStart + 1 + x] + predictor) & 0xff;
    }
    for (let x = 0; x < width; x++) {
      const src = x * bpp;
      const dst = (y * width + x) * 3;
      rgb[dst] = current[src];
      rgb[dst + 1] = current[src + 1];
      rgb[dst + 2] = current[src + 2];
    }
    [previous, current] = [current, previous];
  }
  return { width, height, rgb };
}

function checkNonBlack(image, label) {
  const step = 4;
  let sampled = 0;
  let nonBlack = 0;
  const colors = new Set();
  for (let y = 0; y < image.height; y += step) {
    for (let x = 0; x < image.width; x += step) {
      const offset = (y * image.width + x) * 3;
      const r = image.rgb[offset];
      const g = image.rgb[offset + 1];
      const b = image.rgb[offset + 2];
      sampled += 1;
      if (Math.max(r, g, b) > 8) nonBlack += 1;
      colors.add((r << 16) | (g << 8) | b);
    }
  }
  const ratio = nonBlack / sampled;
  if (ratio < 0.05) {
    fail(`${label} is nearly black (${(ratio * 100).toFixed(1)}% non-black pixels)`);
  }
  if (colors.size < 16) {
    fail(`${label} has only ${colors.size} distinct sampled colors`);
  }
  return { ratio, colors: colors.size };
}

function checkDimensions(image, expected, label) {
  if (image.width !== expected.width || image.height !== expected.height) {
    fail(`${label} is ${image.width}x${image.height}, expected ${expected.width}x${expected.height}`);
  }
}

async function waitForSerial(serialFile, check, timeout, label, vmName) {
  const deadline = Date.now() + timeout;
  let nextStateCheck = Date.now() + 3000;
  let log = '';
  while (Date.now() < deadline) {
    log = cleanText(readSerialFile(serialFile));
    if (log.includes('Kernel panic')) {
      fail(`kernel panic detected while waiting for ${label}\n--- serial tail ---\n${log.slice(-1600)}`);
    }
    if (check(log)) return log;
    if (Date.now() >= nextStateCheck) {
      const state = getVmState(vmName);
      if (state === 'poweroff' || state === 'aborted' || state === 'saved') {
        fail(`VM stopped (${state}) while waiting for ${label}\n--- serial tail ---\n${log.slice(-1600)}`);
      }
      nextStateCheck = Date.now() + 3000;
    }
    await sleep(100);
  }
  fail(`timeout waiting for ${label}\n--- serial tail ---\n${log.slice(-1600)}`);
}

function takeScreenshot(vmName, file) {
  if (fs.existsSync(file)) fs.rmSync(file, { force: true });
  runVBox(['controlvm', vmName, 'screenshotpng', file], 30000);
  if (!fs.existsSync(file) || fs.statSync(file).size <= 1000) {
    fail(`VirtualBox did not write screenshot ${file}`);
  }
  return decodePng(file);
}

function getVmState(vmName) {
  const result = runVBoxResult(['showvminfo', vmName, '--machinereadable'], 15000);
  if (result.status !== 0) return '';
  const match = result.stdout.match(/^VMState="([^"]+)"/m);
  return match ? match[1] : '';
}

async function powerOffVm(vmName) {
  runVBoxResult(['controlvm', vmName, 'poweroff'], 20000);
  const deadline = Date.now() + 15000;
  while (Date.now() < deadline) {
    const state = getVmState(vmName);
    if (!state || state === 'poweroff' || state === 'aborted' || state === 'saved') return;
    await sleep(150);
  }
}

async function deleteVm(vmName) {
  await powerOffVm(vmName);
  for (let attempt = 0; attempt < 12; attempt++) {
    const result = runVBoxResult(['unregistervm', vmName, '--delete'], 30000);
    if (result.status === 0) return true;
    if (/not found|could not find|does not exist/i.test(`${result.stderr}\n${result.stdout}`)) return true;
    if (/running|locked|busy/i.test(`${result.stderr}\n${result.stdout}`)) await powerOffVm(vmName);
    await sleep(500);
  }
  console.error(`WARN: could not remove temporary VirtualBox VM ${vmName}`);
  return false;
}

async function removeDir(dir) {
  let lastError = null;
  for (let attempt = 0; attempt < 20; attempt++) {
    try {
      fs.rmSync(dir, { recursive: true, force: true });
      return true;
    } catch (error) {
      // Windows can keep VM log files open briefly after VBoxSVC releases them.
      lastError = error;
      await sleep(250);
    }
  }
  console.error(`WARN: could not remove temporary folder ${dir}: ${lastError.message}`);
  return false;
}

function vmInfoPath(vmName, fallbackDir) {
  const result = runVBoxResult(['showvminfo', vmName, '--machinereadable'], 15000);
  if (result.status === 0) {
    const line = result.stdout.split(/\r?\n/).find((item) => item.startsWith('CfgFile='));
    if (line) {
      const cfgFile = line.slice('CfgFile='.length).trim().replace(/^"|"$/g, '');
      if (cfgFile) return path.dirname(cfgFile);
    }
  }
  return fallbackDir;
}

function writeVBoxExcerpt(vmName, base, controller, firmware, fallbackDir) {
  const vmDir = vmInfoPath(vmName, fallbackDir);
  const logPath = path.join(vmDir, 'Logs', 'VBox.log');
  const header = `# VBox.log excerpt: VirtualBox controller=${controller}, guest firmware=${firmware === 'uefi' ? 'UEFI' : 'BIOS'}, VRAM=${config.vramMb} MB, 3D=${config.accelerate3d}\n`;
  if (!fs.existsSync(logPath)) {
    fs.writeFileSync(path.join(config.artifactsDir, `${base}-VBox-excerpt.log`), `${header}# VBox.log not found\n`);
    return;
  }
  const patterns = [
    /VirtualBox VM \d/,
    /\bPcBios:/,
    /\bEfiRom\s+<string>/,
    /Found EFI FW Volume/,
    /^\d\d:\d\d:\d\d\.\d+\s+(?:3DEnabled|VMSVGA3dEnabled|VMSVGAEnabled|VMSVGAPciId|VRamSize|GraphicsController)\s/,
    /Display::i_handleDisplayResize:/,
  ];
  const lines = fs.readFileSync(logPath, 'utf8').split(/\r?\n/);
  const selected = lines.filter((line) => patterns.some((pattern) => pattern.test(line))).slice(0, 40);
  fs.writeFileSync(
    path.join(config.artifactsDir, `${base}-VBox-excerpt.log`),
    `${header}${selected.join('\n')}${selected.length ? '\n' : ''}`,
  );
}

function artifactBase(controller, firmware) {
  return [config.artifactPrefix, firmware === 'uefi' ? 'uefi' : '', controller].filter(Boolean).join('-');
}

async function runCombination(controller, firmware) {
  const { artifactsDir, vramMb, accelerate3d, timeoutMs } = config;
  const expected = EXPECTED_RESOLUTION[controller];
  const base = artifactBase(controller, firmware);
  const lockPngPath = path.join(artifactsDir, `${base}-lock.png`);
  const desktopPngPath = path.join(artifactsDir, `${base}-desktop.png`);
  const serialArtifactPath = path.join(artifactsDir, `${base}-serial.log`);
  const selectedFirmware = firmware === 'uefi' ? 'efi64' : 'bios';
  const vmName = `RustyOS-Check-${controller}-${firmware}-${Date.now()}-${process.pid}-${vmCounter++}`;
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-vbox-'));
  const baseFolder = path.join(tempDir, 'vm');
  const serialPath = path.join(tempDir, `${base}-serial.log`);
  const lockTempPath = path.join(tempDir, 'lock.png');
  const desktopTempPath = path.join(tempDir, 'desktop.png');
  fs.mkdirSync(baseFolder, { recursive: true });
  let registered = false;
  let result = null;
  let runError = null;
  let cleanupFailed = false;
  let start = 0;

  try {
    runVBox([
      'createvm', '--name', vmName, '--ostype', 'Other_64',
      '--basefolder', baseFolder, '--register',
    ]);
    registered = true;
    runVBox([
      'modifyvm', vmName,
      '--memory', '1024',
      '--cpus', '2',
      '--vram', String(vramMb),
      '--graphicscontroller', controller,
      '--accelerate-3d', accelerate3d,
      '--firmware', selectedFirmware,
      '--nic1', 'none',
      '--mouse', 'ps2',
      '--keyboard', 'ps2',
      '--audio-enabled', 'off',
      '--boot1', 'dvd',
      '--boot2', 'none',
      '--boot3', 'none',
      '--boot4', 'none',
      '--uart1', '0x3F8', '4',
      '--uart-mode1', 'file', serialPath,
    ]);
    runVBox([
      'storagectl', vmName, '--name', 'SATA', '--add', 'sata',
      '--controller', 'IntelAhci', '--portcount', '1', '--bootable', 'on',
    ]);
    runVBox([
      'storageattach', vmName, '--storagectl', 'SATA', '--port', '0', '--device', '0',
      '--type', 'dvddrive', '--medium', iso,
    ]);
    console.log(`=== ${controller} (${firmware}, VRAM ${vramMb} MB, 3D ${accelerate3d}) ===`);
    start = Date.now();
    runVBox(['startvm', vmName, '--type', 'headless'], 60000);

    let log = await waitForSerial(
      serialPath,
      (text) => text.includes('RUSTYOS_DESKTOP_READY'),
      timeoutMs,
      'RUSTYOS_DESKTOP_READY',
      vmName,
    );
    const readyWallMs = Date.now() - start;
    const requiredMarkers = [
      'RUSTYOS_INIT_START',
      'gpu modules: loaded',
      `splash framebuffer: ${expected.width}x${expected.height}`,
      'RUSTYOS_LOCK_SCREEN shown=true',
      'RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip',
      'RUSTYOS_INPUT_READY devices=2',
      `RUSTYOS_DESKTOP_READY width=${expected.width} height=${expected.height}`,
    ];
    for (const marker of requiredMarkers) {
      if (!log.includes(marker)) {
        fail(`${base}: serial log does not contain ${JSON.stringify(marker)}\n--- serial tail ---\n${log.slice(-1600)}`);
      }
    }
    if (!/RUSTYOS_BROKER_FRAME frames=1 checksum=[0-9a-f]+ sync=page-flip/.test(log)) {
      fail(`${base}: frame 1 was not presented with a DRM page flip\n--- serial tail ---\n${log.slice(-1600)}`);
    }
    if (!/RUSTYOS_INPUT_DEVICE .*kind=keyboard/.test(log)) {
      fail(`${base}: no keyboard input device found`);
    }
    if (!/RUSTYOS_INPUT_DEVICE .*kind=mouse/.test(log)) {
      fail(`${base}: no mouse input device found`);
    }
    const uptimeMatch = log.match(/RUSTYOS_DESKTOP_READY width=\d+ height=\d+ uptime_ms=(\d+)/);
    const guestUptimeMs = uptimeMatch ? Number(uptimeMatch[1]) : null;

    await sleep(600);
    const lockImage = takeScreenshot(vmName, lockTempPath);
    checkDimensions(lockImage, expected, `${base} lock-screen screenshot`);
    const lockMetrics = checkNonBlack(lockImage, `${base} lock screen`);

    runVBox(['controlvm', vmName, 'keyboardputstring', 'rusty']);
    await sleep(150);
    runVBox(['controlvm', vmName, 'keyboardputscancode', '1c', '9c']);
    log = await waitForSerial(
      serialPath,
      (text) => text.includes('RUSTYOS_LOCK_UNLOCKED'),
      Math.min(30000, timeoutMs),
      'RUSTYOS_LOCK_UNLOCKED',
      vmName,
    );
    await sleep(1500);
    const desktopImage = takeScreenshot(vmName, desktopTempPath);
    checkDimensions(desktopImage, expected, `${base} desktop screenshot`);
    if (lockImage.rgb.equals(desktopImage.rgb)) {
      fail(`${base}: desktop screenshot is identical to the lock screen`);
    }
    const desktopMetrics = checkNonBlack(desktopImage, `${base} desktop`);

    await powerOffVm(vmName);
    const finalLog = cleanText(readSerialFile(serialPath));
    if (finalLog.includes('Kernel panic')) fail(`${base}: kernel panic detected in serial log`);
    fs.copyFileSync(lockTempPath, lockPngPath);
    fs.copyFileSync(desktopTempPath, desktopPngPath);
    fs.writeFileSync(serialArtifactPath, finalLog);
    writeVBoxExcerpt(vmName, base, controller, firmware, path.join(baseFolder, vmName));

    result = {
      controller, firmware, width: expected.width, height: expected.height,
      guestUptimeMs, readyWallMs, lockMetrics, desktopMetrics,
      lockPngPath, desktopPngPath, serialArtifactPath,
    };
  } catch (error) {
    const serial = cleanText(readSerialFile(serialPath));
    if (serial) {
      try {
        fs.mkdirSync(artifactsDir, { recursive: true });
        fs.writeFileSync(path.join(artifactsDir, `${base}-failed.log`), serial);
      } catch {}
      console.error(`--- serial tail (${controller}/${firmware}) ---\n${serial.slice(-1600)}`);
    }
    runError = error;
  } finally {
    const deleted = registered ? await deleteVm(vmName) : true;
    let removed = true;
    if (deleted) {
      removed = await removeDir(tempDir);
      if (!removed) console.error(`WARN: keeping temporary folder for manual cleanup: ${tempDir}`);
    } else {
      console.error(`WARN: keeping temporary folder for manual cleanup: ${tempDir}`);
    }
    if (!deleted || !removed) cleanupFailed = true;
  }
  if (runError) throw runError;
  if (cleanupFailed) fail(`${base}: could not remove the temporary VirtualBox VM or folder`);
  const guestText = result.guestUptimeMs === null ? 'unknown' : `${result.guestUptimeMs} ms`;
  console.log(`PASS: ${controller} ${firmware} ${result.width}x${result.height}, guest desktop-ready ${guestText}, wall ${result.readyWallMs} ms`);
  console.log(`  lock screenshot: ${(result.lockMetrics.ratio * 100).toFixed(1)}% non-black, ${result.lockMetrics.colors} colors`);
  console.log(`  desktop screenshot: ${(result.desktopMetrics.ratio * 100).toFixed(1)}% non-black, ${result.desktopMetrics.colors} colors`);
  console.log(`  artifacts: ${displayPath(result.lockPngPath)}, ${displayPath(result.desktopPngPath)}, ${displayPath(result.serialArtifactPath)}`);
  return result;
}

async function main() {
  if (!fs.existsSync(iso)) fail(`ISO not found at ${iso}; run: bash image/build-iso.sh`);
  config = readConfig();
  const { artifactsDir, vramMb, accelerate3d, firmwareList, controllerList } = config;
  if (vramMb < 4 || vramMb > 256) fail(`VBOX_VRAM_MB must be between 4 and 256, got ${vramMb}`);
  vboxBin = findVBoxManage();
  const versionResult = runVBoxResult(['--version'], 15000);
  if (versionResult.error || versionResult.status !== 0) {
    const detail = versionResult.error ? versionResult.error.message : `${versionResult.stderr}\n${versionResult.stdout}`.trim();
    fail(`cannot run VBoxManage (${vboxBin}): ${detail}`);
  }
  vboxVersion = versionResult.stdout.trim();
  console.log(`VirtualBox ${vboxVersion}: ${iso}`);
  console.log(`matrix: firmware=${firmwareList.join(',')} controllers=${controllerList.join(',')} VRAM=${vramMb} MB 3D=${accelerate3d}`);
  fs.mkdirSync(artifactsDir, { recursive: true });
  const results = [];
  for (const firmware of firmwareList) {
    for (const controller of controllerList) {
      results.push(await runCombination(controller, firmware));
    }
  }
  console.log(`PASS: VirtualBox display checks (${results.length}/${results.length} combinations)`);
}

main().catch((error) => {
  if (!process.exitCode) process.exitCode = 1;
  if (error && error.message && !`${error.message}`.startsWith('FAIL:')) {
    console.error(`FAIL: ${error.message}`);
  }
});
