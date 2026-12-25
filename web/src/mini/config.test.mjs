import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  arrangeRows,
  audienceOf,
  currentTab,
  friendsName,
  friendsPath,
  homeBlock,
  homeOn,
  imageOf,
  imageUrl,
  isPart,
  leadsTo,
  linkIcon,
  askedModules,
  clipTab,
  linkUrl,
  moduleOf,
  moduleTabs,
  normalizeConfig,
  personFirst,
  pick,
  profileBlock,
  profileButtons,
  profileOn,
  rowsWithModules,
  say,
  shownBanners,
  siteFriendsName,
  shownTo,
  standardConfig,
  wantsModules,
  withName,
  withPercent,
} from './config.ts';

const kinds = (blocks) => blocks.map((block) => block.kind);
const keys = (tabs) => tabs.map((tab) => tab.std);
const rowNames = (items) => items.map((item) => item.std ?? `own:${item.label.ru}`);

test('без настроек мини-приложение выглядит как раньше', () => {
  for (const raw of [undefined, null, {}, [], 'мусор', 5]) {
    assert.deepEqual(normalizeConfig(raw), standardConfig());
  }
  const config = standardConfig();
  assert.deepEqual(kinds(config.home), ['banners', 'greeting', 'subscription', 'actions', 'sections']);
  assert.deepEqual(kinds(config.home.filter(homeOn)), ['banners', 'subscription', 'actions', 'sections']);
  assert.deepEqual(keys(config.tabs), ['home', 'plans', 'connect', 'profile']);
  assert.deepEqual(kinds(config.profile), ['person', 'balance', 'friends', 'help', 'links', 'account', 'documents']);
  assert.deepEqual(kinds(config.profile.filter(profileOn)), ['person', 'balance', 'friends', 'help', 'links', 'account', 'documents']);
  assert.deepEqual(rowNames(homeBlock(config, 'sections').items), ['friends', 'roulette', 'addons', 'gifts', 'promo', 'payments', 'guide', 'support']);
  assert.deepEqual(homeBlock(config, 'actions').items, [{ std: 'renew' }, { std: 'devices' }]);
  assert.equal(config.header.balance, true);
  assert.equal(config.header.avatar, false);
  assert.equal(friendsPath(config), '/app/friends');
});

test('порядок и показ блоков главной берутся из настроек', () => {
  const config = normalizeConfig({
    header: { balance: false, avatar: true },
    home: [
      { kind: 'sections', on: false },
      { kind: 'greeting', on: true, title: { ru: 'Привет' } },
      { kind: 'subscription', on: false },
      { kind: 'video' },
      { kind: 'greeting', on: false },
      null,
    ],
  });
  assert.equal(config.header.balance, false);
  assert.equal(config.header.avatar, true);
  assert.deepEqual(kinds(config.home), ['banners', 'sections', 'greeting', 'subscription', 'actions']);
  assert.deepEqual(kinds(config.home.filter(homeOn)), ['banners', 'greeting', 'subscription', 'actions']);
  assert.equal(homeBlock(config, 'greeting').title.ru, 'Привет');
});

test('подписку нельзя спрятать, а недостающие блоки встают на место', () => {
  const config = normalizeConfig({ home: [{ kind: 'actions', items: [] }, { kind: 'subscription', on: false }] });
  assert.ok(homeOn(homeBlock(config, 'subscription')));
  assert.deepEqual(homeBlock(config, 'actions').items, []);
  assert.deepEqual(kinds(config.home), ['banners', 'greeting', 'actions', 'sections', 'subscription']);
});

test('новый раздел из кода встаёт на своё место, чужой пропускается', () => {
  const rows = arrangeRows([
    { std: 'support' },
    { label: { ru: 'Канал' }, to: 'https://t.me/news' },
    { std: 'friends', on: false },
    { std: 'support' },
    { std: 'renew' },
    { std: 'неизвестно' },
    null,
  ]);
  assert.deepEqual(rowNames(rows), ['support', 'own:Канал', 'friends', 'roulette', 'addons', 'gifts', 'promo', 'payments', 'guide']);
  assert.equal(rows[2].on, false);
});

test('кнопка, которой нет в списке, и повтор пропускаются', () => {
  const config = normalizeConfig({
    home: [
      {
        kind: 'actions',
        items: [{ std: 'gifts' }, { std: 'plans' }, { std: 'неизвестно' }, { std: 'gifts' }, { label: { ru: 'Канал' }, to: 'https://t.me/news' }, null],
      },
    ],
  });
  assert.deepEqual(rowNames(homeBlock(config, 'actions').items), ['gifts', 'own:Канал']);
});

test('без обязательных вкладок меню остаётся стандартным', () => {
  const tabs = (list) => keys(normalizeConfig({ tabs: list }).tabs);
  assert.deepEqual(tabs([{ std: 'profile' }, { std: 'plans' }, { std: 'home' }]), ['profile', 'plans', 'home']);
  assert.deepEqual(tabs([{ std: 'home' }, { std: 'plans' }, { std: 'friends' }, { std: 'support' }, { std: 'profile' }]), ['home', 'plans', 'friends', 'support', 'profile']);
  const standard = ['home', 'plans', 'connect', 'profile'];
  assert.deepEqual(tabs([]), standard);
  assert.deepEqual(tabs([{ std: 'home' }, { std: 'profile' }]), standard);
  assert.deepEqual(tabs([{ std: 'home' }, { std: 'plans' }, { std: 'profile' }, { std: 'trial' }]), ['home', 'plans', 'profile']);
  assert.deepEqual(tabs([{ std: 'home' }, { std: 'plans' }, { std: 'profile' }, { std: 'friends' }, { std: 'gifts' }, { std: 'promo' }]), standard);
});

test('профиль: обязательные блоки видны всегда', () => {
  const config = normalizeConfig({
    profile: [
      { kind: 'account', on: false },
      { kind: 'help', on: false },
      { kind: 'balance', on: false },
      { kind: 'links', items: [{ std: 'promo' }, { label: { ru: 'Сайт' }, to: 'https://example.com' }] },
    ],
  });
  assert.deepEqual(kinds(config.profile), ['person', 'account', 'documents', 'help', 'balance', 'friends', 'links']);
  assert.deepEqual(kinds(config.profile.filter(profileOn)), ['person', 'account', 'documents', 'help', 'friends', 'links']);
  assert.deepEqual(profileBlock(config, 'links').items, [{ label: { ru: 'Сайт' }, to: 'https://example.com' }]);
});

test('профиль: шапка с фото видна, пока её не выключат, и всегда стоит первой', () => {
  const old = normalizeConfig({ profile: [{ kind: 'account' }, { kind: 'person' }] });
  assert.equal(profileOn(profileBlock(old, 'person')), true);
  assert.equal(kinds(old.profile)[0], 'person');
  assert.equal(profileBlock(old, 'help').gifts, undefined);
  assert.equal(profileOn(profileBlock(normalizeConfig({ profile: [{ kind: 'person', on: 'да' }] }), 'person')), true);
  const off = normalizeConfig({ profile: [{ kind: 'balance' }, { kind: 'person', on: false }, { kind: 'help', gifts: true }] });
  assert.equal(profileOn(profileBlock(off, 'person')), false);
  assert.deepEqual(kinds(off.profile), ['person', 'balance', 'friends', 'help', 'links', 'account', 'documents']);
  assert.equal(profileBlock(off, 'help').gifts, true);
  const list = [{ kind: 'help' }, { kind: 'person' }, { kind: 'account' }];
  assert.deepEqual(kinds(personFirst(list)), ['person', 'help', 'account']);
  const first = [{ kind: 'person' }, { kind: 'help' }];
  assert.equal(personFirst(first), first);
});

test('профиль: кнопки под именем есть, пока их или шапку не выключат', () => {
  const buttons = (person) => profileButtons(normalizeConfig({ profile: [{ kind: 'person', ...person }] }));
  assert.equal(profileButtons(standardConfig()), true);
  assert.equal(buttons({}), true);
  assert.equal(buttons({ buttons: 'нет' }), true);
  assert.equal(buttons({ buttons: false }), false);
  assert.equal(buttons({ on: false }), false);
  assert.equal(buttons({ on: false, buttons: true }), false);
});

test('«Друзья» по умолчанию на своём экране, карточкой — в профиле', () => {
  const path = (block) => friendsPath(normalizeConfig({ profile: [{ kind: 'friends', ...block }] }));
  assert.equal(path({}), '/app/friends');
  assert.equal(path({ place: 'screen' }), '/app/friends');
  assert.equal(path({ place: 'card' }), '/app/profile');
  assert.equal(path({ on: false }), '/app/friends');
  assert.equal(path({ on: false, place: 'card' }), '/app/friends');
});

test('текст берётся по языку клиента', () => {
  assert.equal(say({ ru: 'Скидка', en: 'Sale' }, 'en'), 'Sale');
  assert.equal(say({ ru: 'Скидка' }, 'en'), 'Скидка');
  assert.equal(say({ ru: 'Скидка', en: '' }, 'en'), 'Скидка');
  assert.equal(say({ en: 'Sale' }, 'ru'), '');
  assert.equal(say(undefined, 'ru'), '');
  assert.equal(pick({ ru: 'Купить' }, 'ru', 'Тарифы'), 'Купить');
  assert.equal(pick({ ru: 'Купить' }, 'en', 'Plans'), 'Plans');
  assert.equal(pick({ ru: '' }, 'ru', 'Подписки пока нет'), '');
  assert.equal(pick(null, 'ru', 'Тарифы'), 'Тарифы');
});

test('имя подставляется, а без имени текст остаётся связным', () => {
  assert.equal(withName('Привет, {name}!', 'Алексей'), 'Привет, Алексей!');
  assert.equal(withName('Привет, {name}!', null), 'Привет!');
  assert.equal(withName('{name}, рады видеть вас', null), 'Рады видеть вас');
  assert.equal(withName('{name}!', null), '');
  assert.equal(withName('Добрый день', null), 'Добрый день');
  assert.equal(withName('Привет, {name}! {name}, загляните в тарифы', null), 'Привет!, загляните в тарифы');
  assert.equal(withPercent('Вы получаете {percent}% и ещё {percent}%', 30), 'Вы получаете 30% и ещё 30%');
});

test('аудитория считается по всем подпискам клиента', () => {
  const sub = (status, kind = 'paid') => ({ status, subscription: { kind } });
  assert.equal(audienceOf([]), 'new');
  assert.equal(audienceOf([sub('expired')]), 'ended');
  assert.equal(audienceOf([sub('expired', 'trial')]), 'ended');
  assert.equal(audienceOf([sub('trial', 'trial')]), 'trial');
  assert.equal(audienceOf([sub('expired'), sub('trial', 'trial')]), 'trial');
  assert.equal(audienceOf([sub('expired'), sub('limited')]), 'active');
  assert.equal(audienceOf([sub('trial', 'trial'), sub('active', 'gift')]), 'active');
  assert.ok(shownTo(undefined, 'new'));
  assert.ok(shownTo([], 'ended'));
  assert.ok(shownTo(['new', 'ended'], 'ended'));
  assert.ok(!shownTo(['new'], 'active'));
});

test('ссылки открываются только по https', () => {
  assert.equal(linkUrl('https://example.com/a?b=1#c'), 'https://example.com/a?b=1#c');
  for (const bad of ['http://example.com', 'javascript:alert(1)', 'data:text/html,x', 'tg://resolve', '//example.com', '/app', 'https://a b', 'https://x"y', "https://x'y", 'https://x<y', 'https://', '', null, undefined]) {
    assert.equal(linkUrl(bad), null, String(bad));
  }
});

test('значок своей ссылки выбирается сам, если его не задали', () => {
  assert.equal(linkIcon({ to: 'https://t.me/news' }), 'send');
  assert.equal(linkIcon({ to: 'https://example.com' }), 'globe');
  assert.equal(linkIcon({ to: 'roulette' }), 'trophy');
  assert.equal(linkIcon({ to: 'https://t.me/news', icon: 'flag' }), 'flag');
});

test('картинка баннера по языку, без английской — русская', () => {
  const ru = { tag: 'a', kind: 'png', url: '/ru.png' };
  const en = { tag: 'b', kind: 'jpeg' };
  for (const theme of ['dark', 'light']) {
    assert.equal(imageOf({ image: ru, image_en: en }, 'ru', theme), ru);
    assert.equal(imageOf({ image: ru, image_en: en }, 'en', theme), en);
    assert.equal(imageOf({ image: ru }, 'en', theme), ru);
    assert.equal(imageOf({ image_en: en }, 'ru', theme), null);
  }
  assert.equal(imageUrl(ru), '/ru.png');
  assert.equal(imageUrl(en), '/api/public/miniapp/b.jpg');
  assert.equal(imageUrl(null), null);
});

test('подсветка вкладки как раньше, свои вкладки подсвечиваются на своём экране', () => {
  const standard = standardConfig().tabs;
  for (const path of ['/app', '/app/', '/app/topup', '/app/payments', '/app/roulette', '/app/promo']) {
    assert.equal(currentTab(standard, path), 'home', path);
  }
  assert.equal(currentTab(standard, '/app/plans'), 'plans');
  assert.equal(currentTab(standard, '/app/connect'), 'connect');
  assert.equal(currentTab(standard, '/app/profile/email'), 'profile');
  assert.equal(currentTab(standard, '/app/friends'), 'profile');
  for (const path of ['/app/gifts', '/app/addons', '/app/trial', '/app/support/3', '/app/withdraw']) {
    assert.equal(currentTab(standard, path), null, path);
  }
  const own = [{ std: 'home' }, { std: 'plans' }, { std: 'roulette' }, { std: 'friends' }, { std: 'profile' }];
  assert.equal(currentTab(own, '/app/roulette'), 'roulette');
  assert.equal(currentTab(own, '/app/friends'), 'friends');
  assert.equal(currentTab(own, '/app/promo'), 'home');
});

test('из превью принимаются только известные части экрана', () => {
  assert.ok(isPart('tabs'));
  assert.ok(isPart('sections'));
  assert.ok(isPart('account'));
  for (const bad of ['', 'script', '__proto__', null, 5, {}]) {
    assert.ok(!isPart(bad));
  }
});

test('кнопка «Друзья» называется как строка в «Разделах»', () => {
  const named = (label, on) => normalizeConfig({ home: [{ kind: 'sections', on, items: [{ std: 'friends', on, label }] }], profile: [{ kind: 'friends', title: { ru: 'Заголовок' } }] });
  assert.equal(friendsName(standardConfig(), 'ru', 'Друзья'), 'Друзья');
  assert.equal(friendsName(normalizeConfig(undefined), 'en', 'Friends'), 'Friends');
  assert.equal(friendsName(named({ ru: 'Пригласить', en: 'Invite' }), 'ru', 'Друзья'), 'Пригласить');
  assert.equal(friendsName(named({ ru: 'Пригласить', en: 'Invite' }), 'en', 'Friends'), 'Invite');
  assert.equal(friendsName(named({ ru: 'Пригласить' }), 'en', 'Friends'), 'Friends');
  assert.equal(friendsName(named({ ru: '   ' }), 'ru', 'Друзья'), 'Друзья');
  assert.equal(friendsName(named({}), 'ru', 'Друзья'), 'Друзья');
  assert.equal(friendsName(named({ ru: 'Пригласить' }, false), 'ru', 'Друзья'), 'Пригласить');
});

test('кабинет берёт то же название «Друзей» из настроек мини-приложения', () => {
  const miniapp = { home: [{ kind: 'sections', on: false, items: [{ std: 'friends', label: { ru: 'Пригласить', en: 'Invite' } }] }] };
  assert.equal(siteFriendsName({ miniapp }, 'ru', 'Друзья'), 'Пригласить');
  assert.equal(siteFriendsName({ miniapp }, 'en', 'Friends'), 'Invite');
  assert.equal(siteFriendsName({ miniapp: null }, 'ru', 'Друзья'), 'Друзья');
  assert.equal(siteFriendsName({}, 'en', 'Friends'), 'Friends');
});

test('в светлой теме видна светлая картинка, но английская важнее', () => {
  const [image, image_light, image_en] = ['a', 'b', 'c'].map((tag) => ({ tag, kind: 'png' }));
  assert.equal(imageOf({ image, image_light }, 'ru', 'light'), image_light);
  assert.equal(imageOf({ image, image_light }, 'ru', 'dark'), image);
  assert.equal(imageOf({ image, image_light }, 'en', 'light'), image_light);
  assert.equal(imageOf({ image, image_light, image_en }, 'en', 'light'), image_en);
  assert.equal(imageOf({ image, image_light, image_en }, 'en', 'dark'), image_en);
  assert.equal(imageOf({ image, image_light, image_en }, 'ru', 'light'), image_light);
  assert.equal(imageOf({ image, image_light: null }, 'ru', 'light'), image);
});

test('баннер с недоступным разделом не показывается, без ссылки и со своей ссылкой остаётся', () => {
  const image = { tag: 'a', kind: 'png' };
  const items = [{ image, to: 'carryover' }, { image }, { image, to: 'https://example.com' }, { image, to: 'plans', on: false }, { image, to: 'plans', for: ['new'] }];
  const shown = (open) => shownBanners(items, 'active', 'ru', 'light', (to) => (open.includes(to) ? { to } : to.startsWith('https') ? { url: to } : null)).map((item) => item.index);
  assert.deepEqual(shown(['plans']), [1, 2]);
  assert.deepEqual(shown(['plans', 'carryover']), [0, 1, 2]);
  assert.deepEqual(shownBanners(undefined, 'new', 'ru', 'dark', () => null), []);
});

test('ссылка на раздел ищется в баннерах, кнопках и своих ссылках', () => {
  const find = (raw) => leadsTo(normalizeConfig(raw), 'carryover');
  const own = { label: { ru: 'Перенос' }, to: 'carryover' };
  assert.equal(find({}), false);
  assert.equal(find({ home: [{ kind: 'banners', items: [{ title: { ru: 'Перенос' }, to: 'carryover' }] }] }), true);
  assert.equal(find({ home: [{ kind: 'actions', items: [own] }] }), true);
  assert.equal(find({ home: [{ kind: 'sections', items: [own] }] }), true);
  assert.equal(find({ profile: [{ kind: 'links', items: [own] }] }), true);
  assert.equal(find({ profile: [{ kind: 'links', items: [{ ...own, on: false }] }] }), false);
  assert.equal(find({ profile: [{ kind: 'links', on: false, items: [own] }] }), false);
});

test('модуль без правок стоит последним, а поставленный второй раз не появляется', () => {
  const names = (items) => rowsWithModules(items, ['bonus', 'game']).map((item) => item.std ?? item.to);
  const standard = homeBlock(standardConfig(), 'sections').items;
  assert.deepEqual(names(standard).slice(-3), ['support', 'module:bonus', 'module:game']);
  const moved = homeBlock(normalizeConfig({ home: [{ kind: 'sections', items: [{ to: 'module:game' }, { to: 'module:game' }, { to: 'module:bonus', on: false }] }] }), 'sections').items;
  assert.deepEqual(names(moved).filter((name) => name.startsWith('module:')), ['module:game', 'module:bonus']);
  assert.equal(moved.find((item) => item.to === 'module:bonus').on, false);
  assert.equal(moved.length, 10);
});

test('модуль в меню внизу: вкладка остаётся одна и подсвечивается на своём экране', () => {
  const config = normalizeConfig({ tabs: [{ std: 'home' }, { std: 'plans' }, { to: 'module:bonus' }, { to: 'module:bonus' }, { to: 'https://example.com' }, { std: 'profile' }] });
  assert.deepEqual(config.tabs, [{ std: 'home' }, { std: 'plans' }, { to: 'module:bonus' }, { std: 'profile' }]);
  assert.ok(moduleTabs(config));
  assert.ok(!moduleTabs(standardConfig()));
  assert.equal(currentTab(config.tabs, '/app/m/bonus'), 'module:bonus');
  assert.equal(currentTab(config.tabs, '/app/m/bonus-2'), null);
  assert.equal(currentTab(config.tabs, '/app'), 'home');
});

test('список модулей нужен, только когда модулю есть где стоять', () => {
  const hidden = { kind: 'sections', on: false };
  assert.ok(wantsModules(standardConfig()));
  assert.ok(!wantsModules(normalizeConfig({ home: [hidden] })));
  assert.ok(wantsModules(normalizeConfig({ home: [hidden], profile: [{ kind: 'links', items: [{ to: 'module:bonus' }] }] })));
  assert.ok(!wantsModules(normalizeConfig({ home: [hidden], profile: [{ kind: 'links', items: [{ to: 'module:bonus', on: false }] }] })));
  assert.ok(wantsModules(normalizeConfig({ home: [hidden, { kind: 'banners', items: [{ to: 'module:bonus' }] }] })));
});

test('номер модуля в ссылке только разрешённый', () => {
  assert.equal(moduleOf('module:wolf-moons2'), 'wolf-moons2');
  for (const bad of ['module:', 'module:a', 'module:2game', 'module:../x', 'game', null, 5]) {
    assert.equal(moduleOf(bad), null);
  }
});

test('спрашиваем только модули, которые где-то стоят', () => {
  const modules = ['bonus', 'game'];
  assert.deepEqual(askedModules(standardConfig(), modules), modules);
  const off = { kind: 'sections', items: [{ to: 'module:bonus', on: false }] };
  assert.deepEqual(askedModules(normalizeConfig({ home: [off] }), modules), ['game']);
  assert.deepEqual(askedModules(normalizeConfig({ home: [off], tabs: [{ std: 'home' }, { std: 'plans' }, { to: 'module:bonus' }, { std: 'profile' }] }), modules).sort(), modules);
  assert.deepEqual(askedModules(normalizeConfig({ home: [{ kind: 'sections', on: false }], profile: [{ kind: 'links', items: [{ to: 'module:game' }, { to: 'module:lost' }] }] }), modules), ['game']);
});

test('название от модуля в меню внизу не длиннее 12 символов', () => {
  assert.equal(clipTab('Задания дня'), 'Задания дня');
  assert.equal(clipTab('Задания недели'), 'Задания нед…');
  assert.equal([...clipTab('🎁🎁🎁🎁🎁🎁🎁🎁🎁🎁🎁🎁🎁')].length, 12);
});
