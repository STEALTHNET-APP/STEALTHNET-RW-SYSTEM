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

const { boughtText, missing, onceLine, revenueText, ruleLine, shareText } = await import('./sales.ts');

const sales = (more) => ({ reached: 1240, buyers: 37, before: 21, revenue: 1_850_000, counting: false, ...more });
const plain = (text) => text.replaceAll('\u00a0', ' ');

test('строка рассылки: сколько купили и на какую сумму', () => {
  assert.equal(plain(onceLine(sales(), 'RUB')), 'Купили 37 на 18 500 ₽');
  assert.equal(plain(onceLine(sales({ counting: true }), 'RUB')), 'Купили 37 на 18 500 ₽, ещё считаем');
  assert.equal(plain(onceLine(sales({ buyers: 0, revenue: 0 }), 'RUB')), 'Купили 0');
});

test('без права на деньги сумма не показывается', () => {
  const hidden = sales({ revenue: undefined });
  assert.equal(revenueText(hidden, 'RUB'), null);
  assert.equal(boughtText(hidden, 'RUB'), 'купили 37');
});

test('строка правила: за всё время и за месяц', () => {
  const rule = { id: 1, total: sales(), recent: sales({ buyers: 5, revenue: 250_000 }) };
  assert.equal(plain(ruleLine(rule, 'RUB')), 'купили 37 на 18 500 ₽, за 30 дней 5 на 2 500 ₽');
  assert.equal(plain(ruleLine({ ...rule, recent: sales({ buyers: 0, revenue: 0 }) }, 'RUB')), 'купили 37 на 18 500 ₽, за 30 дней 0');
  assert.equal(ruleLine({ ...rule, total: sales({ buyers: 0, revenue: 0 }) }, 'RUB'), 'купили 0');
});

test('доля купивших', () => {
  assert.equal(plain(shareText(37, 1240)), '3 %');
  assert.equal(plain(shareText(8, 240)), '3,3 %');
  assert.equal(plain(shareText(120, 240)), '50 %');
  assert.equal(plain(shareText(0, 240)), '0 %');
  assert.equal(shareText(0, 0), '—');
});

test('с сервера запрашиваются только новые рассылки', () => {
  assert.deepEqual(missing([1, 2, 3], [2]), [1, 3]);
  assert.equal(missing(Array.from({ length: 500 }, (_, n) => n), []).length, 200);
});
