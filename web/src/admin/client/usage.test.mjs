import assert from 'node:assert/strict';
import { test } from 'node:test';
import { barHeight, hasUsage, usageDay, usageRows, usageTotal } from './usage.ts';

const GB = 1024 ** 3;

const usage = {
  from: '2026-11-29',
  days: [4 * GB, 0, 6 * GB],
  nodes: [
    { name: 'DE-1', country_code: 'DE', total_bytes: 3 * GB, days: [3 * GB, 0, 0] },
    { name: 'NL-1', country_code: 'NL', total_bytes: 7 * GB, days: [GB, 0, 6 * GB] },
    { name: 'FI-1', country_code: 'FI', total_bytes: 0, days: [0, 0, 0] },
  ],
};

test('за всё время ноды идут от большей к меньшей, пустых нет', () => {
  assert.equal(usageTotal(usage, null), 10 * GB);
  assert.deepEqual(
    usageRows(usage, null).map((row) => [row.name, row.bytes, row.share]),
    [
      ['NL-1', 7 * GB, 70],
      ['DE-1', 3 * GB, 30],
    ],
  );
});

test('за выбранный день показан только его трафик', () => {
  assert.equal(usageTotal(usage, 0), 4 * GB);
  assert.deepEqual(
    usageRows(usage, 0).map((row) => row.name),
    ['DE-1', 'NL-1'],
  );
  assert.deepEqual(usageRows(usage, 1), []);
  assert.equal(usageTotal(usage, 9), 0);
});

test('трафик нод вне списка собран в одну строку', () => {
  const rows = usageRows({ ...usage, nodes: usage.nodes.slice(0, 1) }, null);
  assert.deepEqual(
    rows.map((row) => [row.name, row.bytes]),
    [
      ['DE-1', 3 * GB],
      ['Другие ноды', 7 * GB],
    ],
  );
  const rounded = usageRows({ ...usage, days: [10 * GB + 1024], nodes: usage.nodes }, null);
  assert.equal(rounded.length, 2);
  assert.deepEqual(usageRows({ ...usage, nodes: [] }, null), []);
});

test('ссылка на трафик появляется, только когда он был', () => {
  assert.equal(hasUsage(usage), true);
  assert.equal(hasUsage({ ...usage, days: [0, 0, 0] }), false);
  assert.equal(hasUsage(null), false);
  assert.equal(hasUsage(undefined), false);
});

test('дни переходят через конец месяца', () => {
  const day = (index) => {
    const date = new Date(usageDay(usage, index));
    return [date.getMonth() + 1, date.getDate()];
  };
  assert.deepEqual(day(0), [11, 29]);
  assert.deepEqual(day(2), [12, 1]);
});

test('маленький день виден на графике, пустой не занимает место', () => {
  assert.equal(barHeight(0, 100), 0);
  assert.equal(barHeight(1, 1000), 3);
  assert.equal(barHeight(500, 1000), 50);
  assert.equal(barHeight(0, 0), 0);
});
