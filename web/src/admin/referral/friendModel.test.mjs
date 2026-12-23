import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    return next(specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier) ? `${specifier}.ts` : specifier, context);
  },
});

const { draftOf, friendCardText, friendOf, friendProblem, friendTermsText, invitedNote, sample, savedText } = await import('./friendModel.ts');

const zone = { offset_minutes: 180, now: '2026-12-23T10:00:00Z' };
const flat = (text) => text.replaceAll('\u00a0', ' ');
const friend = { percent: 10, payments: 3, days: 90, ends_at: null, until: null };

test('сохранённая скидка открывается в окне и собирается обратно', () => {
  const { until, ...body } = friend;
  assert.equal(until, null);
  assert.deepEqual(friendOf(draftOf(friend, zone), zone), body);
  assert.equal(friendOf(draftOf(null, zone), zone), null);
  const first = draftOf({ ...friend, payments: 1, days: null }, zone);
  assert.deepEqual([first.scope, first.term], ['first', 'none']);
  assert.equal(draftOf({ ...friend, payments: null }, zone).scope, 'all');
});

test('дата — последний день скидки по часовому поясу панели', () => {
  const draft = { ...draftOf(friend, zone), term: 'date', date: '2027-03-23' };
  const saved = friendOf(draft, zone);
  assert.equal(saved.ends_at, '2027-03-23T20:59:59.000Z');
  assert.equal(saved.days, null);
  assert.equal(draftOf(saved, zone).date, '2027-03-23');
});

test('ошибки окна названы словами, прошедшую дату без изменений оставляем', () => {
  const draft = draftOf(friend, zone);
  assert.equal(friendProblem(draft, zone), null);
  assert.equal(friendProblem({ ...draft, percent: '' }, zone), 'Укажите размер скидки');
  assert.equal(flat(friendProblem({ ...draft, percent: '91' }, zone)), 'Скидка от 1 до 90 %');
  assert.equal(friendProblem({ ...draft, payments: '0' }, zone), 'Число оплат от 1 до 100');
  assert.equal(friendProblem({ ...draft, days: '4000' }, zone), 'Число дней от 1 до 3650');
  const past = { ...draft, term: 'date', date: '2026-12-01' };
  assert.equal(friendProblem(past, zone), 'Эта дата уже прошла');
  const before = friendOf(past, zone);
  assert.equal(friendProblem(past, zone, before), null);
  assert.equal(friendOf(past, zone, before).ends_at, before.ends_at);
  assert.equal(friendProblem({ ...draft, on: false, percent: 'x' }, zone), null);
});

test('условия коротко в таблице и полно в карточке', () => {
  assert.equal(flat(friendTermsText(friend)), 'первые 3 оплаты, 90 дней');
  assert.equal(friendTermsText({ ...friend, payments: 1, days: null }), 'первая оплата');
  assert.equal(friendTermsText({ ...friend, payments: null, days: null, until: 'до 23 марта' }), 'все оплаты, до 23 марта');
  assert.equal(flat(friendCardText(friend)), 'Скидка на первые 3 оплаты, 90 дней с регистрации');
});

test('пример и подписи считают деньги и друзей', () => {
  assert.deepEqual(sample(10, 30), { full: 100000, discounted: 90000, reward: 27000 });
  const draft = draftOf(friend, zone);
  assert.equal(flat(invitedNote(draft, 48)), '48 друзей. Без отметки их цены не изменятся. Уже сделанные покупки идут в счёт');
  assert.equal(flat(invitedNote({ ...draft, on: false }, 1)), '1 друг. Без отметки выданные скидки останутся');
  assert.equal(savedText({ granted: 0, changed: 0, revoked: 0 }), 'Условия сохранены');
  assert.equal(flat(savedText({ granted: 2, changed: 3, revoked: 0 })), 'Условия сохранены, цены изменились у 5 друзей');
});
