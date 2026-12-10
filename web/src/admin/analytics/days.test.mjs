import { test } from 'node:test';
import assert from 'node:assert/strict';
import { bucketLabel, daysRows, stepsFor } from './days.ts';

const steps = (from, to) => stepsFor(from, to).map(([s]) => s);

test('шаги таблицы зависят от длины периода', () => {
  assert.deepEqual(steps('2026-12-10', '2026-12-10'), ['day']);
  assert.deepEqual(steps('2026-12-01', '2026-12-10'), ['day', 'week']);
  assert.deepEqual(steps('2025-12-10', '2026-12-10'), ['day', 'week', 'month']);
  assert.deepEqual(steps('2024-01-01', '2026-12-10'), ['week', 'month']);
  assert.deepEqual(steps('2016-01-01', '2026-12-10'), ['month']);
});

test('название строки короткое, год — только у прошлых лет', () => {
  assert.deepEqual(bucketLabel('2026-12-09', '2026-12-09', 'day', '2026-12-10'), { main: '9 декабря', week: 'ср' });
  assert.deepEqual(bucketLabel('2025-12-09', '2025-12-09', 'day', '2026-12-10'), { main: '9 дек 2025', week: 'вт' });
  assert.deepEqual(bucketLabel('2026-11-30', '2026-12-06', 'week', '2026-12-10'), { main: '30 ноя – 6 дек' });
  assert.deepEqual(bucketLabel('2026-12-07', '2026-12-10', 'week', '2026-12-10'), { main: '7 – 10 дек' });
  assert.deepEqual(bucketLabel('2026-11-01', '2026-11-30', 'month', '2026-12-10'), { main: 'Ноябрь 2026' });
});

test('в файл идут столбцы, итог, среднее и строки', () => {
  const days = {
    columns: [
      { title: 'Выручка', unit: 'money' },
      { title: 'Ушли', unit: 'count' },
    ],
    rows: [
      { from: '2026-12-07', to: '2026-12-10', live: true, cells: [30000, null] },
      { from: '2026-11-30', to: '2026-12-06', live: false, cells: [70000, 4] },
    ],
    total: [100000, 4],
    average: [70000, 4],
  };
  const plain = (v) => (v === null ? '' : String(v));
  assert.deepEqual(daysRows(days, 'week', plain), [
    ['Неделя', 'Выручка', 'Ушли'],
    ['Итого', '100000', '4'],
    ['В среднем за неделю', '70000', '4'],
    ['2026-12-07 – 2026-12-10', '30000', ''],
    ['2026-11-30 – 2026-12-06', '70000', '4'],
  ]);
});
