import assert from 'node:assert/strict';
import { test } from 'node:test';
import { displayName, emailName } from './types.ts';

const row = (patch = {}) => ({ name: null, telegram_id: null, email: null, client: { id: 3 }, ...patch });

test('клиент с почтой без Telegram назван частью почты до «@»', () => {
  assert.equal(displayName(row({ email: 'kireevigor13@gmail.com' })), 'kireevigor13');
  assert.equal(displayName(row()), 'Клиент 3');
  assert.equal(displayName(row({ email: '@gmail.com' })), 'Клиент 3');
});

test('имя и Telegram по-прежнему важнее почты', () => {
  assert.equal(displayName(row({ name: ' Алексей Морозов ', email: 'alex@mail.ru' })), 'Алексей Морозов');
  assert.equal(displayName(row({ telegram_id: '5093118422', email: 'alex@mail.ru' })), 'id 5093118422');
});

test('часть почты до «@» без пробелов', () => {
  assert.equal(emailName(' anna.petrova@yandex.ru '), 'anna.petrova');
  assert.equal(emailName(null), null);
  assert.equal(emailName(undefined), null);
  assert.equal(emailName(''), null);
});
