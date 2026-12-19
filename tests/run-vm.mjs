#!/usr/bin/env node
// RustyOS interactive VM launcher.
//
// Starts test.iso in a QEMU window with UEFI firmware, virtio-gpu,
// virtio-keyboard, and virtio-tablet. By default it attaches a temporary copy
// of rustyos-data.img so the VM has a persistent home for that run and the
// seed image in the repository is never changed. Use --no-disk for a RAM-only
// home, or --data-out <path> to keep a data disk across runs.
//
// Environment overrides:
//   QEMU_BIN    QEMU binary (default: auto-detect qemu-system-x86_64)
//   QEMU_L      QEMU firmware search dir (adds -L <dir>)
//   QEMU_ACCEL  accelerator, for example "kvm" or "tcg,thread=multi"
//   OVMF_CODE   UEFI firmware code image (auto-detected when omitted)
//   OVMF_VARS   optional UEFI variable store template (copied to temp)
//
// Requires Node.js 18+ (no npm packages). Run `bash image/build-iso.sh` first.
//
// Examples:
//   node tests/run-vm.mjs
//   node tests/run-vm.mjs --no-disk
//   node tests/run-vm.mjs --data-out /tmp/rustyos-data.img
//   node tests/run-vm.mjs --serial
//   node tests/run-vm.mjs --check
//   node tests/run-vm.mjs --print

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { tcgCpuArgs } from './qemu-args.mjs';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function usage() {
  console.log(`RustyOS interactive VM launcher

Usage:
  node tests/run-vm.mjs [options]

Options:
  --iso <path>       ISO to boot (default: test.iso)
  --data-out <path>  Use this data disk. If it does not exist, copy the seed
                     rustyos-data.img to it. The file is kept after exit.
  --no-disk          Do not attach a data disk (RAM-only /home)
  --serial           Show the guest serial console in this terminal
  --display <name>   QEMU display backend (default: QEMU graphical window)
  --check            Resolve QEMU, firmware, ISO, and data disk, then exit
  --print            Print the QEMU command line, then exit
  -h, --help         Show this help

Environment:
  QEMU_BIN, QEMU_L, QEMU_ACCEL, OVMF_CODE, OVMF_VARS

Inside the VM, use the RustyOS menu to Shut Down or Restart. Close the QEMU
window to stop the VM at any time.`);
}

function parseArgs(argv) {
  const opts = {
    iso: path.join(repo, 'test.iso'),
    dataOut: '',
    noDisk: false,
    serial: false,
    display: '',
    check: false,
    print: false,
    help: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`${arg} needs a value`);
      return argv[++i];
    };
    switch (arg) {
      case '--iso':
        opts.iso = path.resolve(next());
        break;
      case '--data-out':
        opts.dataOut = path.resolve(next());
        break;
      case '--no-disk':
        opts.noDisk = true;
        break;
      case '--serial':
        opts.serial = true;
        break;
      case '--display':
        opts.display = next();
        break;
      case '--check':
        opts.check = true;
        break;
      case '--print':
        opts.print = true;
        break;
      case '-h':
      case '--help':
        opts.help = true;
        break;
      default:
        throw new Error(`unknown option: ${arg}`);
    }
  }
  if (opts.noDisk && opts.dataOut) {
    throw new Error('--no-disk cannot be combined with --data-out');
  }
  return opts;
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

function findQemu() {
  const candidates = [
    process.env.QEMU_BIN,
    'C:/tmp/rustyos-qemu/qemu-system-x86_64.exe',
    'C:/Program Files/qemu/qemu-system-x86_64.exe',
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  const onPath = findOnPath(
    process.platform === 'win32'
      ? ['qemu-system-x86_64.exe', 'qemu-system-x86_64']
      : ['qemu-system-x86_64'],
  );
  if (onPath) return onPath;
  throw new Error(
    'QEMU not found. Install QEMU or set QEMU_BIN to qemu-system-x86_64.',
  );
}

function findQemuL(qemuBin) {
  if (process.env.QEMU_L) return process.env.QEMU_L;
  const dir = path.dirname(qemuBin);
  for (const candidate of [path.join(dir, 'share'), path.join(dir, '..', 'share')]) {
    if (fs.existsSync(path.join(candidate, 'edk2-x86_64-code.fd'))) {
      return path.resolve(candidate);
    }
  }
  return '';
}

function findOvmfCode(qemuL) {
  const candidates = [
    process.env.OVMF_CODE,
    qemuL ? path.join(qemuL, 'edk2-x86_64-code.fd') : '',
    qemuL ? path.join(qemuL, 'OVMF', 'OVMF_CODE_4M.fd') : '',
    '/usr/share/OVMF/OVMF_CODE_4M.fd',
    '/usr/share/OVMF/OVMF_CODE.fd',
    '/usr/share/edk2/x64/OVMF_CODE.4m.fd',
    '/usr/share/edk2-ovmf/x64/OVMF_CODE.fd',
    'C:/Program Files/qemu/share/edk2-x86_64-code.fd',
    'C:/Program Files/qemu/share/OVMF/OVMF_CODE_4M.fd',
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error(
    `UEFI firmware code image not found. Set OVMF_CODE. Tried: ${candidates.join(', ')}`,
  );
}

function buildArgs({ qemuL, ovmfCode, varsFile, iso, dataImage, serial, display }) {
  const accel = (process.env.QEMU_ACCEL || '').trim();
  const args = [
    '-machine', 'q35', ...tcgCpuArgs(accel), '-m', '1024', '-smp', '2', '-nic', 'none', '-vga', 'none',
    '-name', 'RustyOS',
    '-drive', `if=pflash,format=raw,readonly=on,unit=0,file=${ovmfCode}`,
    '-device', 'virtio-gpu-pci',
    '-device', 'virtio-keyboard-pci',
    '-device', 'virtio-tablet-pci',
  ];
  if (display) args.push('-display', display);
  args.push('-serial', serial ? 'stdio' : 'none');
  if (dataImage) args.push('-drive', `if=virtio,format=raw,file=${dataImage}`);
  args.push('-cdrom', iso);
  if (varsFile) args.push('-drive', `if=pflash,format=raw,unit=1,file=${varsFile}`);
  if (qemuL) args.unshift('-L', qemuL);
  if (accel) args.unshift('-accel', accel);
  return args;
}

function main() {
  let opts;
  try {
    opts = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`error: ${error.message}`);
    process.exitCode = 2;
    return;
  }
  if (opts.help) {
    usage();
    return;
  }
  if (!fs.existsSync(opts.iso)) {
    console.error(`error: ISO not found at ${opts.iso}; run: bash image/build-iso.sh`);
    process.exitCode = 1;
    return;
  }
  const seed = path.join(repo, 'rustyos-data.img');
  let qemuBin;
  let qemuL;
  let ovmfCode;
  try {
    qemuBin = findQemu();
    qemuL = findQemuL(qemuBin);
    ovmfCode = findOvmfCode(qemuL);
    if (process.env.OVMF_VARS && !fs.existsSync(process.env.OVMF_VARS)) {
      throw new Error(`OVMF_VARS not found: ${process.env.OVMF_VARS}`);
    }
    if (opts.check) {
      console.log(`qemu: ${qemuBin}`);
      console.log(`firmware: ${ovmfCode}`);
      console.log(`iso: ${opts.iso}`);
      if (opts.noDisk) {
        console.log('data: (RAM-only, no disk)');
      } else if (opts.dataOut) {
        const state = fs.existsSync(opts.dataOut) ? '' : ' (will be copied from rustyos-data.img)';
        console.log(`data: ${opts.dataOut}${state}`);
      } else {
        console.log(`data: ${seed} (temporary copy per run)`);
      }
      if (process.env.OVMF_VARS) console.log(`vars: ${process.env.OVMF_VARS}`);
      return;
    }
    if (!opts.noDisk && !opts.dataOut && !fs.existsSync(seed)) {
      throw new Error(`data image not found at ${seed}; run: bash image/build-iso.sh`);
    }
  } catch (error) {
    console.error(`error: ${error.message}`);
    process.exitCode = 1;
    return;
  }

  let tempDir = '';
  let keepTemp = false;
  const ensureTempDir = () => {
    if (!tempDir) tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-vm-'));
    return tempDir;
  };
  const cleanup = () => {
    if (tempDir && !keepTemp) {
      try { fs.rmSync(tempDir, { recursive: true, force: true }); } catch {}
      tempDir = '';
    }
  };
  process.once('exit', cleanup);

  try {
    let dataImage = '';
    if (!opts.noDisk) {
      if (opts.dataOut) {
        if (!fs.existsSync(opts.dataOut)) {
          if (!fs.existsSync(seed)) {
            throw new Error(`data image not found at ${seed}; run: bash image/build-iso.sh`);
          }
          fs.copyFileSync(seed, opts.dataOut);
        }
        dataImage = opts.dataOut;
      } else {
        if (!fs.existsSync(seed)) {
          throw new Error(`data image not found at ${seed}; run: bash image/build-iso.sh`);
        }
        dataImage = path.join(ensureTempDir(), 'rustyos-data.img');
        fs.copyFileSync(seed, dataImage);
      }
    }

    let varsFile = process.env.OVMF_VARS || '';
    if (varsFile) {
      const copy = path.join(ensureTempDir(), 'vars.fd');
      fs.copyFileSync(varsFile, copy);
      varsFile = copy;
    }

    const args = buildArgs({
      qemuL,
      ovmfCode,
      varsFile,
      iso: opts.iso,
      dataImage,
      serial: opts.serial,
      display: opts.display,
    });

    if (opts.print) {
      console.log([qemuBin, ...args].map((part) => (/\s/.test(part) ? JSON.stringify(part) : part)).join(' '));
      if (tempDir) {
        // Keep the temporary disk and firmware variables for the printed
        // command so the user can run it as shown.
        keepTemp = true;
        console.log(`# Temporary files kept for this command: ${tempDir}`);
      }
      return;
    }

    console.log('Starting RustyOS in QEMU...');
    console.log(`  ISO:  ${opts.iso}`);
    console.log(`  Data: ${dataImage || '(RAM-only, no disk)'}`);
    if (!opts.dataOut && dataImage) {
      console.log('  This data disk is temporary and is deleted when QEMU exits.');
      console.log('  Use --data-out <path> to keep files across VM runs.');
    }
    console.log('Use the RustyOS menu to Shut Down or Restart. Close the QEMU window to stop.');
    const child = spawn(qemuBin, args, { stdio: 'inherit' });
    let stopping = false;
    const stop = () => {
      if (stopping) return;
      stopping = true;
      try { child.kill(); } catch {}
    };
    process.once('SIGINT', stop);
    process.once('SIGTERM', stop);
    child.on('error', (error) => {
      cleanup();
      console.error(`error: could not start QEMU (${qemuBin}): ${error.message}`);
      process.exitCode = 1;
    });
    child.on('exit', (code, signal) => {
      cleanup();
      if (signal) console.log(`QEMU stopped by signal ${signal}.`);
      else console.log(`QEMU exited with code ${code}.`);
      if (code && code !== 0) process.exitCode = code;
    });
  } catch (error) {
    cleanup();
    console.error(`error: ${error.message}`);
    process.exitCode = 1;
  }
}

main();
