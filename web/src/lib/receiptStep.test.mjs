import { test } from 'node:test';
import assert from 'node:assert/strict';
import { offersChoice, receiptStep, wantsEmail } from './receiptStep.ts';

const plain = { needs_email: false };
const strict = { needs_email: true };
const optional = { needs_email: true, receipt_optional: true };
const nobody = { email: null, receipt_email: null };

test('способ без чеков почту не просит', () => {
  assert.equal(receiptStep(plain, nobody, false, null), 'none');
  assert.equal(receiptStep(null, nobody, false, null), 'none');
});

test('без настройки почту просят как раньше', () => {
  assert.equal(receiptStep(strict, nobody, false, null), 'email');
  assert.equal(offersChoice(strict, nobody, false), false);
});

test('с настройкой сначала вопрос, потом отказ или почта', () => {
  assert.equal(offersChoice(optional, nobody, false), true);
  assert.equal(receiptStep(optional, nobody, false, null), 'ask');
  assert.equal(receiptStep(optional, nobody, false, 'no'), 'declined');
  assert.equal(receiptStep(optional, nobody, false, 'yes'), 'email');
});

test('почта уже есть — вопроса нет', () => {
  assert.equal(receiptStep(optional, { email: 'anna@example.com' }, false, null), 'none');
  assert.equal(receiptStep(optional, { receipt_email: 'anna@example.com' }, false, null), 'email');
  assert.equal(offersChoice(optional, { receipt_email: 'anna@example.com' }, false), false);
});

test('после отказа сервера в счёте без почты вопрос пропадает', () => {
  assert.equal(wantsEmail(plain, nobody, true), true);
  assert.equal(receiptStep(optional, nobody, true, 'no'), 'email');
});
