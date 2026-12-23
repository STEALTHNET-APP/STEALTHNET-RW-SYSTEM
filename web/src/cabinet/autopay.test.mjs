import assert from 'node:assert/strict';
import { test } from 'node:test';
import { autopayKey, autopayOn, methodToPay } from './autopay.ts';

const month = { provider: 'antilopay', method: 'sbp', renewal: { amount: { minor: 29900, currency: 'RUB' }, every: 'раз в месяц', note: '' } };
const year = { ...month, renewal: { ...month.renewal, amount: { minor: 249000, currency: 'RUB' }, every: 'раз в год' } };
const plain = { provider: 'platega', method: 'sbp' };

test('без отметки оплата остаётся разовой', () => {
  assert.equal(autopayOn(month, null), false);
  assert.equal(methodToPay(month, null), 'sbp');
});

test('с отметкой уходит оплата с автопродлением', () => {
  assert.equal(methodToPay(month, autopayKey(month)), 'subscription');
});

test('согласие на одну сумму не переносится на другой срок', () => {
  assert.equal(autopayOn(year, autopayKey(month)), false);
  assert.equal(methodToPay(year, autopayKey(month)), 'sbp');
});

test('у способа без автопродления отметки нет', () => {
  assert.equal(autopayKey(plain), null);
  assert.equal(autopayOn(plain, null), false);
  assert.equal(methodToPay(plain, autopayKey(month)), 'sbp');
  assert.equal(methodToPay({ provider: 'cryptobot', method: null }, null), undefined);
});
