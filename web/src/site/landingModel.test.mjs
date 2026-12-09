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

const { afterNote, everywhereOf, flippedHidden, isRow, movedOrder, rowCards, rowOffers, rowSpec } = await import('./landingModel.ts');

test('точка перед «Во всех вариантах» ставится, только если описание не кончается знаком', () => {
  const stop = [
    'Скидка -5%',
    '<b>Скидка -20%</b>',
    'Тариф «Семья»',
    'Оплата в <a href="https://t.me/bot">боте</a>',
    'Версия <code>2.1</code>',
  ];
  for (const note of stop) {
    assert.equal(afterNote(note), '. ', note);
  }
  const ended = [
    'Оплата в боте.',
    'Скидка!',
    'Подходит для семьи?',
    'И это не всё…',
    'Подробнее в боте...',
    '<b>Скидка -20%!</b>',
    'Оплата в <a href="https://t.me/bot">боте</a>.',
    '<i>Подарок. </i>',
    'Пишите «спасибо».',
    'Он ответил: «Спасибо.»',
    '(Только для новых клиентов.)',
    'Отзыв: «Это „лучший“ тариф!»',
    '&quot;Готово.&quot;',
  ];
  for (const note of ended) {
    assert.equal(afterNote(note), ' ', note);
  }
});

const GB = 1024 ** 3;
const plain = (text) => text.replace(/\u00a0/g, ' ');

function offer(id, { devices = 3, limit = null, countries = [], periods = [] } = {}) {
  return {
    category: { id: 1, name: 'Основные', sort: 0 },
    tariff: { id, name: `Тариф ${id}`, description: null, devices: { included: devices, extra: null }, traffic: { limit_bytes: limit, reset: 'month' } },
    periods,
    countries,
  };
}

function term(id, days, months) {
  return { period_id: id, days, months };
}

const ids = (list) => list.map((o) => o.tariff.id);

test('одним рядом тарифы идут по списку оператора, новые в конце, скрытых нет', () => {
  const offers = [offer(1), offer(2), offer(3), offer(4)];
  assert.deepEqual(ids(rowOffers(offers, null, null)), [1, 2, 3, 4]);
  assert.deepEqual(ids(rowOffers(offers, [3, 99, 1, 3], [2])), [3, 1, 4]);
  assert.deepEqual(ids(rowOffers(offers, null, [1, 2, 3, 4])), []);
  assert.equal(isRow('row'), true);
  for (const layout of ['tabs', 'grid', null, undefined]) {
    assert.equal(isRow(layout), false, String(layout));
  }
});

test('одним рядом каждый срок — своя карточка, выделена первая по списку с выделенным сроком', () => {
  const a = offer(1, { periods: [term(11, 30, 1), term(12, 365, 12)] });
  const b = offer(2, { periods: [term(21, 365, 12)] });
  const { cards, marked } = rowCards([b, a], { months: 12 });
  assert.deepEqual(
    cards.map((card) => [card.offer.tariff.id, card.period.period_id]),
    [
      [2, 21],
      [1, 11],
      [1, 12],
    ],
  );
  assert.equal(marked, 0);
  assert.equal(rowCards([a, b], { months: 12 }).marked, 1);
  assert.equal(rowCards([a, b], { days: 7 }).marked, -1);
  assert.equal(rowCards([a, b], null).marked, -1);
  assert.deepEqual(rowCards([], { months: 12 }), { cards: [], marked: -1 });
});

test('строка «Во всех вариантах» только про то, что есть у всех показанных тарифов', () => {
  const same = rowSpec([offer(1), offer(2)]);
  assert.deepEqual(same.common.map(plain), ['3 устройства', 'трафик без лимита']);
  assert.deepEqual([...same.own.values()], [[], []]);
  assert.equal(plain(everywhereOf(same.common)), 'Во всех вариантах: 3 устройства, трафик без лимита.');

  const mixed = rowSpec([offer(1), offer(2, { devices: 10 }), offer(3, { limit: 50 * GB })]);
  assert.deepEqual(mixed.common, []);
  assert.equal(everywhereOf(mixed.common), '');
  assert.deepEqual(
    [...mixed.own.entries()].map(([id, parts]) => [id, parts.map(plain)]),
    [
      [1, ['3 устройства', 'трафик без лимита']],
      [2, ['10 устройств', 'трафик без лимита']],
      [3, ['3 устройства', '50 ГБ в месяц']],
    ],
  );

  const servers = rowSpec([offer(1, { countries: ['NL'] }), offer(2)]);
  assert.deepEqual(servers.common.map(plain), ['3 устройства', 'трафик без лимита']);
  assert.deepEqual(servers.own.get(1)?.map(plain), ['серверы в Нидерландах']);
  assert.deepEqual(servers.own.get(2), []);
});

test('стрелки переставляют тариф, а порядок каталога как есть не хранится', () => {
  const offers = [offer(1), offer(2), offer(3)];
  assert.deepEqual(movedOrder(offers, null, 2, -1), [1, 3, 2]);
  assert.deepEqual(movedOrder(offers, null, 0, 1), [2, 1, 3]);
  assert.equal(movedOrder(offers, [1, 3, 2], 2, -1), null);
  assert.deepEqual(movedOrder(offers, [2, 1], 2, -1), [2, 3, 1]);
  assert.deepEqual(movedOrder(offers, [7, 3], 0, 1), [1, 3, 2, 7]);
  assert.deepEqual(movedOrder(offers, [2, 7], 0, 1), [1, 2, 3, 7]);
  assert.deepEqual(movedOrder(offers, [2, 1], 0, -1), [2, 1]);
  assert.equal(movedOrder(offers, null, 2, 1), null);
  assert.equal(movedOrder(offers, null, 5, -1), null);
});

test('выключатель прячет тариф и возвращает его на сайт', () => {
  assert.deepEqual(flippedHidden(null, 3), [3]);
  assert.deepEqual(flippedHidden([3], 5), [3, 5]);
  assert.deepEqual(flippedHidden([3, 5], 3), [5]);
  assert.equal(flippedHidden([5], 5), null);
});
