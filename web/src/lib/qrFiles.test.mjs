import assert from 'node:assert/strict';
import test from 'node:test';
import { crc32 as zlibCrc } from 'node:zlib';
import { cellSize, crc32, PNG_SIDE, qrModules, qrSvg, refFileName, SHEET_HEIGHT, SHEET_WIDTH, sheetLayout, withDpi } from './qrFiles.ts';

const SITE = 'https://vpn.example.com/?ref=K7M2PX9Q';
const BOT = 'https://t.me/example_vpn_bot?start=ref_K7M2PX9Q';

function chunk(type, data) {
  const body = new Uint8Array(4 + data.length);
  body.set([...type].map((c) => c.charCodeAt(0)), 0);
  body.set(data, 4);
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, data.length);
  out.set(body, 4);
  view.setUint32(8 + data.length, zlibCrc(body));
  return out;
}

function fakePng() {
  const parts = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', new Uint8Array(13).fill(1)), chunk('IDAT', new Uint8Array([1, 2, 3])), chunk('IEND', new Uint8Array())];
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

test('QR для печати с коррекцией M и белым полем в 4 модуля', () => {
  const code = qrModules(BOT);
  const plain = qrModules(BOT, 0);
  assert.equal(code.size, plain.size + 8);
  assert.ok(code.data[0].every((dark) => !dark));
  assert.ok(code.data[3].every((dark) => !dark));
  assert.equal(code.data[4][4], true);
  const low = qrModules('A'.repeat(60), 0, 'L');
  const medium = qrModules('A'.repeat(60), 0, 'M');
  assert.ok(medium.size >= low.size);
});

test('PNG одного кода не меньше 1024 точек и без дробных клеток', () => {
  for (const url of [SITE, BOT]) {
    const code = qrModules(url);
    const cell = cellSize(code.size);
    assert.ok(cell * code.size >= PNG_SIDE);
    assert.ok((cell - 1) * code.size < PNG_SIDE);
  }
});

test('SVG — целый квадрат на белом фоне', () => {
  const svg = qrSvg(SITE);
  const code = qrModules(SITE);
  assert.match(svg, /^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg"/);
  assert.ok(svg.includes(`viewBox="0 0 ${code.size} ${code.size}"`));
  assert.ok(svg.includes('fill="#ffffff"'));
  const side = Number(/width="(\d+)"/.exec(svg)[1]);
  assert.ok(side >= PNG_SIDE);
});

test('имя файла с кодом приглашения без лишних знаков', () => {
  assert.equal(refFileName('K7M2PX9Q', 'bot', 'png'), 'ref-K7M2PX9Q-bot.png');
  assert.equal(refFileName('K7M2PX9Q', 'site', 'svg'), 'ref-K7M2PX9Q-site.svg');
  assert.equal(refFileName('ab/../c d', 'print', 'png'), 'ref-abcd-print.png');
  assert.equal(refFileName('', 'print', 'png'), 'ref-print.png');
});

test('лист A5 при 300 dpi: два кода рядом, один по центру', () => {
  assert.equal(SHEET_WIDTH, 2480);
  assert.equal(SHEET_HEIGHT, 1754);
  const two = sheetLayout(2);
  assert.equal(two.boxes.length, 2);
  const [a, b] = two.boxes;
  assert.ok(a.x + a.side < b.x);
  assert.equal(a.x, SHEET_WIDTH - (b.x + b.side));
  assert.ok(two.title.y + two.title.size / 2 < a.y);
  for (const [i, box] of two.boxes.entries()) {
    assert.ok(box.x >= 100 && box.y + box.side < two.labels[i].y - two.labels[i].size / 2);
    assert.equal(two.labels[i].x, box.x + box.side / 2);
    assert.ok(two.labels[i].y + two.labels[i].size / 2 < two.footer.y - two.footer.size / 2);
  }
  assert.ok(two.footer.y + two.footer.size / 2 < SHEET_HEIGHT - 60);
  const one = sheetLayout(1);
  assert.equal(one.boxes.length, 1);
  assert.equal(one.boxes[0].x + one.boxes[0].side / 2, SHEET_WIDTH / 2);
  assert.equal(sheetLayout(5).boxes.length, 2);
});

test('PNG получает отметку 300 dpi сразу после IHDR', () => {
  const sample = new TextEncoder().encode('STEALTHNET');
  assert.equal(crc32(sample), zlibCrc(sample));
  const png = fakePng();
  const marked = withDpi(png);
  assert.equal(marked.length, png.length + 21);
  assert.deepEqual([...marked.subarray(0, 33)], [...png.subarray(0, 33)]);
  const view = new DataView(marked.buffer);
  assert.equal(view.getUint32(33), 9);
  assert.equal(String.fromCharCode(...marked.subarray(37, 41)), 'pHYs');
  assert.equal(view.getUint32(41), 11811);
  assert.equal(view.getUint32(45), 11811);
  assert.equal(marked[49], 1);
  assert.equal(view.getUint32(50), zlibCrc(marked.subarray(37, 50)));
  assert.deepEqual([...marked.subarray(54)], [...png.subarray(33)]);
  assert.equal(withDpi(marked), marked);
  const broken = new Uint8Array([1, 2, 3]);
  assert.equal(withDpi(broken), broken);
});
