import { test } from 'node:test';
import assert from 'node:assert/strict';
import { reachStateText } from './reach.ts';

test('состояние ноды из России описано словами', () => {
  const at = '2026-12-08T09:00:00Z';
  assert.equal(reachStateText({ state: 'open', fails: 0, checked_at: at }, 3), 'Открывается');
  assert.equal(reachStateText({ state: 'open', fails: 2, checked_at: at }, 3), 'Не открылась 2 из 3 раз подряд');
  assert.equal(reachStateText({ state: 'unknown', fails: 1, checked_at: at }, 3), 'Не открылась 1 из 3 раз подряд');
  assert.equal(reachStateText({ state: 'blocked', fails: 7, checked_at: at }, 3), 'Недоступна из России');
  assert.equal(reachStateText({ state: 'skipped', fails: 0, checked_at: at }, 3), 'Не проверяется');
  assert.equal(reachStateText({ state: 'unknown', fails: 0, checked_at: null }, 3), 'Ещё не проверялась');
  assert.equal(reachStateText({ state: 'unknown', fails: 0, checked_at: at }, 3), 'Ждёт проверки');
});
