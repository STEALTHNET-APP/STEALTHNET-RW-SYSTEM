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

const { freshPlans, hiddenNote, linkedTarget, openFor, plansFor, ruledFlat, ruledTargets, sellableTargets } = await import('./renewPlans.ts');

const sub = (id, categoryId, tariffId, kind = 'paid') => ({
  status: 'active',
  tariff: categoryId === null ? null : { category_id: categoryId },
  subscription: { id, kind, tariff_id: tariffId, ended_at: null, mirror: { expire_at: '2027-02-19T00:00:00Z' } },
});
const category = (id, limit = null) => ({ id, name: `Категория ${id}`, sort: id, subscription_limit: limit });
const offer = (id, group, days = [30]) => ({
  category: group,
  tariff: { id, devices: { included: 3, extra: null }, traffic: { limit_bytes: null, reset: 'never' } },
  periods: days.map((day, at) => ({ period_id: id * 10 + at, months: day / 30, days: day })),
});
const ids = (offers) => offers.map((item) => item.tariff.id);

const offers = [offer(1, category(1)), offer(2, category(1)), offer(3, category(2))];
const list = [sub(5, 1, 1), sub(7, 2, 3)];
const rule = { subscriptions: { 5: [1], 7: [3] }, fresh: [1, 2, 3] };

test('без правила список тарифов прежний', () => {
  assert.equal(freshPlans(offers, null), offers);
  for (const target of [null, 'new', 5, 7]) {
    assert.equal(plansFor(offers, null, target, list), offers);
  }
});

test('у каждой подписки свои тарифы, у новой все', () => {
  assert.deepEqual(ids(plansFor(offers, rule, 5, list)), [1]);
  assert.deepEqual(ids(plansFor(offers, rule, 7, list)), [3]);
  assert.deepEqual(ids(plansFor(offers, rule, 'new', list)), [1, 2, 3]);
  assert.deepEqual(ids(plansFor(offers, { ...rule, fresh: [3] }, 'new', list)), [3]);
});

test('подписку без ограничений можно продлить по всему, кроме полной чужой категории', () => {
  const full = [offer(1, category(1, 1)), offer(2, category(1, 1)), offer(3, category(2))];
  const held = [sub(5, 1, 1), sub(8, null, null)];
  const free = { subscriptions: { 5: [1] }, fresh: [3] };
  assert.deepEqual(ids(plansFor(full, free, 8, held)), [3]);
  assert.deepEqual(ids(plansFor(offers, free, 8, held)), [1, 2, 3]);
  assert.deepEqual(ids(plansFor(full.slice(0, 2), free, 8, held)), [1, 2]);
});

test('новая подписка не предлагается, когда оформить её не на что', () => {
  assert.deepEqual(ruledTargets(list, offers, rule, false, null), [5, 7, 'new']);
  assert.deepEqual(ruledTargets(list, offers, { ...rule, fresh: [] }, false, null), [5, 7]);
  assert.deepEqual(ruledTargets([], offers, { subscriptions: {}, fresh: [] }, false, null), ['new']);
  assert.deepEqual(ruledTargets(list, offers, rule, false, 7), [7]);
});

test('ссылка на тариф выбирает подписку, которой он подходит', () => {
  const targets = [5, 7, 'new'];
  assert.equal(linkedTarget(list, offers, rule, targets, 5, 1), 5);
  assert.equal(linkedTarget(list, offers, rule, targets, 5, 2), 'new');
  assert.equal(linkedTarget(list, offers, { ...rule, fresh: [] }, [5, 7], 5, 3), 7);
  assert.equal(linkedTarget(list, offers, { ...rule, fresh: [] }, [5, 7], 5, 2), 5);
  assert.equal(linkedTarget(list, offers, rule, targets, 5, 99), 5);
  assert.equal(linkedTarget(list, offers, rule, targets, 5, null), 5);
});

test('сроки отдельными тарифами собираются в один выбор и при правиле', () => {
  const terms = [offer(1, category(1), [30]), offer(2, category(1), [90]), offer(3, category(2), [30])];
  const own = { subscriptions: { 5: [1, 2] }, fresh: [1, 2, 3] };
  const plain = plansFor(terms, own, 5, list);
  assert.deepEqual(ids(ruledFlat(plain, plain, 'RUB')), [1, 2]);
  assert.equal(ruledFlat(plansFor(terms, own, 'new', list), terms, 'RUB'), null);
});

test('скрытый тариф открыт только подписке, которая на нём', () => {
  const hidden = { ...offer(4, category(1)), renews: [5] };
  const all = [hidden, ...offers];
  assert.equal(openFor(offers, 'new'), offers);
  assert.deepEqual(ids(plansFor(all, null, 5, list)), [4, 1, 2, 3]);
  for (const target of [null, 'new', 7]) {
    assert.deepEqual(ids(plansFor(all, null, target, list)), [1, 2, 3]);
  }
  assert.deepEqual(ids(freshPlans(all, null)), [1, 2, 3]);
  const own = { subscriptions: { 5: [4], 7: [3] }, fresh: [1, 2, 3] };
  assert.deepEqual(ids(plansFor(all, own, 5, list)), [4]);
  assert.deepEqual(ids(plansFor(all, own, 7, list)), [3]);
  assert.deepEqual(ids(plansFor(all, { subscriptions: {}, fresh: [1] }, 7, list)), [1, 2, 3]);
});

test('ссылка на скрытый тариф ведёт к своей подписке', () => {
  const all = [{ ...offer(4, category(1)), renews: [5] }, ...offers];
  assert.equal(linkedTarget(list, all, null, [7, 5, 'new'], 7, 4), 5);
  assert.equal(linkedTarget(list, all, null, [7, 'new'], 7, 4), 7);
  assert.equal(linkedTarget(list, all, null, [7, 5, 'new'], 7, 1), 7);
});

test('новая подписка не предлагается, когда в продаже ничего нет', () => {
  const hidden = { ...offer(4, category(1)), renews: [5] };
  assert.deepEqual(sellableTargets([5, 'new'], [hidden]), [5]);
  assert.deepEqual(sellableTargets([5, 'new'], [hidden, ...offers]), [5, 'new']);
  assert.deepEqual(sellableTargets([5, 'new'], []), [5, 'new']);
  assert.deepEqual(sellableTargets(['new'], [hidden]), ['new']);
});

test('подсказка про свой скрытый тариф и предупреждение при уходе с него', () => {
  const hidden = { ...offer(4, category(1)), renews: [5] };
  hidden.tariff.name = 'Старт';
  const all = [hidden, ...offers];
  assert.equal(hiddenNote(all, 5, hidden, undefined).own, true);
  const leaving = hiddenNote(all, 5, offers[0], undefined);
  assert.equal(leaving.own, false);
  assert.match(leaving.text, /Старт/);
  assert.match(hiddenNote(offers, 5, offers[0], 'Летний').text, /Летний/);
  assert.equal(hiddenNote(all, 'new', offers[0], undefined), null);
  assert.equal(hiddenNote(all, 7, offers[0], undefined), null);
  assert.equal(hiddenNote(all, 5, null, undefined), null);
});
