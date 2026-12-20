import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  NO_ACCESS,
  accessReady,
  accessSummary,
  newAdminBody,
  pageChanges,
  pageRows,
  pageToggled,
  pagesSummary,
  staffRights,
  toggled,
} from './accessModel.ts';

const GAME = { id: 'bonus-game', title: 'Бонус-игра', name: 'Бонус-игра', enabled: true, permission: 'marketing', permission_title: 'Маркетинг' };
const SHOP = { id: 'shop', title: 'Витрина', name: 'Магазин', enabled: true, permission: 'modules', permission_title: 'Модули' };
const CLIENTS = { id: 'notes', title: 'Заметки', name: 'Заметки', enabled: true, permission: 'clients_read', permission_title: 'Клиенты: просмотр' };
const PAGES = [GAME, SHOP, CLIENTS];
const PARTS = ['broadcast', 'promo', 'promolinks', 'gifts', 'contests', 'roulette', 'utm'];

const access = (permissions, module_pages = {}) => ({ ...NO_ACCESS, permissions, module_pages });
const notes = (rights, pages = PAGES) => Object.fromEntries(pageRows({}, pages, rights).map((row) => [row.id, row.note]));

test('без страниц модулей список доступа прежний', () => {
  for (const pages of [null, []]) {
    assert.deepEqual(pageRows({}, pages, []), []);
    assert.equal(accessSummary(NO_ACCESS, pages), 'Пока ничего не отмечено');
    assert.equal(accessSummary(access(['clients_read', 'clients_write', 'promo', 'settings']), pages), 'Клиенты: просмотр, изменения · Промокоды · Настройки');
  }
  assert.equal(accessSummary(access(['clients_read', 'discounts']), null), 'Клиенты: просмотр, личные скидки');
  assert.equal(accessSummary({ ...access(['utm']), utm_links: [4, 7], utm_sums: true }, PAGES), 'UTM-метки (2 ссылки, с суммами)');
  assert.equal(accessSummary({ ...access(['utm']), utm_sources: ['vk'] }, PAGES), 'UTM-метки (1 источник)');
  assert.equal(accessReady(NO_ACCESS), false);
  assert.equal(accessReady(access(['promo'])), true);
  assert.equal(accessReady({ ...access(['utm']), utm_links: [] }), false);
});

test('первая галочка открывает просмотр, вторая разрешает менять', () => {
  const view = pageToggled({ shop: 'full' }, 'bonus-game');
  assert.deepEqual(view, { shop: 'full', 'bonus-game': 'view' });
  const full = pageChanges(view, 'bonus-game');
  assert.deepEqual(full, { shop: 'full', 'bonus-game': 'full' });
  assert.deepEqual(pageChanges(full, 'bonus-game'), view);
  assert.deepEqual(pageToggled(full, 'bonus-game'), { shop: 'full' });
  assert.deepEqual(view, { shop: 'full', 'bonus-game': 'view' });
});

test('рядом со страницей написано, каким правом она уже открыта', () => {
  assert.deepEqual(notes(staffRights('support')), { 'bonus-game': '', shop: 'модуль «Магазин»', notes: 'уже открыта правом «Клиенты: просмотр»' });
  assert.equal(notes(staffRights('read_only')).notes, 'уже открыта правом «Клиенты: просмотр»');
  assert.equal(notes([]).notes, '');
  assert.equal(notes(['modules']).shop, 'модуль «Магазин» · уже открыта правом «Модули»');
  assert.equal(notes(PARTS)['bonus-game'], 'уже открыта правом «Маркетинг»');
  assert.equal(notes(PARTS.slice(1))['bonus-game'], '');
  const offers = [{ ...GAME, permission: 'discounts', permission_title: 'Личные скидки' }];
  assert.equal(notes(staffRights('support'), offers)['bonus-game'], '');
  for (const rights of [staffRights('support', true), ['discounts'], ['money']]) {
    assert.equal(notes(rights, offers)['bonus-game'], 'уже открыта правом «Личные скидки»');
  }
});

test('выключенный модуль подписан', () => {
  const off = [
    { ...GAME, enabled: false },
    { ...SHOP, enabled: false },
  ];
  assert.deepEqual(notes([], off), { 'bonus-game': 'модуль выключен', shop: 'модуль «Магазин» выключен' });
});

test('отметка страницы, которой больше нет, остаётся в списке до снятия', () => {
  const marks = { old: 'full', 'bonus-game': 'view' };
  const rows = pageRows(marks, [GAME], []);
  assert.deepEqual(
    rows.map((row) => [row.id, row.title, row.access, row.installed, row.note]),
    [
      ['bonus-game', 'Бонус-игра', 'view', true, ''],
      ['old', 'old', 'full', false, 'такой страницы больше нет'],
    ],
  );
  assert.deepEqual(
    pageRows(pageToggled(marks, 'old'), [GAME], []).map((row) => row.id),
    ['bonus-game'],
  );
  assert.deepEqual(
    pageRows(marks, null, []).map((row) => [row.id, row.note]),
    [
      ['old', ''],
      ['bonus-game', ''],
    ],
  );
});

test('страницы модулей дописаны к списку доступа с уровнем', () => {
  assert.equal(accessSummary(access(['clients_read'], { 'bonus-game': 'view' }), PAGES), 'Клиенты: просмотр · Бонус-игра (просмотр)');
  assert.equal(accessSummary(access([], { shop: 'full', 'bonus-game': 'view' }), PAGES), 'Бонус-игра (просмотр) · Витрина (просмотр и изменения)');
  assert.equal(pagesSummary({ 'bonus-game': 'full' }, PAGES), 'Бонус-игра (просмотр и изменения)');
  assert.equal(pagesSummary({}, PAGES), 'не отмечены');
});

test('для выборочного доступа хватает одной страницы модуля', () => {
  assert.equal(accessReady(access([], { 'bonus-game': 'view' })), true);
  assert.equal(accessReady({ ...access(['utm'], { 'bonus-game': 'view' }), utm_sources: [] }), false);
});

test('переключение разделов не снимает страницы модулей', () => {
  const marks = { 'bonus-game': 'full' };
  const on = toggled(access([], marks), 'clients_delete');
  assert.deepEqual(on.permissions, ['clients_delete', 'clients_read', 'clients_write']);
  assert.deepEqual(on.module_pages, marks);
  assert.deepEqual(toggled(access([], marks), 'discounts'), access(['discounts', 'clients_read'], marks));
  const off = toggled(on, 'clients_read');
  assert.deepEqual(off, access([], marks));
  const utm = toggled({ ...access(['utm'], marks), utm_links: [4], utm_sums: true }, 'utm');
  assert.deepEqual(utm, access([], marks));
});

test('новому сотруднику уходят только отметки, которые действуют в его роли', () => {
  const marked = access(['promo'], { 'bonus-game': 'view' });
  const email = 'olga@example.com';
  assert.deepEqual(newAdminBody(email, 'custom', marked), { email, role: 'custom', ...marked });
  for (const role of ['support', 'read_only']) {
    assert.deepEqual(newAdminBody(email, role, marked), { email, role, module_pages: { 'bonus-game': 'view' } });
    assert.deepEqual(newAdminBody(email, role, NO_ACCESS), { email, role });
  }
  for (const role of ['owner', 'admin']) {
    assert.equal(staffRights(role), null);
    assert.deepEqual(newAdminBody(email, role, marked), { email, role });
  }
  assert.equal(staffRights('custom'), null);
});

test('изменение баланса отмечается в «Клиентах», тянет просмотр и входит в «Деньги»', () => {
  assert.deepEqual(toggled(NO_ACCESS, 'balance'), access(['balance', 'clients_read']));
  assert.deepEqual(toggled(access(['balance', 'clients_read']), 'clients_read'), NO_ACCESS);
  assert.deepEqual(toggled(access(['balance', 'clients_read', 'discounts']), 'balance'), access(['clients_read', 'discounts']));
  assert.equal(accessSummary(access(['clients_read', 'balance']), null), 'Клиенты: просмотр, изменение баланса');
  assert.equal(accessSummary(access(['clients_read', 'discounts', 'balance']), null), 'Клиенты: просмотр, личные скидки, изменение баланса');
  const offers = [{ ...GAME, permission: 'balance', permission_title: 'Изменение баланса' }];
  assert.equal(notes(staffRights('support'), offers)['bonus-game'], '');
  assert.equal(notes(staffRights('support', true), offers)['bonus-game'], '');
  for (const rights of [staffRights('support', false, true), ['balance'], ['money']]) {
    assert.equal(notes(rights, offers)['bonus-game'], 'уже открыта правом «Изменение баланса»');
  }
  assert.deepEqual(staffRights('support', true, true), ['clients_read', 'clients_write', 'support', 'discounts', 'balance']);
  assert.deepEqual(staffRights('read_only', false, true), ['clients_read', 'balance']);
  assert.equal(staffRights('admin', true, true), null);
});

test('просмотр финансов и отключение устройств независимы и требуют только просмотр клиентов', () => {
  for (const right of ['clients_finance', 'clients_disconnect']) {
    const selected = toggled(NO_ACCESS, right);
    assert.deepEqual(selected, access([right, 'clients_read']));
    assert.deepEqual(toggled(selected, 'clients_read'), NO_ACCESS);
  }
  const both = toggled(toggled(NO_ACCESS, 'clients_finance'), 'clients_disconnect');
  assert.deepEqual(toggled(both, 'clients_finance'), access(['clients_read', 'clients_disconnect']));
  assert.deepEqual(toggled(both, 'clients_read'), NO_ACCESS);
});
