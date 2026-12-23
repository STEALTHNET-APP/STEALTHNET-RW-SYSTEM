import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { aliasText, conversionText, detailText, filters, friendTitle, joinFriends, monthTitle, restLines, rewardText } = await import('./invited.ts');

const rub = (minor) => ({ minor, currency: 'RUB' });
const money = (value) => `${value.minor / 100} ₽`;
const friend = (more = {}) => ({ alias: 4827, name: null, month: '2026-11', status: 'active', payments: 2, earned: rub(15000), gift: null, ...more });
const counts = (more = {}) => ({ active: 0, unpaid: 0, trial: 0, expired: 0, nothing: 0, deleted: 0, ...more });

test('конверсия не округляется до нуля и до ста', () => {
  const share = (paid, invited) => conversionText({ paid, invited, active: 0 });
  assert.equal(share(0, 0), '—');
  assert.equal(share(0, 7), '0%');
  assert.equal(share(18, 25), '72%');
  assert.equal(share(1, 1000), '<1%');
  assert.equal(share(999, 1000), '99%');
  assert.equal(share(3, 3), '100%');
});

test('месяц и имя приглашённого', () => {
  assert.equal(monthTitle('2026-12'), 'Декабрь 2026');
  assert.equal(monthTitle('2026-13'), '2026-13');
  assert.equal(aliasText(4827), 'Участник 4827');
  assert.equal(friendTitle({ alias: 4827, name: 'Марина' }), 'Марина');
});

test('пустые отборы скрыты, выбранный остаётся', () => {
  const keys = (list) => list.map((f) => `${f.key}:${f.count}`);
  assert.deepEqual(keys(filters(counts({ active: 3, nothing: 2, deleted: 4 }), 'all')), ['all:5', 'active:3', 'nothing:2']);
  assert.deepEqual(keys(filters(counts({ active: 3 }), 'trial')), ['all:3', 'active:3', 'trial:0']);
});

test('начисление и подарок', () => {
  const plain = (text) => text.replaceAll('\u00a0', ' ');
  const issued = { days: 30, plan: null, waiting: false };
  assert.equal(rewardText(friend(), false, money), '150 ₽');
  assert.equal(rewardText(friend({ earned: rub(0) }), false, money), '0 ₽');
  assert.equal(rewardText(friend({ earned: rub(0) }), true, money), '—');
  assert.equal(plain(rewardText(friend({ earned: rub(0), gift: issued }), true, money)), '30 дней');
  assert.equal(rewardText(friend({ earned: rub(0), gift: { ...issued, waiting: true } }), false, money), 'ждёт выдачи');
  assert.equal(plain(detailText(friend({ gift: issued }), true, money)), '2 оплаты подписки, считая продления. Вам начислено 150 ₽. Подарок вам: 30 дней.');
  assert.equal(detailText(friend({ payments: 0, earned: rub(0) }), true, money), 'Оплат подписки нет.');
  assert.equal(detailText(friend({ payments: 0, earned: rub(0) }), false, money), 'Оплат подписки нет. Вам начислено 0 ₽.');
});

test('остаток показывает только ненулевое', () => {
  const rest = { deeper: rub(34000), other: rub(0) };
  assert.deepEqual(restLines({ rest, counts: counts() }, money), ['С оплат друзей ваших друзей: 340 ₽']);
  assert.equal(restLines({ rest: { deeper: rub(0), other: rub(100) }, counts: counts({ deleted: 2 }) }, money).length, 2);
});

test('страницы склеиваются без повторов', () => {
  const list = joinFriends([friend()], [friend(), friend({ alias: 1000 })]);
  assert.deepEqual(list.map((f) => f.alias), [4827, 1000]);
});
