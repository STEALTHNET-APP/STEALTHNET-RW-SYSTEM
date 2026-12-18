import { registerHooks } from 'node:module';
import { test } from 'node:test';
import assert from 'node:assert/strict';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { firstTarget, giftName, giftUntil, targetBody } = await import('./gifting.ts');
const first = { subscription_id: 42, number: 1, tariff: 'Стандарт', expire_at: '2027-02-14T12:00:00Z', active: true };
const third = { ...first, subscription_id: 307, number: 3 };

test('при выключенной настройке сохраняются прежние название и подпись', () => {
  const choice = { ...third, number: undefined };
  assert.equal(giftName(choice, 'bot'), 'Стандарт');
  assert.equal(giftName({ ...choice, tariff: null }), 'подписку');
  assert.equal(giftUntil(choice), 'Срок добавится к этой подписке');
});

test('одинаковый тариф и день окончания различаются по номеру из общего списка', () => {
  assert.equal(giftName(first), 'Стандарт · 1');
  assert.equal(giftName(third, 'tariff'), 'Стандарт · 3');
  assert.equal(giftName(third, 'bot'), 'Стандарт · 3');
  assert.equal(giftName(third, 'number'), 'Подписка №3');
  assert.equal(giftName({ ...first, number: undefined }, 'number'), 'Стандарт');
  assert.equal(giftUntil(first, 'bot').replaceAll('\u00a0', ' '), 'Активна до 14 февраля 2027');
  assert.equal(giftUntil(first, 'tariff').replaceAll('\u00a0', ' '), 'Активна до 14 февраля');
  assert.equal(giftUntil({ ...third, active: false }, 'bot').replaceAll('\u00a0', ' '), 'Истекла 14 февраля 2027');
  assert.equal(giftUntil({ ...third, expire_at: null }), 'Срок добавится к этой подписке');
});

test('подарок передаёт id подписки, а не её номер, и соблюдает запрет на новую', () => {
  const preview = { multi: true, current: null, choices: [first, third] };
  assert.equal(firstTarget(preview), 'new');
  assert.equal(firstTarget({ ...preview, new_allowed: false }), 42);
  assert.deepEqual(targetBody('GIFT', third.subscription_id), { code: 'GIFT', subscription_id: 307, new: false });
  assert.deepEqual(targetBody('GIFT', 'new'), { code: 'GIFT', subscription_id: null, new: true });
});
