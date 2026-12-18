import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

process.env.TZ = 'Asia/Vladivostok';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { blankDraft, contractsNote, dayText, draftBody, draftPercent, draftProblem, endsAt, lastDay, originText, ownReason, splitDiscounts, stateText, tariffsText, termsText } = await import('./discountModel.ts');

const view = { offset_minutes: 180, now: '2026-12-16T22:30:00Z' };
const plain = (text) => text?.replaceAll(' ', ' ') ?? null;
const discount = (extra = {}) => ({
  id: 1,
  percent: 20,
  once: true,
  tariff_ids: [],
  ends_at: null,
  source: 'admin',
  reason: null,
  admin: 'support@example.com',
  created_at: '2026-12-16T15:30:00Z',
  revoked_at: null,
  used: 0,
  held: 0,
  last_used_at: null,
  state: 'active',
  ...extra,
});

test('срок заканчивается в конце дня по поясу панели', () => {
  const draft = { ...blankDraft(), percent: '20' };
  assert.equal(endsAt(draft, view), null);
  assert.equal(endsAt({ ...draft, term: 'week' }, view), '2026-12-24T20:59:59.000Z');
  assert.equal(endsAt({ ...draft, term: 'month' }, view), '2027-01-16T20:59:59.000Z');
  assert.equal(endsAt({ ...draft, term: 'date', date: '2027-02-14' }, view), '2027-02-14T20:59:59.000Z');
  assert.equal(endsAt({ ...draft, term: 'date', date: '' }, view), null);
  assert.equal(endsAt({ ...draft, term: 'date', date: '2026-12-17' }, { ...view, offset_minutes: -300 }), '2026-12-18T04:59:59.000Z');
  assert.equal(plain(dayText('2026-12-24T20:59:59.000Z', view)), '24 декабря');
  assert.equal(plain(dayText('2027-02-14T20:59:59.000Z', view)), '14 февраля 2027');
});

test('последний день совпадает с тем, что написали клиенту', () => {
  assert.equal(plain(lastDay('2026-12-23T20:59:59Z', view)), '23 декабря');
  assert.equal(plain(lastDay('2026-12-23T21:00:00Z', view)), '23 декабря');
  assert.equal(plain(lastDay('2026-12-23T21:00:01Z', view)), '24 декабря');
  assert.equal(plain(termsText(discount({ ends_at: '2026-12-23T21:00:00Z' }), view)), 'на одну оплату, до 23 декабря');
});

test('размер скидки — от 1 до 90', () => {
  for (const [text, expected] of [
    ['', null],
    ['0', null],
    ['1', 1],
    ['90', 90],
    ['91', null],
    ['5.5', null],
  ]) {
    assert.equal(draftPercent({ ...blankDraft(), percent: text }), expected, text);
  }
});

test('подсказка говорит, чего не хватает', () => {
  const ok = { ...blankDraft(), percent: '20' };
  assert.equal(draftProblem(ok, view), null);
  assert.equal(draftProblem(blankDraft(), view), 'Укажите размер скидки');
  assert.equal(plain(draftProblem({ ...ok, percent: '95' }, view)), 'Скидка — от 1 до 90 %');
  assert.equal(draftProblem({ ...ok, picked: true }, view), 'Отметьте хотя бы один тариф');
  assert.equal(draftProblem({ ...ok, picked: true, tariffs: [3] }, view), null);
  assert.equal(draftProblem({ ...ok, term: 'date' }, view), 'Выберите дату');
  assert.equal(draftProblem({ ...ok, term: 'date', date: '2026-12-16' }, view), 'Эта дата уже прошла');
  assert.equal(draftProblem({ ...ok, term: 'date', date: '2026-12-17' }, view), null);
});

test('в запрос не попадают снятые тарифы и пустая причина', () => {
  const draft = { ...blankDraft(), percent: '20', tariffs: [3, 5], reason: '  ' };
  assert.deepEqual(draftBody(draft, view, 'k', true), { percent: 20, once: true, tariff_ids: [], ends_at: null, reason: null, request_id: 'k', notify: true });
  assert.deepEqual(draftBody({ ...draft, picked: true, once: false, reason: ' Сбой ' }, view, 'k', false), {
    percent: 20,
    once: false,
    tariff_ids: [3, 5],
    ends_at: null,
    reason: 'Сбой',
    request_id: 'k',
    notify: false,
  });
});

test('строка скидки говорит об условиях, тарифах и том, откуда она', () => {
  assert.equal(termsText(discount(), view), 'на одну оплату');
  assert.equal(plain(termsText(discount({ once: false, ends_at: '2026-12-24T20:59:59Z' }), view)), 'на все оплаты, до 24 декабря');
  const tariffs = [
    { id: 3, name: 'Стандарт', on_sale: true },
    { id: 5, name: 'Безлимит', on_sale: false },
  ];
  assert.equal(tariffsText(discount(), tariffs), null);
  assert.equal(tariffsText(discount({ tariff_ids: [3] }), tariffs), 'Тариф: Стандарт');
  assert.equal(tariffsText(discount({ tariff_ids: [5, 9] }), tariffs), 'Тарифы: Безлимит, №9');
  assert.equal(plain(originText(discount(), view)), 'support@example.com, 17 декабря');
  assert.equal(plain(originText(discount({ admin: null }), view)), '17 декабря');
  assert.equal(plain(originText(discount({ source: 'auto', admin: null }), view)), 'Из авторассылки, 17 декабря');
  assert.equal(plain(originText(discount({ source: 'auto', admin: null, reason: 'Давно не покупал' }), view)), 'Из авторассылки «Давно не покупал», 17 декабря');
  assert.equal(ownReason(discount({ source: 'auto', reason: 'Давно не покупал' })), null);
  assert.equal(ownReason(discount({ reason: 'Сбой' })), 'Сбой');
  assert.equal(plain(originText(discount({ source: 'import', admin: null }), view)), 'Из прежней панели, 17 декабря');
  assert.equal(plain(originText(discount({ source: 'module', admin: null, reason: 'Модуль «Лови сигнал»: Разовая скидка 5%' }), view)), 'Модуль «Лови сигнал»: Разовая скидка 5%, 17 декабря');
  assert.equal(plain(originText(discount({ source: 'module', admin: null }), view)), 'От внешнего модуля, 17 декабря');
  assert.equal(ownReason(discount({ source: 'module', reason: 'Модуль «Лови сигнал»' })), null);
});

test('состояние видно у занятой, использованной, отозванной и просроченной', () => {
  assert.equal(stateText(discount(), view), null);
  assert.equal(stateText(discount({ held: 1 }), view), 'Стоит в неоплаченном счёте');
  assert.equal(plain(stateText(discount({ once: false, used: 2 }), view)), 'Использована 2 раза');
  assert.equal(plain(stateText(discount({ state: 'used', used: 1, last_used_at: '2026-12-16T10:00:00Z' }), view)), 'Использована 16 декабря');
  assert.equal(plain(stateText(discount({ state: 'revoked', revoked_at: '2026-12-16T10:00:00Z' }), view)), 'Отозвана 16 декабря');
  assert.equal(plain(stateText(discount({ state: 'expired', ends_at: '2026-12-10T20:59:59Z' }), view)), 'Срок вышел 10 декабря');
});

test('действующие и прошлые скидки разделены', () => {
  const list = [discount({ id: 1 }), discount({ id: 2, state: 'used' }), discount({ id: 3, state: 'revoked' })];
  const { active, past } = splitDiscounts({ ...view, discounts: list, tariffs: [], contracts: [] });
  assert.deepEqual(active.map((d) => d.id), [1]);
  assert.deepEqual(past.map((d) => d.id), [2, 3]);
});

test('про автосписание платёжки предупреждаем, только когда оно есть', () => {
  assert.equal(contractsNote([]), null);
  assert.match(contractsNote(['Lava.top', 'Platega']), /через Lava\.top и Platega: там сумма фиксированная/);
});
