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

const { daysText, daysUntil, personName, suggestedDays, summaryText } = await import('./model.ts');

const today = new Date(2026, 11, 18);
const request = (endsOn) => ({ ends_on: endsOn });

test('срок подставляется по дате окончания и пределу из настроек', () => {
  assert.equal(daysUntil('2027-01-30', today), 43);
  assert.equal(suggestedDays(request('2027-01-30'), 180, today), 43);
  assert.equal(suggestedDays(request('2027-12-30'), 180, today), 180);
  assert.equal(suggestedDays(request('2027-12-30'), 0, today), 377);
  assert.equal(suggestedDays(request('2026-12-01'), 180, today), 0);
});

test('подписи для оператора', () => {
  assert.equal(daysText(1), '1 день');
  assert.equal(daysText(43), '43 дня');
  assert.equal(daysText(180), '180 дней');
  assert.equal(personName({ id: 7, name: null, username: 'alex', email: null }), '@alex');
  assert.equal(personName({ id: 7, name: null, username: null, email: null }), 'Клиент №7');
  assert.equal(summaryText({ open: 0, approved: 3, rejected: 1 }), 'Новых заявок нет');
  assert.equal(summaryText({ open: 4, approved: 0, rejected: 0 }), 'Ждут решения: 4');
});
