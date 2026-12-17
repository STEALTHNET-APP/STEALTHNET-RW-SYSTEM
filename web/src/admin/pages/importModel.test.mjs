import assert from 'node:assert/strict';
import { test } from 'node:test';
import { multiChosen, refreshChosen, skipsOf, startOptions } from './importModel.ts';

const row = (code) => ({ code, count: 1, text: code });
const plan = { count: 5, starts: 2, stops: 1, unsold: 0, kept: [row('kept')], taken: [row('taken')] };
const run = (id, refresh, options) => ({ id, state: 'ready', preview: { skipped: [row('plain')], refresh }, options });

test('галочка снята, пока её не отметили', () => {
  const first = run('a', plan);
  assert.equal(refreshChosen(first, null), false);
  assert.equal(refreshChosen(first, { run: 'a', value: true }), true);
  assert.equal(startOptions(first, false, null, { run: 'a', value: true }).refresh_subscriptions, true);
});

test('у нового файла галочка снова снята', () => {
  assert.equal(refreshChosen(run('b', plan), { run: 'a', value: true }), false);
});

test('прерванный перенос помнит выбор, пока его не сняли', () => {
  const stopped = { ...run('a', plan, { refresh_subscriptions: true }), state: 'interrupted' };
  assert.equal(refreshChosen(stopped, null), true);
  assert.equal(refreshChosen(stopped, { run: 'a', value: false }), false);
  assert.equal(startOptions(stopped, false, null, null).refresh_subscriptions, true);
});

test('без блока значение не отправляется', () => {
  for (const refresh of [null, undefined]) {
    assert.equal(refreshChosen(run('a', refresh, { refresh_subscriptions: true }), { run: 'a', value: true }), false);
  }
  assert.equal(refreshChosen(null, { run: 'a', value: true }), false);
});

test('список под галочкой зависит от неё', () => {
  const codes = (list) => list.map((s) => s.code);
  assert.deepEqual(codes(skipsOf(run('a', plan), false)), ['kept']);
  assert.deepEqual(codes(skipsOf(run('a', plan), true)), ['taken']);
  assert.deepEqual(codes(skipsOf(run('a', null), true)), ['plain']);
});

test('почта и несколько подписок уходят как раньше', () => {
  const differs = { id: 'a', state: 'ready', preview: { skipped: [], mail: { action: 'differs' }, multi: { action: 'differs', recommended: true } } };
  assert.deepEqual(startOptions(differs, true, null, null), { replace_mail: true, replace_multi: true, refresh_subscriptions: false });
  assert.equal(multiChosen(differs, false), false);
  assert.equal(startOptions(run('a', null), true, true, null).replace_mail, false);
});
