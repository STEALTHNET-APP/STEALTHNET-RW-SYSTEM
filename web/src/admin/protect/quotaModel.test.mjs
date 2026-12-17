import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { emptyQuota, quotaActions, quotaEnd, quotaInput, quotaLine, quotaProblem, quotaSample, quotaState, sourceText } = await import('./quotaModel.ts');

const plain = (text) => text.replace(/ /g, ' ');
const GB = 1024 ** 3;
const squads = [
  { uuid: 'a', name: 'Игры' },
  { uuid: 'b', name: 'Медленный' },
];

const event = (extra) => ({ period: 'month', window_end: '2030-01-01T00:00:00Z', cut_squad: 'a', cut_started_at: null, cut_at: null, gave_fallback: false, lifted_at: null, lift_reason: null, note: null, warned_at: null, ...extra });

test('конец периода считается по часам панели', () => {
  const day = (period, offset, now) => quotaEnd(period, offset, new Date(now)).toISOString().slice(0, 10);
  assert.equal(day('day', 180, '2026-12-15T22:30:00Z'), '2026-12-17');
  assert.equal(day('week', 0, '2026-12-20T23:59:00Z'), '2026-12-21');
  assert.equal(day('month', 0, '2026-12-31T10:00:00Z'), '2027-01-01');
  assert.equal(day('month', 180, '2026-12-31T22:00:00Z'), '2027-02-01');
});

test('пример сообщения берёт название, квоту и период правила', () => {
  const look = { title: 'Стриминг', titleEn: 'Streaming', period: 'month', gb: 100, offset: 0, now: new Date('2026-12-10T00:00:00Z') };
  const text = '{title}: {used} / {limit} {per}, {until} {foo}';
  assert.equal(plain(quotaSample(text, look, 'ru')), 'Стриминг: 102 ГБ / 100 ГБ в месяц, 01.01 в 00:00 {foo}');
  assert.equal(plain(quotaSample(text, look, 'en')), 'Streaming: 102 GB / 100 GB per month, 1 January, 00:00 {foo}');
  assert.match(quotaSample('{title}', { ...look, titleEn: '' }, 'en'), /Стриминг/);
  assert.equal(quotaSample('{tariff} №{sub_index}', look, 'ru'), '🚀 Стандарт №1');
  assert.equal(quotaSample('{tariff} #{sub_index}', look, 'en'), '🚀 Standard #1');
});

test('форма не сохраняется без названия, серверов и действия', () => {
  const form = { ...emptyQuota(), title: 'Игры', nodes: ['n'], cut_squad: 'a' };
  assert.equal(quotaProblem(form, 'nodes', true), null);
  assert.match(quotaProblem({ ...form, title: ' ' }, 'nodes', true), /назвать/);
  assert.match(quotaProblem({ ...form, nodes: [] }, 'nodes', true), /ноду/);
  assert.match(quotaProblem(form, 'squad', true), /сквад/);
  assert.match(quotaProblem({ ...form, cut_squad: null }, 'nodes', true), /снимать/);
  assert.match(quotaProblem({ ...form, fallback_squad: 'a' }, 'nodes', true), /отличаться/);
  assert.match(quotaProblem({ ...form, warn: false }, 'nodes', false), /действие/);
});

test('правило описывается серверами и действиями', () => {
  const rule = { ...emptyQuota(), id: 1, limit_bytes: 50 * GB, nodes: ['x', 'y'], cut_squad: 'a', fallback_squad: 'b', alert: true };
  assert.equal(quotaActions(rule, squads), 'Снять сквад «Игры», выдать «Медленный», написать клиенту, сообщить админам');
  assert.equal(sourceText(rule, [{ uuid: 'x', name: 'NL' }, { uuid: 'y', name: 'DE' }], squads), 'NL, DE');
  assert.equal(plain(sourceText(rule, [], squads)), '2 ноды');
  assert.equal(sourceText({ ...rule, squad: 'b' }, [], squads), 'ноды сквада «Медленный»');
  assert.equal(quotaInput(rule).limit_gb, 50);
});

test('состояние случая и строка клиента', () => {
  assert.deepEqual(quotaState(event({ cut_started_at: 'x' })), { text: 'Снимаем сквад', sub: 'ждём ответа Remnawave', tone: 'muted', active: true });
  assert.match(quotaState(event({ cut_started_at: 'x', cut_at: 'x' })).text, /^Сквад снят до/);
  assert.deepEqual(quotaState(event({ note: 'Remnawave отказала снять сквад: нет прав' })), { text: 'Сквад не снят', sub: 'Remnawave отказала снять сквад: нет прав', tone: 'muted', active: false });
  assert.deepEqual(quotaState(event({ cut_started_at: 'x', lifted_at: 'y', lift_reason: 'renewal' })), { text: 'Сквад возвращён', sub: 'подписка продлена', tone: 'ink', active: false });
  assert.equal(quotaState(event({ cut_started_at: 'x', lifted_at: 'y', lift_reason: 'changed' })).text, 'Снятие закрыто');
  assert.equal(quotaState(event({ note: 'единственный сквад' })).sub, 'единственный сквад');
  assert.equal(quotaState(event({ cut_squad: null, warned_at: 'x' })).text, 'Клиент предупреждён');
  const quota = { used_bytes: 12 * GB, limit_bytes: 10 * GB, extra_bytes: 5 * GB, window_end: '2030-01-01T00:00:00Z', free: false, event_id: null, cut_at: null };
  assert.equal(plain(quotaLine(quota).text), '12 ГБ из 15 ГБ');
  assert.match(quotaLine({ ...quota, event_id: 4, cut_at: '2026-12-10T00:00:00Z' }).note, /сквад снят до/);
  assert.match(quotaLine({ ...quota, event_id: 4 }).note, /новый период/);
  assert.match(quotaLine({ ...quota, free: true }).note, /не действует/);
});

test('новые действия квоты перечислены в списке, старые правила их не получают', () => {
  const rule = { ...emptyQuota(), id: 1, warn: true, cut_squad: 'a' };
  assert.equal(quotaActions(rule, squads), 'Снять сквад «Игры», написать клиенту');
  assert.equal(
    quotaActions({ ...rule, sell: true, show_client: true, early_percent: 80 }, squads),
    'Снять сквад «Игры», написать клиенту, предупредить на 80%, показывать остаток клиенту, продавать гигабайты',
  );
  assert.equal(quotaActions({ ...rule, cut_squad: null, sell: true }, squads), 'Написать клиенту');
});

test('пример предупреждения заранее считает остаток от порога', () => {
  const look = { title: 'Игры', titleEn: '', period: 'month', gb: 50, offset: 0, now: new Date('2026-12-10T00:00:00Z') };
  assert.equal(plain(quotaSample('{used} из {limit}, осталось {left}', look, 'ru', 80)), '40 ГБ из 50 ГБ, осталось 10 ГБ');
});
