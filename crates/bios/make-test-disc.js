// A small disc with the program exectest.exe loads and the files iotest.exe
// reads:
//   node make-test-disc.js child.exe exectest.iso
const fs = require('fs');
const [program, out] = process.argv.slice(2);
const SECTOR = 2048;
// Each word tells where it is.
const data = Buffer.alloc(3 * SECTOR);
for (let n = 0; n < data.length; n += 4) data.writeUInt32LE(n, n);
const files = [
    ['CHILD.EXE;1', fs.readFileSync(program)],
    ['DATA.BIN;1', data],
    ['SYSTEM.CNF;1', Buffer.from('BOOT = cdrom:\\CHILD.EXE;1\r\nTCB = 4\r\nEVENT = 10\r\nSTACK = 801FFF00\r\n')],
];
const ROOT = 20;
const SUB = ROOT + 1;
let next = SUB + 1;
const placed = files.map(([name, data]) => {
    const at = next;
    next += Math.ceil(data.length / SECTOR);
    return { name, data, at };
});
const image = Buffer.alloc(Math.max(next, 32) * SECTOR);
// Numbers are stored in both byte orders.
const both = (at, value) => {
    image.writeUInt32LE(value, at);
    image.writeUInt32BE(value, at + 4);
};
function record(at, name, lba, size, folder) {
    const length = 33 + name.length + (name.length % 2 ? 0 : 1);
    image[at] = length;
    both(at + 2, lba);
    both(at + 10, size);
    image[at + 25] = folder ? 2 : 0;
    image.writeUInt16LE(1, at + 28);
    image.writeUInt16BE(1, at + 30);
    image[at + 32] = name.length;
    image.write(name, at + 33, 'latin1');
    return length;
}
// The volume descriptor and the one that ends the list.
const volume = 16 * SECTOR;
image.write('\x01CD001\x01', volume, 'latin1');
image.write('PLAYSTATION', volume + 8, 'latin1');
both(volume + 80, image.length / SECTOR);
image.writeUInt16LE(SECTOR, volume + 128);
image.writeUInt16BE(SECTOR, volume + 130);
both(volume + 132, 22);
image.writeUInt32LE(18, volume + 140);
image.writeUInt32BE(19, volume + 148);
record(volume + 156, '\0', ROOT, SECTOR, true);
image.write('\xffCD001\x01', 17 * SECTOR, 'latin1');
// The path table: the root and the folder in it, in either byte order.
for (const [sector, big] of [[18, false], [19, true]]) {
    const at = sector * SECTOR;
    image[at] = 1;
    big ? image.writeUInt32BE(ROOT, at + 2) : image.writeUInt32LE(ROOT, at + 2);
    big ? image.writeUInt16BE(1, at + 6) : image.writeUInt16LE(1, at + 6);
    image[at + 10] = 3;
    big ? image.writeUInt32BE(SUB, at + 12) : image.writeUInt32LE(SUB, at + 12);
    big ? image.writeUInt16BE(1, at + 16) : image.writeUInt16LE(1, at + 16);
    image.write('SUB', at + 18, 'latin1');
}
const inner = Buffer.from('inside a folder\r\n');
const INNER = next;
next += 1;
inner.copy(image, INNER * SECTOR);
let sub = SUB * SECTOR;
sub += record(sub, '\0', SUB, SECTOR, true);
sub += record(sub, '\x01', ROOT, SECTOR, true);
record(sub, 'INNER.TXT;1', INNER, inner.length, false);
let at = ROOT * SECTOR;
at += record(at, '\0', ROOT, SECTOR, true);
at += record(at, '\x01', ROOT, SECTOR, true);
for (const file of placed.slice(0, 2)) {
    at += record(at, file.name, file.at, file.data.length, false);
    file.data.copy(image, file.at * SECTOR);
}
// The folder comes between the files, in the order of the names.
at += record(at, 'SUB', SUB, SECTOR, true);
for (const file of placed.slice(2)) {
    at += record(at, file.name, file.at, file.data.length, false);
    file.data.copy(image, file.at * SECTOR);
}
fs.writeFileSync(out, image);
