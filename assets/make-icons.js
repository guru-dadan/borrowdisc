// Draws the BorrowDisc icon and writes it in every format the packages need:
//   node assets/make-icons.js
const fs = require("fs");
const path = require("path");
const zlib = require("zlib");

const GREEN = [31, 77, 63];
const PALE = [221, 229, 221];
const ORANGE = [255, 122, 61];
const DARK = [20, 32, 27];

// Colour at a point of the unit square, or null outside the icon.
function colourAt(x, y) {
  const edge = 0.04;
  const corner = 0.22;
  const dx = Math.max(edge + corner - x, x - (1 - edge - corner), 0);
  const dy = Math.max(edge + corner - y, y - (1 - edge - corner), 0);
  if (x < edge || x > 1 - edge || y < edge || y > 1 - edge || Math.hypot(dx, dy) > corner) {
    return null;
  }
  const r = Math.hypot(x - 0.5, y - 0.5);
  if (r < 0.055) return GREEN;
  if (r < 0.15) return ORANGE;
  if (r < 0.34) return PALE;
  if (r < 0.37) return DARK;
  return GREEN;
}

function pixels(size) {
  const samples = 4;
  const rows = Buffer.alloc(size * (size * 4 + 1));
  for (let py = 0; py < size; py++) {
    for (let px = 0; px < size; px++) {
      const sum = [0, 0, 0];
      let covered = 0;
      for (let sy = 0; sy < samples; sy++) {
        for (let sx = 0; sx < samples; sx++) {
          const colour = colourAt(
            (px + (sx + 0.5) / samples) / size,
            (py + (sy + 0.5) / samples) / size,
          );
          if (colour) {
            covered++;
            colour.forEach((value, i) => (sum[i] += value));
          }
        }
      }
      const at = py * (size * 4 + 1) + 1 + px * 4;
      sum.forEach((value, i) => (rows[at + i] = covered ? Math.round(value / covered) : 0));
      rows[at + 3] = Math.round((covered / (samples * samples)) * 255);
    }
  }
  return rows;
}

function png(size) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(zlib.crc32(body));
    return Buffer.concat([length, body, crc]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size, 0);
  header.writeUInt32BE(size, 4);
  header.set([8, 6, 0, 0, 0], 8); // 8-bit RGBA
  return Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", header),
    chunk("IDAT", zlib.deflateSync(pixels(size), { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

// Windows: a directory of PNG images.
function ico(sizes) {
  const images = sizes.map(png);
  const header = Buffer.alloc(6 + 16 * sizes.length);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(sizes.length, 4);
  let offset = header.length;
  sizes.forEach((size, i) => {
    const at = 6 + 16 * i;
    header.set([size % 256, size % 256, 0, 0], at);
    header.writeUInt16LE(1, at + 4);
    header.writeUInt16LE(32, at + 6);
    header.writeUInt32LE(images[i].length, at + 8);
    header.writeUInt32LE(offset, at + 12);
    offset += images[i].length;
  });
  return Buffer.concat([header, ...images]);
}

// macOS: typed PNG entries.
function icns(entries) {
  const blocks = entries.map(([type, size]) => {
    const image = png(size);
    const head = Buffer.alloc(8);
    head.write(type, 0, "ascii");
    head.writeUInt32BE(image.length + 8, 4);
    return Buffer.concat([head, image]);
  });
  const head = Buffer.alloc(8);
  head.write("icns", 0, "ascii");
  head.writeUInt32BE(8 + blocks.reduce((total, b) => total + b.length, 0), 4);
  return Buffer.concat([head, ...blocks]);
}

const out = (name, data) => fs.writeFileSync(path.join(__dirname, name), data);
out("icon-256.png", png(256));
out("icon.ico", ico([16, 24, 32, 48, 64, 128, 256]));
out("icon.icns", icns([
  ["icp4", 16], ["icp5", 32], ["ic11", 32], ["ic12", 64], ["ic07", 128],
  ["ic13", 256], ["ic08", 256], ["ic14", 512], ["ic09", 512], ["ic10", 1024],
]));
