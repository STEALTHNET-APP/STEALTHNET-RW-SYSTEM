import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { buildFirst, buildFriend, exampleText, firstDraft, friendDraft, friendText } = await import('./bonusModel.ts');
const { friendBonusText, levelRows, welcomeLeft, welcomeText } = await import('../../lib/referral.ts');

const plain = (text) => text.replaceAll(/[\u00a0\u202f]/g, ' ');

test('выключенные бонусы уходят как null', () => {
  const terms = { model: 'percent', first: null, friend: null };
  assert.equal(firstDraft(terms).on, false);
  assert.equal(friendDraft(terms).kind, 'none');
  assert.equal(buildFirst(firstDraft(terms)).value, null);
  assert.equal(buildFriend(friendDraft(terms)).value, null);
});

test('черновик возвращает сохранённые условия', () => {
  const terms = { model: 'percent', first: { percent: 50, payments: 2 }, friend: { kind: 'percent', percent: 20, payments: 3 } };
  assert.deepEqual(buildFirst(firstDraft(terms)), { value: terms.first, errors: {} });
  assert.deepEqual(buildFriend(friendDraft(terms)), { value: terms.friend, errors: {} });
  const days = { kind: 'days', days: 7 };
  assert.deepEqual(buildFriend(friendDraft({ model: 'gift', friend: days })), { value: days, errors: {} });
});

test('границы процентов, оплат и дней', () => {
  assert.deepEqual(Object.keys(buildFirst({ on: true, percent: '0', payments: '101' }).errors), ['percent', 'payments']);
  assert.deepEqual(buildFirst({ on: true, percent: '100', payments: '100' }).errors, {});
  assert.deepEqual(Object.keys(buildFriend({ kind: 'days', days: '366', percent: '', payments: '' }).errors), ['days']);
});

test('пример считает остаток', () => {
  const friend = { kind: 'percent', percent: 20, payments: 3 };
  const terms = { model: 'percent', levels: [30, 10, 0], first: { percent: 50, payments: 1 }, friend: null };
  assert.equal(
    plain(exampleText(terms, friend, 'RUB')),
    'С первой оплаты в 1 000 ₽: пригласившему 500 ₽, приглашённому 200 ₽, второму уровню 100 ₽. Вам остаётся 200 ₽.',
  );
  assert.equal(plain(exampleText({ ...terms, model: 'gift' }, friend, 'RUB')), 'С первой оплаты в 1 000 ₽: приглашённому 200 ₽. Вам остаётся 800 ₽.');
  assert.equal(exampleText(terms, { kind: 'days', days: 7 }, 'RUB'), null);
  assert.equal(exampleText({ ...terms, first: { percent: 90, payments: 1 } }, friend, 'RUB'), null);
});

test('тексты для клиента', () => {
  assert.deepEqual(
    levelRows([30, 10, 0]).map((r) => r.percent),
    [30, 10],
  );
  assert.deepEqual(
    levelRows([30, 10, 0], { percent: 50, payments: 3 }).map((r) => [r.label, r.percent]),
    [
      ['С первых 3 оплат друга', 50],
      ['Со следующих оплат друга', 30],
      ['С оплат их друзей', 10],
    ],
  );
  const bonus = { kind: 'percent', percent: 20, payments: 3 };
  assert.equal(friendBonusText(bonus), 'Другу тоже бонус: 20% на баланс с каждой из первых 3 оплат.');
  assert.equal(welcomeLeft({ ...bonus, left: 3 }), null);
  assert.equal(plain(welcomeLeft({ ...bonus, left: 2 })), 'Осталось с бонусом: 2 оплаты');
  assert.equal(plain(welcomeText({ kind: 'days', days: 7, left: 1 })), 'Вас пригласил друг. После первой покупки подписки добавим к ней 7 дней.');
  assert.equal(plain(friendText({ kind: 'days', days: 7 })), 'Приглашённому 7 дней к подписке после первой покупки.');
});
