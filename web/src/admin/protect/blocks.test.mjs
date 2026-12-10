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

const {
  actionAsk,
  actionText,
  changeText,
  clientsText,
  deviceName,
  doneText,
  hitText,
  holdersNote,
  holdersOf,
  hwidText,
  kindText,
  leftText,
  liveText,
  looksLikeAddress,
  nobodyText,
  nodeNote,
  ownersText,
  placeText,
  removeText,
  shortHwid,
  termHours,
  TERMS,
  termText,
  uniqueDevices,
  waitingText,
} = await import('./blocksModel.ts');

const NB = ' ';
const NOW = new Date(2026, 11, 10, 2, 30).getTime();
const at = (day, hour, minute) => new Date(2026, 11, day, hour, minute).toISOString();

const node = (name, extra = {}) => ({ uuid: name, name, connected: true, trouble: null, version: '2.8.0', synced_at: at(9, 18, 1), ...extra });

const block = (extra = {}) => ({ nodes: null, created_at: at(9, 18, 0), ...extra });

const holder = (extra = {}) => ({ client_id: 7, client: { client_id: 7, name: 'Артём Л.' }, present: true, state: 'done', times: 1, last_at: at(10, 2, 0), note: null, ...extra });

const device = (extra = {}) => ({ action: 'notify', checked_at: at(10, 2, 0), holders: [], ...extra });

test('срок показан датой, а рядом видно, сколько осталось', () => {
  const until = (hours, minutes = 0) => new Date(NOW + hours * 3_600_000 + minutes * 60_000).toISOString();
  assert.equal(leftText(until(0, 0.5), NOW), 'меньше минуты');
  assert.equal(leftText(until(0, 59), NOW), `ещё 59${NB}минут`);
  assert.equal(leftText(until(16), NOW), `ещё 16${NB}часов`);
  assert.equal(leftText(until(47), NOW), `ещё 47${NB}часов`);
  assert.equal(leftText(until(24 * 7), NOW), `ещё 7${NB}дней`);
  assert.equal(leftText(until(1, -0.1), NOW), `ещё 1${NB}час`);
  assert.equal(leftText(until(24, -0.1), NOW), `ещё 24${NB}часа`);
  assert.equal(leftText(until(24 * 7, -0.1), NOW), `ещё 7${NB}дней`);
  assert.equal(leftText(until(24 * 6 + 8), NOW), `ещё 6${NB}дней`);
  assert.deepEqual(termText(null, NOW), { main: 'Без срока', note: 'пока не снимете' });
  assert.match(termText(until(16), NOW).main, /^До \d+/);
});

test('у «Без срока» часов нет, у остальных сроков есть', () => {
  assert.equal(termHours('forever'), null);
  assert.equal(termHours('hour'), 1);
  assert.equal(termHours('week'), 168);
  assert.equal(TERMS.filter(([, , hours]) => hours === null).length, 1);
});

test('в строке адреса видно, на каких нодах он заблокирован', () => {
  const nodes = [node('NL-1'), node('DE-1'), node('TR-1'), node('FI-1')];
  assert.equal(placeText(block(), nodes), 'Все ноды');
  assert.equal(placeText(block({ nodes: ['NL-1', 'DE-1'] }), nodes), 'NL-1, DE-1');
  assert.equal(placeText(block({ nodes: ['NL-1', 'DE-1', 'TR-1', 'FI-1'] }), nodes), 'NL-1, DE-1 и ещё 2');
  assert.equal(placeText(block({ nodes: ['NL-1', 'DE-1'] }), null), `2${NB}ноды`);
  assert.equal(placeText(block({ nodes: ['удалённая'] }), nodes), 'Этих нод больше нет в Remnawave');
});

test('нода, до которой блокировка не дошла, названа по имени и с причиной', () => {
  assert.equal(waitingText(block(), [node('NL-1')]), null);
  assert.equal(waitingText(block(), null), null);
  assert.equal(waitingText(block(), [node('NL-1'), node('TR-1', { connected: false })]), 'TR-1 не в сети, отправим, когда вернётся');
  assert.equal(waitingText(block(), [node('NL-1', { connected: false }), node('TR-1', { connected: false })]), 'NL-1, TR-1 не в сети, отправим, когда вернутся');
  assert.equal(waitingText(block(), [node('NL-1', { trouble: 'old_node' })]), 'NL-1: нужна нода 2.7.0 или новее');
  assert.equal(waitingText(block(), [node('NL-1', { trouble: 'old_kernel' })]), 'NL-1: нужно ядро Linux 5.7 или новее');
  assert.equal(waitingText(block(), [node('NL-1', { synced_at: null })]), 'NL-1: ещё не отправлено');
  assert.equal(waitingText(block({ created_at: at(10, 1, 0) }), [node('NL-1')]), 'NL-1: ещё не отправлено');
  assert.equal(waitingText(block({ nodes: ['DE-1'] }), [node('NL-1', { connected: false }), node('DE-1')]), null);
});

test('без истории адресов панель не обещает, что никого не заденет', () => {
  assert.equal(clientsText(null, { history: false, torrents: false, covered: 0 }), 'Неизвестно');
  assert.equal(clientsText(0, { history: false, torrents: true, covered: 0 }), 'Неизвестно');
  assert.equal(clientsText(0, { history: true, torrents: false, covered: 0 }), 'Неизвестно');
  assert.equal(clientsText(0, { history: true, torrents: false, covered: 1 }), 'Никого');
  assert.equal(clientsText(2, { history: false, torrents: true, covered: 0 }), `2${NB}клиента`);
});

test('«Кого заденет» называет клиентов и честно говорит, когда не знает', () => {
  const base = { address: '203.0.113.24', refusal: null, kind: 'unknown', clients: 0, people: [], sources: { history: true, torrents: true, covered: 14 }, days: 14 };
  const person = (id, name) => ({ client_id: id, client: name ? { client_id: id, name } : null, seen_at: at(6, 12, 0) });
  const two = hitText({ ...base, clients: 2, people: [person(7, 'Артём Л.'), person(4821, 'Ольга')] });
  assert.equal(two.strong, `Кого заденет: 2${NB}клиента`);
  assert.equal(two.rest, ` заходили с этого адреса за 14${NB}дней`);
  assert.match(two.note, /^Артём Л\. \(.+\) и Ольга \(.+\)\. У обоих перестанет работать VPN через этот адрес$/);
  const one = hitText({ ...base, clients: 1, people: [person(7, 'Артём Л.')] });
  assert.equal(one.rest, ` заходил с этого адреса за 14${NB}дней`);
  assert.match(one.note, /У клиента перестанет/);
  const many = hitText({ ...base, clients: 9, people: [person(7, 'Артём Л.'), person(8, 'Ольга')] });
  assert.match(many.note, / и ещё 7\. У всех перестанет/);
  assert.equal(hitText(base).strong, 'Никого не заденет:');
  const fresh = hitText({ ...base, sources: { history: true, torrents: false, covered: 3 } });
  assert.equal(fresh.rest, ` за 3${NB}дня с этого адреса никто не заходил`);
  const young = hitText({ ...base, sources: { history: true, torrents: false, covered: 0 } });
  assert.equal(young.strong, 'Кого заденет, неизвестно.');
  assert.match(young.rest, /ещё не собрал адреса/);
  const early = hitText({ ...base, clients: 1, people: [person(7, 'Артём Л.')], sources: { history: true, torrents: false, covered: 0 } });
  assert.equal(early.rest, ` заходил с этого адреса за 14${NB}дней`);
  const blind = hitText({ ...base, sources: { history: false, torrents: false, covered: 0 } });
  assert.match(blind.rest, /«Анти-шаринг», он выключен/);
  assert.equal(blind.strong, 'Кого заденет, неизвестно.');
  assert.equal(blind.note, null);
  assert.match(hitText({ ...base, sources: { history: false, torrents: true, covered: 0 } }).note, /В отчётах о торрентах/);
});

test('об адресе мобильного оператора и CDN форма предупреждает', () => {
  assert.match(kindText('mobile'), /мобильного оператора/);
  assert.match(kindText('cdn'), /CDN/);
  for (const kind of ['unknown', 'home', 'hosting', 'private']) {
    assert.equal(kindText(kind), null, kind);
  }
});

test('адрес отправляется на проверку, только когда он вписан целиком', () => {
  for (const text of ['203.0.113.24', ' 203.0.113.24 ', '203.0.113.0/24', '2001:db8::42', '2001:db8::/32', '::ffff:203.0.113.24']) {
    assert.equal(looksLikeAddress(text), true, text);
  }
  for (const text of ['', '203.0.113', '203.0.113.', 'example.com', '203.0.113.24:443', 'ab:cd', '10']) {
    assert.equal(looksLikeAddress(text), false, text);
  }
});

test('если Remnawave не ответила, панель не говорит, что адрес уже заблокирован', () => {
  assert.equal(doneText({ sent: true }, 'block'), 'Адрес заблокирован');
  assert.equal(doneText({ sent: true }, 'lift'), 'Блокировка снята');
  assert.match(doneText({ sent: false }, 'block'), /как только Remnawave ответит/);
  assert.match(doneText({ sent: false }, 'lift'), /как только Remnawave ответит/);
});

test('число действующих блокировок согласовано', () => {
  assert.equal(liveText(1), `1${NB}действует`);
  assert.equal(liveText(3), `3${NB}действуют`);
  assert.equal(liveText(11), `11${NB}действуют`);
});

test('код устройства показан коротко, а вписать его можно только целиком', () => {
  assert.equal(shortHwid('3f8a41d2-77aa-4e51'), '3f8a…4e51');
  assert.equal(shortHwid('короткий'), 'короткий');
  assert.equal(hwidText('  3f8a41d2 '), '3f8a41d2');
  for (const text of ['', '   ', 'две части', 'x'.repeat(257)]) {
    assert.equal(hwidText(text), null);
  }
  assert.equal(deviceName(null), 'Неизвестное устройство');
  assert.equal(deviceName('iPhone 15 Pro · iOS 27'), 'iPhone 15 Pro · iOS 27');
});

test('одно устройство в двух подписках клиента показано один раз', () => {
  const list = [
    { subscription_id: 1, hwid: 'a', title: 'iPhone', added_at: at(6, 12, 0) },
    { subscription_id: 2, hwid: 'a', title: 'iPhone', added_at: at(7, 12, 0) },
    { subscription_id: 2, hwid: 'b', title: 'Pixel', added_at: at(7, 12, 0) },
  ];
  assert.deepEqual(
    uniqueDevices(list).map((row) => row.hwid),
    ['a', 'b'],
  );
});

test('колонка «У кого» называет клиентов, у которых устройство есть сейчас', () => {
  const holders = [holder(), holder({ client_id: 8 }), holder({ client_id: 9 }), holder({ client_id: 10 }), holder({ client_id: 11, present: false })];
  const view = holdersOf({ holders });
  assert.equal(view.names.length, 3);
  assert.equal(view.more, 1);
  assert.equal(nobodyText(device()), 'Ни у кого');
  assert.equal(nobodyText(device({ checked_at: null })), 'Ещё не проверяли');
});

test('под именами видно, что панель сделала и что не получилось', () => {
  assert.equal(holdersNote(device()), null);
  assert.match(holdersNote(device({ holders: [holder()] })).text, /^заметили /);
  assert.deepEqual(holdersNote(device({ action: 'disable', holders: [holder({ state: 'off' })] })), { text: 'подписка выключена', bad: false });
  assert.deepEqual(holdersNote(device({ action: 'disable', holders: [holder({ state: 'off' }), holder({ client_id: 8, state: 'off' })] })), { text: `выключены 2${NB}подписки`, bad: false });
  assert.deepEqual(holdersNote(device({ action: 'disable', holders: [holder({ state: 'off' }), holder({ client_id: 8, state: 'done' })] })), { text: `выключена 1${NB}подписка`, bad: false });
  assert.deepEqual(holdersNote(device({ action: 'unlink', holders: [holder({ state: 'failed', note: 'Remnawave не ответила' })] })), { text: 'Отвязать не получилось: Remnawave не ответила', bad: true });
  assert.deepEqual(holdersNote(device({ action: 'disable', holders: [holder({ note: 'подписка уже была выключена' })] })), { text: 'подписка уже была выключена', bad: false });
  assert.match(holdersNote(device({ action: 'unlink', holders: [holder({ present: false, times: 2 })] })).text, new RegExp(`^срабатывало 2${NB}раза, последний `));
});

test('перед мерой форма спрашивает и говорит, скольких заденет', () => {
  assert.equal(actionAsk('unlink', 2).title, `Отвязать устройство у 2${NB}клиентов?`);
  assert.equal(actionAsk('disable', 1).title, `Выключить подписку у 1${NB}клиента?`);
  assert.match(actionAsk('unlink', 0).text, /Сейчас его нет ни у кого/);
  assert.match(actionAsk('disable', 0).text, /Сейчас его нет ни у кого/);
});

test('смена действия предупреждает о клиентах и о выключенных подписках', () => {
  const off = device({ action: 'disable', holders: [holder({ state: 'off' })] });
  assert.deepEqual(changeText(off, 'disable').title, null);
  assert.match(changeText(off, 'notify').text, /Выключенная подписка снова включится\.$/);
  assert.equal(changeText(off, 'unlink').title, `Отвязать устройство у 1${NB}клиента?`);
  assert.match(changeText(off, 'unlink').text, /снова включится\.$/);
  const plain = device({ holders: [holder(), holder({ client_id: 8 })] });
  assert.equal(changeText(plain, 'disable').title, `Выключить подписку у 2${NB}клиентов?`);
  assert.equal(changeText(plain, 'disable').yes, 'Выключать');
  assert.doesNotMatch(changeText(plain, 'notify').text, /включ/);
});

test('когда устройство убирают, панель говорит о подписках, которые вернёт', () => {
  assert.equal(removeText(device({ holders: [holder()] })), 'Панель перестанет за ним следить.');
  assert.match(removeText(device({ holders: [holder({ state: 'off' })] })), new RegExp(`снова включит 1${NB}подписку`));
});

test('проверка устройства называет клиентов и чужих пользователей Remnawave', () => {
  const owner = (id, name) => ({ client_id: id, client: { client_id: id, name } });
  assert.deepEqual(ownersText({ title: null, owners: [], strangers: 0, listed: false }), { strong: 'Сейчас устройства нет ни у кого из клиентов', rest: '' });
  assert.deepEqual(ownersText({ title: 'iPhone', owners: [owner(7, 'Артём Л.'), owner(8, 'Ольга')], strangers: 0, listed: false }), { strong: `Сейчас у 2${NB}клиентов: `, rest: 'Артём Л., Ольга' });
  assert.match(ownersText({ title: 'iPhone', owners: [], strangers: 1, listed: false }).rest, /Remnawave не из этой панели/);
});

test('у ноды в списке видно, почему блокировка на неё не дойдёт', () => {
  assert.equal(nodeNote(node('NL-1')), null);
  assert.equal(nodeNote(node('NL-1', { connected: false })), 'не в сети');
  assert.equal(nodeNote(node('NL-1', { connected: false, trouble: 'old_node' })), 'нужна нода 2.7.0 или новее');
});

test('у каждого действия своё название', () => {
  assert.equal(actionText('notify'), 'Только сообщить');
  assert.equal(actionText('unlink'), 'Отвязать');
  assert.equal(actionText('disable'), 'Выключить подписку');
});
