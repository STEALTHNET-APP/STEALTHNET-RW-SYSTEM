import assert from 'node:assert/strict';
import test from 'node:test';
import { joinReferrers, putReferrer, recipientText } from './participants.ts';

const request = (extra = {}) => ({ id: 1, method: 'card', details: '4111111111111111', ...extra });
const summary = (recipient) => ({ payout_methods: [{ id: 'card', title: 'Карта', hint: '', min: null, ...(recipient ? { recipient } : {}) }] });
const row = (client_id, personal_percent = null) => ({ client_id, personal_percent, invited: 0 });

test('банк и имя видны рядом с номером карты', () => {
  assert.deepEqual(recipientText(request({ bank: 'Банк Пример', recipient: 'Иван П.' }), summary(true)), { text: 'Банк Пример, Иван П.', known: true });
  assert.deepEqual(recipientText(request({ bank: 'Банк Пример', recipient: 'Иван П.' }), summary(false)), { text: 'Банк Пример, Иван П.', known: true });
});

test('старая заявка без банка и имени отмечена только при включённой настройке', () => {
  assert.deepEqual(recipientText(request(), summary(true)), { text: 'Банк и имя не указаны', known: false });
  assert.equal(recipientText(request(), summary(false)), null);
  assert.equal(recipientText(request({ method: 'sbp' }), summary(true)), null);
  assert.equal(recipientText(request(), null), null);
});

test('новый участник встаёт первым и не повторяется при догрузке', () => {
  const added = putReferrer([row(1), row(2)], 3, 45, row(3, 45));
  assert.deepEqual(added.map((x) => x.client_id), [3, 1, 2]);
  assert.deepEqual(joinReferrers(added, [row(3, 45), row(4)]).map((x) => x.client_id), [3, 1, 2, 4]);
});

test('у участника из списка процент меняется на месте', () => {
  const changed = putReferrer([row(1), row(2, 40)], 2, null, null);
  assert.deepEqual(changed.map((x) => [x.client_id, x.personal_percent]), [[1, null], [2, null]]);
  assert.equal(putReferrer([row(1)], 9, null, null).length, 1);
});
