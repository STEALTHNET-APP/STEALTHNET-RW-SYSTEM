import assert from 'node:assert/strict';
import test from 'node:test';
import { tariffGroups } from './limitTariffs.ts';

const tariff = (id, name, category, on_sale = true) => ({ id, name, category, on_sale });

test('тарифы одной категории идут без заголовка, скрытый помечен', () => {
  assert.deepEqual(tariffGroups([tariff(1, 'Стандарт', 'Обычные'), tariff(2, 'Большой', 'Обычные', false)], []), [
    {
      title: null,
      items: [
        { id: 1, name: 'Стандарт', note: null },
        { id: 2, name: 'Большой', note: 'не продаётся' },
      ],
    },
  ]);
});

test('несколько категорий подписаны, порядок сохраняется', () => {
  const groups = tariffGroups([tariff(3, 'Стандарт', 'Обычные'), tariff(1, 'Стандарт', 'Семейные'), tariff(2, 'Большой', 'Семейные')], []);
  assert.deepEqual(
    groups.map((group) => [group.title, group.items.map((item) => item.id)]),
    [
      ['Обычные', [3]],
      ['Семейные', [1, 2]],
    ],
  );
});

test('удалённый тариф из правила остаётся в списке отдельно', () => {
  const kept = [
    { id: 1, name: 'Стандарт', category: 'Обычные', deleted: false },
    { id: 9, name: 'Старый', category: 'Обычные', deleted: true },
  ];
  assert.deepEqual(
    tariffGroups([tariff(1, 'Стандарт', 'Обычные')], kept).map((group) => [group.title, group.items.map((item) => item.name)]),
    [
      [null, ['Стандарт']],
      ['Удалённые', ['Старый']],
    ],
  );
  assert.deepEqual(tariffGroups([], []), []);
});

test('пока список тарифов не загружен, видны уже выбранные', () => {
  const kept = [{ id: 1, name: 'Стандарт', category: 'Обычные', deleted: false }];
  assert.deepEqual(tariffGroups(null, kept), [{ title: null, items: [{ id: 1, name: 'Стандарт', note: null }] }]);
  assert.deepEqual(tariffGroups(null, []), []);
});
