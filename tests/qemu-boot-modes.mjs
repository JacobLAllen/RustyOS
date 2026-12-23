#!/usr/bin/env node
// RustyOS QEMU boot-mode coverage.
//
// Builds temporary ISOs with different kernel command lines from the current
// init binary and cached pinned inputs, then boots each in QEMU:
//
//   1. self-test: DRM + MBR-partitioned persistent disk, 13/13 checks, sandbox probes
//   2. fallback:  fbdev + RAM home (rustyos.persistence=off), 13/13 checks, sandbox
//   3. reset:     same data disk with rustyos.reset=1, backs up then removes files
//   4. restore:   same data disk with rustyos.test=restore, restores the backup
//                 through /bin/rustyos-restore under the session sandbox
//   5. ext4 install: blank MBR target formatted with ext4, fsck, 13/13 checks
//   6. ext4 reboot: same ext4 disk, fsck + persistence + 13/13 checks
//   7. ext4 reset: same ext4 disk backs up a 0600 private fixture and mirrors it
//                 to an ext4 off-disk disk, then resets
//   8. ext4 restore: uid 1000 restore of that ext4 backup reads the 0600 file
//   9. ext4 off-disk restore: uid 1000 --offdisk restore reads the 0600 file
//  10. recovery shell: root shell on ext4 /home
//  11. crash:     session exits after handoff; PID 1 falls back to shell self-test
//  12. timeout:   session never signals handoff; PID 1 times out and falls back
//  13. broker disconnect: broker exits after frame 1; session exits code 12
//  14. broker present failure: broker rejects every frame; session exits code 12
//  15. broker present failure after frame 1: pointer input triggers a rejected
//      second present; session exits code 12
//  16. broker clock present failure after frame 1: no input; the minute tick
//      triggers a rejected second present; session exits code 12
//  17. splash:    rustyos.splash_ms=2500 holds the splash for at least 2500 ms
//  18. legacy:    DRM + legacy FAT16 superfloppy mounted as /dev/vda, 13/13 checks
//  19. off-disk install+reset: blank /dev/vdb formatted ext4, backup mirrored
//  20. off-disk boot restore: fresh home disk restored from /mnt/backup backup
//  21. desktop=off: compatibility shell over serial, runs a command, exits
//
// Also checks the display broker (uid 1001, Landlock+seccomp, page-flip) and
// per-app Landlock helpers for Files/Notes/Settings/Reminders/Calculator/Gallery.
//
// Environment overrides:
//   QEMU_BIN            QEMU binary (default: qemu-system-x86_64)
//   QEMU_L              QEMU firmware search dir (adds -L <dir>)
//   QEMU_ACCEL          accelerator, for example "kvm" or "tcg,thread=multi"
//   OVMF_CODE           UEFI firmware code image (auto-detected when omitted)
//   OVMF_VARS           optional UEFI variable store template (copied to temp)
//   TIMEOUT_MS          per-boot timeout (default: 180000)
//   IMAGE_BUILDER_BIN   image builder binary (default: target/release/...)
//   INIT_BIN            static musl init binary (default: target/.../rustyos-init)
//
// Requires Node.js 18+ (no npm packages). Run `bash image/build-iso.sh` first
// so the static init binary and cached assets exist.

import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { tcgCpuArgs } from './qemu-args.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const qemuBin = process.env.QEMU_BIN || 'qemu-system-x86_64';
const qemuL = process.env.QEMU_L || '';
const qemuAccel = (process.env.QEMU_ACCEL || '').trim();
const timeoutMs = Number(process.env.TIMEOUT_MS || 180000);
const artifactsDir = path.join(repo, 'artifacts');
const baseCmdline = 'console=ttyS0 quiet loglevel=3 rdinit=/init';
const sandboxLine = /RUSTYOS_SANDBOX applied=landlock\+seccomp landlock_abi=\d+ no_new_privs=1 seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked/;
const afterFirstMode = 'RUSTYOS_BROKER_TEST_MODE mode=present-fail-after-first';
const afterFirstFrame1 = 'RUSTYOS_BROKER_FRAME frames=1';
const afterFirstFailInject = 'RUSTYOS_BROKER_FAIL_INJECT mode=present-fail-after-first frames=1';
const afterFirstBrokerExit = 'RUSTYOS_BROKER_EXIT frames=1';
const inputPresentWarningPrefix = 'WARN: present failed';
const clockPresentWarningPrefix = 'WARN: clock present failed';
const inputPresentFailure = `${inputPresentWarningPrefix}: broker rejected frame: ERR simulated-present-failure`;
const clockPresentFailure = `${clockPresentWarningPrefix}: broker rejected frame: ERR simulated-present-failure`;
const clockFailureOrder = new RegExp(`RUSTYOS_DESKTOP_READY[^\\n]*uptime_ms=(\\d+)[\\s\\S]*?${afterFirstFailInject}[\\s\\S]*?${clockPresentFailure}[\\s\\S]*?${afterFirstBrokerExit} uptime_ms=(\\d+)`);
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function fail(message) {
  console.error(`FAIL: ${message}`);
  process.exitCode = 1;
  throw new Error(message);
}

function existingBinary(preferred, fallback) {
  for (const candidate of [preferred, fallback].filter(Boolean)) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return preferred;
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

async function main() {
  const initBin = existingBinary(
    process.env.INIT_BIN ||
      path.join(repo, 'target/x86_64-unknown-linux-musl/release/rustyos-init'),
    path.join(repo, 'target/x86_64-unknown-linux-musl/release/rustyos-init.exe'),
  );
  if (!fs.existsSync(initBin)) {
    fail(`static init binary not found at ${initBin}; run: bash image/build-iso.sh`);
  }
  const builder = existingBinary(
    process.env.IMAGE_BUILDER_BIN || path.join(repo, 'target/release/rustyos-image-builder'),
    path.join(repo, 'target/release/rustyos-image-builder.exe'),
  );
  if (!fs.existsSync(builder)) {
    fail(
      `image builder not found at ${builder}; run: cargo build --release --locked -p rustyos-image-builder`,
    );
  }
  const dataSource = path.join(repo, 'rustyos-data.img');
  if (!fs.existsSync(dataSource)) {
    fail(`data image not found at ${dataSource}; run: bash image/build-iso.sh`);
  }
  const ext4Target = path.join(os.tmpdir(), `rustyos-ext4-target-${process.pid}-${Date.now()}.img`);
  try {
    execFileSync(
      builder,
      ['data', '--layout', 'ext4', '--size-mib', '64', '--out', ext4Target],
      { cwd: repo, encoding: 'utf8', timeout: 60000, stdio: ['ignore', 'pipe', 'pipe'] },
    );
  } catch (error) {
    fail(`could not build ext4 install target: ${error.stderr || error.message}`);
  }
  const ovmfCode = findOvmfCode();
  fs.mkdirSync(artifactsDir, { recursive: true });
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'rustyos-modes-'));

  // Derive a legacy superfloppy from the MBR seed: copy partition 1 to LBA 0
  // and clear BPB hidden sectors. Init must fall back from /dev/vda1 to /dev/vda.
  const writeLegacySuperfloppy = (source, dest) => {
    const bytes = fs.readFileSync(source);
    const entry = 446;
    const startLba = bytes.readUInt32LE(entry + 8);
    const sectors = bytes.readUInt32LE(entry + 12);
    if (startLba !== 2048 || sectors < 4096) {
      fail(`unexpected MBR layout in ${source}: start=${startLba} sectors=${sectors}`);
    }
    const offset = startLba * 512;
    const image = Buffer.from(bytes.subarray(offset, offset + sectors * 512));
    image.writeUInt32LE(0, 28); // FAT16 BPB hidden sectors = 0
    fs.writeFileSync(dest, image);
  };

  const buildIso = (name, cmdline) => {
    const iso = path.join(tempDir, `${name}.iso`);
    const workDir = path.join(tempDir, `${name}-work`);
    try {
      execFileSync(
        builder,
        [
          'iso',
          '--init-bin', initBin,
          '--out', iso,
          '--work-dir', workDir,
          '--cache-dir', path.join(repo, 'build/cache'),
          '--no-download',
          '--cmdline', cmdline,
        ],
        { cwd: repo, encoding: 'utf8', timeout: 120000, stdio: ['ignore', 'pipe', 'pipe'] },
      );
    } catch (error) {
      const detail = `${error.stdout || ''}${error.stderr || ''}`.trim();
      fail(`could not build ${name} ISO: ${detail || error.message}`);
    }
    return iso;
  };

  const runBoot = async ({
    name,
    iso,
    dataImage,
    attachDisk = true,
    interactive = false,
    checks = [],
    artifact,
    shellCommands = null,
    extraDrives = [],
    pointerMoveAfterMarker = null,
  }) => {
    const serialPort = await getFreePort();
    const qmpPort = pointerMoveAfterMarker ? await getFreePort() : 0;
    const args = [
      '-machine', 'q35', ...tcgCpuArgs(qemuAccel), '-m', '1024', '-smp', '2', '-nic', 'none', '-vga', 'none',
      '-display', 'none', '-no-reboot',
      '-serial', `tcp:127.0.0.1:${serialPort},server=on,wait=off`,
      '-drive', `if=pflash,format=raw,readonly=on,unit=0,file=${ovmfCode}`,
      '-device', 'virtio-gpu-pci', '-device', 'virtio-keyboard-pci', '-device', 'virtio-tablet-pci',
      '-cdrom', iso,
    ];
    if (qmpPort) args.push('-qmp', `tcp:127.0.0.1:${qmpPort},server=on,wait=off`);
    if (attachDisk) args.push('-drive', `if=virtio,format=raw,file=${dataImage}`);
    for (const extra of extraDrives) args.push('-drive', `if=virtio,format=raw,file=${extra}`);
    if (qemuL) args.unshift('-L', qemuL);
    if (qemuAccel) args.unshift('-accel', qemuAccel);
    if (process.env.OVMF_VARS) {
      if (!fs.existsSync(process.env.OVMF_VARS)) fail(`OVMF_VARS not found: ${process.env.OVMF_VARS}`);
      const varsCopy = path.join(tempDir, `vars-${name}-${serialPort}.fd`);
      fs.copyFileSync(process.env.OVMF_VARS, varsCopy);
      args.push('-drive', `if=pflash,format=raw,unit=1,file=${varsCopy}`);
    }

    const child = spawn(qemuBin, args, { cwd: tempDir, stdio: ['ignore', 'ignore', 'pipe'] });
    let qemuStderr = '';
    let exited = null;
    let spawnError = null;
    child.on('error', (error) => { spawnError = error; });
    child.on('exit', (code, signal) => { exited = { code, signal }; });
    child.stderr.on('data', (chunk) => { qemuStderr += chunk.toString(); });

    let serialText = '';
    let serialSocket;
    let qmpSocket;
    try {
      serialSocket = await connectTcp(serialPort);
    } catch (error) {
      child.kill();
      const detail = spawnError ? spawnError.message : error.message;
      fail(`${name}: serial port did not open: ${detail}\n${qemuStderr.slice(0, 800)}`);
    }
    serialSocket.on('data', (chunk) => { serialText += chunk.toString('latin1'); });

    const waitFor = async (predicate, timeout, label) => {
      const deadline = Date.now() + timeout;
      while (!predicate()) {
        if (spawnError) fail(`${name}: cannot start QEMU (${qemuBin}): ${spawnError.message}`);
        if (exited) fail(`${name}: QEMU exited early (code ${exited.code}, signal ${exited.signal}) while waiting for ${label}`);
        if (Date.now() > deadline) fail(`${name}: timeout waiting for ${label}`);
        await sleep(25);
      }
    };
    const waitMarker = async (marker, timeout = timeoutMs) => {
      await waitFor(() => {
        if (serialText.includes('Kernel panic')) fail(`${name}: kernel panic detected while waiting for ${marker}`);
        return serialText.includes(marker);
      }, timeout, marker);
    };
    const sendPointerMove = async () => {
      qmpSocket = await connectTcp(qmpPort);
      let buffer = '';
      let nextId = 1;
      const pending = new Map();
      qmpSocket.on('data', (chunk) => {
        buffer += chunk.toString();
        let index;
        while ((index = buffer.indexOf('\n')) >= 0) {
          const line = buffer.slice(0, index).trim();
          buffer = buffer.slice(index + 1);
          if (!line) continue;
          const message = JSON.parse(line);
          const waiter = message.id && pending.get(message.id);
          if (!waiter) continue;
          pending.delete(message.id);
          if (message.error) waiter.reject(new Error(JSON.stringify(message.error)));
          else waiter.resolve(message.return);
        }
      });
      const command = (execute, args = {}) =>
        new Promise((resolve, reject) => {
          const id = String(nextId++);
          pending.set(id, { resolve, reject });
          qmpSocket.write(`${JSON.stringify({ execute, arguments: args, id })}\n`);
          setTimeout(() => {
            if (pending.delete(id)) reject(new Error(`QMP timeout: ${execute}`));
          }, 15000);
        });
      await sleep(250);
      await command('qmp_capabilities');
      await command('input-send-event', {
        events: [
          { type: 'abs', data: { axis: 'x', value: 8000 } },
          { type: 'abs', data: { axis: 'y', value: 6000 } },
        ],
      });
    };

    try {
      if (interactive) {
        await waitMarker('RUSTYOS_SHELL_STARTED');
        await waitFor(
          () => cleanText(serialText).includes('/ #'),
          15000,
          'compatibility shell prompt',
        );
        if (shellCommands) {
          for (const step of shellCommands) {
            serialSocket.write(step.send);
            // The echoed command contains the marker once; wait for the
            // command output to print it a second time before checking.
            await waitFor(
              () => {
                if (serialText.includes('Kernel panic')) {
                  fail(`${name}: kernel panic detected while waiting for ${step.wait}`);
                }
                return serialText.split(step.wait).length - 1 >= 2;
              },
              30000,
              `${step.wait} output`,
            );
          }
        } else {
          serialSocket.write('echo RUSTYOS_OFF_$((6*7)); busybox uname -r\n');
          await waitMarker('RUSTYOS_OFF_42', 30000);
          await waitMarker('7.3.9-0-virt', 30000);
        }
        await sleep(300);
        serialSocket.write('exit\n');
        await waitMarker('RUSTYOS_SHELL_EXITED', 30000);
      } else {
        if (pointerMoveAfterMarker) {
          await waitMarker(pointerMoveAfterMarker);
          await sendPointerMove();
        }
        for (const marker of checks.map((check) => check.marker).filter(Boolean)) {
          await waitMarker(marker);
        }
      }

      const exitDeadline = Date.now() + 20000;
      while (Date.now() < exitDeadline && !exited) await sleep(50);
      if (!exited) {
        child.kill();
        fail(`${name}: QEMU did not exit after poweroff`);
      }
      if (exited.code !== 0) {
        fail(`${name}: QEMU exited with code ${exited.code}, signal ${exited.signal}`);
      }
      const log = cleanText(serialText);
      if (log.includes('Kernel panic')) fail(`${name}: kernel panic in serial log`);
      for (const check of checks) {
        if (check.marker && !log.includes(check.marker)) {
          fail(`${name}: missing marker ${check.marker}`);
        }
        for (const needle of check.contains || []) {
          if (!log.includes(needle)) fail(`${name}: serial log does not contain ${JSON.stringify(needle)}`);
        }
        for (const needle of check.notContains || []) {
          if (log.includes(needle)) fail(`${name}: serial log unexpectedly contains ${JSON.stringify(needle)}`);
        }
        if (check.regex && !check.regex.test(log)) {
          fail(`${name}: serial log does not match ${check.regex}`);
        }
        if (check.verify) check.verify(log);
      }
      fs.writeFileSync(path.join(artifactsDir, artifact), log);
      console.log(`PASS: ${name} (log: artifacts/${artifact})`);
    } catch (error) {
      const log = cleanText(serialText);
      const safeName = name.replace(/[^a-z0-9._-]+/gi, '-');
      fs.writeFileSync(path.join(artifactsDir, `${safeName}-failed.log`), log);
      if (qemuStderr.trim()) console.error(`--- ${name} qemu stderr ---\n${qemuStderr.slice(-800)}`);
      console.error(`--- ${name} serial tail ---\n${log.slice(-1800)}`);
      throw error;
    } finally {
      try { if (serialSocket) serialSocket.destroy(); } catch {}
      try { if (qmpSocket) qmpSocket.destroy(); } catch {}
      try { if (!exited) child.kill(); } catch {}
    }
  };

  try {
    const legacyData = path.join(tempDir, 'legacy-superfloppy.img');
    writeLegacySuperfloppy(dataSource, legacyData);
    const blankImage = (name) => {
      const image = path.join(tempDir, name);
      const fd = fs.openSync(image, 'w');
      fs.ftruncateSync(fd, 80 * 1024 * 1024);
      fs.closeSync(fd);
      return image;
    };
    const offdiskImage = blankImage('offdisk-blank.img');
    const offdiskData = path.join(tempDir, 'offdisk-home.img');
    const offdiskRestoreData = path.join(tempDir, 'offdisk-restore-home.img');
    const ext4BackupImage = blankImage('ext4-backup.img');
    const afterFirstFailureChecks = (failureWarning, otherWarningPrefix) => [
      { contains: ['cmdline parsed: desktop=true test=true restore_test=false crash_test=false timeout_test=false', 'RUSTYOS_SESSION_START user=rusty uid=1000', afterFirstMode, afterFirstFrame1, 'RUSTYOS_DESKTOP_READY', afterFirstFailInject, failureWarning, 'RUSTYOS_SESSION_EXIT code=Some(12)', 'RUSTYOS_NO_FRAMEBUFFER: continuing to shell', 'RUSTYOS_TEST_DONE uptime_ms='] },
      { regex: /RUSTYOS_FRAME_PRESENTED frames=1 render_ms=[0-9.]+ present_ms=[0-9.]+ checksum=[0-9a-f]+/ },
      { regex: sandboxLine },
      { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_BROKER_REAPED code=Some(0)', 'ok=true'] },
      { notContains: ['Kernel panic', 'WARN: initial desktop present failed', otherWarningPrefix, 'RUSTYOS_BROKER_FRAME frames=2', 'RUSTYOS_FRAME_PRESENTED frames=2', 'RUSTYOS_SELFTEST_FAILED', 'RUSTYOS_SANDBOX_FAILED'] },
    ];
    const modes = [
      {
        name: 'self-test (DRM/disk)',
        iso: buildIso('selftest', `${baseCmdline} rustyos.test=1`),
        artifact: 'qemu-selftest.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat', 'RUSTYOS_HOME_SCHEMA version=2 status=upgraded', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_TERMINAL_EXEC user=rusty mode=direct', 'RUSTYOS_APP_SANDBOX_SELFTEST ok=true', 'RUSTYOS_APP_SANDBOX_SELFTEST ok=true profiles=7', 'RUSTYOS_APP_SANDBOX app=notes landlock_abi=', 'RUSTYOS_APP_SANDBOX app=settings landlock_abi=', 'RUSTYOS_APP_SANDBOX app=files landlock_abi=', 'RUSTYOS_APP_SANDBOX app=calculator landlock_abi=', 'RUSTYOS_APP_SANDBOX app=gallery landlock_abi=', 'RUSTYOS_APP_SANDBOX app=reminders landlock_abi=', 'RUSTYOS_BROKER_SANDBOX applied=landlock+seccomp no_new_privs=1 seccomp_mode=2 landlock_probe=blocked seccomp_probe=blocked home_probe=blocked', 'RUSTYOS_SESSION_SPAWN user=rusty uid=1000', 'RUSTYOS_BROKER_SPAWN user=broker uid=1001 gid=1000', 'RUSTYOS_BROKER_ACCEPT kind=input uid=1000', 'RUSTYOS_BROKER_ACCEPT kind=display uid=1000', 'RUSTYOS_DISPLAY_CLIENT broker=connected backend=drm sync=page-flip', 'RUSTYOS_BROKER_REAPED code=Some(0)', 'RUSTYOS_SELFTEST_RESET ok=true', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { regex: /RUSTYOS_BROKER_FRAME frames=1 checksum=[0-9a-f]+ sync=page-flip uptime_ms=\d+/ },
          { marker: 'framebuffer ready: 1280x800', contains: ['backend=drm', 'sync=page-flip'] },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_INPUT_NONE'] },
        ],
      },
      {
        name: 'fallback self-test (fbdev/RAM)',
        iso: buildIso('fallback', `${baseCmdline} rustyos.test=1 rustyos.display=fbdev rustyos.persistence=off`),
        artifact: 'qemu-selftest-fallback.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'persistence=false display=fbdev', 'RUSTYOS_HOME mode=ram device=tmpfs fs=tmpfs', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_DISPLAY_CLIENT broker=connected backend=fbdev sync=fbdev', 'RUSTYOS_APP_SANDBOX_SELFTEST ok=true profiles=7', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'ok=true'] },
          { regex: sandboxLine },
          { marker: 'framebuffer ready: 1280x800', contains: ['backend=fbdev', 'sync=fbdev'] },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'backend=drm', 'mode=disk'] },
        ],
      },
      {
        name: 'reset self-test (disk)',
        iso: buildIso('reset', `${baseCmdline} rustyos.test=1 rustyos.reset=1`),
        artifact: 'qemu-selftest-reset.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'reset=true', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat', 'RUSTYOS_HOME_BACKUP path=/home/.rustyos-backups/reset-', 'RUSTYOS_HOME_RESET removed=', 'RUSTYOS_BACKUP_PRUNE root=/home/.rustyos-backups keep=3', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true'] },
          { regex: sandboxLine },
          { regex: /RUSTYOS_HOME_BACKUP path=(\/home\/\.rustyos-backups\/reset-\d+) files=[1-9]\d* bytes=[1-9]\d* uptime_ms=\d+[\s\S]*?RUSTYOS_HOME_RESET removed=[1-9]\d* backup=\1 path=\/home\/rusty uptime_ms=\d+/ },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff', 'ok=true'] },
          { notContains: ['Kernel panic'] },
        ],
      },
      {
        name: 'restore self-test (disk)',
        iso: buildIso('restore', `${baseCmdline} rustyos.test=restore`),
        artifact: 'qemu-selftest-restore.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=true', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat', 'RUSTYOS_SESSION_START user=rusty uid=1000 width=1280 height=800 test=true restore_test=true', 'RUSTYOS_RESTORE_SELFTEST_START', 'RUSTYOS_RESTORE_SELFTEST ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { regex: /RUSTYOS_RESTORE_SELFTEST_START[\s\S]*?reset-\d+(?:-\d+)? files=[1-9]\d* bytes=[1-9]\d* path=\/home\/\.rustyos-backups\/reset-\d+(?:-\d+)?[\s\S]*?RUSTYOS_HOME_RESTORE backup=(\/home\/\.rustyos-backups\/reset-\d+(?:-\d+)?) path=\/home\/rusty files=[1-9]\d* bytes=[1-9]\d* removed=\d+ uptime_ms=\d+[\s\S]*?RUSTYOS_RESTORE_SELFTEST ok=true/ },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_RESTORE_SELFTEST_FAILED', 'RUSTYOS_RESTORE_SELFTEST_ERROR'] },
        ],
      },
      {
        name: 'ext4 install self-test (disk)',
        iso: buildIso('ext4-install', `${baseCmdline} rustyos.install=1 rustyos.test=1`),
        dataImage: ext4Target,
        artifact: 'qemu-selftest-ext4-install.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'install=true', 'RUSTYOS_INSTALL device=/dev/vda partition=/dev/vda1 fs=ext4 status=ok', 'RUSTYOS_FSCK device=/dev/vda1 fs=ext4 status=ok', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_TERMINAL_EXEC user=rusty mode=direct', 'RUSTYOS_APP_SANDBOX_SELFTEST ok=true', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_INSTALL_FAILED', 'fs=vfat', 'fs=tmpfs'] },
        ],
      },
      {
        name: 'ext4 reboot fsck self-test (disk)',
        iso: buildIso('ext4-reboot', `${baseCmdline} rustyos.test=1`),
        dataImage: ext4Target,
        artifact: 'qemu-selftest-ext4-reboot.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'install=false', 'RUSTYOS_FSCK device=/dev/vda1 fs=ext4 status=ok', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_INSTALL device=', 'fs=vfat', 'fs=tmpfs', 'RUSTYOS_INSTALL_FAILED'] },
        ],
      },
      {
        name: 'ext4 reset backup (0600 private fixture, local + off-disk)',
        iso: buildIso('ext4-reset', `${baseCmdline} rustyos.test=1 rustyos.reset=1 rustyos.backup_install=1`),
        dataImage: ext4Target,
        extraDrives: [ext4BackupImage],
        artifact: 'qemu-selftest-ext4-reset.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'reset=true', 'backup_install=true', 'RUSTYOS_BACKUP_DISK device=/dev/vdb1 mount=/mnt/backup fs=ext4 status=mounted', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4', 'RUSTYOS_RESTORE_PRIVATE_SEED path=/home/rusty/.restore-private-selftest mode=0600 uid=1000', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: /RUSTYOS_HOME_BACKUP path=(\/home\/\.rustyos-backups\/reset-\d+) files=[1-9]\d* bytes=[1-9]\d* uptime_ms=\d+[\s\S]*?RUSTYOS_HOME_RESET removed=8 backup=\1 path=\/home\/rusty uptime_ms=\d+/ },
          { regex: /RUSTYOS_OFFDISK_BACKUP path=\/mnt\/backup\/rustyos-backups\/reset-\d+ files=[1-9]\d* bytes=[1-9]\d* uptime_ms=\d+/ },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_OFFDISK_BACKUP status=failed', 'RUSTYOS_INSTALL_FAILED'] },
        ],
      },
      {
        name: 'ext4 restore 0600 backup as uid 1000',
        iso: buildIso('ext4-restore-private', `${baseCmdline} rustyos.test=restore`),
        dataImage: ext4Target,
        artifact: 'qemu-selftest-ext4-restore.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=true', 'RUSTYOS_FSCK device=/dev/vda1 fs=ext4 status=ok', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4', 'RUSTYOS_SESSION_START user=rusty uid=1000 width=1280 height=800 test=true restore_test=true', 'RUSTYOS_RESTORE_SELFTEST_START mode=local', 'RUSTYOS_HOME_RESTORE backup=/home/.rustyos-backups/reset-', 'RUSTYOS_RESTORE_PRIVATE_SELFTEST path=/home/rusty/.restore-private-selftest mode=0600 uid=1000 content=ok', 'RUSTYOS_RESTORE_SELFTEST ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_RESTORE_SELFTEST_FAILED', 'RUSTYOS_RESTORE_SELFTEST_ERROR'] },
        ],
      },
      {
        name: 'ext4 off-disk 0600 backup restore as uid 1000',
        iso: buildIso('ext4-restore-offdisk-private', `${baseCmdline} rustyos.test=restore-offdisk`),
        dataImage: ext4Target,
        extraDrives: [ext4BackupImage],
        artifact: 'qemu-selftest-ext4-restore-offdisk.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=true', 'RUSTYOS_BACKUP_DISK device=/dev/vdb1 mount=/mnt/backup fs=ext4 status=mounted', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4', 'RUSTYOS_SESSION_START user=rusty uid=1000 width=1280 height=800 test=true restore_test=true', 'RUSTYOS_RESTORE_SELFTEST_START mode=offdisk', 'RUSTYOS_RESTORE_PRIVATE_SELFTEST path=/home/rusty/.restore-private-selftest mode=0600 uid=1000 content=ok', 'RUSTYOS_RESTORE_SELFTEST ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: /RUSTYOS_HOME_RESTORE backup=\/mnt\/backup\/rustyos-backups\/reset-\d+ path=\/home\/rusty files=[1-9]\d* bytes=[1-9]\d* removed=\d+ uptime_ms=\d+/ },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_RESTORE_SELFTEST_FAILED', 'RUSTYOS_RESTORE_SELFTEST_ERROR', 'RUSTYOS_HOME_RESTORE backup=/home/.rustyos-backups'] },
        ],
      },
      {
        name: 'recovery shell (ext4/rescue)',
        iso: buildIso('recovery', `${baseCmdline} rustyos.recovery=1 rustyos.poweroff_on_shell_exit=1`),
        dataImage: ext4Target,
        artifact: 'qemu-recovery.log',
        interactive: true,
        shellCommands: [
          { send: 'id -u; echo RUSTYOS_RECOVERY_UID_DONE\n', wait: 'RUSTYOS_RECOVERY_UID_DONE' },
          { send: "grep ' /home ' /proc/mounts; echo RUSTYOS_RECOVERY_MOUNT_DONE\n", wait: 'RUSTYOS_RECOVERY_MOUNT_DONE' },
          { send: 'test -f /home/.rustyos-auth && echo RUSTYOS_RECOVERY_AUTH_OK\n', wait: 'RUSTYOS_RECOVERY_AUTH_OK' },
        ],
        checks: [
          { contains: ['cmdline parsed: desktop=true test=false restore_test=false crash_test=false timeout_test=false', 'recovery=true', 'RUSTYOS_RECOVERY_READY mode=rescue', 'RUSTYOS_FSCK device=/dev/vda1 fs=ext4 status=ok', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=ext4', 'RUSTYOS_SHELL_STARTED', 'RUSTYOS_SHELL_EXITED'] },
          { regex: /\n0\n\s*RUSTYOS_RECOVERY_UID_DONE/ },
          { regex: /\/dev\/vda1 \/home ext4 rw/ },
          { marker: 'RUSTYOS_RECOVERY_AUTH_OK' },
          { notContains: ['Kernel panic', 'RUSTYOS_SESSION_START', 'RUSTYOS_SANDBOX', 'backend=drm'] },
        ],
      },
      {
        name: 'session crash recovery',
        iso: buildIso('crash', `${baseCmdline} rustyos.test=crash`),
        artifact: 'qemu-selftest-crash.log',
        attachDisk: false,
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=false crash_test=true timeout_test=false', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_SESSION_CRASH_TEST', 'RUSTYOS_SESSION_EXIT code=Some(1)', 'WARN: desktop session ended without a power action (code=Some(1)); starting compatibility shell', 'RUSTYOS_SHELL_OK', 'RUSTYOS_TEST_SHELL_EXIT code=0', 'RUSTYOS_TEST_DONE uptime_ms='] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['ok=true'] },
          { notContains: ['Kernel panic', 'RUSTYOS_SELFTEST_FAILED', 'RUSTYOS_SANDBOX_FAILED'] },
        ],
      },
      {
        name: 'session timeout recovery',
        iso: buildIso('timeout', `${baseCmdline} rustyos.test=timeout`),
        artifact: 'qemu-selftest-timeout.log',
        attachDisk: false,
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=false crash_test=false timeout_test=true', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_SESSION_TIMEOUT_TEST', 'WARN: timed out waiting for desktop session display handoff', 'RUSTYOS_SESSION_EXIT code=None', 'WARN: desktop session ended without a power action (code=None); starting compatibility shell', 'RUSTYOS_SHELL_OK', 'RUSTYOS_TEST_SHELL_EXIT code=0', 'RUSTYOS_TEST_DONE uptime_ms='] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['ok=true'] },
          { notContains: ['Kernel panic', 'RUSTYOS_SELFTEST_FAILED', 'RUSTYOS_SANDBOX_FAILED'] },
        ],
      },
      {
        name: 'broker disconnect exits session code 12',
        iso: buildIso('broker-disconnect', `${baseCmdline} rustyos.test=broker-disconnect`),
        artifact: 'qemu-selftest-broker-disconnect.log',
        attachDisk: false,
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=false crash_test=false timeout_test=false', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_BROKER_TEST_MODE mode=disconnect', 'RUSTYOS_BROKER_FAIL_INJECT mode=disconnect frames=1', 'RUSTYOS_BROKER_FRAME frames=1', 'RUSTYOS_DESKTOP_READY', 'WARN: broker input channel closed; exiting session', 'RUSTYOS_BROKER_EXIT frames=1', 'RUSTYOS_SESSION_EXIT code=Some(12)', 'RUSTYOS_NO_FRAMEBUFFER: continuing to shell', 'RUSTYOS_TEST_DONE uptime_ms='] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_BROKER_REAPED code=Some(0)', 'ok=true'] },
          { notContains: ['Kernel panic', 'RUSTYOS_SELFTEST_FAILED', 'RUSTYOS_SANDBOX_FAILED', 'RUSTYOS_RESTORE_SELFTEST'] },
        ],
      },
      {
        name: 'broker present failure exits session code 12',
        iso: buildIso('present-fail', `${baseCmdline} rustyos.test=present-fail`),
        artifact: 'qemu-selftest-present-fail.log',
        attachDisk: false,
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=false crash_test=false timeout_test=false', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_BROKER_TEST_MODE mode=present-fail', 'RUSTYOS_BROKER_FAIL_INJECT mode=present-fail frames=0', 'WARN: initial desktop present failed: broker rejected frame: ERR simulated-present-failure', 'RUSTYOS_SESSION_EXIT code=Some(12)', 'RUSTYOS_NO_FRAMEBUFFER: continuing to shell', 'RUSTYOS_TEST_DONE uptime_ms='] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['ok=true'] },
          { notContains: ['Kernel panic', 'RUSTYOS_SELFTEST_FAILED', 'RUSTYOS_SANDBOX_FAILED', 'RUSTYOS_BROKER_FRAME'] },
        ],
      },
      {
        name: 'broker present failure after frame 1 exits session code 12',
        iso: buildIso('present-fail-after-first', `${baseCmdline} rustyos.test=present-fail-after-first`),
        artifact: 'qemu-selftest-present-fail-after-first.log',
        attachDisk: false,
        pointerMoveAfterMarker: 'RUSTYOS_DESKTOP_READY',
        checks: afterFirstFailureChecks(inputPresentFailure, clockPresentWarningPrefix),
      },
      {
        name: 'broker clock present failure after frame 1 exits session code 12',
        iso: buildIso('present-fail-after-first-clock', `${baseCmdline} rustyos.test=present-fail-after-first-clock`),
        artifact: 'qemu-selftest-present-fail-after-first-clock.log',
        attachDisk: false,
        checks: [
          ...afterFirstFailureChecks(clockPresentFailure, inputPresentWarningPrefix),
          { verify: (log) => {
            if (log.split(afterFirstFailInject).length !== 2 || log.split(clockPresentFailure).length !== 2) {
              fail('clock present failure: expected one fail-inject marker and one clock warning');
            }
            const match = log.match(clockFailureOrder);
            if (!match) fail('clock present failure: missing ordered desktop-ready, fail-inject, clock-warning, or broker-exit markers');
            if (Number(match[2]) <= Number(match[1])) {
              fail(`clock present failure: broker exit uptime ${match[2]} was not after desktop ready uptime ${match[1]}`);
            }
          } },
        ],
      },
      {
        name: 'splash hold timing (DRM/RAM self-test)',
        iso: buildIso('splash', `${baseCmdline} rustyos.test=1 rustyos.splash_ms=2500`),
        artifact: 'qemu-selftest-splash.log',
        attachDisk: false,
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true restore_test=false crash_test=false timeout_test=false splash_ms=2500', 'RUSTYOS_SPLASH_READY', 'boot stage complete in ', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic'] },
          { verify: (log) => {
            const match = log.match(/RUSTYOS_SPLASH_READY uptime_ms=(\d+)[\s\S]*?boot stage complete in \d+ ms \(init clock\) uptime_ms=(\d+)/);
            if (!match) fail('splash hold: missing splash/boot-stage timing markers');
            const held = Number(match[2]) - Number(match[1]);
            if (held < 2500) fail(`splash hold: boot stage completed ${held} ms after splash ready, expected at least 2500 ms`);
          } },
        ],
      },
      {
        name: 'legacy superfloppy self-test (DRM/disk)',
        iso: buildIso('legacy', `${baseCmdline} rustyos.test=1`),
        dataImage: legacyData,
        artifact: 'qemu-selftest-legacy.log',
        checks: [
          { contains: ['RUSTYOS_HOME mode=disk device=/dev/vda fs=vfat', 'RUSTYOS_SESSION_START user=rusty uid=1000', 'RUSTYOS_TERMINAL_EXEC user=rusty mode=direct', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: sandboxLine },
          { marker: 'framebuffer ready: 1280x800', contains: ['backend=drm'] },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'device=/dev/vda1', 'no data disk device'] },
        ],
      },
      {
        name: 'off-disk install and mirrored reset backup',
        iso: buildIso('offdisk-install', `${baseCmdline} rustyos.test=1 rustyos.reset=1 rustyos.backup_install=1 rustyos.backup_keep=2`),
        dataImage: offdiskData,
        prepareData: () => fs.copyFileSync(sharedData, offdiskData),
        extraDrives: [offdiskImage],
        artifact: 'qemu-selftest-offdisk-install.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'reset=true', 'backup_install=true', 'backup_keep=2', 'RUSTYOS_INSTALL device=/dev/vdb partition=/dev/vdb1 fs=ext4 status=ok', 'RUSTYOS_BACKUP_INSTALL device=/dev/vdb partition=/dev/vdb1 fs=ext4 status=ok', 'RUSTYOS_FSCK device=/dev/vdb1 fs=ext4 status=ok', 'RUSTYOS_BACKUP_DISK device=/dev/vdb1 mount=/mnt/backup fs=ext4 status=mounted path=/mnt/backup/rustyos-backups', 'RUSTYOS_OFFDISK_BACKUP path=/mnt/backup/rustyos-backups/reset-', 'RUSTYOS_BACKUP_PRUNE root=/mnt/backup/rustyos-backups keep=2', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: /RUSTYOS_OFFDISK_BACKUP path=(\/mnt\/backup\/rustyos-backups\/reset-\d+(?:-\d+)?) files=[1-9]\d* bytes=[1-9]\d*/ },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_OFFDISK_BACKUP status=failed', 'RUSTYOS_BACKUP_INSTALL device=/dev/vdb status=failed', 'RUSTYOS_INSTALL_FAILED'] },
        ],
      },
      {
        name: 'off-disk boot restore (fresh home disk)',
        iso: buildIso('offdisk-restore', `${baseCmdline} rustyos.test=1 rustyos.backup_install=1 rustyos.restore=offdisk:latest`),
        dataImage: offdiskRestoreData,
        extraDrives: [offdiskImage],
        artifact: 'qemu-selftest-offdisk-restore.log',
        checks: [
          { contains: ['cmdline parsed: desktop=true test=true', 'backup_install=true', 'restore=offdisk:latest', 'RUSTYOS_INSTALL device=/dev/vdb partition=/dev/vdb1 fs=ext4 status=existing', 'RUSTYOS_BACKUP_INSTALL device=/dev/vdb partition=/dev/vdb1 fs=ext4 status=existing', 'RUSTYOS_BACKUP_DISK device=/dev/vdb1 mount=/mnt/backup fs=ext4 status=mounted path=/mnt/backup/rustyos-backups', 'RUSTYOS_BOOT_RESTORE backup=/mnt/backup/rustyos-backups/reset-', 'path=/home/rusty', 'status=ok', 'RUSTYOS_HOME mode=disk device=/dev/vda1 fs=vfat', 'RUSTYOS_SELFTEST_RESULT passed=13 total=13 ok=true', 'RUSTYOS_TEST_DONE uptime_ms=', 'ok=true'] },
          { regex: /RUSTYOS_BOOT_RESTORE backup=(\/mnt\/backup\/rustyos-backups\/reset-\d+(?:-\d+)?) path=\/home\/rusty files=[1-9]\d* bytes=[1-9]\d* removed=\d+ status=ok/ },
          { regex: sandboxLine },
          { marker: 'RUSTYOS_TEST_DONE', contains: ['RUSTYOS_SHUTDOWN_REQUESTED action=PowerOff'] },
          { notContains: ['Kernel panic', 'RUSTYOS_BOOT_RESTORE status=failed', 'RUSTYOS_INSTALL_FAILED'] },
        ],
      },
      {
        name: 'compatibility shell (desktop=off)',
        iso: buildIso('desktop-off', `${baseCmdline} rustyos.desktop=off rustyos.poweroff_on_shell_exit=1`),
        artifact: 'qemu-desktop-off.log',
        interactive: true,
        attachDisk: false,
        checks: [
          { contains: ['cmdline parsed: desktop=false', 'RUSTYOS_SHELL_STARTED', 'RUSTYOS_OFF_42', '7.3.9-0-virt', 'RUSTYOS_SHELL_EXITED'] },
          { notContains: ["can't access tty", 'Kernel panic', 'RUSTYOS_SANDBOX'] },
        ],
      },
    ];

    // Share one data disk between the first self-test and the reset boot, so
    // reset boots on a disk that already contains the seeded files and note.
    const sharedData = path.join(tempDir, 'shared-data.img');
    fs.copyFileSync(dataSource, sharedData);
    // Off-disk modes use copies so the shared disk state stays independent.
    fs.copyFileSync(dataSource, offdiskRestoreData);
    for (const mode of modes) {
      if (mode.prepareData) mode.prepareData();
      await runBoot({ ...mode, dataImage: mode.dataImage || sharedData });
    }
    console.log(`PASS: all ${modes.length} boot modes verified in QEMU`);
  } finally {
    try { fs.rmSync(ext4Target, { force: true }); } catch {}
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
