import { test } from 'node:test';
import assert from 'node:assert/strict';
import { clientFrom, protectSections, seesProtect } from './sections.ts';

test('разделы защиты видны только у включённых модулей', () => {
  assert.deepEqual(protectSections(['promo', 'antibot'], true), { antibot: true, limits: false, torrents: false });
  assert.deepEqual(protectSections(['limits'], true), { antibot: false, limits: true, torrents: false });
  assert.deepEqual(protectSections(['torrents'], true), { antibot: false, limits: false, torrents: true });
  assert.deepEqual(protectSections(['antibot', 'limits'], true), { antibot: true, limits: true, torrents: false });
  assert.deepEqual(protectSections(undefined, true), { antibot: false, limits: false, torrents: false });
});

test('разделы защиты открыты тем, у кого есть и «Клиенты», и «Модули»', () => {
  const only = (list) => (permission) => list.includes(permission);
  assert.equal(seesProtect(only(['clients_read', 'modules'])), true);
  for (const rights of [[], ['clients_read'], ['modules'], ['clients_read', 'clients_write', 'support']]) {
    assert.equal(seesProtect(only(rights)), false, rights.join(', '));
  }
  assert.deepEqual(protectSections(['antibot', 'limits', 'torrents'], false), { antibot: false, limits: false, torrents: false });
});

test('журнал одного клиента открывается по номеру из адреса', () => {
  assert.equal(clientFrom('4152'), 4152);
  for (const raw of [null, '', '0', '-3', '12abc', '1.5', '../4']) {
    assert.equal(clientFrom(raw), null, String(raw));
  }
});
