// Draws the characters of the ROM that are not kanji, from the glyphs below,
// which were drawn for this project. Run it after changing them:
//   node make-font.js
// It writes font/charset2.bin (16x15) and font/ascii.bin (8x15).
'use strict';
const fs = require('fs');
const path = require('path');

// Five columns and eight rows each, the last row for what hangs below the line.
// A row is a number whose bit 4 is the left column.
const GLYPHS = {
  ' ': '00 00 00 00 00 00 00 00', '!': '04 04 04 04 04 00 04 00',
  '"': '0A 0A 0A 00 00 00 00 00', '#': '0A 0A 1F 0A 1F 0A 0A 00',
  '$': '04 0F 14 0E 05 1E 04 00', '%': '18 19 02 04 08 13 03 00',
  '&': '0C 12 14 08 15 12 0D 00', "'": '04 04 08 00 00 00 00 00',
  '(': '02 04 08 08 08 04 02 00', ')': '08 04 02 02 02 04 08 00',
  '*': '00 04 15 0E 15 04 00 00', '+': '00 04 04 1F 04 04 00 00',
  ',': '00 00 00 00 0C 04 08 00', '-': '00 00 00 1F 00 00 00 00',
  '.': '00 00 00 00 00 0C 0C 00', '/': '00 01 02 04 08 10 00 00',
  '0': '0E 11 13 15 19 11 0E 00', '1': '04 0C 04 04 04 04 0E 00',
  '2': '0E 11 01 02 04 08 1F 00', '3': '1F 02 04 02 01 11 0E 00',
  '4': '02 06 0A 12 1F 02 02 00', '5': '1F 10 1E 01 01 11 0E 00',
  '6': '06 08 10 1E 11 11 0E 00', '7': '1F 01 02 04 08 08 08 00',
  '8': '0E 11 11 0E 11 11 0E 00', '9': '0E 11 11 0F 01 02 0C 00',
  ':': '00 0C 0C 00 0C 0C 00 00', ';': '00 0C 0C 00 0C 04 08 00',
  '<': '02 04 08 10 08 04 02 00', '=': '00 00 1F 00 1F 00 00 00',
  '>': '08 04 02 01 02 04 08 00', '?': '0E 11 01 02 04 00 04 00',
  '@': '0E 11 01 0D 15 15 0E 00',
  A: '0E 11 11 11 1F 11 11 00', B: '1E 11 11 1E 11 11 1E 00',
  C: '0E 11 10 10 10 11 0E 00', D: '1C 12 11 11 11 12 1C 00',
  E: '1F 10 10 1E 10 10 1F 00', F: '1F 10 10 1E 10 10 10 00',
  G: '0E 11 10 17 11 11 0F 00', H: '11 11 11 1F 11 11 11 00',
  I: '0E 04 04 04 04 04 0E 00', J: '07 02 02 02 02 12 0C 00',
  K: '11 12 14 18 14 12 11 00', L: '10 10 10 10 10 10 1F 00',
  M: '11 1B 15 15 11 11 11 00', N: '11 11 19 15 13 11 11 00',
  O: '0E 11 11 11 11 11 0E 00', P: '1E 11 11 1E 10 10 10 00',
  Q: '0E 11 11 11 15 12 0D 00', R: '1E 11 11 1E 14 12 11 00',
  S: '0F 10 10 0E 01 01 1E 00', T: '1F 04 04 04 04 04 04 00',
  U: '11 11 11 11 11 11 0E 00', V: '11 11 11 11 11 0A 04 00',
  W: '11 11 11 15 15 15 0A 00', X: '11 11 0A 04 0A 11 11 00',
  Y: '11 11 11 0A 04 04 04 00', Z: '1F 01 02 04 08 10 1F 00',
  '[': '0E 08 08 08 08 08 0E 00', '\\': '00 10 08 04 02 01 00 00',
  ']': '0E 02 02 02 02 02 0E 00', '^': '04 0A 11 00 00 00 00 00',
  _: '00 00 00 00 00 00 00 1F', '`': '08 04 02 00 00 00 00 00',
  a: '00 00 0E 01 0F 11 0F 00', b: '10 10 16 19 11 11 1E 00',
  c: '00 00 0E 10 10 11 0E 00', d: '01 01 0D 13 11 11 0F 00',
  e: '00 00 0E 11 1F 10 0E 00', f: '06 09 08 1C 08 08 08 00',
  g: '00 00 0F 11 11 0F 01 0E', h: '10 10 16 19 11 11 11 00',
  i: '04 00 0C 04 04 04 0E 00', j: '02 00 06 02 02 02 12 0C',
  k: '10 10 12 14 18 14 12 00', l: '0C 04 04 04 04 04 0E 00',
  m: '00 00 1A 15 15 11 11 00', n: '00 00 16 19 11 11 11 00',
  o: '00 00 0E 11 11 11 0E 00', p: '00 00 1E 11 11 1E 10 10',
  q: '00 00 0F 11 11 0F 01 01', r: '00 00 16 19 10 10 10 00',
  s: '00 00 0E 10 0E 01 1E 00', t: '08 08 1C 08 08 09 06 00',
  u: '00 00 11 11 11 13 0D 00', v: '00 00 11 11 11 0A 04 00',
  w: '00 00 11 11 15 15 0A 00', x: '00 00 11 0A 04 0A 11 00',
  y: '00 00 11 11 11 0F 01 0E', z: '00 00 1F 02 04 08 1F 00',
  '{': '02 04 04 08 04 04 02 00', '|': '04 04 04 04 04 04 04 00',
  '}': '08 04 04 02 04 04 08 00', '~': '00 00 08 15 02 00 00 00',
  // Marks of the Japanese sets that have no ASCII form.
  '、': '00 00 00 00 10 08 04 00', '。': '00 00 00 00 0C 12 0C 00',
  '・': '00 00 00 0C 0C 00 00 00', 'ー': '00 00 00 1F 00 00 00 00',
  '―': '00 00 00 1F 00 00 00 00', '‐': '00 00 00 0E 00 00 00 00',
  '−': '00 00 00 1F 00 00 00 00', '〜': '00 00 08 15 02 00 00 00',
  '‖': '0A 0A 0A 0A 0A 0A 0A 00', '…': '00 00 00 00 00 15 00 00',
  '‥': '00 00 00 00 00 0A 00 00', '‘': '02 04 04 00 00 00 00 00',
  '’': '04 04 08 00 00 00 00 00', '“': '05 0A 0A 00 00 00 00 00',
  '”': '0A 0A 14 00 00 00 00 00', '「': '07 04 04 04 00 00 00 00',
  '」': '00 00 00 00 04 04 1C 00', '±': '04 04 1F 04 04 00 1F 00',
  '×': '00 11 0A 04 0A 11 00 00', '÷': '00 04 00 1F 00 04 00 00',
  '°': '06 09 06 00 00 00 00 00', '○': '00 0E 11 11 11 0E 00 00',
  '●': '00 0E 1F 1F 1F 0E 00 00', '□': '00 1F 11 11 11 1F 00 00',
  '■': '00 1F 1F 1F 1F 1F 00 00', '△': '00 04 04 0A 0A 11 1F 00',
  '▲': '00 04 04 0E 0E 1F 1F 00', '▽': '00 1F 11 0A 0A 04 04 00',
  '▼': '00 1F 1F 0E 0E 04 04 00', '◇': '00 04 0A 11 0A 04 00 00',
  '◆': '00 04 0E 1F 0E 04 00 00', '☆': '04 04 1F 0E 0A 11 00 00',
  '★': '04 04 1F 0E 0E 11 00 00', '→': '00 04 02 1F 02 04 00 00',
  '←': '00 04 08 1F 08 04 00 00', '↑': '04 0E 15 04 04 04 04 00',
  '↓': '04 04 04 04 15 0E 04 00',
};
// What stands for a character that has no glyph here: kana, kanji and such.
const MISSING = '1F 11 11 11 11 11 1F 00';

const rows = (glyph) => glyph.split(' ').map((hex) => parseInt(hex, 16));
// Fifteen lines from the eight rows: the body doubled, the last row once.
const tall = (glyph) => {
  const r = rows(glyph);
  return Array.from({ length: 15 }, (_, y) => r[y >> 1]);
};

// Where the console says each code of the first sets is (see font.rs).
const RUNS = require('./font/runs.json');

const decoder = new TextDecoder('shift_jis', { fatal: true });
function character(code) {
  try {
    return decoder.decode(Uint8Array.of(code >> 8, code & 0xff));
  } catch {
    return null;
  }
}

const COUNT = (0x69d68 - 0x66000) / 30;
const charset2 = Buffer.alloc(COUNT * 30);
for (const [first, length, index] of RUNS) {
  for (let n = 0; n < length; n++) {
    const found = character(first + n);
    // Codes that stand for nothing lead to places of other characters.
    if (found === null || index + n >= COUNT || (first + n) % 256 === 0x7f) continue;
    const plain = found.normalize('NFKC');
    let glyph = GLYPHS[found] ?? GLYPHS[plain];
    if (found === '　') glyph = GLYPHS[' '];
    tall(glyph ?? MISSING).forEach((row, y) => {
      let wide = 0;
      for (let x = 0; x < 5; x++) if (row & (0x10 >> x)) wide |= 0x3 << (11 - 2 * x);
      charset2.writeUInt16BE(wide, (index + n) * 30 + 2 * y);
    });
  }
}

// The characters 21h to 7Fh.
const ascii = Buffer.alloc((0x7f - 0x21 + 1) * 15);
for (let code = 0x21; code < 0x7f; code++) {
  tall(GLYPHS[String.fromCharCode(code)] ?? MISSING).forEach((row, y) => {
    ascii[(code - 0x21) * 15 + y] = row << 1;
  });
}

fs.writeFileSync(path.join(__dirname, 'font', 'charset2.bin'), charset2);
fs.writeFileSync(path.join(__dirname, 'font', 'ascii.bin'), ascii);
