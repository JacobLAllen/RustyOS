// Regenerates the Node-built compatibility test fixtures in this directory.
// Usage: node crates/shell/assets/generate-test-fixtures.mjs [out-dir]
// Sleep-Windows.exe is built separately from Sleep-Windows.rs; see README.md.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const out = process.argv[2] ? path.resolve(process.argv[2]) : here;
fs.mkdirSync(out, { recursive: true });

// 1. AppImage marker: ELF magic with AI\x02 at offset 8. Detection sees an
//    AppImage and install rejects it before extraction.
const appimage = Buffer.alloc(256);
appimage.write('\x7fELF', 0, 'latin1');
appimage[4] = 2;
appimage[5] = 1;
appimage[6] = 1;
appimage[8] = 0x41;
appimage[9] = 0x49;
appimage[10] = 2;
fs.writeFileSync(path.join(out, 'bad-appimage.appimage'), appimage);

// 2. Fake UDIF disk image (same layout as the host test fake_dmg()).
const dmg = Buffer.alloc(2048);
const tail = dmg.length - 512;
dmg.write('koly', tail, 'latin1');
dmg.writeUInt32BE(4, tail + 4);
dmg.writeUInt32BE(512, tail + 8);
dmg.writeBigUInt64BE(0n, tail + 24);
dmg.writeBigUInt64BE(1024n, tail + 32);
dmg.writeBigUInt64BE(1024n, tail + 40);
dmg.writeBigUInt64BE(512n, tail + 48);
fs.writeFileSync(path.join(out, 'Test-Darwin.dmg'), dmg);

// 3. Fake MSI compound-file header (same as host test fake_msi()).
const msi = Buffer.alloc(1024);
Buffer.from([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]).copy(msi);
fs.writeFileSync(path.join(out, 'Test-MSI.msi'), msi);

// 4. Android APK with the same minimal binary AndroidManifest.xml as the host test.
function axmlDocument() {
  const strings = [
    'manifest', 'package', 'com.example.hello', 'versionName', '2.5',
    'application', 'label', 'Hello Droid', 'uses-permission', 'name',
    'android.permission.INTERNET',
  ];
  const poolParts = [];
  const offsets = [];
  let poolLen = 0;
  for (const text of strings) {
    offsets.push(poolLen);
    const units = [...text].map((c) => c.charCodeAt(0));
    const buf = Buffer.alloc(2 + units.length * 2 + 2);
    buf.writeUInt16LE(units.length, 0);
    units.forEach((u, i) => buf.writeUInt16LE(u, 2 + i * 2));
    buf.writeUInt16LE(0, 2 + units.length * 2);
    poolParts.push(buf);
    poolLen += buf.length;
  }
  const headerSize = 28;
  const stringsStart = headerSize + offsets.length * 4;
  const poolSize = stringsStart + poolLen;
  const pool = Buffer.alloc(poolSize);
  pool.writeUInt16LE(1, 0);
  pool.writeUInt16LE(headerSize, 2);
  pool.writeUInt32LE(poolSize, 4);
  pool.writeUInt32LE(strings.length, 8);
  pool.writeUInt32LE(0, 12);
  pool.writeUInt32LE(0, 16);
  pool.writeUInt32LE(stringsStart, 20);
  pool.writeUInt32LE(0, 24);
  offsets.forEach((o, i) => pool.writeUInt32LE(o, headerSize + i * 4));
  Buffer.concat(poolParts).copy(pool, stringsStart);
  const indexOf = (wanted) => strings.indexOf(wanted);
  const element = (name, attrs) => {
    const chunk = Buffer.alloc(36 + attrs.length * 20);
    chunk.writeUInt16LE(0x0102, 0);
    chunk.writeUInt16LE(16, 2);
    chunk.writeUInt32LE(chunk.length, 4);
    chunk.writeUInt32LE(1, 8);
    chunk.writeUInt32LE(0xffffffff, 12);
    chunk.writeUInt32LE(0xffffffff, 16);
    chunk.writeUInt32LE(indexOf(name), 20);
    chunk.writeUInt16LE(20, 24);
    chunk.writeUInt16LE(20, 26);
    chunk.writeUInt16LE(attrs.length, 28);
    let off = 36;
    for (const [attr, value] of attrs) {
      const valueIdx = indexOf(value);
      chunk.writeUInt32LE(0xffffffff, off);
      chunk.writeUInt32LE(indexOf(attr), off + 4);
      chunk.writeUInt32LE(valueIdx, off + 8);
      chunk.writeUInt16LE(8, off + 12);
      chunk.writeUInt8(0, off + 14);
      chunk.writeUInt8(0x03, off + 15);
      chunk.writeUInt32LE(valueIdx, off + 16);
      off += 20;
    }
    return chunk;
  };
  const elements = [
    element('manifest', [['package', 'com.example.hello'], ['versionName', '2.5']]),
    element('uses-permission', [['name', 'android.permission.INTERNET']]),
    element('application', [['label', 'Hello Droid']]),
  ];
  const size = 8 + pool.length + elements.reduce((n, b) => n + b.length, 0);
  const out = Buffer.alloc(size);
  out.writeUInt16LE(0x0003, 0);
  out.writeUInt16LE(8, 2);
  out.writeUInt32LE(size, 4);
  pool.copy(out, 8);
  let off = 8 + pool.length;
  for (const e of elements) {
    e.copy(out, off);
    off += e.length;
  }
  return out;
}

function zipStored(entries) {
  const parts = [];
  const central = [];
  let offset = 0;
  for (const [name, data] of entries) {
    const nameBuf = Buffer.from(name, 'latin1');
    const local = Buffer.alloc(30 + nameBuf.length);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt32LE(0, 10);
    local.writeUInt32LE(0, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    nameBuf.copy(local, 30);
    const cd = Buffer.alloc(46 + nameBuf.length);
    cd.writeUInt32LE(0x02014b50, 0);
    cd.writeUInt16LE(20, 4);
    cd.writeUInt16LE(20, 6);
    cd.writeUInt16LE(0, 8);
    cd.writeUInt16LE(0, 10);
    cd.writeUInt32LE(0, 12);
    cd.writeUInt32LE(0, 16);
    cd.writeUInt32LE(data.length, 20);
    cd.writeUInt32LE(data.length, 24);
    cd.writeUInt16LE(nameBuf.length, 28);
    cd.writeUInt16LE(0, 30);
    cd.writeUInt16LE(0, 32);
    cd.writeUInt16LE(0, 34);
    cd.writeUInt16LE(0, 36);
    cd.writeUInt32LE(0, 38);
    cd.writeUInt32LE(offset, 42);
    nameBuf.copy(cd, 46);
    parts.push(local, data);
    central.push(cd);
    offset += local.length + data.length;
  }
  const cdBuf = Buffer.concat(central);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(cdBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);
  return Buffer.concat([...parts, cdBuf, eocd]);
}

const apk = zipStored([
  ['AndroidManifest.xml', axmlDocument()],
  ['classes.dex', Buffer.from('dex\n')],
]);
fs.writeFileSync(path.join(out, 'HelloDroid.apk'), apk);
console.log(
  ['bad-appimage.appimage', 'Test-Darwin.dmg', 'Test-MSI.msi', 'HelloDroid.apk']
    .map((f) => `${f} ${fs.statSync(path.join(out, f)).size}`)
    .join('\n'),
);
