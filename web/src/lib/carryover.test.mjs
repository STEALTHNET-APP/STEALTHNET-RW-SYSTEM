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

const { dayBounds, daysLeft, formProblem, openEntry, showEntry } = await import('./carryover.ts');

const limits = { max_files: 5, max_bytes: 10 * 1024 * 1024, service: 100, message: 1000, max_ahead_days: 730 };
const today = new Date(2026, 11, 18);

test('кнопка видна, когда можно подать или уже есть заявка', () => {
  assert.equal(showEntry(null), false);
  assert.equal(showEntry({ request: null, allowed: false, limits }), false);
  assert.equal(showEntry({ request: null, allowed: true, limits }), true);
  assert.equal(showEntry({ request: { id: 1, status: 'approved' }, allowed: false, limits }), true);
});

test('баннер на перенос видят те, кто может подать заявку или ждёт ответа', () => {
  const state = (allowed, status) => ({ request: status ? { id: 1, status } : null, allowed, limits });
  assert.equal(openEntry(null), false);
  assert.equal(openEntry(state(false)), false);
  assert.equal(openEntry(state(true)), true);
  assert.equal(openEntry(state(false, 'open')), true);
  assert.equal(openEntry(state(false, 'approved')), false);
  assert.equal(openEntry(state(true, 'rejected')), true);
  assert.equal(openEntry(state(false, 'rejected')), false);
  assert.equal(openEntry(state(true, 'cancelled')), true);
});

test('дни до окончания считаются по календарю', () => {
  assert.equal(daysLeft('2026-12-19', today), 1);
  assert.equal(daysLeft('2027-01-30', today), 43);
  assert.equal(daysLeft('30.01.2027', today), null);
  assert.deepEqual(dayBounds(limits, today), { min: '2026-12-19', max: '2028-12-17' });
});

test('форма говорит, чего не хватает', () => {
  assert.equal(formProblem(' ', '2027-01-30', 1, limits, today), 'Укажите название сервиса');
  assert.equal(formProblem('VPN', '', 1, limits, today), 'Укажите дату окончания подписки');
  assert.equal(formProblem('VPN', '2026-12-18', 1, limits, today), 'Дата окончания должна быть в будущем');
  assert.match(formProblem('VPN', '2029-01-30', 1, limits, today), /730/);
  assert.equal(formProblem('VPN', '2027-01-30', 0, limits, today), 'Приложите хотя бы один скриншот');
  assert.equal(formProblem('VPN', '2027-01-30', 2, limits, today), null);
});
