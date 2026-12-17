import { test } from 'node:test';
import assert from 'node:assert/strict';
import { canUndo, notifyNote, operationState, operationTitle, ordered, orderedReport, personTitle, previewLead, reportLead, rowLine, runLabel, undoText } from './bulkBalance.ts';

const rub = (minor) => ({ minor, currency: 'RUB' });
const fmt = (value) => `${value.minor / 100} ₽`;
const person = (client_id, extra = {}) => ({ client_id, name: `Клиент ${client_id}`, telegram_username: null, telegram_id: null, email: null, ...extra });

const take = {
  missing: 1,
  clients: [
    { ...person(1), balance: rub(90_000), after: rub(40_000), in_bot: true },
    { ...person(2), balance: rub(10_000), after: null, in_bot: true },
    { ...person(3), balance: rub(50_000), after: rub(0), in_bot: false },
  ],
};

const none = { waiting: 0, done: 0, skipped: 0, cancelled: 0, undone: 0, stuck: 0 };
const report = (counts, extra = {}) => ({
  id: 'op',
  delta: rub(50_000),
  reason: 'Сбой',
  notify: false,
  created_at: '2026-12-17T10:00:00Z',
  admin: null,
  undone_at: null,
  undone_by: null,
  running: false,
  missing: 0,
  counts: { ...none, ...counts },
  ...extra,
});

test('перед списанием видно, у кого не хватит денег', () => {
  assert.equal(previewLead(take, rub(-50_000), fmt), 'Спишем у 2 клиентов по 500 ₽, всего 1000 ₽. Не хватает денег у 1 клиента: там баланс не изменится. Уже удалены или не найдены: 1.');
  assert.deepEqual(
    ordered(take.clients).map((row) => row.client_id),
    [2, 1, 3],
  );
  assert.equal(runLabel(rub(-50_000), 2, fmt), 'Списать у 2 клиентов по 500 ₽');
  assert.equal(runLabel(rub(50_000), 1, fmt), 'Начислить 1 клиенту по 500 ₽');
  assert.equal(runLabel(null, 0, fmt), 'Начислить');
  assert.equal(previewLead({ missing: 0, clients: [take.clients[1]] }, rub(-50_000), fmt), 'Ни у кого из отмеченных не хватает денег на это списание.');
});

test('про сообщение сказано, кому оно не придёт', () => {
  assert.equal(notifyNote(null), 'Клиент увидит сумму, причину — нет');
  assert.equal(notifyNote(take), 'Клиент увидит сумму, причину — нет. Без бота 1 из 2: им сообщение не придёт');
});

test('отчёт считает изменённых и пропущенных', () => {
  assert.equal(reportLead(report({ done: 3, skipped: 2 }), fmt), 'Начислено 3 клиентам по 500 ₽, всего 1500 ₽. Не изменился баланс у 2 клиентов.');
  assert.equal(reportLead(report({ done: 1, skipped: 1, waiting: 3 }, { running: true }), fmt), 'Начисляем: 2 из 5. Окно можно закрыть, операция продолжится.');
  assert.equal(reportLead(report({ skipped: 1 }, { delta: rub(-50_000) }), fmt), 'Балансы не изменились. Не изменился баланс у 1 клиента.');
});

test('отмена не обещает лишнего и повторяется для оставшихся', () => {
  const fresh = report({ done: 2 });
  assert.equal(canUndo(fresh), true);
  assert.match(undoText(fresh, fmt), /^Заберём обратно по 500 ₽ у 2 клиентов\./);
  const stuck = report({ undone: 1, stuck: 1 }, { undone_at: '2026-12-17T11:00:00Z' });
  assert.equal(canUndo(stuck), true);
  assert.equal(reportLead(stuck, fmt), 'Операция отменена: у 1 клиента забрали обратно по 500 ₽. Осталось без отмены: 1.');
  assert.equal(canUndo(report({ undone: 2 }, { undone_at: '2026-12-17T11:00:00Z' })), false);
  assert.equal(canUndo(report({ skipped: 2 })), false);
  const back = report({ done: 2 }, { delta: rub(-50_000) });
  assert.equal(undoText(back, fmt), 'Вернём по 500 ₽ 2 клиентам. Клиентам об отмене не напишем.');
});

test('строки отчёта говорят словами, что случилось', () => {
  const row = (status, problem, balance) => ({ ...person(1), status, problem, balance });
  const r = report({ done: 1 });
  assert.equal(rowLine(row('done', null, rub(60_000)), r, fmt).text, 'стало 600 ₽');
  assert.equal(rowLine(row('skipped', 'not_enough', rub(100)), r, fmt).text, 'не хватило, есть 1 ₽');
  assert.equal(rowLine(row('stuck', 'not_enough', rub(100)), r, fmt).text, 'уже потрачено, есть 1 ₽');
  assert.equal(rowLine(row('skipped', 'gone', null), r, fmt).text, 'клиент удалён');
  assert.deepEqual(
    orderedReport([
      { ...row('done', null, null), client_id: 1 },
      { ...row('stuck', null, null), client_id: 3 },
      { ...row('skipped', null, null), client_id: 2 },
    ]).map((item) => item.client_id),
    [3, 2, 1],
  );
});

test('название операции и клиента', () => {
  assert.equal(operationTitle(report({ done: 4 }), fmt), 'Начисление 4 клиентам по 500 ₽');
  assert.equal(operationState(report({ done: 4, skipped: 2 })), 'не изменилось у 2');
  assert.equal(operationState(report({ undone: 4 }, { undone_at: 'x' })), 'отменена');
  assert.equal(personTitle(person(7, { name: null, telegram_username: 'alex' })), '@alex');
  assert.equal(personTitle(person(7, { name: ' ', email: 'alex@example.com' })), 'alex@example.com');
  assert.equal(personTitle(person(7, { name: null })), '№7');
});
