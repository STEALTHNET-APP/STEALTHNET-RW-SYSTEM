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

const { fromMainPlan } = await import('./fromMainModel.ts');
const { money } = await import('../../lib/format.ts');

const rub = (minor) => ({ minor, currency: 'RUB' });

test('показывает оба баланса до и после перевода', () => {
  const plan = fromMainPlan(rub(120_000), rub(0), 80_000);
  assert.equal(plan.ready, true);
  assert.equal(plan.tooMuch, false);
  assert.deepEqual(plan.rows, [
    { label: 'Основной', now: money(rub(120_000)), after: money(rub(40_000)) },
    { label: 'Реферальный', now: money(rub(0)), after: money(rub(80_000)) },
  ]);
  assert.equal(plan.limit, `Можно перевести до ${money(rub(120_000))}`);
});

test('без суммы и при нехватке «после» не считается', () => {
  for (const minor of [null, 120_001]) {
    const plan = fromMainPlan(rub(120_000), rub(5_000), minor);
    assert.equal(plan.ready, false);
    assert.deepEqual(
      plan.rows.map((row) => row.after),
      ['—', '—'],
    );
  }
  assert.equal(fromMainPlan(rub(120_000), rub(0), 120_001).tooMuch, true);
  assert.equal(fromMainPlan(rub(120_000), rub(0), 120_001).limit, `Больше, чем на основном балансе: можно до ${money(rub(120_000))}`);
  assert.equal(fromMainPlan(rub(120_000), rub(0), 120_000).ready, true);
});

test('пустой основной баланс', () => {
  const plan = fromMainPlan(rub(0), rub(3_000), null);
  assert.equal(plan.limit, 'На основном балансе нет денег');
  assert.equal(fromMainPlan(rub(0), rub(3_000), 100).ready, false);
});
