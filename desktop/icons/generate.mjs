// Run `node desktop/icons/generate.mjs` with ImageMagick 7 + librsvg.
// The generated files are checked in, so a normal Cargo build needs neither.
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

process.chdir(fileURLToPath(new URL('.', import.meta.url)));
const source = execFileSync('magick', [
  '-background', 'none', '-density', '384', 'RSVG:LumaTerm.svg', '-strip', 'PNG32:-',
]);
function png(size, mac = false) {
  const edge = mac ? Math.round(size * 0.855) : size;
  return execFileSync('magick', [
    '-', '-resize', String(edge), '-gravity', 'center', '-background', 'none',
    '-extent', size + 'x' + size, '-strip', 'PNG32:-',
  ], { input: source });
}
writeFileSync('LumaTerm.png', png(128));

// PNG-backed 32-bit ICO entries for the shell, taskbar and file explorer.
const sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
const directory = Buffer.alloc(6 + sizes.length * 16);
directory.writeUInt16LE(1, 2);
directory.writeUInt16LE(sizes.length, 4);
let offset = directory.length;
const images = sizes.map((size, i) => {
  const data = png(size);
  const pos = 6 + 16 * i;
  directory[pos] = directory[pos + 1] = size % 256;
  directory.writeUInt16LE(1, pos + 4);
  directory.writeUInt16LE(32, pos + 6);
  directory.writeUInt32LE(data.length, pos + 8);
  directory.writeUInt32LE(offset, pos + 12);
  offset += data.length;
  return data;
});
writeFileSync('LumaTerm.ico', Buffer.concat([directory, ...images]));

// Include the transparent margin and Retina variants in the macOS icon.
function chunk(type, bytes) {
  const header = Buffer.alloc(8);
  header.write(type);
  header.writeUInt32BE(8 + bytes.length, 4);
  return Buffer.concat([header, bytes]);
}
const entries = {
  icp4: 16, icp5: 32, icp6: 64, ic07: 128, ic08: 256, ic09: 512,
  ic10: 1024, ic11: 32, ic12: 64, ic13: 256, ic14: 512,
};
const chunks = Object.entries(entries).map(([tag, size]) => chunk(tag, png(size, true)));
writeFileSync('LumaTerm.icns', chunk('icns', Buffer.concat(chunks)));
