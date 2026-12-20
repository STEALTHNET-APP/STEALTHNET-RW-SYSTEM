import assert from 'node:assert/strict';
import { test } from 'node:test';
import { customTraffic, trafficOptions } from './grantTraffic.ts';

const periods = [50, 100, 250, 50].map((gb, id) => ({ id: id + 1, traffic_limit_bytes: gb * 1024 ** 3, days: id === 3 ? 60 : 30, active: true }));

test('Пакеты с одним сроком различаются, одинаковые лимиты не повторяются', () => {
  const options = trafficOptions(periods);
  assert.deepEqual(options.map((p) => p.id), [1, 2, 3]);
  assert.deepEqual(customTraffic(options, 2, '37'), { period_id: 2 });
  assert.equal(customTraffic(options, 99, ''), null);
});

test('Безлимит и старый ответ без лимитов оставляют прежний запрос', () => {
  const options = trafficOptions([{ id: 1 }, { id: 2, traffic_limit_bytes: null }]);
  assert.deepEqual(options, []);
  assert.equal(customTraffic(options, 'custom', '37'), undefined);
  assert.equal(trafficOptions([{ id: 1, traffic_limit_bytes: null }, periods[1]]).length, 2);
});

test('Свой объём доступен и при одном пакете, только в допустимом диапазоне', () => {
  const options = trafficOptions([periods[0]]);
  for (const gb of [1, 37, 1_000_000]) {
    assert.deepEqual(customTraffic(options, 'custom', String(gb)), { gigabytes: gb });
  }
  for (const bad of ['', '0', '-1', '1.5', '1e3', '1000001']) {
    assert.equal(customTraffic(options, 'custom', bad), null);
  }
});
