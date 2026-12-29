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

const { bonusLine } = await import('./bonusModel.ts');
const rub = (minor) => ({ minor, currency: 'RUB' });
const flat = (line) => Object.fromEntries(Object.entries(line).map(([key, value]) => [key, value.replace(/\u00a0/g, ' ')]));
const order = { id: 'o', kind: 'new', status: 'fulfilled', label: null, tariff_id: 1, tariff_name: 'Стандарт', days: 30, months: 1, extra_devices: 0, total: rub(60000) };
const at = new Date(2025, 6, 7, 14, 5).toISOString();
const own = { at, level: 1, amount: rub(12000), granted: rub(12000), reversed: rub(0), source: { percent: 20, payment: { number: 41, amount: rub(60000) }, order } };

test('у начисления видно когда, за какую оплату и какой процент', () => {
  const line = flat(bonusLine(own));
  assert.equal(line.when, '7 июля 2025, 14:05');
  assert.match(line.what, /^Оплата «Стандарт» на .+, 600 ₽ · 20%$/);
  assert.equal(line.back, '');
});

test('у начисления до переноса есть только дата, а снятое после возврата названо', () => {
  assert.deepEqual(flat(bonusLine({ ...own, source: null })), { when: '7 июля 2025, 14:05', what: 'Начислено до переноса', back: '' });
  assert.equal(flat(bonusLine({ ...own, source: null, level: 2 })).what, 'Начислено до переноса · уровень 2');
  assert.equal(flat(bonusLine({ ...own, amount: rub(9000), reversed: rub(3000) })).back, 'Начислено 120 ₽, снято из-за возврата 30 ₽');
});
