import { test } from 'node:test';
import assert from 'node:assert/strict';
import { historyRows } from './paymentRows.ts';

const payment = (id, created_at) => ({ id, created_at });
const bonus = (kind, created_at) => ({ kind, created_at, amount: { minor: 5_000, currency: 'RUB' } });
const shape = (rows) => rows.map((row) => (row.kind === 'payment' ? row.payment.id : row.bonus.kind));

const newer = payment('p3', '2026-12-04T12:00:00Z');
const middle = payment('p2', '2026-12-02T12:00:00Z');
const older = payment('p1', '2026-11-20T12:00:00Z');
const email = bonus('email_bonus', '2026-12-03T09:00:00Z');
const channel = bonus('channel_bonus', '2026-11-01T09:00:00Z');

test('бонус встаёт между оплатами по времени', () => {
  assert.deepEqual(shape(historyRows([newer, middle, older], [channel, email], false)), ['p3', 'email_bonus', 'p2', 'p1', 'channel_bonus']);
});

test('бонус старше загруженных оплат ждёт следующей страницы', () => {
  assert.deepEqual(shape(historyRows([newer, middle], [channel, email], true)), ['p3', 'email_bonus', 'p2']);
  assert.deepEqual(shape(historyRows([newer, middle, older], [channel, email], false)).at(-1), 'channel_bonus');
});

test('без оплат видны одни бонусы', () => {
  assert.deepEqual(shape(historyRows([], [email, channel], false)), ['email_bonus', 'channel_bonus']);
  assert.deepEqual(historyRows([], [], false), []);
});

test('порядок оплат не меняется', () => {
  const same = payment('p0', '2026-12-04T12:00:00Z');
  assert.deepEqual(shape(historyRows([newer, same, middle], [], false)), ['p3', 'p0', 'p2']);
});
