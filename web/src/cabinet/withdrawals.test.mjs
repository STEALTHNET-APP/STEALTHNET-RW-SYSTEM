import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      try {
        return next(`${specifier}.ts`, context);
      } catch {
        return next(`${specifier}/index.ts`, context);
      }
    }
    return next(specifier, context);
  },
});

const { payoutFields, payoutProblem, payoutTarget, payoutTo } = await import('./withdrawals.ts');

const card = { id: 'card', title: 'Карта', hint: '', min: null };
const asked = { ...card, recipient: true };
const form = { bank: ' Банк Пример ', recipient: ' Иван П. ', details: ' 4111 1111 1111 1111 ' };

test('без настройки заявка уходит как раньше', () => {
  assert.equal(payoutProblem(card, '5', { ...form, bank: '', recipient: '' }), null);
  assert.deepEqual(payoutFields(card, form), { method: 'card', details: '4111 1111 1111 1111' });
});

test('с настройкой банк и имя обязательны', () => {
  assert.equal(payoutProblem(asked, '5', { ...form, details: ' ' }), 'Укажите сумму и реквизиты');
  assert.equal(payoutProblem(asked, '5', { ...form, bank: ' ' }), 'Укажите название банка');
  assert.equal(payoutProblem(asked, '5', { ...form, recipient: '' }), 'Укажите имя получателя');
  assert.equal(payoutProblem(asked, '5', form), null);
  assert.deepEqual(payoutFields(asked, form), { method: 'card', details: '4111 1111 1111 1111', bank: 'Банк Пример', recipient: 'Иван П.' });
});

test('в заявке с именем видны только последние цифры карты', () => {
  const old = { method: 'card', details: '4111111111111111' };
  const full = { ...old, bank: 'Банк Пример', recipient: 'Иван П.' };
  assert.equal(payoutTarget(old), '4111111111111111');
  assert.equal(payoutTo(old), null);
  assert.equal(payoutTarget(full), '•• 1111');
  assert.equal(payoutTo(full), 'Банк Пример, Иван П.');
});
