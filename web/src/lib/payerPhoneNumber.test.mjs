import { test } from 'node:test';
import assert from 'node:assert/strict';
import { phoneNumber, wantsPhone } from './payerPhoneNumber.ts';

test('номер приводится к одному виду', () => {
  for (const raw of ['+79991234567', '79991234567', '89991234567', '9991234567', ' +7 (999) 123-45-67 ', '8 999 123 45 67', '+7\u00a0999\u00a0123\u201145\u201167', '999.123.45.67']) {
    assert.equal(phoneNumber(raw), '+79991234567', raw);
  }
});

test('чужие и недописанные номера не принимаются', () => {
  for (const raw of ['', '+7', '+7999123456', '+799912345678', '+89991234567', '+9991234567', '+74951234567', '+77011234567', '+375291234567', '+12025550123', '79991234567 доб. 1', '++79991234567', '7+9991234567', 'anna@example.com']) {
    assert.equal(phoneNumber(raw), null, raw);
  }
});

test('номер спрашивается только у способа, которому он нужен', () => {
  assert.equal(wantsPhone({ needs_phone: true }), true);
  assert.equal(wantsPhone({}), false);
  assert.equal(wantsPhone(null), false);
});
