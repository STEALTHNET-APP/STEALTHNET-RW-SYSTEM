import { test } from 'node:test';
import assert from 'node:assert/strict';
import { servedAdmin } from './adminPage.ts';

function page(content) {
  return {
    querySelector: (selectors) => (selectors === 'meta[name="sn-admin"]' && content !== null ? { getAttribute: (name) => (name === 'content' ? content : null) } : null),
  };
}

test('админка открывается, только если сервер отдал её страницу', () => {
  assert.equal(servedAdmin(page('1')), true);
  assert.equal(servedAdmin(page(null)), false);
  assert.equal(servedAdmin(page('')), false);
  assert.equal(servedAdmin(page('0')), false);
  assert.equal(servedAdmin(null), false);
});

test('при разработке страница приходит без метки, и админка открывается', () => {
  assert.equal(servedAdmin(page(null), true), true);
  assert.equal(servedAdmin(null, true), true);
});
