import { test } from 'node:test';
import assert from 'node:assert/strict';
import { nextByLetter, step } from './pick.ts';

test('закрытый список открывается стрелками, Enter и пробелом на выбранном пункте, Home и End — на крайних', () => {
  for (const key of ['ArrowDown', 'ArrowUp', 'Enter', ' ']) {
    assert.equal(step(key, 2, 6, true), 2, key);
  }
  assert.equal(step('Home', 2, 6, true), 0);
  assert.equal(step('PageUp', 2, 6, true), 0);
  assert.equal(step('End', 2, 6, true), 5);
  assert.equal(step('PageDown', 2, 6, true), 5);
  assert.equal(step('Escape', 2, 6, true), null);
  assert.equal(step('Tab', 2, 6, true), null);
});

test('в открытом списке стрелки двигают по одному пункту и не выходят за края', () => {
  assert.equal(step('ArrowDown', 2, 6, false), 3);
  assert.equal(step('ArrowUp', 2, 6, false), 1);
  assert.equal(step('ArrowDown', 5, 6, false), 5);
  assert.equal(step('ArrowUp', 0, 6, false), 0);
  assert.equal(step('Home', 4, 6, false), 0);
  assert.equal(step('End', 1, 6, false), 5);
  assert.equal(step('Enter', 1, 6, false), null);
  assert.equal(step('ArrowDown', 0, 0, false), null);
});

test('буква переходит к следующему пункту на эту букву по кругу, без учёта регистра', () => {
  const labels = ['С запуска', 'Этот месяц', 'Прошлый месяц', '30 дней', '90 дней', '12 месяцев'];
  assert.equal(nextByLetter(labels, 0, 'п'), 2);
  assert.equal(nextByLetter(labels, 0, 'П'), 2);
  assert.equal(nextByLetter(labels, 2, 'с'), 0);
  assert.equal(nextByLetter(labels, 0, 'с'), 0);
  assert.equal(nextByLetter(labels, 0, '9'), 4);
  assert.equal(nextByLetter(labels, 0, 'я'), null);
  const twins = ['с прошлым периодом', 'с прошлым годом', 'не сравнивать'];
  assert.equal(nextByLetter(twins, 0, 'с'), 1);
  assert.equal(nextByLetter(twins, 1, 'с'), 0);
});
