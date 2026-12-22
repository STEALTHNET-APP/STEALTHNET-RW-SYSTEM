import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    return next(specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier) ? `${specifier}.ts` : specifier, context);
  },
});

const { bonusAmount, bonusPlace, bonusState, bonusTitle } = await import('./payments.ts');

const row = (kind, minor) => ({ kind, created_at: '2026-12-04T12:00:00Z', amount: { minor, currency: 'RUB' } });
const plain = (value) => String(value.minor);

test('снятый бонус показан со знаком минус', () => {
  const taken = row('referral_welcome_reversal', -10_000);
  assert.equal(bonusAmount(taken, plain), '−10000');
  assert.equal(bonusTitle(taken.kind), 'Бонус за приглашение снят');
  assert.equal(bonusState(taken), 'Возврат');
  assert.equal(bonusPlace(taken), 'с баланса');
});

test('начисленный бонус показан со знаком плюс', () => {
  const given = row('referral_welcome', 20_000);
  assert.equal(bonusAmount(given, plain), '+20000');
  assert.equal(bonusState(given), 'Начислено');
  assert.equal(bonusPlace(given), 'на баланс');
});
