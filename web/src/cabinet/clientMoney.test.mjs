import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    return next(specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier) ? `${specifier}.ts` : specifier, context);
  },
});

const { clientMoney, paymentHint, balanceShortfall } = await import('./clientMoney.ts');
const { amountText, paymentNote } = await import('./payments.ts');
const { planTotal } = await import('../mini/planPrices.ts');
const { inLang } = await import('../lib/i18n.ts');
const { money } = await import('../lib/format.ts');
const { stars } = await import('./model.ts');
const rub = (minor) => ({ currency: 'RUB', minor });
const old = { currency: 'RUB', appearance: {} };
const exact = { currency: 'RUB', appearance: { show_kopecks: true } };
const method = { kind: 'balance', unavailable: { type: 'insufficient_balance', balance: rub(26490), missing: rub(10) } };
const plain = (s) => s.replaceAll('\u00a0', ' ');

test('старые настройки и выключенная опция сохраняют округление, настройки панелей независимы', () => {
  for (const site of [old, { ...old, appearance: { show_kopecks: false } }]) {
    assert.equal(clientMoney(site), money);
    assert.equal(plain(paymentHint(site, method, rub(0))), 'Не хватает: на балансе 265 ₽');
    assert.equal(plain(clientMoney(exact)(rub(26490))), '264,90 ₽');
    assert.equal(plain(clientMoney(site)(rub(26490))), '265 ₽');
  }
});

test('остаток и нехватка из одного расчёта, даже когда баланс в профиле устарел', () => {
  assert.equal(plain(paymentHint(exact, method, rub(26500))), 'На балансе 264,90 ₽. Не хватает 0,10 ₽');
  assert.equal(plain(balanceShortfall(exact, method.unavailable, rub(0))), 'На балансе 264,90 ₽. Не хватает 0,10 ₽');
  assert.equal(plain(balanceShortfall(old, method.unavailable, rub(0))), 'Не хватает: на балансе 0 ₽');
  assert.equal(plain(paymentHint(exact, { kind: 'balance', unavailable: null }, rub(26500))), 'На балансе 265 ₽');
  assert.equal(plain(balanceShortfall(exact, { balance: rub(26499), missing: rub(1) })), 'На балансе 264,99 ₽. Не хватает 0,01 ₽');
});

test('целые рубли, отрицательные суммы, английский, доллары и звёзды', () => {
  const format = clientMoney(exact);
  assert.equal(plain(format(rub(0))), '0 ₽');
  assert.equal(plain(format(rub(26500))), '265 ₽');
  assert.equal(plain(format(rub(-100005))), '−1 000,05 ₽');
  assert.equal(inLang('en', () => format(rub(26490))), '₽264.90');
  const usd = { currency: 'USD', minor: 900 };
  assert.equal(clientMoney({ ...exact, currency: 'USD' }), money);
  assert.equal(format(usd, true), '$9');
  assert.equal(format(usd), '$9.00');
  assert.equal(amountText({ currency: 'XTR', minor: 15 }, format), stars(15));
  assert.equal(plain(amountText(rub(26505), format)), '265,05 ₽');
  assert.match(plain(paymentNote({ amount: rub(26505), refunded: rub(10), method: 'СБП' }, format)), /0,10 ₽ из 265,05 ₽/);
  const quote = { total: rub(26505), stars: { total: 41 } };
  assert.equal(plain(planTotal(true, 'balance', quote, format)), '265,05 ₽');
  assert.equal(planTotal(true, 'stars', quote, format), stars(41));
  const provider = { kind: 'stars', amount: { stars: 41 } };
  assert.equal(paymentHint(exact, provider, rub(0)), paymentHint(exact, { ...provider, amount: 41 }, rub(0)));
  assert.equal(paymentHint(exact, { kind: 'external', hint: 'СБП' }, rub(0)), 'СБП');
});
