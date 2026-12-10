import { test } from 'node:test';
import assert from 'node:assert/strict';
import { openTabs, startTab, tabNeed, usesFilters } from './tabs.ts';

const only = (list) => (permission) => list.includes(permission);

test('вкладка «Инфраструктура» открывается своим правом, остальные — правом «Деньги»', () => {
  assert.equal(tabNeed('infra'), 'infrastructure');
  assert.equal(tabNeed('economy'), 'money');
  assert.deepEqual(
    openTabs(only(['infrastructure'])).map(([key]) => key),
    ['infra'],
  );
  assert.equal(openTabs(only(['money'])).some(([key]) => key === 'infra'), false);
  assert.equal(openTabs(only(['money', 'infrastructure'])).length, 11);
});

test('начальная вкладка — из ссылки, если она доступна, иначе первая доступная', () => {
  assert.equal(startTab('economy', only(['money'])), 'economy');
  assert.equal(startTab('economy', only(['infrastructure'])), 'infra');
  assert.equal(startTab(null, only(['infrastructure'])), 'infra');
  assert.equal(startTab('infra', only(['money', 'infrastructure'])), 'infra');
  assert.equal(startTab(null, only(['money'])), 'money');
});

test('фильтры по тарифам и платёжкам к инфраструктуре не относятся', () => {
  assert.equal(usesFilters('infra'), false);
  assert.equal(usesFilters('money'), true);
});
