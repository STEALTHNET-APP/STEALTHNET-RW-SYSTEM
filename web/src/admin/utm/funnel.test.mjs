import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ageDays, ageText, costOf, early, funnel, payback, paybackText } from './funnel.ts';

const rows = (steps) => steps.map((s) => [s.title, s.value, s.share]);

test('доли шагов считаются от пришедших, а не от прошлого шага', () => {
  assert.deepEqual(rows(funnel({ registrations: 20, trials: 10, connected: 12, paid: 5 }, true)), [
    ['Пришли', 20, null],
    ['Попробовали', 10, 50],
    ['Подключились', 12, 60],
    ['Оплатили', 5, 25],
  ]);
});

test('без пробного периода шаг «попробовали» не показывается', () => {
  assert.deepEqual(
    funnel({ registrations: 4, trials: 0, connected: 3, paid: 1 }, false).map((s) => s.key),
    ['arrived', 'connected', 'paid'],
  );
});

test('без пришедших доли пустые, а не деление на ноль', () => {
  assert.deepEqual(rows(funnel({ registrations: 0, trials: 0, connected: 0, paid: 0 }, true)).map((r) => r[2]), [null, null, null, null]);
});

test('метке меньше 30 дней — рано судить, дни склоняются', () => {
  const now = Date.parse('2026-11-18T12:00:00Z');
  assert.equal(ageDays('2026-11-06T10:00:00Z', now), 12);
  assert.equal(ageDays('2026-11-19T10:00:00Z', now), 0);
  assert.equal(ageDays(null, now), null);
  assert.equal(early(12), true);
  assert.equal(early(30), false);
  assert.equal(early(null), false);
  assert.equal(ageText(1), '1 день');
  assert.equal(ageText(22), '22 дня');
  assert.equal(ageText(11), '11 дней');
  assert.equal(ageText(45), '45 дней');
});

test('окупаемость считается от расхода и всей выручки пришедших', () => {
  const p = payback(5_000_000, { registrations: 200, paid: 20, revenue_all: 3_200_000 });
  assert.deepEqual(p, { spent: 5_000_000, perArrived: 25_000, perPaid: 250_000, returned: 3_200_000, share: 64 });
  const rub = (minor) => `${minor / 100} ₽`;
  assert.equal(paybackText(p, rub), 'Вернулось 32000 ₽ из 50000 ₽, до окупаемости 18000 ₽.');
  assert.equal(paybackText(payback(1000, { registrations: 1, paid: 1, revenue_all: 1500 }), rub), 'Окупилась: вернулось 15 ₽, на 5 ₽ больше, чем потрачено.');
  assert.equal(paybackText(payback(1000, { registrations: 1, paid: 1, revenue_all: 1000 }), rub), 'Окупилась: вернулось ровно 10 ₽.');
});

test('без пришедших и оплативших цена клиента не считается', () => {
  const p = payback(10_000, { registrations: 0, paid: 0 });
  assert.equal(p.perArrived, null);
  assert.equal(p.perPaid, null);
  assert.equal(p.share, 0);
  assert.equal(paybackText(p, (m) => String(m)), 'Выручки пока нет: до окупаемости 10000.');
});

test('окупаемость берёт расходы по датам, а без них — бюджет', () => {
  const budget = { minor: 500_000, currency: 'RUB' };
  const amount = { minor: 320_000, currency: 'RUB' };
  assert.equal(costOf({ link: { budget }, spent: { amount, count: 2 } }), amount);
  assert.equal(costOf({ link: { budget }, spent: { amount: { minor: 0, currency: 'RUB' }, count: 0 } }), budget);
  assert.equal(costOf({ link: { budget } }), budget);
  assert.equal(costOf({ link: {} }), undefined);
});
