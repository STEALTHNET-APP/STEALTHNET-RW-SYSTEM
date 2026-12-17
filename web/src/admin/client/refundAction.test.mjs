import assert from 'node:assert/strict';
import { test } from 'node:test';
import { stopField, stopsByDefault } from './refundAction.ts';

test('автопродление выключается само, когда дни снимают или подписку отключают', () => {
  assert.equal(stopsByDefault('cut'), true);
  assert.equal(stopsByDefault('disable'), true);
  assert.equal(stopsByDefault('keep'), false);
});

test('выбор про автопродление уходит на сервер, только если его показали', () => {
  assert.deepEqual(stopField(true, true), { stop_autorenew: true });
  assert.deepEqual(stopField(true, false), { stop_autorenew: false });
  assert.deepEqual(stopField(false, true), {});
});
