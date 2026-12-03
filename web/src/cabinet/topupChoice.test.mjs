import { test } from 'node:test';
import assert from 'node:assert/strict';
import { rememberAmount, startAmount } from './topupChoice.ts';

const RUB = [30_000, 50_000, 100_000, 200_000].map((minor) => ({ minor }));

function memory() {
  const data = new Map();
  return {
    getItem: (key) => data.get(key) ?? null,
    setItem: (key, value) => data.set(key, String(value)),
  };
}

test('в первый раз выбрана первая сумма', () => {
  assert.equal(startAmount(RUB, 'RUB', memory()), 30_000);
});

test('после обновления страницы выбрана последняя нажатая сумма', () => {
  const store = memory();
  rememberAmount(100_000, 'RUB', store);
  assert.equal(startAmount(RUB, 'RUB', store), 100_000);
  rememberAmount(50_000, 'RUB', store);
  assert.equal(startAmount(RUB, 'RUB', store), 50_000);
});

test('если такой суммы больше нет, выбрана первая', () => {
  const store = memory();
  rememberAmount(70_000, 'RUB', store);
  assert.equal(startAmount(RUB, 'RUB', store), 30_000);
});

test('сумма в другой валюте не подхватывается', () => {
  const store = memory();
  rememberAmount(50_000, 'USD', store);
  assert.equal(startAmount(RUB, 'RUB', store), 30_000);
  assert.equal(startAmount([{ minor: 500 }, { minor: 50_000 }], 'USD', store), 50_000);
});

test('без сумм ничего не выбрано', () => {
  assert.equal(startAmount([], 'USD', memory()), null);
});

test('без хранилища работает как в первый раз', () => {
  const broken = {
    getItem: () => {
      throw new Error('denied');
    },
    setItem: () => {
      throw new Error('denied');
    },
  };
  rememberAmount(100_000, 'RUB', broken);
  assert.equal(startAmount(RUB, 'RUB', broken), 30_000);
  assert.equal(startAmount(RUB, 'RUB', null), 30_000);
  assert.equal(startAmount(RUB, 'RUB'), 30_000);
});
