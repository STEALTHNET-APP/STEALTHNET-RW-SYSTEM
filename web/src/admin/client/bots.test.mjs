import { test } from 'node:test';
import assert from 'node:assert/strict';
import { botTitle, cameFrom } from './bots.ts';

const reserve = { name: 'Резерв', username: 'reserve_bot', main: false, removed: false };

test('бот подписан именем и адресом, удалённый — с пометкой', () => {
  assert.equal(botTitle(reserve), 'Резерв (@reserve_bot)');
  assert.equal(botTitle({ ...reserve, username: null, removed: true }), 'Резерв, удалён из панели');
});

test('неизвестный бот не выдаётся за основной, у клиента с сайта строки нет', () => {
  const none = { first: null, recorded: false, opened: [reserve] };
  assert.equal(cameFrom(none, 'bot'), 'не записан');
  assert.equal(cameFrom(none, 'miniapp'), 'не записан');
  assert.equal(cameFrom(none, 'web'), null);
  assert.equal(cameFrom({ ...none, first: reserve }, 'bot'), 'Резерв (@reserve_bot)');
});
