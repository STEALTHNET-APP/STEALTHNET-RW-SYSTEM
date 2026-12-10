import { test } from 'node:test';
import assert from 'node:assert/strict';
import { NO_FEE, feeBody, feeForm, feePercent } from './providerFees.ts';

test('процент читается с запятой и точкой, лишнее отклоняется', () => {
  assert.equal(feePercent('3,5'), 350);
  assert.equal(feePercent(' 2.75 % '), 275);
  assert.equal(feePercent('0'), 0);
  assert.equal(feePercent(''), null);
  assert.equal(feePercent('50'), 5000);
  assert.equal(feePercent('50,01'), 'wrong');
  assert.equal(feePercent('-1'), 'wrong');
  assert.equal(feePercent('3,555'), 'wrong');
});

test('комиссия показывается и сохраняется без изменений', () => {
  const fee = { base: { percent: 350, fixed_minor: 1000 }, methods: { sbp: 70 } };
  const form = feeForm(fee);
  assert.deepEqual(form, { percent: '3,5', fixed: '10', methods: { sbp: '0,7' } });
  assert.deepEqual(feeBody(form, ['sbp']), { percent: 350, fixed_minor: 1000, methods: { sbp: 70 } });
  assert.deepEqual(feeForm({ base: { percent: 0, fixed_minor: 0 } }).percent, '0');
  assert.deepEqual(feeForm(undefined), NO_FEE);
});

test('пустая комиссия снимается, пропавший способ не отправляется', () => {
  assert.deepEqual(feeBody(NO_FEE, []), { percent: null, fixed_minor: null, methods: {} });
  assert.deepEqual(feeBody({ ...NO_FEE, methods: { old: '2', sbp: '' } }, ['sbp']).methods, {});
  assert.equal(feeBody({ ...NO_FEE, percent: 'много' }, []), null);
});
