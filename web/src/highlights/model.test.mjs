import assert from 'node:assert/strict';
import { test } from 'node:test';

const { cabinetTarget, gestureOf, highlightsIn, imageAhead, inTheme, leadsTo, shownWhile, stepFrom } = await import('./model.ts');
const { highlightsOpen, holdHighlights, onHighlightsOpen } = await import('./openState.ts');

const item = (name, banners, more = {}) => ({
  title: { ru: name },
  cover: `/${name}.jpg`,
  miniapp: true,
  cabinet: true,
  seconds: 7,
  banners: Array.from({ length: banners }, (_, n) => ({ image: `/${name}-${n}.jpg` })),
  ...more,
});

test('каждое место показывает только свои подборки, а без них — ничего', () => {
  const list = [item('a', 1, { cabinet: false }), item('b', 1, { miniapp: false }), item('c', 0)];
  assert.deepEqual(highlightsIn(list, 'miniapp').map((x) => x.title.ru), ['a']);
  assert.deepEqual(highlightsIn(list, 'cabinet').map((x) => x.title.ru), ['b']);
  assert.deepEqual(highlightsIn(null, 'cabinet'), []);
  assert.deepEqual(highlightsIn(undefined, 'miniapp'), []);
});

test('после последнего баннера идёт следующая подборка, после последней просмотр закрывается', () => {
  const list = [item('a', 2), item('b', 1)];
  assert.deepEqual(stepFrom(list, { item: 0, banner: 0 }, 'next'), { item: 0, banner: 1 });
  assert.deepEqual(stepFrom(list, { item: 0, banner: 1 }, 'next'), { item: 1, banner: 0 });
  assert.equal(stepFrom(list, { item: 1, banner: 0 }, 'next'), null);
  assert.deepEqual(stepFrom(list, { item: 1, banner: 0 }, 'back'), { item: 0, banner: 1 });
  assert.deepEqual(stepFrom(list, { item: 0, banner: 0 }, 'back'), { item: 0, banner: 0 });
});

test('заранее грузится только следующий баннер', () => {
  const list = [item('a', 2), item('b', 1)];
  assert.equal(imageAhead(list, { item: 0, banner: 0 }), '/a-1.jpg');
  assert.equal(imageAhead(list, { item: 0, banner: 1 }), '/b-0.jpg');
  assert.equal(imageAhead(list, { item: 1, banner: 0 }), null);
});

test('пока новый баннер грузится, на экране остаётся прежний', () => {
  const [a, b] = item('a', 2).banners;
  assert.equal(shownWhile(a, null), a);
  assert.equal(shownWhile(b, { banner: a, ok: true }), a);
  assert.equal(shownWhile(b, { banner: a, ok: false }), b);
  assert.equal(shownWhile(b, { banner: b, ok: true }), b);
  const same = { ...a, button: { label: { ru: 'Купить' }, to: 'plans' } };
  assert.equal(shownWhile(same, { banner: a, ok: true }), same);
});

test('в светлой теме берётся светлая картинка, а без неё — основная', () => {
  const list = [item('a', 2, { cover_light: '/a-light.jpg' }), item('b', 1)];
  list[0].banners[0].image_light = '/a-0-light.jpg';
  assert.equal(inTheme(list, 'dark'), list);
  const light = inTheme(list, 'light');
  assert.deepEqual(light.map((x) => x.cover), ['/a-light.jpg', '/b.jpg']);
  assert.deepEqual(light[0].banners.map((x) => [x.image, x.lit === true]), [['/a-0-light.jpg', true], ['/a-1.jpg', false]]);
  assert.equal(light[1].banners[0].image, '/b-0.jpg');
  assert.equal(imageAhead(light, { item: 0, banner: 1 }), '/b-0.jpg');
  assert.equal(list[0].cover, '/a.jpg');
});

test('ссылка на раздел ищется только в подборках этого места', () => {
  const list = [item('a', 1, { cabinet: false })];
  list[0].banners[0].button = { label: { ru: 'Перенести' }, to: 'carryover' };
  assert.equal(leadsTo(list, 'miniapp', 'carryover'), true);
  assert.equal(leadsTo(list, 'cabinet', 'carryover'), false);
  assert.equal(leadsTo(list, 'miniapp', 'plans'), false);
  assert.equal(leadsTo(null, 'miniapp', 'carryover'), false);
});

test('касание листает, удержание только останавливает, смахивание вниз закрывает', () => {
  const base = { dx: 0, dy: 0, ms: 90, x: 300, width: 390 };
  assert.equal(gestureOf(base), 'next');
  assert.equal(gestureOf({ ...base, x: 60 }), 'back');
  assert.equal(gestureOf({ ...base, ms: 900 }), null);
  assert.equal(gestureOf({ ...base, dx: 20 }), null);
  assert.equal(gestureOf({ ...base, dy: 140, dx: 30, ms: 900 }), 'close');
  assert.equal(gestureOf({ ...base, dy: -140 }), null);
  assert.equal(gestureOf({ ...base, dx: -90 }), 'next');
  assert.equal(gestureOf({ ...base, dx: 90 }), 'back');
});

test('кнопка баннера в кабинете ведёт только в открытые разделы', () => {
  const none = { topup: false, addons: false, promo: false, connect: false, trial: false, friends: false, gifts: false, roulette: false, faq: false, carryover: false, support: null };
  const all = { topup: true, addons: true, promo: true, connect: true, trial: true, friends: true, gifts: true, roulette: true, faq: true, carryover: true, support: { to: '/cabinet/help' } };
  assert.deepEqual(cabinetTarget('plans', none), { to: '/cabinet/pay' });
  for (const key of ['topup', 'addons', 'promo', 'connect', 'trial', 'friends', 'gifts', 'roulette', 'faq', 'carryover', 'support']) {
    assert.equal(cabinetTarget(key, none), null, key);
    assert.match(cabinetTarget(key, all).to, /^\/cabinet/, key);
  }
  assert.deepEqual(cabinetTarget('https://example.com/a', none), { url: 'https://example.com/a' });
  assert.equal(cabinetTarget('javascript:alert(1)', all), null);
});

test('признак открытого просмотра держится, пока открыт хотя бы один', () => {
  const seen = [];
  const stop = onHighlightsOpen(() => seen.push(highlightsOpen()));
  const first = holdHighlights();
  const second = holdHighlights();
  first();
  first();
  assert.equal(highlightsOpen(), true);
  second();
  assert.equal(highlightsOpen(), false);
  assert.deepEqual(seen, [true, false]);
  stop();
  holdHighlights()();
  assert.equal(seen.length, 2);
});
