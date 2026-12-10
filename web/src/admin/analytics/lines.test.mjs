import { test } from 'node:test';
import assert from 'node:assert/strict';
import { breakdownRows, tableRows } from './csvTable.ts';
import { breakdownLines, cellList, tableLines } from './lines.ts';

const text = (value) => (value === null || value === undefined ? '' : String(value));
const share = (cells, col, i) => (cells[col.share_of] ? `${Math.round((cells[i] / cells[col.share_of]) * 100)}%` : null);

const table = {
  type: 'table',
  columns: [
    { title: 'Пришли', unit: 'count' },
    { title: 'Оплатили', unit: 'count', share_of: 0 },
    { title: 'Пик', unit: 'count' },
  ],
  rows: [
    { label: 'Реклама', cells: [30, 3, 9], children: [{ label: 'весна', cells: [20, 2, 9] }] },
    { label: 'Друзья', cells: [10, 5, 4] },
  ],
  total: { label: 'Итого', cells: [40, 8, null] },
};

const breakdown = {
  key: 'tariff',
  title: 'По тарифам',
  rows: [
    { key: 'a', label: 'Первый', value: 700, count: 7, prev: 500 },
    { key: 'b', label: 'Второй', value: 300, count: 3 },
  ],
  total: { value: 1000, count: 10, prev: 500 },
};

test('итог таблицы — первая строка, остальные идут как шли', () => {
  const lines = tableLines(table);
  assert.deepEqual(
    lines.map(({ row, total }) => [row.label, total]),
    [['Итого', true], ['Реклама', false], ['Друзья', false]],
  );
});

test('нет итога от сервера — строки «Итого» нет', () => {
  const { total, ...plain } = table;
  assert.deepEqual(tableLines(plain).map(({ row }) => row.label), ['Реклама', 'Друзья']);
  assert.deepEqual(breakdownLines({ ...breakdown, total: undefined }).map(({ row }) => row.label), ['Первый', 'Второй']);
});

test('в CSV итог стоит сразу под заголовками, проценты и пустые ячейки на местах', () => {
  assert.deepEqual(tableRows(table, tableLines(table), text, share), [
    ['', 'Пришли', 'Оплатили', 'Оплатили, доля', 'Пик'],
    ['Итого', '40', '8', '20%', ''],
    ['Реклама', '30', '3', '10%', '9'],
    ['  весна', '20', '2', '10%', '9'],
    ['Друзья', '10', '5', '50%', '4'],
  ]);
});

test('подпись итога попадает в CSV отдельным столбцом', () => {
  const noted = { ...table, total: { ...table.total, sub: 'только время внутри периода' } };
  const [head, total, first] = tableRows(noted, tableLines(noted), text, share);
  assert.deepEqual(head.slice(0, 3), ['', '', 'Пришли']);
  assert.deepEqual(total.slice(0, 3), ['Итого', 'только время внутри периода', '40']);
  assert.deepEqual(first.slice(0, 3), ['Реклама', '', '30']);
});

test('«Из чего сложилось»: итог первой строкой на экране и в CSV', () => {
  const lines = breakdownLines(breakdown);
  assert.deepEqual(lines[0], { row: { key: 'total', label: 'Итого', value: 1000, count: 10, prev: 500 }, total: true });
  assert.deepEqual(breakdownRows(breakdown, lines, 'money', text), [
    ['По тарифам', 'Значение', 'Штук', 'Прошлый период'],
    ['Итого', '1000', 10, '500'],
    ['Первый', '700', 7, '500'],
    ['Второй', '300', 3, ''],
  ]);
});

test('число открывает свой список: столбец со своим списком, иначе первый столбец с долей', () => {
  const columns = [
    { title: 'Расход', unit: 'money' },
    { title: 'Пришли', unit: 'count' },
    { title: 'Оплатили', unit: 'count', share_of: 1 },
    { title: 'Подозрительные', unit: 'count', share_of: 1, list: 'suspicious' },
  ];
  const list = { kind: 'clients', set: 'source', slice: 'utm:vk' };
  const row = { label: 'vk', cells: [1000, 30, 3, 4], list };
  assert.equal(cellList(row, columns, 0), undefined);
  assert.equal(cellList(row, columns, 1), list);
  assert.equal(cellList(row, columns, 2), undefined);
  assert.deepEqual(cellList(row, columns, 3), { ...list, set: 'suspicious' });
  assert.equal(cellList({ ...row, cells: [1000, 30, 3, 0] }, columns, 3), undefined);
  assert.equal(cellList({ ...row, list: undefined }, columns, 3), undefined);
});
