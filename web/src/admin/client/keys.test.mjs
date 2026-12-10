import assert from 'node:assert/strict';
import { test } from 'node:test';
import { keyGroups, keyName, keysText, keyTotal } from './keys.ts';

const NL = 'vless://a@node.example.com:443?x=1#%F0%9F%87%B3%F0%9F%87%B1%20%D0%9D%D0%B8%D0%B4%D0%B5%D1%80%D0%BB%D0%B0%D0%BD%D0%B4%D1%8B';
const BAD = 'trojan://b@node.example.com:443#%E0%A4%A';

test('название ключа — раскодированный хвост после решётки', () => {
  assert.equal(keyName(NL), '🇳🇱 Нидерланды');
  assert.equal(keyName('ss://c@node.example.com:443#Польша'), 'Польша');
  assert.equal(keyName('vless://a@node.example.com:443#A%23B'), 'A#B');
});

test('битое название видно как есть, пустое названо', () => {
  assert.equal(keyName(BAD), '%E0%A4%A');
  assert.equal(keyName('vless://a@node.example.com:443'), 'Без названия');
  assert.equal(keyName('vless://a@node.example.com:443#%20'), 'Без названия');
});

test('группы идут по порядку, пустые не показываются', () => {
  const groups = keyGroups({ active: [NL], disabled: [], hidden: [BAD] }, '');
  assert.deepEqual(
    groups.map((group) => [group.title, group.rows.length]),
    [
      ['Активные', 1],
      ['Скрытые', 1],
    ],
  );
  assert.deepEqual(keyGroups({ active: [], disabled: [], hidden: [] }, ''), []);
});

test('поиск по названию не смотрит на регистр и на сам ключ', () => {
  const keys = { active: [NL, 'vless://a@node.example.com:443#Польша'], disabled: ['vless://a@node.example.com:443#Нидерланды 2'], hidden: [] };
  const found = keyGroups(keys, ' нидерл ');
  assert.equal(keyTotal(found), 2);
  assert.equal(keyTotal(keyGroups(keys, 'node.example')), 0);
  assert.equal(keysText(found), `${NL}\nvless://a@node.example.com:443#Нидерланды 2`);
});
