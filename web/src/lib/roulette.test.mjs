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

const { RECHECK_MS, errorText, freeDue, left, prizeGiven, recheckDue, rules, spinsLine, tile, zoneLabel } = await import('./roulette.ts');
const { ApiError } = await import('./api.ts');

const plain = (text) => text.replaceAll(' ', ' ');
const rub = (minor) => ({ minor, currency: 'RUB' });
const sector = (index, prize, chance, over = {}) => ({ index, prize, kind: prize.kind, title: '', custom: false, weight: 1, chance, ...over });
const spins = (over = {}) => ({ free_ready: false, free_next_at: null, free_blocked: null, purchase: 0, total: 0, ...over });
const wheel = (over = {}) => ({
  ready: true,
  version: 1,
  sectors: [],
  spins: spins(),
  free_every_days: null,
  free_for: 'all',
  per_purchase: false,
  purchase_min: null,
  history: [],
  ...over,
});
const NOW = Date.parse('2026-12-03T12:00:00Z');

test('плитка ленты показывает приз коротко', () => {
  assert.deepEqual(tile(sector(0, { kind: 'days', days: 3 }, 10)), { big: '+3', small: 'дня', empty: false, long: false });
  const cash = tile(sector(1, { kind: 'balance', amount: rub(5000) }, 10));
  assert.equal(plain(cash.big), '50 ₽');
  assert.equal(cash.small, 'на баланс');
  assert.equal(tile(sector(2, { kind: 'promo', percent: 10, valid_days: 14 }, 10)).big, '−10%');
  assert.deepEqual(tile(sector(3, { kind: 'empty' }, 10)), { big: 'Пусто', small: '', empty: true, long: false });
  assert.deepEqual(tile(sector(4, { kind: 'days', days: 30 }, 10, { custom: true, title: 'Суперприз' })), { big: 'Суперприз', small: '', empty: false, long: true });
});

test('до бесплатного вращения пишется понятный срок', () => {
  assert.equal(plain(left('2026-12-06T17:00:00Z', NOW)), 'через 3 дня 5 часов');
  assert.equal(plain(left('2026-12-05T12:00:00Z', NOW)), 'через 2 дня');
  assert.equal(plain(left('2026-12-03T14:30:00Z', NOW)), 'через 2 часа 30 минут');
  assert.equal(plain(left('2026-12-03T15:00:00Z', NOW)), 'через 3 часа');
  assert.equal(plain(left('2026-12-03T13:01:00Z', NOW)), 'через 1 час 1 минуту');
  assert.equal(plain(left('2026-12-03T12:10:00Z', NOW)), 'через 10 минут');
  assert.equal(left('2026-12-03T11:00:00Z', NOW), 'совсем скоро');
});

test('строка вращений объясняет, откуда они и когда будут', () => {
  assert.deepEqual(spinsLine(wheel({ spins: spins({ free_ready: true, purchase: 1, total: 2 }) }), NOW), { head: 'вращения есть', sub: '1 бесплатное и 1 за покупку', next: null });
  const later = spinsLine(wheel({ spins: spins({ free_next_at: '2026-12-04T12:00:00Z' }) }), NOW);
  assert.equal(later.head, 'вращений нет');
  assert.equal(plain(later.sub), 'Бесплатное — через 1 день');
  assert.equal(spinsLine(wheel({ spins: spins({ free_blocked: 'Бесплатное — клиентам с подпиской' }) }), NOW).sub, 'Бесплатное — клиентам с подпиской');
  assert.equal(spinsLine(wheel({ per_purchase: true }), NOW).sub, 'Вращение даётся за каждую покупку');
  assert.equal(spinsLine(wheel(), NOW).sub, 'Загляните позже');
  assert.equal(later.next, null);
});

test('с купленными вращениями видно, когда будет следующее бесплатное', () => {
  const bought = spinsLine(wheel({ spins: spins({ free_next_at: '2026-12-06T17:00:00Z', purchase: 2, total: 2 }) }), NOW);
  assert.equal(bought.head, 'вращения есть');
  assert.equal(bought.sub, '2 за покупки');
  assert.equal(plain(bought.next), 'Следующее бесплатное — через 3 дня 5 часов');
  assert.equal(spinsLine(wheel({ spins: spins({ purchase: 1, total: 1 }) }), NOW).next, null);
  assert.equal(spinsLine(wheel({ spins: spins({ free_ready: true, free_next_at: '2026-12-06T17:00:00Z', total: 1 }) }), NOW).next, null);
});

test('без права на бесплатное срок не показывается, только причина', () => {
  const blocked = spinsLine(wheel({ spins: spins({ free_blocked: 'Бесплатно крутить можно клиентам с подпиской', purchase: 1, total: 1 }) }), NOW);
  assert.equal(blocked.next, null);
  assert.equal(blocked.sub, '1 за покупку');
});

test('рулетка ждёт срок бесплатного вращения и не дёргает сервер чаще раза в минуту', () => {
  const due = '2026-12-03T12:00:00Z';
  assert.equal(freeDue(null), null);
  assert.equal(freeDue(wheel({ spins: spins({ free_next_at: due }) })), due);
  assert.equal(freeDue(wheel({ spins: spins({ free_ready: true, free_next_at: due }) })), null);
  assert.equal(recheckDue(null, NOW, 0), false);
  assert.equal(recheckDue('2026-12-03T12:00:01Z', NOW, 0), false);
  assert.equal(recheckDue(due, NOW, 0), true);
  assert.equal(recheckDue(due, NOW, NOW - RECHECK_MS + 1), false);
  assert.equal(recheckDue(due, NOW, NOW - RECHECK_MS), true);
  assert.equal(recheckDue('не дата', NOW, 0), false);
});

test('правила собирают частоту, покупки и шансы с одинаковыми призами вместе', () => {
  const list = rules(
    wheel({
      free_every_days: 7,
      free_for: 'paid',
      per_purchase: true,
      purchase_min: rub(30000),
      sectors: [sector(0, { kind: 'empty' }, 30), sector(1, { kind: 'days', days: 3 }, 45.4), sector(2, { kind: 'empty' }, 24.6)],
    }),
  ).map(plain);
  assert.deepEqual(list, [
    'Бесплатно — раз в 7 дней, клиентам с купленной или подаренной подпиской.',
    'За каждую оплату от 300 ₽ — ещё одно вращение.',
    'Шансы: пусто — 54.6%, +3 дня — 45.4%.',
  ]);
  assert.deepEqual(rules(wheel({ free_every_days: 1, free_for: 'subscribers' })).map(plain), ['Бесплатно — раз в 1 день, клиентам с подпиской.']);
  assert.deepEqual(rules(wheel({ per_purchase: true, sectors: [sector(0, { kind: 'days', days: 3 }, 0)] })), ['За каждую оплату — ещё одно вращение.']);
});

test('без шансов от сервера строка про шансы не появляется', () => {
  const hidden = [sector(0, { kind: 'empty' }, null, { weight: null }), sector(1, { kind: 'days', days: 3 }, null, { weight: null })];
  assert.deepEqual(rules(wheel({ per_purchase: true, sectors: hidden })), ['За каждую оплату — ещё одно вращение.']);
});

test('ежедневная попытка называет полночь и часовой пояс', () => {
  const daily = (over) => rules(wheel({ free_every_days: 1, free_mode: 'daily', free_zone: 'Europe/Moscow', ...over })).map(plain);
  assert.deepEqual(daily({}), ['Бесплатная попытка каждый день в 00:00 (МСК).']);
  assert.deepEqual(daily({ free_for: 'subscribers' }), ['Бесплатная попытка каждый день в 00:00 (МСК), клиентам с подпиской.']);
  assert.deepEqual(daily({ free_for: 'paid', free_zone: 'Asia/Yekaterinburg' }), ['Бесплатная попытка каждый день в 00:00 (UTC+5), клиентам с купленной или подаренной подпиской.']);
  assert.deepEqual(daily({ free_mode: 'interval', free_zone: null }), ['Бесплатно — раз в 1 день.']);
  assert.equal(zoneLabel('Europe/Berlin', Date.parse('2026-07-01T00:00:00Z')), 'UTC+2');
  assert.equal(zoneLabel('Europe/Berlin', Date.parse('2026-12-01T00:00:00Z')), 'UTC+1');
  assert.equal(zoneLabel('Nowhere/City'), 'Nowhere/City');
});

test('выключенный модуль и сбой сети объясняются по-человечески', () => {
  assert.equal(errorText(new ApiError(404, 'module.disabled', 'Модуль выключен')), 'Рулетка сейчас выключена');
  assert.equal(errorText(new ApiError(422, 'roulette.no_spins', 'Вращений нет')), 'Вращений нет');
  assert.equal(errorText(new TypeError('fetch failed')), 'Сервер не ответил');
});

test('обновлять кабинет нужно только когда приз уже начислен', () => {
  const item = (prize) => ({ id: 1, sector: 0, title: '', prize, state: 'given', note: null, code: null, at: '2026-12-03T12:00:00Z' });
  assert.equal(prizeGiven(item({ kind: 'days', days: 3 })), true);
  assert.equal(prizeGiven(item({ kind: 'balance', amount: rub(100) })), true);
  assert.equal(prizeGiven(item({ kind: 'promo', percent: 10, valid_days: 14 })), false);
  assert.equal(prizeGiven(item({ kind: 'empty' })), false);
});
