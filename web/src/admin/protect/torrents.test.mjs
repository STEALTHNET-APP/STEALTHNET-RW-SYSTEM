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
  addressText,
  emptyText,
  hiddenText,
  measuresBody,
  measuresLead,
  nodesLead,
  nodesText,
  pausedText,
  pollTrouble,
  previewText,
  reportsText,
  restrictText,
  shownAddresses,
  spans,
  spanText,
  thresholdOf,
  thresholdProblem,
  troubleText,
  turnOffText,
  turnOnText,
  unblockAsk,
  unblockedText,
  untilText,
  warnText,
} = await import('./torrentsModel.ts');

const NB = ' ';
const local = (day, hour, minute) => new Date(2026, 11, day, hour, minute).toISOString();
const NOW = new Date(2026, 11, 10, 2, 30).getTime();

function summary(extra = {}) {
  return {
    days: 14,
    measures: {
      warn: { on: false, reports: 3, days: 7, since: null },
      restrict: { on: false, reports: 10, days: 7, hours: 24, since: null },
    },
    over: { warn: 3, restrict: 2 },
    restricted: 0,
    alert: { on: false, ready: true },
    poll: { at: local(10, 2, 25), ok: true, supported: true },
    ...extra,
  };
}

function measures(warn, restrict) {
  const base = summary().measures;
  return { warn: { ...base.warn, ...warn }, restrict: { ...base.restrict, ...restrict } };
}

test('отрезки времени не длиннее срока хранения', () => {
  assert.deepEqual(spans(14), [1, 7, 14]);
  assert.deepEqual(spans(30), [1, 7, 30]);
  assert.deepEqual(spans(7), [1, 7]);
  assert.deepEqual(spans(3), [1, 3]);
  assert.deepEqual(spans(1), [1]);
  assert.deepEqual([1, 7, 30].map(spanText), ['Сутки', `7${NB}дней`, `30${NB}дней`]);
});

test('срок блокировки: сегодня, завтра или дата', () => {
  assert.equal(untilText(local(10, 3, 14), NOW), '03:14');
  assert.equal(untilText(local(11, 0, 5), NOW), 'завтра, 00:05');
  assert.equal(untilText(local(12, 18, 0), NOW), `12${NB}декабря, 18:00`);
});

test('состояние адреса словами', () => {
  const address = (state, until = null) => ({ address: '203.0.113.24', state, until, last_at: local(10, 2, 0) });
  assert.equal(addressText(address('blocked', local(10, 3, 14)), NOW), 'заблокирован до 03:14');
  assert.equal(addressText(address('blocked'), NOW), 'заблокирован до перезапуска ноды');
  assert.equal(addressText(address('over'), NOW), 'блокировка закончилась');
  assert.equal(addressText(address('lifted'), NOW), 'блокировка снята');
  assert.equal(addressText(address('never'), NOW), 'плагин не блокирует, только сообщает');
  assert.equal(pausedText({ until: local(11, 2, 14) }, NOW), 'подписка выключена до завтра, 02:14');
  assert.equal(pausedText({ until: null }, NOW), 'подписка выключена');
});

test('длинные списки адресов и нод сворачиваются', () => {
  const list = [1, 2, 3, 4, 5].map((n) => ({ address: `203.0.113.${n}`, state: 'over', until: null, last_at: local(10, 1, 0) }));
  assert.equal(shownAddresses(list.slice(0, 3), false).length, 3);
  assert.equal(shownAddresses(list, false).length, 2);
  assert.equal(hiddenText(list), `ещё 3${NB}адреса`);
  assert.equal(shownAddresses(list, true).length, 5);
  const nodes = ['NL-1', 'DE-1', 'FI-1', 'SE-1', 'PL-1'].map((name) => ({ name }));
  assert.equal(nodesText(nodes.slice(0, 4)), 'NL-1, DE-1, FI-1, SE-1');
  assert.equal(nodesText(nodes), 'NL-1, DE-1, FI-1 и ещё 2');
});

test('вопрос о снятии называет единственный адрес', () => {
  const item = (states) => ({ addresses: states.map((state, n) => ({ address: `203.0.113.${n + 1}`, state, until: null, last_at: local(10, 1, 0) })) });
  assert.equal(unblockAsk(item(['over', 'blocked'])), 'Снять блокировку с адреса 203.0.113.2?');
  assert.equal(unblockAsk(item(['blocked', 'blocked'])), `Снять блокировку с 2${NB}адресов?`);
  assert.equal(unblockedText(1), 'Блокировка снята');
  assert.equal(unblockedText(3), `Блокировка снята с 3${NB}адресов`);
});

test('пустой список объясняет причину', () => {
  assert.equal(emptyText(summary({ poll: null }), 7), 'Отчётов пока нет. Панель спрашивает их у Remnawave каждые 5 минут');
  assert.equal(emptyText(summary(), 7), `Отчётов о торрентах за 7${NB}дней нет`);
  assert.equal(emptyText(summary(), 1), 'Отчётов о торрентах за сутки нет');
  assert.equal(pollTrouble(summary()), null);
  assert.equal(pollTrouble(summary({ poll: null })), null);
  assert.match(pollTrouble(summary({ poll: { at: local(10, 2, 25), ok: false, supported: false } })), /^Remnawave не ответила на проверку/);
  assert.equal(reportsText(0), 'нет отчётов');
  assert.equal(reportsText(21), `21${NB}отчёт`);
});

test('сколько нод работает', () => {
  const node = (trouble) => ({ uuid: 'n', name: 'NL-1', plugin: null, trouble, version: null });
  assert.equal(nodesLead([]), 'В Remnawave нет включённых нод');
  assert.match(nodesLead([node(null), node('no_plugin'), node(null)]), /^Плагин работает на 2 из 3\./);
  assert.match(nodesLead([node(null)]), /^Плагин работает на всех нодах\./);
  assert.match(nodesLead([node(null), node('unknown'), node('no_plugin')]), /^Плагин работает на 1 из 3, ещё на 1 проверить не удалось\./);
  assert.match(nodesLead([node('unknown'), node('no_plugin')]), /^Проверить плагин не удалось на 1 из 2\./);
  assert.match(nodesLead([node('unknown'), node('unknown')]), /^Проверить плагин не удалось\./);
});

test('у каждой неполадки есть понятное объяснение', () => {
  for (const trouble of ['no_plugin', 'blocker_off', 'unknown', 'offline', 'old_node', 'old_xray', 'old_kernel', 'no_sniffing']) {
    const text = troubleText({ uuid: 'n', name: 'TR-1 Стамбул', plugin: 'Default', trouble, version: '5.4.0' });
    assert.ok(text.title && text.note, trouble);
    assert.equal(text.steps === null, trouble === 'offline', trouble);
  }
  assert.equal(troubleText({ uuid: 'n', name: 'NL-1', plugin: 'Default', trouble: null, version: null }), null);
  assert.equal(
    troubleText({ uuid: 'n', name: 'US-1', plugin: 'Default', trouble: 'blocker_off', version: null }).note,
    'Плагин «Default» назначен, но блокировка торрентов в нём не включена',
  );
  const unread = (plugin) => troubleText({ uuid: 'n', name: 'US-1', plugin, trouble: 'unknown', version: null });
  assert.equal(unread('Default').title, 'Проверить не удалось');
  assert.equal(unread('Default').note, 'Remnawave не отдала настройки плагина «Default»');
  assert.equal(unread('').note, 'Remnawave не отдала настройки плагина');
  assert.equal(troubleText({ uuid: 'n', name: 'US-1', plugin: 'A', trouble: 'old_kernel', version: '5.4.0' }).note, 'Сейчас 5.4.0, плагинам нужно 5.7 или новее');
});

test('выключенная мера показывает, кого она коснулась бы', () => {
  assert.equal(warnText(summary()), `После 3${NB}отчётов за 7${NB}дней, в бот или на почту. Сейчас получили бы 3${NB}клиента`);
  assert.equal(restrictText(summary()), `После 10${NB}отчётов за 7${NB}дней, на 24${NB}часа. Сейчас под меру попали бы 2${NB}клиента`);
  assert.equal(warnText(summary({ over: { warn: 0, restrict: 0 } })), `После 3${NB}отчётов за 7${NB}дней, в бот или на почту. Сейчас не получил бы никто`);
  assert.equal(restrictText(summary({ over: { warn: 0, restrict: 1 } })), `После 10${NB}отчётов за 7${NB}дней, на 24${NB}часа. Сейчас под меру попал бы 1${NB}клиент`);
});

test('включённая мера показывает, с какого времени считает', () => {
  const on = summary({ measures: measures({ on: true, reports: 1, days: 1, since: local(10, 14, 0) }, { on: true, since: local(9, 9, 30) }), restricted: 2 });
  assert.equal(warnText(on), `После 1${NB}отчёта за сутки, в бот или на почту. Считаются отчёты с 10${NB}декабря, 14:00.`);
  assert.equal(
    restrictText(on),
    `После 10${NB}отчётов за 7${NB}дней, на 24${NB}часа. Считаются отчёты с 9${NB}декабря, 09:30. Сейчас выключено: 2${NB}подписки.`,
  );
  assert.equal(turnOffText(on), `2${NB}подписки, выключенные за торренты, снова заработают через пару минут.`);
});

test('подпись карточки честно говорит, трогает ли панель клиентов', () => {
  assert.equal(measuresLead(summary()), 'Сейчас панель только показывает список и клиентов не трогает');
  assert.equal(measuresLead(summary({ alert: { on: true, ready: true } })), 'Сейчас панель пишет администраторам, а клиентов не трогает');
  assert.equal(measuresLead(summary({ measures: measures({ on: true }, { on: true }) })), 'Сейчас панель пишет клиентам и выключает подписки');
  assert.equal(
    measuresLead(summary({ measures: measures({ on: true }, { on: true }), alert: { on: true, ready: true } })),
    'Сейчас панель пишет клиентам, выключает подписки и пишет администраторам',
  );
});

test('перед включением меры видно число клиентов', () => {
  assert.match(turnOnText('warn', summary()), new RegExp(`сообщение получили бы 3${NB}клиента\\. Считаться будут только новые отчёты`));
  assert.match(turnOnText('restrict', summary()), new RegExp(`под меру попали бы 2${NB}клиента\\. Считаться будут только новые отчёты`));
  assert.match(turnOnText('restrict', summary({ over: { warn: 0, restrict: 0 } })), /под меру не попал бы никто/);
  assert.equal(previewText('warn', 0), 'Сейчас столько отчётов нет ни у кого');
  assert.equal(previewText('restrict', 1), `Сейчас под меру попал бы 1${NB}клиент`);
});

test('пороги проверяются до отправки', () => {
  assert.equal(thresholdOf(' 12 '), 12);
  for (const raw of ['', 'abc', '1.5', '-3', '1234567']) {
    assert.equal(thresholdOf(raw), null, raw);
  }
  const good = { reports: 3, days: 7, hours: 24 };
  assert.equal(thresholdProblem('warn', good, 14), null);
  assert.equal(thresholdProblem('warn', { ...good, hours: null }, 14), null);
  assert.match(thresholdProblem('restrict', { ...good, hours: null }, 14), /от 1 до 720 часов/);
  assert.match(thresholdProblem('warn', { ...good, reports: 0 }, 14), /от 1 до 1000/);
  assert.match(thresholdProblem('warn', { ...good, days: 15 }, 14), /от 1 до 14/);
});

test('сохранение одной меры не меняет другую', () => {
  const now = measures({ on: true, since: local(9, 1, 0) }, { hours: 48 });
  assert.deepEqual(measuresBody(now, { restrict: { on: true } }), {
    warn: { on: true, reports: 3, days: 7 },
    restrict: { on: true, reports: 10, days: 7, hours: 48 },
  });
});
