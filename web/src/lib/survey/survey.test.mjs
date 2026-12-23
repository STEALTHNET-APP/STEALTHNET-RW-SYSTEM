import assert from 'node:assert/strict';
import test from 'node:test';
import { answered, picked, surveyFits, surveyFrom } from './model.ts';

test('один вариант заменяется, несколько отмечаются и снимаются', () => {
  assert.deepEqual(picked('single', ['a'], 'b'), ['b']);
  assert.deepEqual(picked('multi', ['a'], 'b'), ['a', 'b']);
  assert.deepEqual(picked('multi', ['a', 'b'], 'a'), ['b']);
});

test('пустой ответ не считается ответом', () => {
  assert.equal(answered({ kind: 'text' }, { options: [], words: '  ' }), false);
  assert.equal(answered({ kind: 'text' }, { options: [], words: 'да' }), true);
  assert.equal(answered({ kind: 'multi' }, { options: [], words: '' }), false);
});

test('опрос не мешает оплате, подключению и переписке', () => {
  for (const path of ['/cabinet', '/cabinet/', '/cabinet/help', '/app', '/app/profile', '/app/support']) {
    assert.equal(surveyFits(path), true, path);
  }
  for (const path of ['/cabinet/pay', '/cabinet/topup/', '/cabinet/help/12', '/app/plans', '/app/connect', '/app/support/new', '/app/support/5']) {
    assert.equal(surveyFits(path), false, path);
  }
});

test('номер опроса берётся из ссылки', () => {
  assert.equal(surveyFrom('?survey=12&x=1'), 12);
  assert.equal(surveyFrom('?survey=0'), null);
  assert.equal(surveyFrom('?survey=1e3'), null);
  assert.equal(surveyFrom(''), null);
});
