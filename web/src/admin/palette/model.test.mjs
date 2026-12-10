import { test } from 'node:test';
import assert from 'node:assert/strict';
import { clientQuery, fold, inTextEditor, isMac, matchTargets, opensPalette, paletteTargets, shortcutLabel } from './model.ts';
import { SECTIONS } from '../pages/settingsAccess.ts';

const only = (list) => (permission) => list.includes(permission);

const OWNER_NAV = [
  { key: 'home', label: 'Главная', to: '/admin', icon: 'home' },
  { key: 'clients', label: 'Клиенты', to: '/admin/clients', icon: 'users' },
  { key: 'support', label: 'Поддержка', to: '/admin/support', icon: 'chat' },
  { key: 'money', label: 'Деньги', to: '/admin/money', icon: 'card' },
  { key: 'tariffs', label: 'Тарифы', to: '/admin/tariffs', icon: 'tag' },
  { key: 'infra', label: 'Инфраструктура', to: '/admin/infra', icon: 'server' },
  { key: 'm-utm', label: 'UTM-метки', to: '/admin/m/utm', icon: 'chart' },
  { key: 'modules', label: 'Модули', to: '/admin/modules', icon: 'blocks' },
  { key: 'audit', label: 'Журнал действий', to: '/admin/audit', icon: 'book' },
  { key: 'payment-events', label: 'Уведомления платёжек', to: '/admin/money/webhooks', icon: 'receipt' },
  { key: 'settings', label: 'Настройки', to: '/admin/settings', icon: 'sliders' },
];

const ALL = [
  'clients_read',
  'clients_write',
  'money',
  'refunds',
  'tariffs',
  'infrastructure',
  'support',
  'marketing',
  'modules',
  'settings',
  'admins',
  'clients_login',
  'remna_sync',
  'backups',
  'audit_log',
  'bot_management',
  'utm',
];

const paths = (targets) => targets.map((target) => target.to);

test('с одним правом «UTM-метки» в палитре только метки и свой профиль', () => {
  const nav = [{ key: 'm-utm', label: 'UTM-метки', to: '/admin/m/utm', icon: 'chart' }];
  const targets = paletteTargets(nav, SECTIONS, ['antibot', 'limits', 'utm'], only(['utm']));
  assert.deepEqual(paths(targets), ['/admin/m/utm', '/admin/security', '/admin/bug-report']);
  assert.equal(clientQuery('Иван', false), null);
  assert.equal(clientQuery('12345', false), null);
});

test('поддержка видит клиентов и обращения, но не вкладки защиты, инфраструктуру и настройки', () => {
  const nav = OWNER_NAV.filter((item) => ['home', 'clients', 'support'].includes(item.key));
  const can = only(['clients_read', 'clients_write', 'support']);
  const targets = paths(paletteTargets(nav, SECTIONS, ['antibot', 'limits'], can));
  assert.ok(targets.includes('/admin/clients'));
  for (const hidden of ['/admin/clients/antibot', '/admin/clients/limits', '/admin/infra/squads', '/admin/infra/hosts', '/admin/infra/billing', '/admin/settings/general', '/admin/settings/admins', '/admin/settings/remnawave/sync']) {
    assert.equal(targets.includes(hidden), false, hidden);
  }
  assert.equal(clientQuery('Иван', true), 'Иван');
});

test('вкладки клиентов видны только при включённом модуле и правах «Клиенты» и «Модули»', () => {
  const nav = OWNER_NAV.filter((item) => item.key === 'clients');
  const antibot = (modules, rights) => paths(paletteTargets(nav, SECTIONS, modules, only(rights))).includes('/admin/clients/antibot');
  assert.equal(antibot([], ['clients_read', 'modules']), false);
  assert.equal(antibot(['antibot'], ['utm']), false);
  assert.equal(antibot(['antibot'], ['clients_read']), false);
  assert.equal(antibot(['antibot'], ['modules']), false);
  assert.equal(antibot(['antibot'], ['clients_read', 'modules']), true);
  const sharing = (modules, rights) => paths(paletteTargets(nav, SECTIONS, modules, only(rights))).filter((path) => ['/admin/clients/antishare', '/admin/clients/geography'].includes(path));
  assert.deepEqual(sharing([], ['clients_read', 'modules']), []);
  assert.deepEqual(sharing(['antishare'], ['clients_read', 'clients_write']), []);
  assert.deepEqual(sharing(['antishare'], ['modules']), []);
  assert.deepEqual(sharing(['antishare'], ['clients_read', 'modules']), ['/admin/clients/antishare', '/admin/clients/geography']);
});

test('разделы настроек открываются по своим правам', () => {
  const settingsOnly = paths(paletteTargets([], SECTIONS, [], only(['settings'])));
  assert.ok(settingsOnly.includes('/admin/settings/general'));
  assert.equal(settingsOnly.includes('/admin/settings/admins'), false);
  assert.equal(settingsOnly.includes('/admin/settings/backups'), false);
  assert.equal(settingsOnly.includes('/admin/settings/import'), false);
  const backups = paths(paletteTargets([], SECTIONS, [], only(['backups'])));
  assert.deepEqual(backups, ['/admin/settings/backups', '/admin/security', '/admin/bug-report']);
  const sync = paths(paletteTargets([], SECTIONS, [], only(['remna_sync'])));
  assert.deepEqual(sync, ['/admin/settings/remnawave/sync', '/admin/security', '/admin/bug-report']);
  const owner = paths(paletteTargets(OWNER_NAV, SECTIONS, ['antibot', 'limits'], only(ALL)));
  for (const section of SECTIONS) {
    assert.ok(owner.includes(section.to), section.to);
  }
  assert.equal(new Set(owner).size, owner.length);
});

test('поиск по разделам понимает начало слов, синонимы и ё', () => {
  const targets = paletteTargets(OWNER_NAV, SECTIONS, ['antibot', 'limits'], only(ALL));
  assert.equal(matchTargets(targets, 'ноды')[0].to, '/admin/infra');
  assert.equal(matchTargets(targets, 'сквад')[0].to, '/admin/infra/squads');
  assert.equal(matchTargets(targets, 'оплата серв')[0].to, '/admin/infra/billing');
  assert.equal(matchTargets(targets, 'Журнал')[0].to, '/admin/audit');
  assert.equal(matchTargets(targets, 'платёжки')[0].to, '/admin/money/webhooks');
  assert.equal(matchTargets(targets, 'платежки')[0].to, '/admin/money/webhooks');
  assert.equal(matchTargets(targets, 'наст')[0].to, '/admin/settings');
  assert.deepEqual(matchTargets(targets, 'zzz'), []);
  assert.equal(matchTargets(targets, '  ').length, targets.length);
  assert.equal(fold('  ЁЛКА  Ёж '), 'елка еж');
});

test('поиск клиентов начинается с двух знаков, номер — с первой цифры', () => {
  assert.equal(clientQuery('', true), null);
  assert.equal(clientQuery('и', true), null);
  assert.equal(clientQuery('7', true), '7');
  assert.equal(clientQuery('№ 12', true), '№ 12');
  assert.equal(clientQuery(' @ab ', true), '@ab');
  assert.equal(clientQuery('x'.repeat(300), true).length, 200);
});

test('⌘K на Mac и Ctrl+K на остальных, в любой раскладке', () => {
  const press = (extra) => ({ key: 'k', code: 'KeyK', metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...extra });
  assert.equal(opensPalette(press({ metaKey: true }), true), true);
  assert.equal(opensPalette(press({ ctrlKey: true }), true), false);
  assert.equal(opensPalette(press({ ctrlKey: true }), false), true);
  assert.equal(opensPalette(press({ metaKey: true }), false), false);
  assert.equal(opensPalette(press({ ctrlKey: true, key: 'л' }), false), true);
  assert.equal(opensPalette(press({ ctrlKey: true, key: 'л', code: undefined }), false), true);
  assert.equal(opensPalette(press({ ctrlKey: true, shiftKey: true }), false), false);
  assert.equal(opensPalette(press({ ctrlKey: true, altKey: true }), false), false);
  assert.equal(opensPalette(press({ ctrlKey: true, defaultPrevented: true }), false), false);
  assert.equal(opensPalette(press({ ctrlKey: true, repeat: true }), false), false);
  assert.equal(opensPalette(press({ ctrlKey: true, key: 'j', code: 'KeyJ' }), false), false);
  assert.equal(shortcutLabel(true), '⌘K');
  assert.equal(shortcutLabel(false), 'Ctrl+K');
  assert.equal(isMac('MacIntel'), true);
  assert.equal(isMac('Win32'), false);
});

test('в редакторах текста Ctrl+K остаётся за редактором', () => {
  assert.equal(inTextEditor({ isContentEditable: true, tagName: 'DIV' }), true);
  assert.equal(inTextEditor({ isContentEditable: false, tagName: 'TEXTAREA' }), true);
  assert.equal(inTextEditor({ isContentEditable: false, tagName: 'INPUT' }), false);
  assert.equal(inTextEditor({ isContentEditable: false, tagName: 'BODY' }), false);
  assert.equal(inTextEditor(null), false);
});
