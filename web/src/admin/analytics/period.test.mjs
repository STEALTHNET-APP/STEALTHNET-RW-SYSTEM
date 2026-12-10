import { test } from 'node:test';
import assert from 'node:assert/strict';
import { comparablePreset, periodText, pointText, presetDates, presetFromParam, PRESETS, rollingPreset } from './period.ts';

test('«Сегодня» и «Вчера» — один день от сегодняшней даты панели', () => {
  assert.deepEqual(presetDates('today', '2026-11-27'), { from: '2026-11-27', to: '2026-11-27' });
  assert.deepEqual(presetDates('yesterday', '2026-11-27'), { from: '2026-11-26', to: '2026-11-26' });
  assert.deepEqual(presetDates('yesterday', '2026-03-01'), { from: '2026-02-28', to: '2026-02-28' });
  assert.deepEqual(presetDates('yesterday', '2026-01-01'), { from: '2025-12-31', to: '2025-12-31' });
  assert.deepEqual(presetDates('7', '2026-11-27'), { from: '2026-11-21', to: '2026-11-27' });
  assert.deepEqual(PRESETS.slice(0, 2), [
    ['today', 'Сегодня'],
    ['yesterday', 'Вчера'],
  ]);
});

test('скользящие 7, 30 и 90 дней сравниваются с предыдущими днями, а не с теми же числами месяца', () => {
  assert.deepEqual(
    PRESETS.map(([p]) => p).filter(rollingPreset),
    ['7', '30', '90'],
  );
});

test('«Всё время» начинается с первого дня, за который есть данные', () => {
  assert.deepEqual(presetDates('all', '2026-12-10', '2025-03-14'), { from: '2025-03-14', to: '2026-12-10' });
  assert.deepEqual(presetDates('all', '2026-12-10', '2026-12-10'), { from: '2026-12-10', to: '2026-12-10' });
  assert.deepEqual(presetDates('month', '2026-12-10', '2025-03-14'), { from: '2026-12-01', to: '2026-12-10' });
});

test('«Всё время» не бывает длиннее десяти лет: такой период сервер отклоняет', () => {
  const unknown = presetDates('all', '2026-12-10');
  assert.deepEqual(unknown, { from: '2016-12-13', to: '2026-12-10' });
  assert.deepEqual(presetDates('all', '2026-12-10', '1970-01-01'), unknown);
  assert.ok((Date.parse(unknown.to) - Date.parse(unknown.from)) / 86_400_000 < 3_700);
});

test('«Всё время» сравнивать не с чем', () => {
  assert.deepEqual(
    PRESETS.map(([p]) => p).filter((p) => !comparablePreset(p)),
    ['all'],
  );
});

test('период из адреса принимается только из списка', () => {
  assert.equal(presetFromParam('yesterday'), 'yesterday');
  assert.equal(presetFromParam('7'), '7');
  assert.equal(presetFromParam('custom'), null);
  assert.equal(presetFromParam('week'), null);
  assert.equal(presetFromParam(null), null);
});

test('столбик за месяц подписан месяцем и годом, за неделю — её началом', () => {
  assert.equal(pointText('2025-03-01', 'month', true), 'Март 2025');
  assert.equal(pointText('2024-12-11', 'month', true), 'Декабрь 2024');
  assert.equal(pointText('2026-03-02', 'week', false), 'Неделя с 2 марта');
  assert.equal(pointText('2025-12-29', 'week', true), 'Неделя с 29 декабря 2025');
  assert.equal(pointText('2026-03-01', 'day', false), '1 марта');
});

test('один день подписывается датой, даже первого числа', () => {
  assert.equal(periodText('2026-04-01', '2026-04-01'), '1 апреля 2026');
  assert.equal(periodText('2026-11-26', '2026-11-26'), '26 ноября 2026');
  assert.equal(periodText('2026-04-01', '2026-04-30'), 'Апрель 2026');
  assert.equal(periodText('2026-04-01', '2026-04-15'), 'Апрель 2026, по 15');
});
