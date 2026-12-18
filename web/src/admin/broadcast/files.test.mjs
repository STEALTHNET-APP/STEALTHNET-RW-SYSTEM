import { test } from 'node:test';
import assert from 'node:assert/strict';
import { bigOnDisk, clock, fileProblem, kindOf, fileSize } from './files.ts';

const limits = { image_bytes: 10_000_000, video_bytes: 50_000_000 };

test('вид вложения берётся по типу файла', () => {
  assert.equal(kindOf({ type: 'image/png', name: 'a.png' }), 'photo');
  assert.equal(kindOf({ type: 'image/jpeg', name: 'a.jpg' }), 'photo');
  assert.equal(kindOf({ type: 'video/mp4', name: 'promo.mp4' }), 'video');
  assert.equal(kindOf({ type: 'video/quicktime', name: 'IMG_0001.MOV' }), 'mov');
  assert.equal(kindOf({ type: '', name: 'clip.mov' }), 'mov');
  assert.equal(kindOf({ type: 'image/gif', name: 'a.gif' }), null);
  assert.equal(kindOf({ type: 'video/webm', name: 'a.webm' }), null);
});

test('пределы Telegram: картинка до 10 МБ, видео до 50 МБ', () => {
  assert.equal(fileProblem({ type: 'image/png', name: 'a.png', size: 10_000_000 }, limits, true), null);
  assert.match(fileProblem({ type: 'image/png', name: 'a.png', size: 10_000_001 }, limits, true), /^Картинка больше 10 МБ/);
  assert.equal(fileProblem({ type: 'video/mp4', name: 'a.mp4', size: 50_000_000 }, limits, true), null);
  assert.match(fileProblem({ type: 'video/mp4', name: 'a.mp4', size: 50_000_001 }, limits, true), /^Видео больше 50 МБ.*«Видео через Telegram».*до 2 ГБ\.$/);
  assert.match(fileProblem({ type: 'video/quicktime', name: 'a.mov', size: 10 }, limits, true), /MP4/);
  assert.match(fileProblem({ type: 'image/gif', name: 'a.gif', size: 10 }, limits, true), /JPEG или PNG или видео MP4/);
});

test('в письмо видео не прикладывается', () => {
  assert.match(fileProblem({ type: 'video/mp4', name: 'a.mp4', size: 10 }, limits, false), /только картинку/);
  assert.equal(fileProblem({ type: 'image/jpeg', name: 'a.jpg', size: 10 }, limits, false), null);
});

test('на сайт видео MP4 до 50 МБ, без отсылки к Telegram', () => {
  assert.equal(fileProblem({ type: 'video/mp4', name: 'a.mp4', size: 50_000_000 }, limits, true, true), null);
  const big = fileProblem({ type: 'video/mp4', name: 'a.mp4', size: 50_000_001 }, limits, true, true);
  assert.match(big, /^Видео больше 50 МБ/);
  assert.doesNotMatch(big, /Telegram/);
  assert.doesNotMatch(fileProblem({ type: 'video/quicktime', name: 'a.mov', size: 10 }, limits, true, true), /Telegram/);
});

test('длительность и размер пишутся коротко', () => {
  assert.equal(clock(34), '0:34');
  assert.equal(clock(65), '1:05');
  assert.equal(clock(3725), '1:02:05');
  assert.equal(clock(null), '0:00');
  assert.equal(fileSize(999), '1 КБ');
  assert.equal(fileSize(512_000), '512 КБ');
  assert.equal(fileSize(6_400_000), '6,4 МБ');
  assert.equal(fileSize(10_000_000), '10 МБ');
  assert.equal(fileSize(10_221_896), '10,2 МБ');
  assert.equal(fileSize(49_960_000), '50 МБ');
  assert.equal(fileSize(49_600_000), '49,6 МБ');
  assert.equal(fileSize(186_000_000), '186 МБ');
  assert.equal(fileSize(1_940_000_000), '1,9 ГБ');
});

test('на сайт ролик до 2 ГБ идёт в папку на диске, без папки — подсказка', () => {
  const big = { type: 'video/mp4', name: 'big.mp4', size: 700_000_000 };
  const huge = { type: 'video/mp4', name: 'huge.mp4', size: 2_200_000_000 };
  const ready = { ready: true, max: 2_147_483_648, hint: null };
  const absent = { ready: false, max: 2_147_483_648, hint: 'Обновите панель на сервере командой sudo stealthnet update' };
  assert.equal(fileProblem(big, limits, true, true, ready), null);
  assert.equal(bigOnDisk(big, limits, true, ready), true);
  assert.equal(bigOnDisk({ ...big, size: 40_000_000 }, limits, true, ready), false);
  assert.equal(bigOnDisk(big, limits, false, ready), false);
  assert.match(fileProblem(huge, limits, true, true, ready), /^Ролик больше 2 ГБ: сожмите/);
  assert.equal(fileProblem(big, limits, true, true, absent), absent.hint);
  assert.match(fileProblem(big, limits, true, true), /^Видео больше 50 МБ: сожмите/);
  assert.match(fileProblem(big, limits, true, false, ready), /«Только на сайте»$/);
  assert.doesNotMatch(fileProblem(big, limits, true, false, absent), /Только на сайте/);
});
