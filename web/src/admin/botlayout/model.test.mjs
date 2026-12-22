import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  admits,
  applyMove,
  arrange,
  canChoose,
  statesOf,
  dropTarget,
  gapTarget,
  hiddenTwin,
  placeText,
  project,
  fillTemplate,
  keyboardFor,
  kindIn,
  messageFor,
  opensText,
  pack,
  place,
  sameRows,
  spread,
  webOn,
  blankLink,
  filledView,
  moduleChanges,
  withModuleLabels,
  linkChanges,
  linkProblem,
  linkSlot,
  newLinkKey,
  removeKey,
  withLinks,
  chosenApps,
  firstPicks,
  sameConnect,
  splitParts,
  togglePick,
  withConnect,
  fillLines,
  ownReferral,
  REFERRAL_SAMPLES,
  SCREEN_KEYS,
  withReferral,
} from './model.ts';

const slot = (key, shown, extra = {}) => ({
  key,
  label: key,
  text: key,
  text_en: key,
  audience: 'all',
  show: 'all',
  when: '',
  off: null,
  hidden: false,
  hideable: true,
  style: null,
  emoji: false,
  kind: 'callback',
  web: null,
  web_note: null,
  shown,
  ...extra,
});

test('раскладка ставит кнопки по рядам, новая кнопка встаёт в конец, удалённая пропускается', () => {
  const rows = [['gone', 'b'], ['a', 'c']];
  const present = [['a', 1], ['b', 2], ['c', 3], ['new', 4]];
  assert.deepEqual(arrange(rows, present), [[2], [1, 3], [4]]);
});

test('в ряду при показе не больше трёх кнопок', () => {
  const present = ['a', 'b', 'c', 'd'].map((k, i) => [k, i]);
  assert.deepEqual(arrange([['a', 'b', 'c', 'd']], present), [[0, 1, 2], [3]]);
  assert.deepEqual(pack(present, 2), [[0, 1], [2, 3]]);
  assert.deepEqual(pack(present, 9), [[0, 1, 2], [3]]);
});

test('без своей раскладки меню идёт подряд по колонкам, со своей — по рядам', () => {
  const screen = {
    key: 'menu',
    packed: 2,
    slots: [slot('a', ['new']), slot('b', ['active']), slot('c', ['new', 'active']), slot('d', ['new'])],
  };
  const rows = [['a', 'b'], ['c', 'd']];
  assert.deepEqual(
    keyboardFor(screen, { rows, custom: false }, 'new', {}).map((r) => r.map((s) => s.key)),
    [['a', 'c'], ['d']],
  );
  assert.deepEqual(
    keyboardFor(screen, { rows, custom: true }, 'new', {}).map((r) => r.map((s) => s.key)),
    [['a'], ['c', 'd']],
  );
  assert.deepEqual(
    keyboardFor(screen, { rows, custom: true }, 'new', { c: true }).map((r) => r.map((s) => s.key)),
    [['a'], ['d']],
  );
});

test('перетаскивание ставит кнопку в ряд или между рядами и не переполняет ряд', () => {
  const rows = [['a'], ['b', 'c'], ['d', 'e', 'f']];
  assert.deepEqual(place(rows, 'a', { row: 1, at: 1 }), [['b', 'a', 'c'], ['d', 'e', 'f']]);
  assert.deepEqual(place(rows, 'b', { row: 1, at: 2 }), [['a'], ['c', 'b'], ['d', 'e', 'f']]);
  assert.deepEqual(place(rows, 'a', { row: 2, at: 0 }), rows);
  assert.deepEqual(place(rows, 'e', { gap: 0 }), [['e'], ['a'], ['b', 'c'], ['d', 'f']]);
  assert.deepEqual(place(rows, 'a', { gap: 3 }), [['b', 'c'], ['d', 'e', 'f'], ['a']]);
});

test('раскладка «по две в ряд» и сравнение рядов', () => {
  const rows = [['a'], ['b', 'c'], ['d']];
  assert.deepEqual(spread(rows, 2), [['a', 'b'], ['c', 'd']]);
  assert.deepEqual(spread(rows, 5), [['a', 'b', 'c'], ['d']]);
  assert.equal(sameRows(rows, [['a'], ['b', 'c'], ['d']]), true);
  assert.equal(sameRows(rows, [['a'], ['c', 'b'], ['d']]), false);
});

test('предпросмотр сообщения собирается из текстов бота с примерами', () => {
  assert.equal(fillTemplate('<b>{brand}</b> {x}', { brand: 'A&B' }), '<b>A&amp;B</b> {x}');
  const view = {
    brand: 'STEALTHNET',
    balance: true,
    texts: {
      'menu.title': '<b>{brand}</b>',
      'menu.greeting': '',
      'menu.no_subscription': 'Подписки пока нет.',
      'menu.single': '\n<b>{tariff}</b> · {status}',
      'menu.single_until': 'До {date}, осталось {days}',
      'menu.single_ended': 'Закончилась {date}',
      'menu.single_traffic': 'Трафик: {used} из {limit}',
      'menu.single_devices': 'Устройства: {count} из {limit}',
      'menu.balance': 'Баланс: {balance}',
      'status.active': 'активна',
      'status.expired': 'истекла',
    },
    texts_en: {},
  };
  assert.equal(messageFor(view, 'menu', 'new', 'ru'), '<b>STEALTHNET</b>\nПодписки пока нет.');
  const ended = messageFor(view, 'menu', 'ended', 'ru');
  assert.ok(ended.includes('<b>Стандарт</b> · истекла'), ended);
  assert.ok(ended.includes('Закончилась 2 ноября 2026'), ended);
  assert.ok(ended.endsWith('Баланс: 150 ₽'), ended);
});

test('бренд, имя и баланс подставляются во все строки главного меню', () => {
  const view = {
    brand: 'A&B',
    balance: false,
    texts: {
      'menu.title': '<b>{brand}</b> · {balance}',
      'menu.greeting': '',
      'menu.no_subscription': '{name}, на балансе {balance}',
      'menu.single': '{tariff} · {status} · {name}',
      'menu.single_until': 'До {date} · {brand}',
      'menu.single_traffic': '',
      'menu.single_devices': '{count} из {limit} · {balance}',
      'status.active': 'активна',
    },
    texts_en: { 'menu.title': '{name} · {balance}' },
  };
  assert.equal(messageFor(view, 'menu', 'new', 'ru'), '<b>A&amp;B</b> · 150 ₽\nАлексей, на балансе 150 ₽');
  assert.equal(messageFor(view, 'menu', 'active', 'ru'), '<b>A&amp;B</b> · 150 ₽\nСтандарт · активна · Алексей\nДо 14 февраля 2027 · A&amp;B\n2 из 3 · 150 ₽');
  assert.equal(messageFor(view, 'menu', 'new', 'en'), 'Ann · $1.50');
});

test('кнопку нельзя скрыть, пока скрыта её пара на другом экране', () => {
  const view = {
    screens: [
      { key: 'menu', title: 'Главное меню', slots: [slot('menu.btn.extend', ['active'], { twin: 'sub.btn.extend' }), slot('menu.btn.buy', ['new'])] },
      { key: 'subscription', title: 'Подписка', slots: [slot('sub.btn.extend', ['active'], { twin: 'menu.btn.extend' })] },
    ],
  };
  const [extend, buy] = view.screens[0].slots;
  const [sub] = view.screens[1].slots;
  const hidden = new Set(['sub.btn.extend']);
  const isHidden = (item) => hidden.has(item.key);
  assert.deepEqual(hiddenTwin(view, extend, isHidden), { slot: sub, screen: 'Подписка' });
  assert.equal(hiddenTwin(view, sub, isHidden), null);
  assert.equal(hiddenTwin(view, buy, isHidden), null);
  hidden.clear();
  assert.equal(hiddenTwin(view, extend, isHidden), null);
});

test('стрелки для выбранного клиента двигают кнопку относительно видимых соседей', () => {
  const rows = [['a', 'x', 'b'], ['c'], ['y'], ['d', 'e', 'f']];
  const visible = (key) => !['x', 'y'].includes(key);
  const shown = project(rows, visible);
  assert.deepEqual(shown.rows, [['a', 'b'], ['c'], ['d', 'e', 'f']]);
  assert.deepEqual(shown.full, [0, 1, 3]);
  assert.deepEqual(applyMove(rows, shown, 'b', 'left'), [['b', 'a', 'x'], ['c'], ['y'], ['d', 'e', 'f']]);
  assert.deepEqual(applyMove(rows, shown, 'a', 'right'), [['x', 'b', 'a'], ['c'], ['y'], ['d', 'e', 'f']]);
  assert.deepEqual(applyMove(rows, shown, 'c', 'up'), [['c'], ['a', 'x', 'b'], ['y'], ['d', 'e', 'f']]);
  assert.deepEqual(applyMove(rows, shown, 'c', 'down'), [['a', 'x', 'b'], ['y'], ['d', 'e', 'f'], ['c']]);
  assert.deepEqual(applyMove(rows, shown, 'e', 'own'), [['a', 'x', 'b'], ['c'], ['y'], ['d', 'f'], ['e']]);
  assert.deepEqual(applyMove(rows, shown, 'c', 'own'), rows);
  assert.deepEqual(applyMove(rows, shown, 'a', 'up'), [['a'], ['x', 'b'], ['c'], ['y'], ['d', 'e', 'f']]);
  assert.deepEqual(applyMove(rows, shown, 'f', 'down'), [['a', 'x', 'b'], ['c'], ['y'], ['d', 'e'], ['f']]);
});

test('перетаскивание по видимым кнопкам и между рядами', () => {
  const rows = [['a', 'x'], ['b'], ['c', 'd', 'e']];
  assert.deepEqual(dropTarget(rows, 'b', 'a', false), { row: 0, at: 0 });
  assert.deepEqual(dropTarget(rows, 'b', 'x', true), { row: 0, at: 2 });
  assert.equal(dropTarget(rows, 'b', 'c', false), null);
  assert.deepEqual(dropTarget(rows, 'd', 'c', false), { row: 2, at: 0 });
  assert.equal(dropTarget(rows, 'a', 'a', true), null);
  const shown = [['a'], ['b'], ['c', 'd', 'e']];
  assert.deepEqual(gapTarget(rows, shown, 0), { gap: 0 });
  assert.deepEqual(gapTarget(rows, shown, 2), { gap: 2 });
  assert.deepEqual(gapTarget(rows, shown, 3), { gap: 3 });
});

test('место кнопки подписано словами', () => {
  const shown = [['a'], ['b', 'c'], ['d', 'e', 'f']];
  assert.equal(placeText(shown, 'a'), 'Ряд 1, одна в ряду');
  assert.equal(placeText(shown, 'c'), 'Ряд 2, вторая из двух');
  assert.equal(placeText(shown, 'f'), 'Ряд 3, третья из трёх');
  assert.equal(placeText(shown, 'z'), null);
});

test('в веб-режиме кнопки с разделом мини-приложения открывают его, остальные остаются в чате', () => {
  const buy = slot('menu.btn.buy', ['new'], { web: 'Тарифы' });
  const docs = slot('menu.btn.documents', ['new'], { web_note: 'Документы открываются в боте: в мини-приложении их нет' });
  const support = slot('menu.btn.support', ['new'], { kind: 'link' });
  const app = slot('menu.btn.app', ['new'], { kind: 'web_app', web: 'Главная' });
  const ready = { web_off: null };
  const off = { web_off: 'Мини-приложение выключено' };
  assert.equal(webOn(ready, 'web'), true);
  assert.equal(webOn(ready, 'classic'), false);
  assert.equal(webOn(off, 'web'), false);
  assert.equal(kindIn(buy, true), 'web_app');
  assert.equal(kindIn(buy, false), 'callback');
  assert.equal(kindIn(docs, true), 'callback');
  assert.equal(kindIn(support, true), 'link');
  assert.equal(kindIn(app, false), 'web_app');
  assert.equal(opensText(buy, true), 'Мини-приложение, раздел «Тарифы»');
  assert.equal(opensText(buy, false), 'Экран бота в чате');
  assert.equal(opensText(docs, true), 'Экран бота в чате');
  assert.equal(opensText(support, true), 'Ссылку');
  assert.equal(opensText(app, false), 'Мини-приложение, раздел «Главная»');
});

test('своя кнопка получает ключ link. и не повторяет занятые', () => {
  const values = [0, 0, 0.5];
  const random = () => values.shift() ?? 0.25;
  const first = newLinkKey([], () => 0);
  assert.equal(first, 'link.00000000');
  assert.match(newLinkKey([first], random), /^link\.[0-9a-z]{8}$/);
  assert.notEqual(newLinkKey([first], random), first);
});

test('своя кнопка в предпросмотре — ссылка, видна всем и с надписью-заглушкой', () => {
  const link = { ...blankLink('link.site', 'menu'), text: ' Наш сайт ', url: 'https://example.com' };
  const view = linkSlot(link, ['new', 'active', 'ended']);
  assert.equal(view.kind, 'link');
  assert.equal(view.text, 'Наш сайт');
  assert.equal(view.text_en, 'Наш сайт');
  assert.equal(view.own, true);
  assert.deepEqual(view.shown, ['new', 'active', 'ended']);
  assert.equal(linkSlot(blankLink('link.x', 'menu'), ['new']).text, 'Новая кнопка');
  assert.equal(linkSlot({ ...link, text_en: 'Our site' }, ['new']).text_en, 'Our site');
  assert.equal(opensText(view, true), 'Ссылку');
  const screen = { key: 'menu', states: ['new', 'active'], slots: [slot('menu.btn.buy', ['new'])], links: [] };
  const other = { ...blankLink('link.help', 'subscription'), text: 'Инструкция' };
  const merged = withLinks(screen, [link, other]);
  assert.deepEqual(
    merged.slots.map((s) => s.key),
    ['menu.btn.buy', 'link.site'],
  );
  assert.deepEqual(merged.links, [link]);
});

test('своя кнопка без надписи или с чужой ссылкой не сохраняется', () => {
  const ok = { ...blankLink('link.site', 'menu'), text: 'Сайт', url: 'https://example.com' };
  assert.equal(linkProblem(ok, 64), null);
  for (const url of ['t.me/stealth_news', '@stealth_news', 'tg://proxy?server=1.2.3.4&port=443&secret=dd00', 'HTTPS://Example.com']) {
    assert.equal(linkProblem({ ...ok, url }, 64), null, url);
  }
  assert.equal(linkProblem({ ...ok, text: '  ' }, 64), 'Напишите надпись на кнопке');
  assert.equal(linkProblem({ ...ok, url: '' }, 64), 'Укажите ссылку');
  assert.match(linkProblem({ ...ok, url: 'http://example.com' }, 64), /https/);
  assert.match(linkProblem({ ...ok, url: 'https://exa mple.com' }, 64), /https/);
  assert.match(linkProblem({ ...ok, text: 'я'.repeat(65) }, 64), /64/);
  assert.match(linkProblem({ ...ok, text_en: 'x'.repeat(65) }, 64), /64/);
});

test('изменения своих кнопок считаются по каждой кнопке', () => {
  const a = { ...blankLink('link.a', 'menu'), text: 'А', url: 'https://a.example.com' };
  const b = { ...blankLink('link.b', 'menu'), text: 'Б', url: 'https://b.example.com' };
  assert.equal(linkChanges([a, b], [a, b]), 0);
  assert.equal(linkChanges([a], [a, b]), 1);
  assert.equal(linkChanges([a, b], [{ ...a, hidden: true }]), 2);
  assert.deepEqual(removeKey([['link.a', 'menu.btn.buy'], ['link.a'], ['menu.btn.app']], 'link.a'), [['menu.btn.buy'], ['menu.btn.app']]);
});

test('пустые поля своей кнопки из ответа сервера заполняются', () => {
  const view = filledView({ screens: [{ key: 'menu', links: [{ key: 'link.site', screen: 'menu', text: 'Сайт', url: 'https://example.com' }] }, { key: 'subscription' }] });
  assert.deepEqual(view.screens[0].links[0], { key: 'link.site', screen: 'menu', text: 'Сайт', text_en: '', url: 'https://example.com', style: null, hidden: false, show: 'all' });
  assert.deepEqual(view.screens[1].links, []);
});

test('кому показывать: кнопка видна только выбранным клиентам, по умолчанию всем', () => {
  for (const state of ['new', 'active', 'ended']) {
    assert.equal(admits('all', state), true, state);
    assert.equal(admits('subscribed', state), state !== 'new', state);
    assert.equal(admits('unsubscribed', state), state === 'new', state);
  }
  const all = ['new', 'active', 'ended'];
  const screen = {
    key: 'menu',
    packed: null,
    states: all,
    slots: [
      slot('menu.btn.options', all),
      slot('menu.btn.referral', all, { show: 'subscribed' }),
      slot('link.site', all, { own: true, show: 'unsubscribed' }),
    ],
    links: [],
  };
  const draft = { rows: [['menu.btn.options'], ['menu.btn.referral'], ['link.site']], custom: true };
  const keys = (rows) => rows.map((r) => r.map((s) => s.key));
  assert.deepEqual(keys(keyboardFor(screen, draft, 'new', {})), [['menu.btn.options'], ['link.site']]);
  assert.deepEqual(keys(keyboardFor(screen, draft, 'active', {})), [['menu.btn.options'], ['menu.btn.referral']]);
  assert.deepEqual(keys(keyboardFor(screen, draft, 'ended', {})), [['menu.btn.options'], ['menu.btn.referral']]);
  assert.deepEqual(keys(keyboardFor(screen, draft, 'new', {}, { 'menu.btn.options': 'subscribed' })), [['link.site']]);
  assert.deepEqual(keys(keyboardFor(screen, draft, 'active', {}, { 'menu.btn.referral': 'all' })), [['menu.btn.options'], ['menu.btn.referral']]);
  assert.deepEqual(keys(keyboardFor(screen, draft, 'active', { 'menu.btn.referral': true })), [['menu.btn.options']]);
  assert.deepEqual(statesOf(screen.slots[1], 'subscribed'), ['active', 'ended']);
  assert.deepEqual(statesOf(screen.slots[1], 'unsubscribed'), ['new']);
  assert.deepEqual(statesOf(slot('menu.btn.buy', ['new'], { audience: 'unsubscribed' }), 'subscribed'), []);
  assert.equal(canChoose('menu', screen.slots[0]), true);
  assert.equal(canChoose('menu', slot('menu.btn.buy', ['new'], { audience: 'unsubscribed' })), false);
  assert.equal(canChoose('subscription', slot('sub.btn.all', ['active', 'ended'])), false);
  assert.equal(linkSlot(blankLink('link.x', 'menu'), all).show, 'all');
  assert.equal(linkSlot({ ...blankLink('link.x', 'menu'), show: 'subscribed' }, all).show, 'subscribed');
});

const store = (ru, en = ru) => ({ ru, en });
const appOf = (id, name, stores, auto = true) => ({ id, name, auto, stores });
const CONNECT = {
  on: true,
  off: null,
  picks: null,
  picks_max: 3,
  platforms: [
    { platform: 'ios', title: 'iPhone и iPad', phone: true, apps: [appOf('happ', 'Happ', [store('App Store'), store('App Store (Россия)', 'App Store (Russia)')]), appOf('beta', 'Beta', [store('App Store')], false)] },
    { platform: 'android', title: 'Android', phone: true, apps: [appOf('happ', 'Happ', [store('Google Play')])] },
    { platform: 'windows', title: 'Windows', phone: false, apps: [] },
  ],
};

const connectScreen = () => ({
  key: 'connect',
  title: 'Подключение',
  rows: [['connect.btn.auto'], ['connect.btn.ios', 'connect.btn.android'], ['connect.btn.other'], ['common.btn.menu']],
  standard: [],
  custom: false,
  packed: null,
  states: ['active'],
  slots: [
    slot('connect.btn.auto', ['active'], { text: 'Автоподключение {app}', text_en: 'Auto-connect {app}' }),
    slot('connect.btn.ios', ['active'], { text: 'Скачать на iPhone ({app})', text_en: 'Download for iPhone ({app})' }),
    slot('connect.btn.android', ['active'], { text: 'Скачать на Android ({app})', text_en: 'Download for Android ({app})' }),
    slot('connect.btn.other', ['active'], { text: 'Другие устройства', text_en: 'Other devices' }),
    slot('common.btn.menu', ['active'], { text: 'В меню', text_en: 'Menu' }),
  ],
  links: [],
});

test('экран подключения в просмотре собирается из списка приложений', () => {
  const screen = withConnect(connectScreen(), CONNECT, { on: true, menu: false, other: false, picks: null });
  const by = Object.fromEntries(screen.slots.map((item) => [item.key, item]));
  assert.equal(by['connect.btn.auto'].text, 'Автоподключение Happ');
  assert.equal(by['connect.btn.auto'].parts.length, 1);
  assert.deepEqual(by['connect.btn.ios'].parts, [
    { text: 'Скачать на iPhone (Happ, App Store)', text_en: 'Download for iPhone (Happ, App Store)' },
    { text: 'Скачать на iPhone (Happ, App Store (Россия))', text_en: 'Download for iPhone (Happ, App Store (Russia))' },
  ]);
  assert.equal(by['connect.btn.android'].text, 'Скачать на Android (Happ)');
  assert.deepEqual(by['connect.btn.other'].shown, []);
  assert.match(by['connect.btn.other'].off, /Нет приложений/);
  assert.equal(by['common.btn.menu'].text, 'В меню');

  const rows = splitParts([[by['connect.btn.auto']], [by['connect.btn.ios']], [by['connect.btn.ios'], by['connect.btn.android']]]);
  assert.deepEqual(rows.map((row) => row.map((item) => [item.key, item.part ?? null])), [
    [['connect.btn.auto', null]],
    [['connect.btn.ios', 0]],
    [['connect.btn.ios', 1]],
    [['connect.btn.ios', 0], ['connect.btn.ios', 1], ['connect.btn.android', null]],
  ]);
  const other = { ...connectScreen(), key: 'menu' };
  assert.equal(withConnect(other, CONNECT, { on: true, menu: false, other: false, picks: null }), other);
});

test('отметки оператора меняют состав, а удалённые приложения не мешают', () => {
  const [ios, android] = CONNECT.platforms;
  assert.deepEqual(chosenApps(ios, null, 3).map((item) => item.id), ['happ']);
  assert.deepEqual(chosenApps(ios, { ios: ['beta'] }, 3).map((item) => item.id), ['beta']);
  assert.deepEqual(chosenApps(ios, { ios: ['gone'] }, 3).map((item) => item.id), ['happ']);
  assert.deepEqual(chosenApps(android, { ios: ['beta'] }, 3), []);
  assert.deepEqual(chosenApps({ ...ios, apps: [] }, null, 3), []);

  const first = firstPicks(CONNECT);
  assert.deepEqual(first, { ios: ['happ'], android: ['happ'] });
  const both = togglePick(CONNECT, { ...first, ios: ['happ', 'gone'] }, 'ios', 'beta');
  assert.deepEqual(both, { ios: ['happ', 'beta'], android: ['happ'] });
  assert.deepEqual(togglePick(CONNECT, both, 'android', 'happ'), { ios: ['happ', 'beta'] });

  const screen = withConnect(connectScreen(), CONNECT, { on: true, menu: false, other: false, picks: { ios: ['beta'] } });
  const by = Object.fromEntries(screen.slots.map((item) => [item.key, item]));
  assert.deepEqual(by['connect.btn.auto'].shown, []);
  assert.equal(by['connect.btn.auto'].text, 'Автоподключение');
  assert.equal(by['connect.btn.ios'].text, 'Скачать на iPhone (Beta)');
  assert.deepEqual(by['connect.btn.android'].shown, []);
  assert.equal(sameConnect({ on: true, menu: false, other: false, picks: null }, { on: true, menu: false, other: false, picks: null }), true);
  assert.equal(sameConnect({ on: true, menu: false, other: false, picks: null }, { on: true, menu: false, other: false, picks: {} }), false);
  assert.equal(sameConnect({ on: true, menu: false, other: false, picks: null }, { on: true, menu: true, other: false, picks: null }), false);
});

test('кнопка подключения в главном меню видна, только пока её включили', () => {
  const states = ['new', 'active', 'ended'];
  const menu = {
    key: 'menu',
    title: 'Главное меню',
    rows: [],
    standard: [],
    custom: false,
    packed: 1,
    states,
    slots: [slot('menu.btn.buy', ['new']), slot('menu.btn.connect', [], { off: 'Выключена' })],
    links: [],
  };
  const seen = (view, state) => withConnect(menu, view, state).slots[1];
  const on = seen(CONNECT, { on: true, menu: true, other: false, picks: null });
  assert.deepEqual(on.shown, states);
  assert.equal(on.off, null);
  for (const [view, state] of [
    [CONNECT, { on: true, menu: false, other: false, picks: null }],
    [CONNECT, { on: false, menu: true, other: false, picks: null }],
    [{ ...CONNECT, off: 'Не задан адрес сервиса' }, { on: true, menu: true, other: false, picks: null }],
  ]) {
    const off = seen(view, state);
    assert.deepEqual(off.shown, []);
    assert.match(off.off, /Кнопка в главном меню/);
  }
  assert.equal(withConnect(menu, CONNECT, { on: true, menu: true, other: false, picks: null }).slots[0], menu.slots[0]);
});

test('номер и ник клиента видны в просмотре меню, подписки и подключения', () => {
  const view = {
    brand: 'VPN',
    balance: false,
    screens: [],
    texts: {
      'menu.title': '{user}',
      'menu.single_until': '<code>{id}</code>',
      'sub.until': '{user} · {date}',
      'connect.manual': '{id} · {user}',
    },
    texts_en: { 'menu.title': '{user}' },
  };
  assert.equal(messageFor(view, 'menu', 'active', 'ru'), '@morozov_a\n<code>5093118422</code>');
  assert.equal(messageFor(view, 'menu', 'active', 'en'), '@ann_w');
  assert.equal(messageFor(view, 'subscription', 'active', 'ru'), '@morozov_a · 14 февраля 2027');
  assert.equal(messageFor(view, 'connect', 'active', 'ru'), '5093118422 · @morozov_a');
});

test('строка без данных пропадает вместе с лишним промежутком, как в боте', () => {
  const template = '<b>Первый: {one}</b>\nДоход: {one_sum}\n\n<b>Второй: {two}</b>\nЕщё {two}\nДоход: {two_sum}\n\nИтого: {total}';
  const shown = (two, total) => fillLines(template, { one: '20', one_sum: '5 <₽>', two, two_sum: two, total });
  assert.equal(shown('10', '7'), '<b>Первый: 20</b>\nДоход: 5 &lt;₽&gt;\n\n<b>Второй: 10</b>\nЕщё 10\nДоход: 10\n\nИтого: 7');
  assert.equal(shown(null, '7'), '<b>Первый: 20</b>\nДоход: 5 &lt;₽&gt;\n\nИтого: 7');
  assert.equal(shown(null, null), '<b>Первый: 20</b>\nДоход: 5 &lt;₽&gt;');
  assert.equal(fillLines('{two}\n\nКонец', { two: null }), 'Конец');
  assert.equal(fillLines('{two}\n{two}', { two: null }), '');
  assert.equal(fillLines('а\n\n\nб {one}', { one: '1' }), 'а\n\n\nб 1');
  assert.equal(fillLines('а {чужое} {', {}), 'а {чужое} {');
});

test('тег на несколько строк остаётся закрытым, когда строка пропадает', () => {
  const none = { x: null };
  assert.equal(fillLines('<blockquote>Всего 5\nВторой {x}</blockquote>\nКонец', none), '<blockquote>Всего 5</blockquote>\nКонец');
  assert.equal(fillLines('Начало\n<b>Второй {x}\nТретий</b>', none), 'Начало\n<b>Третий</b>');
  assert.equal(fillLines('<b>Заголовок\n\n{x}</b>\n\nКонец', none), '<b>Заголовок</b>\n\nКонец');
  assert.equal(fillLines('Начало\n<i>{x}\n{x}</i>\nКонец', none), 'Начало\nКонец');
  assert.equal(fillLines('<a href="https://example.com">Сайт {x}\nдальше</a> <u>{x}</u>\nтут', none), 'тут');
  assert.equal(fillLines('<b><i>{x}\nтекст</i> и ещё\n{x}</b>', none), '<b><i>текст</i> и ещё</b>');
});

const referralView = (extra = {}, texts = {}, withdrawOff = null) => ({
  brand: 'VPN',
  texts: {
    'ref.screen': '',
    'ref.title': '<b>Пригласить друга</b>',
    'ref.percent': '{percent}% — друзья',
    'ref.level2': '{percent}% — их друзья',
    'ref.level3': '{percent}% — друзья их друзей',
    'ref.link': '<code>{link}</code>',
    'ref.invited': '\nПриглашено: {count}',
    'ref.earned': 'Заработано: {amount}',
    'ref.balance': 'На балансе: {amount}',
    'ref.gift': 'Подарок: {gift}',
    'ref.gift_promo': 'Без промокодов',
    'ref.gifts': 'Подарков: {count}',
    ...texts,
  },
  texts_en: { 'ref.screen': '', 'ref.title': 'Invite', 'ref.percent': '{percent}%' },
  screens: [{ key: 'referral', slots: [slot('ref.btn.withdraw', withdrawOff ? [] : ['active'], { off: withdrawOff })] }],
  referral: { withdraw_always: false, off: null, gift: null, skip_promo: false, levels: [20, 10, 0], minimum: '500 ₽', minimum_en: '₽500', site: true, ...extra },
});

test('реферальный экран без своего текста собирается из стандартных строк', () => {
  const standard = messageFor(referralView(), 'referral', 'active', 'ru');
  assert.equal(
    standard,
    '<b>Пригласить друга</b>\n20% — друзья\n10% — их друзья\n<code>https://t.me/your_bot?start=ref_ABC</code>\n\nПриглашено: 12\nЗаработано: 1\u00a0600\u00a0₽\nНа балансе: 100\u00a0₽',
  );
  const gift = referralView({ gift: '14 дней', skip_promo: true }, { 'ref.screen': 'Свой {percent1}' });
  assert.equal(ownReferral(gift, 'ru'), false);
  assert.equal(
    messageFor(gift, 'referral', 'active', 'ru'),
    '<b>Пригласить друга</b>\nПодарок: 14 дней\nБез промокодов\n<code>https://t.me/your_bot?start=ref_ABC</code>\n\nПриглашено: 12\nПодарков: 5',
  );
});

test('свой реферальный экран показывает настоящие проценты и пропускает строки без данных', () => {
  const own = 'Вы: {percent1}%, {income1}\nВторой: {percent2}%, {invited2}\nТретий: {percent3}%\nВыведено: {withdrawn}\n\n{site_link}\nОт {min_withdrawal}\n{user}';
  const view = referralView({}, { 'ref.screen': own });
  assert.equal(ownReferral(view, 'ru'), true);
  assert.equal(ownReferral(view, 'en'), false);
  assert.equal(
    messageFor(view, 'referral', 'active', 'ru'),
    'Вы: 20%, 1\u00a0200\u00a0₽\nВторой: 10%, 7\nВыведено: 1\u00a0000\u00a0₽\n\nhttps://example.com/?ref=ABC\nОт 500 ₽\n@morozov_a',
  );
  assert.ok(messageFor(view, 'referral', 'active', 'en').startsWith('Invite\n20%'));
  const bare = referralView({ site: false, minimum: null }, { 'ref.screen': own });
  assert.equal(messageFor(bare, 'referral', 'active', 'ru'), 'Вы: 20%, 1\u00a0200\u00a0₽\nВторой: 10%, 7\nВыведено: 1\u00a0000\u00a0₽\n\n@morozov_a');
  const closed = referralView({}, { 'ref.screen': own }, 'Вывод выключен');
  assert.equal(messageFor(closed, 'referral', 'active', 'ru'), 'Вы: 20%, 1\u00a0200\u00a0₽\nВторой: 10%, 7\n\nhttps://example.com/?ref=ABC\n@morozov_a');
});

test('суммы в примере сходятся между собой', () => {
  for (const lang of ['ru', 'en']) {
    const money = (name) => Number(REFERRAL_SAMPLES[lang][name].replace(/[^0-9.]/g, ''));
    assert.equal(money('income1') + money('income2') + money('income3'), money('earned'));
    assert.equal(money('earned') - money('withdrawn') - money('transferred'), money('balance'));
  }
});

test('включённый вывод при пустом балансе меняет подсказку только у кнопки вывода', () => {
  const screen = { key: 'referral', slots: [slot('ref.btn.withdraw', ['active'], { when: 'Если есть деньги' }), slot('ref.btn.share', ['active'], { when: 'Всегда' })] };
  assert.equal(withReferral(screen, false), screen);
  assert.deepEqual(
    withReferral(screen, true).slots.map((item) => item.when),
    ['Если вывод включён, и при пустом балансе тоже', 'Всегда'],
  );
  const menu = { key: 'menu', slots: [slot('menu.btn.buy', ['new'])] };
  assert.equal(withReferral(menu, true), menu);
  assert.deepEqual(SCREEN_KEYS, ['menu', 'subscription', 'connect', 'referral']);
  assert.equal(opensText(slot('ref.btn.buy', ['active']), false), 'Покупку или продление подписки');
});

test('Подпись модуля меняется отдельно для каждого языка и возвращается при очистке', () => {
  const buttons = [{ module: 'wheel', button: 'Prize wheel' }, { module: 'game', button: 'Игра' }];
  const screen = { key: 'menu', slots: [{ key: 'menu.btn.modules' }] };
  const original = { game: { ru: '', en: 'Game' } };
  const edit = { wheel: { ru: 'Колесо', en: '' } };
  const draft = { ...original, ...edit };
  assert.deepEqual(moduleChanges(original, draft), edit);
  const slot = withModuleLabels(screen, buttons, draft).slots[0];
  assert.deepEqual(slot.parts, [{ text: 'Колесо', text_en: 'Prize wheel' }, { text: 'Игра', text_en: 'Game' }]);
  assert.deepEqual(splitParts([[slot]]).map((row) => row.map((key) => key.text)), [['Колесо', 'Игра']]);
  assert.deepEqual(splitParts([[slot]], 1).map((row) => row.length), [1, 1]);
  const clear = { wheel: { ru: '', en: '' } };
  assert.deepEqual(moduleChanges(draft, clear), clear);
  assert.equal(withModuleLabels(screen, buttons, clear).slots[0].parts[0].text, 'Prize wheel');
  assert.equal(withModuleLabels(screen, [], draft), screen);
});

test('кнопка на свой экран работает только в главном меню и не подменяет ссылку', () => {
  const link = { ...blankLink('link.event', 'menu'), text: 'Розыгрыш', open_screen: 'scr:go:42:s1' };
  assert.equal(linkProblem(link, 64), null);
  assert.equal(linkSlot(link, ['new']).kind, 'callback');
  assert.ok(linkProblem({ ...link, open_screen: '' }, 64));
  assert.ok(linkProblem({ ...link, screen: 'subscription' }, 64));
  assert.ok(linkProblem({ ...link, url: 'https://example.org/' }, 64));
});

test('кнопка другого устройства видна только после включения и не зависит от подключения в боте', () => {
  const slot = { key: 'sub.btn.other_device', off: 'x', shown: [] };
  const screen = { key: 'subscription', states: ['active', 'ended'], slots: [slot] };
  const state = { on: false, menu: false, other: true, picks: null };
  assert.deepEqual(withConnect(screen, CONNECT, state).slots[0].shown, ['active']);
  assert.equal(withConnect(screen, CONNECT, state).slots[0].off, null);
  assert.deepEqual(withConnect(screen, CONNECT, { ...state, other: false }).slots[0].shown, []);
  assert.deepEqual(withConnect(screen, { ...CONNECT, off: 'Не задан адрес сервиса' }, state).slots[0].shown, []);
  assert.equal(sameConnect(state, { ...state, other: false }), false);
});
