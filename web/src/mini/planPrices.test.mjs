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

const { money } = await import('../lib/format.ts');
const { stars } = await import('../cabinet/model.ts');
const { inStars, planTotal } = await import('./planPrices.ts');

const quote = { currency: 'RUB', total: { minor: 19_900, currency: 'RUB' }, stars: { total: 150 }, lines: [] };

test('до шага оплаты сумма в валюте тарифа, даже если первым способом стоят звёзды', () => {
  assert.equal(inStars(false, 'stars'), false);
  assert.equal(planTotal(false, 'stars', quote), money(quote.total));
});

test('на шаге оплаты сумма в звёздах, пока выбраны звёзды', () => {
  assert.equal(inStars(true, 'stars'), true);
  assert.equal(planTotal(true, 'stars', quote), stars(150));
});

test('другие способы оплаты показывают валюту тарифа на обоих шагах', () => {
  for (const paying of [false, true]) {
    for (const kind of ['external', 'balance', null, undefined]) {
      assert.equal(planTotal(paying, kind, quote), money(quote.total));
    }
  }
});

test('без цены в звёздах и без расчёта звёзды не появляются', () => {
  assert.equal(planTotal(true, 'stars', { ...quote, stars: null }), money(quote.total));
  assert.equal(planTotal(true, 'stars', null), '');
});
