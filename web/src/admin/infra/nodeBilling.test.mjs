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

const { billingBad, billingDate, billingDateText, billingEdit, billingStart } = await import('./nodeBilling.ts');

const local = (y, m, d) => new Date(y, m - 1, d, 12).toISOString();
const now = { uuid: 'b-1', provider_uuid: 'p-1', next_billing_at: local(2027, 1, 5) };

test('дата оплаты читается только настоящая', () => {
  assert.equal(billingDate('03.02.2027'), local(2027, 2, 3));
  assert.equal(billingDate(' 29.02.2028 '), local(2028, 2, 29));
  assert.equal(billingDate('29.02.2027'), null);
  assert.equal(billingDate('45.13.2027'), null);
  assert.equal(billingDate('3.2.2027'), null);
  assert.equal(billingDateText(local(2027, 1, 5)), '05.01.2027');
  assert.equal(billingDateText('нет'), '');
});

test('форма начинается с того, что уже есть у ноды', () => {
  assert.deepEqual(billingStart(now, 'p-2'), { provider: 'p-1', date: '05.01.2027' });
  assert.deepEqual(billingStart(null, 'p-2'), { provider: 'p-2', date: '' });
  assert.deepEqual(billingStart(null, null), { provider: '', date: '' });
});

test('без изменений оплата не отправляется', () => {
  assert.equal(billingEdit(now, null, 'p-1', '05.01.2027'), null);
  assert.equal(billingEdit(null, 'p-2', 'p-2', ''), null);
  assert.equal(billingEdit(null, null, '', ''), null);
});

test('изменения уходят вместе с записью, которую меняют', () => {
  assert.deepEqual(billingEdit(null, null, 'p-1', '03.02.2027'), { uuid: null, provider_uuid: 'p-1', next_billing_at: local(2027, 2, 3) });
  assert.deepEqual(billingEdit(now, null, 'p-1', '06.01.2027'), { uuid: 'b-1', provider_uuid: 'p-1', next_billing_at: local(2027, 1, 6) });
  assert.deepEqual(billingEdit(now, null, 'p-2', '05.01.2027'), { uuid: 'b-1', provider_uuid: 'p-2', next_billing_at: now.next_billing_at });
  assert.deepEqual(billingEdit(now, null, 'p-1', ''), { uuid: 'b-1', provider_uuid: 'p-1', next_billing_at: null });
  assert.deepEqual(billingEdit(now, null, '', '05.01.2027'), { uuid: 'b-1', provider_uuid: null, next_billing_at: null });
  assert.deepEqual(billingEdit(null, 'p-2', 'p-3', ''), { uuid: null, provider_uuid: 'p-3', next_billing_at: null });
});

test('ошибка только у непонятной новой даты', () => {
  assert.equal(billingBad('', ''), false);
  assert.equal(billingBad('05.01.2027', '05.01.2027'), false);
  assert.equal(billingBad('31.04.2027', ''), true);
  assert.equal(billingBad('завтра', '05.01.2027'), true);
});
