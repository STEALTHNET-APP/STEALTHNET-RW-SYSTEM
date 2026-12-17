import { test } from 'node:test';
import assert from 'node:assert/strict';
import { EMPTY, activeKinds, apiPairs, clearKind, conditionsJson, extraProblem, fromAudience, label, pathDetails, readParams, toAudience, writeParams } from './filters.ts';

const options = {
  tariffs: [
    { id: 1, name: 'Стандарт', category_id: 1, deleted: false },
    { id: 3, name: 'Семейный', category_id: 1, deleted: false },
    { id: 2, name: 'Unblock', category_id: 2, deleted: false },
  ],
  categories: [
    { id: 1, name: 'Стандарт' },
    { id: 2, name: 'Unblock' },
  ],
  utm: ['tiktok'],
};

test('адрес страницы читается и пишется без потерь', () => {
  const params = new URLSearchParams('tariff=3,1,3&status=active&source=bot,web,bad&paid=yes&paid_from=500&from=2026-11-01&to=2026-11-25&utm=tiktok&q=иван');
  const cond = readParams(params);
  assert.deepEqual(cond.tariff, [3, 1]);
  assert.equal(cond.status, 'active');
  assert.deepEqual(cond.source, ['bot', 'web']);
  assert.equal(cond.paid, true);
  assert.equal(cond.paid_from, 500);
  assert.equal(cond.from, '2026-11-01');
  const written = writeParams(cond, params);
  assert.equal(written.get('q'), 'иван');
  assert.equal(written.get('tariff'), '3,1');
  assert.deepEqual(readParams(written), cond);
});

test('старый адрес с segment и мусор в адресе', () => {
  assert.equal(readParams(new URLSearchParams('segment=expiring_soon')).status, 'expiring_soon');
  const junk = readParams(new URLSearchParams('status=lost&ends=0&ended=400&lang=de&tariff=x,-1&from=2026-13'));
  assert.deepEqual(junk, EMPTY);
});

test('даты уходят в API началом дня и днём после конца', () => {
  const cond = { ...EMPTY, from: '2026-11-01', to: '2026-11-25' };
  const pairs = Object.fromEntries(apiPairs(cond));
  assert.equal(pairs.from, new Date(2026, 10, 1).toISOString());
  assert.equal(pairs.to, new Date(2026, 10, 26).toISOString());
  const back = fromAudience(toAudience(cond));
  assert.equal(back.from, '2026-11-01');
  assert.equal(back.to, '2026-11-25');
});

test('аудитория рассылки и условия правила', () => {
  const cond = { ...EMPTY, tariff: [1], autorenew: false, invited: true };
  assert.deepEqual(toAudience(cond), { kind: 'filter', tariff: [1], autorenew: false, invited: true });
  assert.deepEqual(conditionsJson(cond), { tariff: [1], autorenew: false, invited: true });
  assert.equal(conditionsJson(EMPTY), null);
  assert.deepEqual(fromAudience({ kind: 'filter', tariff: [1], autorenew: false, invited: true }), cond);
});

test('подписи плашек', () => {
  const cond = { ...EMPTY, tariff: [1, 3, 2], source: ['bot'], ends: 7, paid_from: 1500, telegram: true, email: false };
  assert.equal(label('tariff', cond, options, 'RUB'), 'Тарифы: Стандарт, Семейный и ещё 1');
  assert.equal(label('source', cond, options, 'RUB'), 'Откуда: бот');
  assert.equal(label('term', cond, options, 'RUB'), 'Закончится в ближайшие 7 дней');
  assert.equal(label('paid', cond, options, 'RUB'), 'Оплатили от 1 500 ₽');
  assert.equal(label('paid', cond, options, 'USD'), 'Оплатили от $1 500');
  assert.equal(label('contact', cond, options, 'RUB'), 'Есть Telegram, без почты');
  assert.deepEqual(activeKinds(cond, true), ['tariff', 'term', 'source', 'contact', 'paid']);
  assert.deepEqual(activeKinds(clearKind(cond, 'contact'), true), ['tariff', 'term', 'source', 'paid']);
});

test('подключения: адрес, аудитория и подписи', () => {
  const never = readParams(new URLSearchParams('connected=never'));
  assert.equal(never.connected, 'never');
  assert.equal(label('connections', never, options, 'RUB'), 'Подключений ещё не было');
  assert.deepEqual(toAudience(never), { kind: 'filter', connected: 'never' });
  assert.deepEqual(fromAudience({ kind: 'filter', connected: 'never' }), never);
  assert.deepEqual(readParams(writeParams(never, new URLSearchParams())), never);
  const online = readParams(new URLSearchParams('connected=online'));
  assert.equal(label('connections', online, options, 'RUB'), 'Сейчас онлайн');
  const within = readParams(new URLSearchParams('connected_days=7'));
  assert.equal(within.connected_days, 7);
  assert.equal(label('connections', within, options, 'RUB'), 'Подключались за последние 7\u00a0дней');
  assert.equal(label('connections', { ...EMPTY, connected_days: 1 }, options, 'RUB'), 'Подключались за последние 1\u00a0день');
  const idle = readParams(new URLSearchParams('idle_days=30&lang=en'));
  assert.equal(idle.idle_days, 30);
  assert.equal(label('connections', idle, options, 'RUB'), 'Не подключались больше 30\u00a0дней');
  assert.equal(label('connections', { ...EMPTY, idle_days: 21 }, options, 'RUB'), 'Не подключались больше 21\u00a0дня');
  assert.equal(label('connections', { ...EMPTY, idle_days: 11 }, options, 'RUB'), 'Не подключались больше 11\u00a0дней');
  assert.deepEqual(Object.fromEntries(apiPairs(idle)), { idle_days: '30', lang: 'en' });
  assert.deepEqual(conditionsJson(idle), { idle_days: 30, lang: 'en' });
  assert.deepEqual(activeKinds(idle, true), ['connections', 'lang']);
  assert.deepEqual(clearKind(idle, 'connections'), { ...EMPTY, lang: 'en' });
});

test('подключения: из адреса берётся одно значение, мусор отбрасывается', () => {
  const both = readParams(new URLSearchParams('connected=never&connected_days=7&idle_days=30'));
  assert.equal(both.connected, 'never');
  assert.equal(both.connected_days, null);
  assert.equal(both.idle_days, null);
  const days = readParams(new URLSearchParams('connected_days=7&idle_days=30'));
  assert.equal(days.connected_days, 7);
  assert.equal(days.idle_days, null);
  assert.deepEqual(readParams(new URLSearchParams('connected=maybe&connected_days=0&idle_days=400')), EMPTY);
});

test('отбор по пути клиента приходит из ссылки и доходит до рассылки без потерь', () => {
  const path = { stop: 'connected', from: '2026-09-01', to: '2026-11-30', offset: 180, source: 'utm:vk/games', tariff: 3, again: true };
  const cond = readParams(new URLSearchParams({ path: JSON.stringify(path) }));
  assert.deepEqual(cond.path, path);
  assert.deepEqual(toAudience(cond), { kind: 'filter', path });
  assert.deepEqual(fromAudience(toAudience(cond)), cond);
  assert.deepEqual(readParams(writeParams(cond, new URLSearchParams('q=иван'))), cond);
  assert.deepEqual(JSON.parse(apiPairs(cond).find(([key]) => key === 'path')[1]), path);
  assert.deepEqual(activeKinds(cond, true), ['path']);
  assert.equal(label('path', cond, options, 'RUB'), 'Путь клиента: подключались, но не оплатили');
  assert.equal(pathDetails(cond.path), 'Пришли 01.09.2026 — 30.11.2026. С фильтрами, которые были выбраны в аналитике.');
  assert.equal(pathDetails({ stop: 'invoice', from: '2026-11-01', to: '2026-11-01', offset: 0 }), 'Первая покупка, 01.11.2026.');
  assert.deepEqual(clearKind(cond, 'path'), EMPTY);
});

test('битый путь клиента в ссылке отбрасывается', () => {
  for (const text of ['', 'null', '[]', '{', '{"stop":"came"}', '{"stop":"toString","from":"2026-09-01","to":"2026-09-02"}', '{"stop":"came","from":"вчера","to":"2026-09-02"}']) {
    assert.equal(readParams(new URLSearchParams({ path: text })).path, null, text);
  }
});

test('запрет тарифов: адрес, аудитория и подписи', () => {
  const blocked = readParams(new URLSearchParams('tariff_blocked=yes'));
  assert.equal(blocked.tariff_blocked, true);
  assert.equal(label('blocks', blocked, options, 'RUB'), 'Есть запрет тарифов');
  assert.equal(label('blocks', { ...EMPTY, tariff_blocked: false }, options, 'RUB'), 'Без запрета тарифов');
  assert.deepEqual(toAudience(blocked), { kind: 'filter', tariff_blocked: true });
  assert.deepEqual(fromAudience({ kind: 'filter', tariff_blocked: true }), blocked);
  assert.deepEqual(readParams(writeParams(blocked, new URLSearchParams())), blocked);
  assert.deepEqual(activeKinds(blocked, false), ['blocks']);
  assert.deepEqual(clearKind(blocked, 'blocks'), EMPTY);
  assert.deepEqual(apiPairs(blocked), [['tariff_blocked', 'yes']]);
});

test('доп. устройства: адрес, аудитория и подписи', () => {
  const cond = readParams(new URLSearchParams('tariff=1,3&extra_from=3'));
  assert.equal(cond.extra_from, 3);
  assert.equal(cond.extra_to, null);
  assert.deepEqual(toAudience(cond), { kind: 'filter', tariff: [1, 3], extra_from: 3 });
  assert.deepEqual(fromAudience(toAudience(cond)), cond);
  assert.deepEqual(readParams(writeParams(cond, new URLSearchParams('q=иван'))), cond);
  assert.deepEqual(apiPairs(cond), [['tariff', '1,3'], ['extra_from', '3']]);
  assert.deepEqual(activeKinds(cond, true), ['tariff', 'extra']);
  assert.deepEqual(clearKind(cond, 'extra'), { ...EMPTY, tariff: [1, 3] });
  const text = (from, to) => label('extra', { ...EMPTY, extra_from: from, extra_to: to }, options, 'RUB');
  assert.equal(text(3, null), 'Доп. устройств от 3');
  assert.equal(text(3, 5), 'Доп. устройств от 3 до 5');
  assert.equal(text(3, 3), 'Доп. устройств: 3');
  assert.equal(text(null, 2), 'Доп. устройств до 2');
  assert.equal(text(0, 2), 'Доп. устройств до 2');
  assert.equal(text(null, 0), 'Без доп. устройств');
  assert.equal(text(0, 0), 'Без доп. устройств');
  assert.equal(text(0, null), 'Доп. устройств от 0');
});

test('доп. устройства: ноль сохраняется, пустое условие не уходит', () => {
  const none = { ...EMPTY, extra_to: 0 };
  assert.deepEqual(conditionsJson(none), { extra_to: 0 });
  assert.deepEqual(activeKinds(none, false), ['extra']);
  assert.equal(conditionsJson(readParams(new URLSearchParams('extra_from=&extra_to='))), null);
  const old = fromAudience({ kind: 'filter', tariff: [1] });
  assert.equal(old.extra_from, null);
  assert.deepEqual(toAudience(old), { kind: 'filter', tariff: [1] });
});

test('доп. устройства: неверное число из ссылки не теряется и даёт ошибку', () => {
  for (const query of ['extra_from=5&extra_to=3', 'extra_from=-1', 'extra_to=1001', 'extra_from=много', 'extra_to=2.5']) {
    const cond = readParams(new URLSearchParams(query));
    assert.notEqual(extraProblem(cond), null, query);
    assert.notEqual(conditionsJson(cond), null, query);
    assert.equal(label('extra', cond, options, 'RUB'), 'Доп. устройства: неверный диапазон', query);
  }
  assert.equal(extraProblem(EMPTY), null);
  assert.equal(extraProblem({ ...EMPTY, extra_from: 3, extra_to: 3 }), null);
});
