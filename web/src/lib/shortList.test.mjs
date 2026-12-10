import assert from 'node:assert/strict';
import test from 'node:test';
import { shortList } from './shortList.ts';

const list = (n) => Array.from({ length: n }, (_, i) => i);

test('a long list keeps the first rows', () => {
  assert.equal(shortList(list(40), () => false).length, 6);
});

test('every urgent row stays visible', () => {
  assert.equal(shortList(list(40), (i) => i < 14).length, 14);
});

test('a short tail is not hidden', () => {
  assert.equal(shortList(list(9), () => false).length, 9);
  assert.equal(shortList(list(10), () => false).length, 6);
});
