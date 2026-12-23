import assert from 'node:assert/strict';
import { test } from 'node:test';
import { arrange, cardsOf, fitting, hexOf, lookSummary, lookTitle, moveBlock, neighbour, sameLook, shownBlocks, siteState, styleOf, toggleBlock, withColor, withTariff } from './look.ts';

const none = { order: [], hidden: [], tariffs: {}, colors: {}, logo: null, font: null };
const block = (key, group, tariffs = []) => ({ key, name: key, page: 'index.html', group, tariffs, fields: [] });
const blocks = [block('header', null), block('hero', 0), block('plans', 0, ['plans']), block('faq', 0), block('promo', 1), block('footer', null)];
const main = { name: '--main', label: 'Главный', light: '#1f6b57', dark: '#66ffcc' };
const appearance = { colors: [main], font: '--font', logo: true };
const view = { version: 'v', blocks, values: {}, lost: [], look: none, appearance, brand_logo: '/logo.png', images: '/i/', fonts: '/f/', limits: {} };
const shelf = { every: false, usual: [{ name: 'А' }], tariffs: [{ id: 1, name: 'А', cards: [{ name: 'А' }] }, { id: 2, name: 'Б', cards: [{ name: 'Б' }, { name: 'Б' }] }] };
const names = (look) => shownBlocks(blocks, look.order).map((item) => item.key).join();

test('порядок как на сервере', () => {
  assert.deepEqual(arrange(['a', 'b', 'c'], ['c', 'gone', 'a']), ['c', 'a', 'b']);
  assert.deepEqual(arrange(['n', 'a', 'c'], ['c', 'gone', 'a']), ['n', 'c', 'a']);
});

test('блок двигается только среди соседей, шапка и подвал на месте', () => {
  const moved = moveBlock(blocks, none, 'faq', 'hero', false);
  assert.equal(names(moved), 'header,faq,hero,plans,promo,footer');
  assert.equal(names(moveBlock(blocks, none, 'faq', 'footer', true)), names(none));
  assert.equal(names(moveBlock(blocks, none, 'faq', 'promo', true)), names(none));
  assert.deepEqual(moveBlock(blocks, moved, 'faq', 'plans', true), none);
  assert.equal(neighbour(blocks, moved.order, 'faq', -1), null);
  assert.equal(neighbour(blocks, moved.order, 'faq', 1), 'hero');
  assert.equal(neighbour(blocks, [], 'footer', -1), null);
});

test('скрытие, тариф и цвет возвращаются к исходному', () => {
  assert.deepEqual(toggleBlock(toggleBlock(none, 'faq'), 'faq'), none);
  assert.deepEqual(withTariff(withTariff(none, 'plans', 2), 'plans', null), none);
  assert.deepEqual(withColor(withColor(none, main, 'light', '#2C5FA8'), main, 'light', '#1F6B57'), none);
  assert.equal(sameLook({ ...none, tariffs: { a: 1, b: 2 } }, { ...none, tariffs: { b: 2, a: 1 } }), true);
  assert.equal(sameLook(none, toggleBlock(none, 'faq')), false);
});

test('стиль совпадает с тем, что отдаёт сервер', () => {
  const look = { ...withColor(none, main, 'light', '#2c5fa8'), font: 'system' };
  assert.equal(
    styleOf(look, appearance, '/f/'),
    ':root:root{--main:#2c5fa8;--font:system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;}@media (prefers-color-scheme:dark){:root:root{--main:#66ffcc;}}',
  );
  assert.equal(styleOf(none, appearance, '/f/'), '');
  assert.equal(styleOf({ ...none, font: 'onest' }, appearance, '/f/').match(/@font-face/g).length, 3);
});

test('в превью уходит весь вид сразу', () => {
  const state = siteState(view, { ...none, hidden: ['faq', 'gone'], tariffs: { plans: 2 }, logo: 'aa.png' }, shelf);
  assert.deepEqual(state.order, ['hero', 'plans', 'faq', 'promo']);
  assert.deepEqual(state.hidden, ['faq']);
  assert.equal(state.cards.plans.length, 2);
  assert.equal(state.logo, '/i/aa.png');
  assert.equal(siteState(view, { ...none, logo: 'brand' }, null).logo, '/logo.png');
  assert.deepEqual(cardsOf(shelf, 9), []);
});

test('после замены архива остаются только подходящие правки', () => {
  const kept = fitting({ ...none, order: ['old', 'faq'], hidden: ['old'], tariffs: { old: 1 }, colors: { '--old': { light: '#fff' } } }, view);
  assert.deepEqual(kept, { ...none, order: ['faq'] });
});

test('подписи и цвет', () => {
  assert.equal(lookTitle(appearance), 'Логотип, цвета и шрифт');
  assert.equal(lookTitle({ ...appearance, logo: false, font: null }), 'Цвета');
  assert.equal(lookTitle({ colors: [], font: null, logo: false }), null);
  assert.equal(lookSummary(none, appearance), 'Как в архиве');
  assert.equal(lookSummary({ ...none, font: 'onest', colors: { '--main': { light: '#fff' } } }, appearance), 'Свои цвета, шрифт Onest');
  assert.equal(hexOf('2C5FA8'), '#2c5fa8');
  assert.equal(hexOf('#abc'), '#aabbcc');
  assert.equal(hexOf('red'), null);
});
