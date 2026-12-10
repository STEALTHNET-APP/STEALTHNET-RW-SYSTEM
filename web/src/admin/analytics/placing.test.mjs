import { test } from 'node:test';
import assert from 'node:assert/strict';
import { inPeriod, manyYears, placeMarks, shortList, tipLeft } from './placing.ts';

const mark = (day, text) => ({ day, kind: 'own', text });
const points = (...days) => days.map((at) => ({ at, value: 1 }));
const texts = (placed) => [...placed].map(([i, list]) => [i, list.map((m) => m.text)]);

test('отметка встаёт под свой день, а при шаге в неделю или месяц — под тот столбик, куда день попал', () => {
  const newest = [mark('2026-04-20', 'в'), mark('2026-04-03', 'б'), mark('2026-04-01', 'а')];
  assert.deepEqual(texts(placeMarks(points('2026-04-01', '2026-04-02', '2026-04-03'), newest)), [
    [0, ['а']],
    [2, ['б', 'в']],
  ]);
  assert.deepEqual(texts(placeMarks(points('2026-03-30', '2026-04-06', '2026-04-13', '2026-04-20'), newest)), [
    [0, ['а', 'б']],
    [3, ['в']],
  ]);
  assert.deepEqual(texts(placeMarks(points('2026-03-01', '2026-04-01', '2026-05-01'), newest)), [[1, ['а', 'б', 'в']]]);
});

test('отметка раньше первого столбика не теряется, а без столбиков точек нет', () => {
  assert.deepEqual(texts(placeMarks(points('2026-04-05'), [mark('2026-04-02', 'а')])), [[0, ['а']]]);
  assert.equal(placeMarks([], [mark('2026-04-02', 'а')]).size, 0);
});

test('отметки прошлого выбранного периода не попадают на новый график', () => {
  const all = [mark('2026-03-31', 'до'), mark('2026-04-01', 'край'), mark('2026-04-30', 'край2'), mark('2026-05-01', 'после')];
  assert.deepEqual(inPeriod(all, '2026-04-01', '2026-04-30').map((m) => m.text), ['край', 'край2']);
});

test('в подсказке не больше пяти строк, а подсказка встаёт сбоку от столбика', () => {
  const many = (n) => Array.from({ length: n }, (_, i) => mark('2026-04-01', String(i)));
  assert.deepEqual([shortList(many(5)).shown.length, shortList(many(5)).more], [5, 0]);
  assert.deepEqual([shortList(many(9)).shown.length, shortList(many(9)).more], [4, 5]);
  assert.equal(tipLeft(20, 200, 640), 46);
  assert.equal(tipLeft(600, 200, 640), 374);
  assert.equal(tipLeft(100, 200, 240), 0);
  assert.equal(manyYears('2025-12-01', '2026-01-31'), true);
  assert.equal(manyYears('2026-01-01', '2026-01-31'), false);
});
