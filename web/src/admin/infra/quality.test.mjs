import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { axisText, cellLabel, explain, headline, kindText, metricText, noteOf, peopleText, placeText, portsFrom, shortNumber, skippedGroups, skippedText, titleOf, worsePlaces } = await import('./quality.ts');

const plain = (text) => text.replaceAll('\u00a0', ' ').replaceAll('\u2060', '');
const usual = { speed: 24, stuck: 0.4, loss: 0.6, delay: 66 };
const good = (extra = {}) => ({ people: 40, now: { ...usual }, usual, worse: [], ...extra });
const bad = (reason, now, extra = {}) => good({ now: { ...usual, ...now }, worse: [{ level: 'bad', reason }], ...extra });
const operators = [
  { key: '1', name: 'МТС', kind: 'mobile', merged: 0 },
  { key: '2', name: 'Билайн', kind: 'mobile', merged: 0 },
  { key: '3', name: 'Дом.ру', kind: 'home', merged: 0 },
];
const server = (id, name, cells) => ({ id, name, node: null, state: 'ok', cells });
const view = (servers, extra = {}) => ({ on: true, now: '2026-12-10T09:00:00Z', ready: true, problem: null, operators, servers, skipped: [], ...extra });

test('числа короткие: до десяти с десятыми, дальше целые', () => {
  for (const [value, text] of [
    [0, '0'],
    [0.04, '0,1'],
    [0.4, '0,4'],
    [3, '3'],
    [3.14, '3,1'],
    [9.94, '9,9'],
    [9.96, '10'],
    [23.6, '24'],
    [1234.4, '1 234'],
  ]) {
    assert.equal(plain(shortNumber(value)), text, String(value));
  }
  assert.equal(plain(metricText('speed', 3.14)), '3,1 Мбит/с');
  assert.equal(plain(metricText('stuck', 41)), '41 %');
  assert.equal(plain(metricText('loss', 0.62)), '0,6 %');
  assert.equal(plain(metricText('delay', 66.4)), '66 мс');
  assert.equal(metricText('speed', null), '—');
  assert.equal(plain(axisText('speed', 20)), '20');
  assert.equal(plain(axisText('loss', 5)), '5 %');
});

test('под скоростью видно, чем именно хуже обычного', () => {
  assert.equal(noteOf(good()), null);
  assert.equal(plain(noteOf(bad('stuck', { stuck: 41 }))), 'замирает 41 %');
  assert.equal(plain(noteOf(bad('speed', { speed: 4.2 }))), 'обычно 24');
  assert.equal(plain(noteOf(bad('loss', { loss: 9.3 }))), 'потери 9,3 %');
  assert.equal(plain(noteOf(bad('delay', { delay: 210 }))), 'задержка 210 мс');
});

test('сводка называет худшие места и начинает с самых плохих', () => {
  const warn = good({ now: { ...usual, speed: 11 }, worse: [{ level: 'warn', reason: 'speed' }], people: 500 });
  const now = view([server(1, 'NL-1', [bad('stuck', { stuck: 41 }), good(), null]), server(2, 'DE-1', [warn, good(), good()])]);
  const places = worsePlaces(now);
  assert.deepEqual(
    places.map((p) => titleOf(p.operator, p.server)),
    ['МТС на NL-1', 'МТС на DE-1'],
  );
  assert.equal(plain(placeText(places[0])), 'замирает 41 % подключений, обычно почти ни одного');
  assert.equal(plain(placeText(places[1])), '11 Мбит/с, обычно 24');
  assert.equal(plain(headline(now)), 'Хуже обычного в 2 местах');
  assert.equal(headline(view([server(1, 'NL-1', [bad('loss', { loss: 20 }), null, null])])), 'Хуже обычного в одном месте');
});

test('сводка без тревог честно говорит, что известно', () => {
  assert.equal(headline(null), 'Загружаем замеры…');
  assert.equal(headline(view([server(1, 'NL-1', [good(), null, null])])), 'Везде как обычно');
  assert.match(headline(view([server(1, 'NL-1', [good({ usual: null }), null, null])])), /через два дня/);
  assert.match(headline(view([server(1, 'NL-1', [null, null, null])])), /Ждём первых замеров/);
  assert.equal(headline(view([])), 'Замеров пока нет');
});

test('подробности отличают оператора от сервера', () => {
  const here = bad('stuck', { stuck: 41 });
  const text = (servers, index = 0) => plain(explain(view(servers), servers[0], index));
  assert.equal(text([server(1, 'NL-1', [good(), good(), good()])]), 'Всё как обычно.');
  assert.match(text([server(1, 'NL-1', [good({ usual: null }), null, null])]), /после двух дней/);
  assert.equal(text([server(1, 'NL-1', [here, good(), good()]), server(2, 'DE-1', [good(), good(), good()])]), 'Подключения замирают после первых 12–24 КБ: похоже на фильтрацию у оператора. На других серверах МТС работает как обычно.');
  assert.match(text([server(1, 'NL-1', [here, good(), good()]), server(2, 'DE-1', [here, good(), good()])]), /На других серверах МТС тоже работает хуже: похоже, дело не в сервере/);
  assert.match(text([server(1, 'NL-1', [here, here, here]), server(2, 'DE-1', [good(), good(), good()])]), /На NL-1 хуже и у других операторов: похоже, дело в самом сервере/);
  assert.match(text([server(1, 'NL-1', [here, here, here]), server(2, 'DE-1', [here, here, here])]), /шире одного сервера/);
  assert.equal(text([server(1, 'NL-1', [bad('speed', { speed: 4.8 }), null, null])]), 'Скорость упала в 5 раз.');
  assert.equal(text([server(1, 'NL-1', [bad('speed', { speed: 11 }), null, null])]), 'Скорость упала примерно вдвое.');
});

test('у мостов и остальных свои слова', () => {
  const relay = { key: 'relay', name: 'Мосты и CDN', kind: 'relay', merged: 0 };
  const other = { key: 'other', name: 'Остальные', kind: 'other', merged: 23 };
  assert.equal(titleOf(relay, { name: 'NL-1' }), 'Мосты и CDN на NL-1');
  assert.equal(titleOf(other, { name: 'NL-1' }), 'Остальные операторы на NL-1');
  assert.equal(plain(kindText(other)), 'ещё 23 оператора');
  assert.equal(kindText({ ...other, merged: 0 }), 'прочие сети');
  assert.equal(kindText(operators[0]), 'мобильный');
  assert.equal(kindText(operators[2]), 'домашний');
  const servers = [server(1, 'NL-1', [bad('stuck', { stuck: 41 })]), server(2, 'DE-1', [good()])];
  assert.equal(plain(explain(view(servers, { operators: [relay] }), servers[0], 0)), 'Подключения замирают после первых 12–24 КБ: похоже на фильтрацию. На других серверах мосты и CDN работают как обычно.');
});

test('ячейка читается вслух целиком', () => {
  const one = server(1, 'NL-1', []);
  assert.equal(plain(cellLabel(one, operators[0], bad('stuck', { speed: 3.1, stuck: 41 }))), 'МТС на NL-1: 3,1 Мбит/с, замирает 41 %, хуже обычного');
  assert.equal(plain(cellLabel(one, operators[0], good())), 'МТС на NL-1: 24 Мбит/с');
  assert.equal(plain(cellLabel(one, operators[0], bad('stuck', { speed: null, stuck: 90 }))), 'МТС на NL-1: скорость не измерена, замирает 90 %, хуже обычного');
});

test('серверы без замеров сгруппированы по причине', () => {
  const groups = skippedGroups([
    { id: 1, name: 'Мост', why: 'ports' },
    { id: 2, name: 'NL-1', why: 'agent' },
    { id: 3, name: 'NL-2', why: 'agent' },
  ]);
  assert.deepEqual(
    groups.map((g) => [g.why, g.servers.map((s) => s.name)]),
    [
      ['agent', ['NL-1', 'NL-2']],
      ['ports', ['Мост']],
    ],
  );
  assert.equal(skippedText('agent', true), 'Обновите агент на серверах');
  assert.equal(skippedText('agent', false), 'Обновите агент на сервере');
  assert.equal(plain(peopleText(7)), 'до 7');
  assert.equal(plain(peopleText(1200)), 'до 1 200');
});

test('порты принимаются списком и проверяются', () => {
  assert.deepEqual(portsFrom(''), []);
  assert.deepEqual(portsFrom(' 8443, 443 443;2053 '), [443, 2053, 8443]);
  for (const raw of ['0', '65536', 'https', '443-445', '-1', '1e3']) {
    assert.equal(portsFrom(raw), 'Порты: числа от 1 до 65535 через запятую', raw);
  }
  const many = Array.from({ length: 17 }, (_, i) => i + 1).join(',');
  assert.match(portsFrom(many), /не больше 16, а указано 17/);
});
