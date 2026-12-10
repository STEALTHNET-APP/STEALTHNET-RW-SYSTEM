import { test } from 'node:test';
import assert from 'node:assert/strict';
import { clientFrom, protectSections, seesProtect } from './sections.ts';

test('разделы защиты видны только у включённых модулей', () => {
  const none = { antibot: false, limits: false, torrents: false, antishare: false, blocks: false };
  assert.deepEqual(protectSections(['promo', 'antibot'], true), { ...none, antibot: true });
  assert.deepEqual(protectSections(['limits'], true), { ...none, limits: true });
  assert.deepEqual(protectSections(['torrents'], true), { ...none, torrents: true });
  assert.deepEqual(protectSections(['antishare'], true), { ...none, antishare: true });
  assert.deepEqual(protectSections(['blocks'], true), { ...none, blocks: true });
  assert.deepEqual(protectSections(['antibot', 'limits'], true), { ...none, antibot: true, limits: true });
  assert.deepEqual(protectSections(undefined, true), none);
});

test('разделы защиты открыты тем, у кого есть и «Клиенты», и «Модули»', () => {
  const only = (list) => (permission) => list.includes(permission);
  assert.equal(seesProtect(only(['clients_read', 'modules'])), true);
  for (const rights of [[], ['clients_read'], ['modules'], ['clients_read', 'clients_write', 'support']]) {
    assert.equal(seesProtect(only(rights)), false, rights.join(', '));
  }
  assert.deepEqual(protectSections(['antibot', 'limits', 'torrents', 'antishare', 'blocks'], false), {
    antibot: false,
    limits: false,
    torrents: false,
    antishare: false,
    blocks: false,
  });
});

test('журнал одного клиента открывается по номеру из адреса', () => {
  assert.equal(clientFrom('4152'), 4152);
  for (const raw of [null, '', '0', '-3', '12abc', '1.5', '../4']) {
    assert.equal(clientFrom(raw), null, String(raw));
  }
});
