import { test } from 'node:test';
import assert from 'node:assert/strict';
import { menuAllowed, ownPages } from './menuAccess.ts';

const support = (permission) => ['clients_read', 'clients_write', 'support'].includes(permission);
const MARKETING = ['marketing', 'broadcast', 'promo', 'promolinks', 'gifts', 'contests', 'roulette', 'utm'];
const marketer = (permission) => MARKETING.includes(permission);
const advertiser = (permission) => ['utm'].includes(permission);

test('поддержка не видит в меню разделы маркетинга и денег', () => {
  for (const module of ['analytics', 'referral', 'broadcast', 'promo', 'promolinks', 'gifts', 'contests', 'roulette', 'utm']) {
    assert.equal(menuAllowed(module, support), false, module);
  }
});

test('«Рефералы» открываются правом на заявки на вывод', () => {
  assert.equal(menuAllowed('referral', (permission) => permission === 'withdrawals'), true);
  assert.equal(menuAllowed('analytics', (permission) => permission === 'withdrawals'), false);
});

test('«Автоматизации» видны только с правом «Модули»', () => {
  const only = (list) => (permission) => list.includes(permission);
  assert.equal(menuAllowed('automations', support), false);
  assert.equal(menuAllowed('automations', only(['clients_read'])), false);
  assert.equal(menuAllowed('automations', only(['modules'])), true);
});

test('«Анти-шаринг» виден только с правом «Модули»', () => {
  const only = (list) => (permission) => list.includes(permission);
  assert.equal(menuAllowed('antishare', support), false);
  assert.equal(menuAllowed('antishare', only(['clients_read', 'clients_write'])), false);
  assert.equal(menuAllowed('antishare', only(['modules'])), true);
});

test('«Торренты» и «Блокировки» видны только с правом «Модули»', () => {
  const only = (list) => (permission) => list.includes(permission);
  for (const module of ['torrents', 'blocks']) {
    assert.equal(menuAllowed(module, support), false, module);
    assert.equal(menuAllowed(module, only(['clients_read', 'clients_write'])), false, module);
    assert.equal(menuAllowed(module, only(['modules'])), true, module);
  }
});

test('маркетинг видит свои разделы, но не деньги', () => {
  assert.equal(menuAllowed('broadcast', marketer), true);
  assert.equal(menuAllowed('promo', marketer), true);
  assert.equal(menuAllowed('utm', marketer), true);
  assert.equal(menuAllowed('referral', marketer), false);
  assert.equal(menuAllowed('analytics', marketer), false);
});

test('с одним правом «UTM-метки» в меню только метки', () => {
  assert.equal(menuAllowed('utm', advertiser), true);
  for (const module of ['analytics', 'referral', 'broadcast', 'promo', 'promolinks', 'gifts', 'contests', 'roulette']) {
    assert.equal(menuAllowed(module, advertiser), false, module);
  }
});

test('аналитика видна с правом «Деньги» или «Инфраструктура»', () => {
  const only = (list) => (permission) => list.includes(permission);
  assert.equal(menuAllowed('analytics', only(['infrastructure'])), true);
  assert.equal(menuAllowed('analytics', only(['money'])), true);
  assert.equal(menuAllowed('analytics', only(['support', 'clients_read'])), false);
  assert.equal(menuAllowed('referral', only(['infrastructure'])), false);
});

test('раздел модуля без особого права виден всем', () => {
  assert.equal(menuAllowed('ext-something', support), true);
});

test('промо-ссылки и рулетка получают свой пункт меню только у выборочного доступа', () => {
  const only = (list) => (permission) => list.includes(permission);
  const enabled = ['promo', 'promolinks', 'roulette', 'contests'];
  assert.deepEqual(
    ownPages('custom', enabled, only(['promolinks'])).map((p) => p.module),
    ['promolinks'],
  );
  assert.deepEqual(ownPages('custom', enabled, only(['promo', 'promolinks'])), []);
  assert.deepEqual(
    ownPages('custom', enabled, only(['roulette', 'contests'])).map((p) => p.module),
    ['roulette'],
  );
  assert.deepEqual(ownPages('custom', ['promolinks'], only(['promo', 'promolinks'])).map((p) => p.module), ['promolinks']);
  assert.deepEqual(ownPages('custom', ['promo'], only(['promolinks'])), []);
  assert.deepEqual(ownPages('admin', enabled, marketer), []);
  assert.deepEqual(ownPages('support', enabled, marketer), []);
});
