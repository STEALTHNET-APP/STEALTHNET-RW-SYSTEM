import assert from 'node:assert/strict';
import test from 'node:test';
import { formProblem, monthText, moved, newKey, percent, progress, sliceRows, totalOf, writeLink } from './model.ts';

const limits = { days: 30, options_min: 2, options_max: 6, title: 64, reply: 1000, again_days: 60, earlier_days: [30] };
const text = (ru) => ({ ru, en: '' });
const form = () => ({
  question: text('Почему?'),
  options: [
    { key: 'a', title: text('Дорого'), reply: text('Спасибо'), then: 'thanks' },
    { key: 'b', title: text('Другое'), reply: text('Напишите'), then: 'words' },
  ],
  thanks: text('Спасибо'),
  days: 1,
  trials: false,
});

test('форма подсказывает, что не заполнено', () => {
  assert.equal(formProblem(form(), limits), null);
  assert.match(formProblem({ ...form(), days: 0 }, limits), /от 1 до 30/);
  assert.match(formProblem({ ...form(), days: Number.NaN }, limits), /от 1 до 30/);
  assert.equal(formProblem({ ...form(), question: text(' ') }, limits), 'Напишите вопрос');
  const same = form();
  same.options[1].title.ru = ' ДОРОГО ';
  assert.equal(formProblem(same, limits), 'Надписи вариантов повторяются');
  const mute = form();
  mute.options[1].reply.ru = '';
  assert.match(formProblem(mute, limits), /Вариант 2/);
});

test('порядок вариантов и новый код', () => {
  assert.deepEqual(moved(['a', 'b', 'c'], 2, 0), ['c', 'a', 'b']);
  assert.deepEqual(moved(['a', 'b'], 0, -1), ['a', 'b']);
  assert.equal(newKey(['own1', 'price']), 'own2');
});

test('разбивка причины по тарифам и месяцам', () => {
  const rows = sliceRows(
    [
      { tariff: 'Базовый', asked: 9, answered: 4, answers: { price: 3, later: 1 } },
      { tariff: 'Тихий', asked: 2, answered: 0, answers: {} },
      { month: '2026-12-01', asked: 3, answered: 2, answers: { later: 2 } },
    ],
    'price',
  );
  assert.deepEqual(rows, [
    { label: 'Базовый', hits: 3, answered: 4 },
    { label: 'Декабрь 2026', hits: 0, answered: 2 },
  ]);
  assert.deepEqual(totalOf(rows), { hits: 3, answered: 6 });
  assert.equal(percent(1, 0), 0);
  assert.equal(percent(1, 3), 33);
  assert.equal(monthText('2027-01-01'), 'Январь 2027');
});

test('ссылка на рассылку по ответу', () => {
  assert.equal(writeLink('price', 'Дорого & долго'), `/admin/m/broadcast/new?leaving=price&reason=${new URLSearchParams({ x: 'Дорого & долго' }).toString().slice(2)}`);
});

test('счётчик отправки показывает дошедшие вопросы, пока не уйдут все', () => {
  const run = { state: 'running', total: 6, queued: 0, sent: 0, blocked: 0, failed: 0, waiting: 0 };
  assert.equal(progress(null), null);
  assert.deepEqual(progress(run), { passed: 0, total: 6 });
  assert.deepEqual(progress({ ...run, state: 'done', queued: 6, sent: 2, blocked: 1, failed: 1, waiting: 2 }), { passed: 4, total: 6 });
  assert.deepEqual(progress({ ...run, total: 600, queued: 500, sent: 120, waiting: 380 }), { passed: 120, total: 600 });
  assert.equal(progress({ ...run, state: 'done', queued: 5, sent: 4, failed: 1 }), null);
  assert.equal(progress({ ...run, state: 'stopped', sent: 1 }), null);
});
