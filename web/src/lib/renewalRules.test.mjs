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

const { leftoverText, movedText, pausedUntil } = await import('./renewalRules.ts');

const NOW = Date.parse('2026-11-10T12:00:00Z');
const LATER = '2026-11-15T12:00:00Z';

test('пауза действует только на продление своей категории', () => {
  assert.equal(pausedUntil(LATER, true, false, NOW), LATER);
  assert.equal(pausedUntil(LATER, false, false, NOW), null);
  assert.equal(pausedUntil(LATER, null, false, NOW), null);
  assert.equal(pausedUntil(LATER, true, true, NOW), null);
  assert.equal(pausedUntil('2026-11-10T11:59:00Z', true, false, NOW), null);
  assert.equal(pausedUntil(undefined, true, false, NOW), null);
});

test('остаток трафика назван до оплаты', () => {
  const size = (bytes) => `${bytes} ГБ`;
  assert.equal(leftoverText(undefined, size), null);
  assert.match(leftoverText({ bytes: 60, burned: true, until: LATER }, size), /60\u00a0ГБ не перенесётся/);
  assert.match(leftoverText({ bytes: 60, burned: false, until: LATER }, size), /^Оплатите до 15.ноября/);
});

test('переход на другой тариф называет остаток и новый объём', () => {
  const size = (bytes) => `${bytes} ГБ`;
  assert.equal(movedText(undefined, size), null);
  assert.match(movedText({ bytes: 3, total: 93 }, size), /3\u00a0ГБ перейдёт на новый тариф: всего будет 93\u00a0ГБ/);
  assert.match(movedText({ bytes: 3, total: 93, until: LATER }, size), /если оплатить до 15.ноября/);
});
