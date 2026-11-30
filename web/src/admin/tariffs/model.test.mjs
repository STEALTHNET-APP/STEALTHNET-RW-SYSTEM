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

const { blankDraft, inputOf, moveItem, sortPeriodsByDays } = await import('./model.ts');

test('moveItem переставляет элементы и не меняет исходный список', () => {
  const source = ['a', 'b', 'c', 'd'];
  assert.deepEqual(moveItem(source, 2, 1), ['a', 'c', 'b', 'd']);
  assert.deepEqual(moveItem(source, 0, 3), ['b', 'c', 'd', 'a']);
  assert.deepEqual(moveItem(source, 0, -1), source);
  assert.deepEqual(moveItem(source, 3, 4), source);
  assert.deepEqual(source, ['a', 'b', 'c', 'd']);
});

test('sortPeriodsByDays сортирует сроки по возрастанию, оставляя пустые в конце', () => {
  const mk = (key, days) => ({ key, id: null, days, price: '100', stars: '', other: null, sort: 0, active: true });
  const input = [mk('p1', '30'), mk('p2', ''), mk('p3', '7'), mk('p4', '1'), mk('p5', '0'), mk('p6', '365')];
  const sorted = sortPeriodsByDays(input);
  assert.deepEqual(
    sorted.map((p) => p.key),
    ['p4', 'p3', 'p1', 'p6', 'p2', 'p5'],
  );
});

test('inputOf проставляет sort по текущему порядку сроков после перестановки', () => {
  const draft = blankDraft(1, [{ uuid: '00000000-0000-0000-0000-000000000001', name: 'EU', nodes: 1 }], 'RUB', 3);
  draft.name = 'Стандарт';
  draft.periods = [
    { key: 'a', id: 10, days: '30', price: '199', stars: '', other: null, sort: 0, active: true },
    { key: 'b', id: 11, days: '7', price: '79', stars: '', other: null, sort: 1, active: true },
    { key: 'c', id: null, days: '1', price: '19', stars: '', other: null, sort: 2, active: true },
  ];
  draft.periods = sortPeriodsByDays(draft.periods);
  const { body, error } = inputOf(draft, 'RUB');
  assert.equal(error, null);
  assert.equal(body.sort, 3);
  assert.deepEqual(
    body.periods.map((p) => ({ days: p.days, sort: p.sort })),
    [
      { days: 1, sort: 0 },
      { days: 7, sort: 1 },
      { days: 30, sort: 2 },
    ],
  );
});
