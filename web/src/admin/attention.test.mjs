import { test } from 'node:test';
import assert from 'node:assert/strict';
import { attentionCount, countedTitle } from './attention.ts';

test('число в заголовке вкладки — сумма значков, без отрицательных', () => {
  assert.equal(attentionCount([2, undefined, 3, -1, 0]), 5);
  assert.equal(attentionCount([]), 0);
});

test('число ставится перед заголовком и не копится', () => {
  assert.equal(countedTitle('Админка — Тихий VPN', 3), '(3) Админка — Тихий VPN');
  assert.equal(countedTitle('(3) Админка — Тихий VPN', 5), '(5) Админка — Тихий VPN');
  assert.equal(countedTitle('(5) Админка — Тихий VPN', 0), 'Админка — Тихий VPN');
  assert.equal(countedTitle('Админка — Тихий VPN', 0), 'Админка — Тихий VPN');
  assert.equal(countedTitle('Админка', 120), '(99+) Админка');
  assert.equal(countedTitle('(99+) Админка', 2), '(2) Админка');
});
