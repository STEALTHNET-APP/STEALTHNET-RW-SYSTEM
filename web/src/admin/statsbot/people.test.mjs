import assert from 'node:assert/strict';
import test from 'node:test';
import { choices, flipped, ready, telegramId } from './people.ts';

test('Telegram ID принимается только целым положительным числом', () => {
  assert.equal(telegramId(' 5120 044871 '), 5120044871);
  for (const raw of ['', '0', '-5', '12a', '1.5', '@nick', '99999999999999999']) {
    assert.equal(telegramId(raw), null, raw);
  }
});

test('форма готова, когда заполнены имя, ID и источники', () => {
  const form = { name: 'Партнёр', telegramId: '6001', sources: ['north_blog'] };
  assert.equal(ready(form), true);
  assert.equal(ready({ ...form, name: '  ' }), false);
  assert.equal(ready({ ...form, telegramId: 'x' }), false);
  assert.equal(ready({ ...form, sources: [] }), false);
});

test('уже выданный источник остаётся в списке выбора, даже если он пропал из базы', () => {
  const list = choices([{ name: 'north_blog', links: 1 }, { name: 'radio_mix', links: 0 }], ['radio_mix', 'old_one']);
  assert.deepEqual(list.map((s) => s.name), ['north_blog', 'radio_mix', 'old_one']);
  assert.equal(list[2].links, null);
});

test('галочка источника ставится и снимается', () => {
  assert.deepEqual(flipped(['a'], 'b'), ['a', 'b']);
  assert.deepEqual(flipped(['a', 'b'], 'a'), ['b']);
});
