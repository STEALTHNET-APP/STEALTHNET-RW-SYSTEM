import { test } from 'node:test';
import assert from 'node:assert/strict';
import { passed, pathRows, sinceText, writeQuery } from './path.ts';

const row = (key, title, total, channels, stop) => ({ key, title, total, channels, ...(stop ? { stop } : {}) });
const rows = [
  row('opened', 'Открыли тарифы', 100, [60, 40, 10], { key: 'opened', count: 30, text: 'не выбрали тариф', lost: true, most: true }),
  row('picked', 'Выбрали тариф и срок', 70, [50, 20, 1]),
];

test('доля шага считается от прошлого шага, заметно худший канал отмечен', () => {
  assert.deepEqual(passed(rows, 0, 0), { share: null, low: false });
  assert.deepEqual(passed(rows, 1, 0), { share: 70, low: false });
  assert.deepEqual(passed(rows, 1, 2), { share: 50, low: true });
  assert.equal(passed(rows, 1, 3).low, false);
  assert.equal(passed([row('a', 'А', 0, [0]), row('b', 'Б', 0, [0])], 1, 0).share, null);
});

test('про начало записи шагов говорится, только пока оно видно', () => {
  const day = (iso) => `<${iso}>`;
  const base = { first: rows, again: [], channels: [] };
  assert.match(sinceText({ ...base, complete: false }, day), /после обновления/);
  assert.match(sinceText({ ...base, complete: false, since: '2026-12-10' }, day), /с <2026-12-10>/);
  assert.match(sinceText({ ...base, complete: true, since: '2026-12-10' }, day), /с <2026-12-10>, поэтому/);
  assert.equal(sinceText({ ...base, complete: true }, day), null);
});

test('кнопка «Написать им» передаёт отбор целиком', () => {
  const path = { stop: 'lapsed', from: '2026-09-01', to: '2026-11-30', offset: 180 };
  assert.deepEqual(JSON.parse(new URLSearchParams(writeQuery(path)).get('path')), path);
});

test('выгрузка содержит оба пути', () => {
  const out = pathRows({
    journey: {
      steps: [
        { key: 'came', title: 'Пришли', value: 10, share: 100, passed: 75.5, stops: [{ key: 'came', count: 2, text: 'ничего не сделали', lost: true, most: true }] },
        { key: 'paid', title: 'Оплатили', value: 4, share: 40, stops: [] },
      ],
    },
    purchases: { first: rows, again: [], channels: ['Бот', 'Кабинет', 'Мини-приложение'], complete: true },
  });
  assert.deepEqual(out[2], ['Пришли', 10, '100,0', '', '', '']);
  assert.deepEqual(out[3], ['', '', '', '', 'ничего не сделали', 2]);
  assert.deepEqual(out[4], ['Оплатили', 4, '40,0', '75,5', '', '']);
  assert.deepEqual(out.find((r) => r[0] === 'Открыли тарифы'), ['Открыли тарифы', 100, 60, 40, 10, 'не выбрали тариф', 30]);
  assert.ok(out.some((r) => r[0] === 'Путь покупки: продление'));
});
