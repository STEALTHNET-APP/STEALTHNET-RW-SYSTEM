import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { gigabytes, limitsFrom, ordered, packetsText, placeOf, REMOVE_COMMAND, signsText, speed, speedPair, stateOf, summaryText, troubleText } = await import('./servers.ts');

const NOW = Date.parse('2026-12-10T09:00:00Z');
const ago = (minutes) => new Date(NOW - minutes * 60_000).toISOString();
const plain = (text) => text.replaceAll('\u00a0', ' ');
const GB = 1024 ** 3;
const MBIT = 125_000;

const last = { at: ago(0), cpu: 20, uptime: 3 * 86_400 };
const server = (extra) => ({ id: 1, name: 'NL-1', node: null, node_name: null, state: 'ok', lost_since: null, enrolled: true, code_until: null, muted: false, troubles: [], system: null, last, line: [], limits: {}, ...extra });
const attack = { kind: 'attack', since: ago(34), value: 372_000, usual: 41_000, signs: ['cookies', 'conntrack'] };
const disk = { kind: 'disk', since: ago(300), value: 92.6, usual: null, signs: [] };
const state = (extra) => {
  const found = stateOf(server(extra), NOW);
  return { ...found, text: plain(found.text), note: plain(found.note) };
};

test('состояние сервера одной строкой', () => {
  assert.deepEqual(state({}), { text: 'на связи', note: 'без перезагрузки 3 дня', tone: 'ok' });
  assert.deepEqual(state({ troubles: [disk] }), { text: 'на связи', note: 'диск заполнен на 93 %', tone: 'warn' });
  assert.deepEqual(state({ troubles: [disk, attack] }), { text: 'под атакой 34 мин', note: '372 тыс. пакетов/с, обычно 41 тыс.', tone: 'bad' });
  assert.equal(state({ state: 'lost', lost_since: ago(43) }).text, 'не на связи 43 мин');
  assert.equal(state({ state: 'waiting', enrolled: false, last: null }).text, 'ждёт установки');
  assert.equal(state({ state: 'waiting', enrolled: true, last: null }).text, 'ждёт первых данных');
  assert.match(state({ state: 'waiting', enrolled: false, last: null, code_until: ago(-30) }).note, /^команда действует до \d\d:\d\d$/);
  assert.equal(state({ state: 'revoked' }).note, 'нужна новая команда установки');
});

test('сначала атака, потом потеря связи и перегрузка', () => {
  const list = [
    server({ id: 1, name: 'A' }),
    server({ id: 2, name: 'B', state: 'waiting', enrolled: false }),
    server({ id: 3, name: 'C', troubles: [disk] }),
    server({ id: 4, name: 'D', state: 'lost' }),
    server({ id: 5, name: 'E', troubles: [attack] }),
  ];
  assert.deepEqual(
    ordered(list).map((s) => s.name),
    ['E', 'D', 'C', 'A', 'B'],
  );
  assert.equal(summaryText({ servers: list }), '3 из 4 серверов на связи · 1 под атакой · 1 перегружен · 1 ждёт установки');
  assert.equal(summaryText({ servers: [] }), 'Серверов пока нет');
});

test('числа показаны коротко', () => {
  assert.equal(plain(speed(90 * MBIT)), '90 Мбит/с');
  assert.equal(plain(speed(1.25 * MBIT)), '1,3 Мбит/с');
  assert.equal(plain(speed(1240 * MBIT)), '1,2 Гбит/с');
  assert.equal(plain(speedPair(620 * MBIT, 197 * MBIT)), '↓ 620 ↑ 197 Мбит/с');
  assert.equal(plain(speedPair(1500 * MBIT, 400 * MBIT)), '↓ 1,5 ↑ 0,4 Гбит/с');
  assert.equal(plain(packetsText(950)), '950');
  assert.equal(plain(packetsText(1_240_000)), '1,2 млн');
  assert.equal(plain(gigabytes(0.7 * GB, 2 * GB)), '0,7 из 2 ГБ');
  assert.equal(plain(gigabytes(28 * GB, 80 * GB)), '28 из 80 ГБ');
  assert.equal(plain(troubleText({ kind: 'steal', value: 21.4, usual: null, signs: [] })), 'хостер забирает 21 % процессора');
  assert.equal(signsText(['queue', 'drops']), 'очередь подключений переполнена, сетевая карта теряет пакеты');
});

test('место сервера: нода или свой', () => {
  assert.equal(placeOf(server({})), 'свой сервер');
  assert.equal(placeOf(server({ node: 'u', node_name: 'NL-1' })), 'нода Remnawave');
  assert.equal(placeOf(server({ node: 'u', node_name: 'Amsterdam' })), 'нода Amsterdam');
});

test('свои пороги проверяются до отправки', () => {
  assert.deepEqual(limitsFrom({ cpu: '', disk: '85', packets: '50 000', ratio: '0' }), { disk: 85, packets: 50_000, ratio: 0 });
  assert.equal(limitsFrom({ offline: '1' }), 'Не на связи, минут: от 2 до 1440 или 0');
  assert.equal(limitsFrom({ cpu: '101' }), 'Процессор занят, %: от 1 до 100 или 0');
  assert.equal(limitsFrom({ memory: 'много' }), 'Память занята, %: от 1 до 100 или 0');
});

test('команда удаления на странице, в установщике и в руководстве одна', () => {
  const root = new URL('../../../../', import.meta.url);
  const script = readFileSync(new URL('crates/sn-modules/src/catalog/servers/install.sh', root), 'utf8');
  const line = script.match(/say "Удалить агент: (.*)"/)[1];
  const value = { name: 'stealthnet-agent', unit: '/etc/systemd/system/stealthnet-agent.service', binary: '/usr/local/bin/stealthnet-agent', folder: '/etc/stealthnet-agent' };
  assert.equal(
    line.replace(/\$(\w+)/g, (_, key) => value[key]),
    REMOVE_COMMAND,
  );
  assert.ok(readFileSync(new URL('docs/guide/servers.md', root), 'utf8').includes(REMOVE_COMMAND));
});
