import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { archiveOf, losesTerm, managed, menuItems, nameLength, nextAfter } = await import('./ownSub.ts');
const { fullCategory, liveSubs, payTargets, pickSub, resolveTarget, subLabel, subName, subState, withAsked } = await import('../cabinet/subs.ts');
const { renewable } = await import('../cabinet/buyAsk.ts');

const sub = (id, over = {}) => ({
  status: over.status ?? 'active',
  tariff: { name: over.plan ?? 'Стандарт', category_id: 1 },
  subscription: { id, kind: over.kind ?? 'paid', ended_at: null, client_name: over.name ?? null, archived_at: over.archived ? '2026-12-01T00:00:00Z' : null, mirror: { expire_at: over.expire === undefined ? '2027-02-19T00:00:00Z' : over.expire } },
});
const site = (names = 'tariff') => ({ appearance: { subscription_names: names } });
const away = sub(3, { status: 'expired', archived: true, expire: '2026-11-01T00:00:00Z' });

test('в меню архив закрыт для действующей, а удаление есть только с разрешения оператора', () => {
  const acts = (view, may = true, grace = false) => menuItems(view, may, grace).map((i) => (i.off ? `${i.act}:${i.off}` : i.act));
  assert.deepEqual(acts(sub(1)), ['rename', 'archive:active', 'delete']);
  assert.deepEqual(acts(sub(1), false), ['rename', 'archive:active']);
  assert.deepEqual(acts(sub(1, { status: 'expired' })), ['rename', 'archive', 'delete']);
  assert.deepEqual(acts(sub(1, { status: 'expired' }), true, true), ['rename', 'archive:active', 'delete']);
  assert.deepEqual(acts(away), ['rename', 'restore', 'delete']);
  assert.deepEqual(acts(sub(1, { status: 'blocked' })), ['rename', 'archive:active', 'delete:support']);
});

test('меню нет без подписки, у заблокированного клиента и пока пробный оформляется', () => {
  assert.equal(managed(null, false), false);
  assert.equal(managed(sub(1), true), false);
  assert.equal(managed(sub(1, { status: 'no_subscription' }), false), false);
  assert.equal(managed(sub(1), false), true);
});

test('своё название идёт вместо тарифа, а тариф остаётся рядом', () => {
  const list = [sub(1, { name: 'Семья' }), sub(2)];
  assert.equal(subName(list[0], list, site()), 'Семья');
  assert.equal(subName(list[1], list, site()), 'Стандарт · 2');
  assert.equal(subName(list[0], list, site('number')), 'Семья');
  assert.equal(subLabel(list[0], list, site('bot')), 'Семья');
  assert.equal(subLabel(list[1], list, site('bot')), '2. Стандарт');
  assert.match(subState(list[0], false, site()).text, /^Стандарт · Активна до/);
  assert.match(subState(list[1], false, site()).text, /^Активна до/);
  const twins = [sub(1, { name: 'Дом' }), sub(2, { name: 'Дом' })];
  assert.deepEqual(twins.map((v) => subName(v, twins, site())), ['Дом · 1', 'Дом · 2']);
});

test('архив стоит последним, в выбор оплаты попадает только по просьбе, но место в категории занимает', () => {
  const list = liveSubs([away, sub(4, { status: 'expired', expire: '2026-01-01T00:00:00Z' }), sub(1)]);
  assert.deepEqual(list.map((v) => v.subscription.id), [1, 4, 3]);
  assert.deepEqual(archiveOf(list).map((v) => v.subscription.id), [3]);
  assert.equal(pickSub(list, null).subscription.id, 1);
  const targets = payTargets(list, true);
  assert.deepEqual(targets, [1, 4, 'new']);
  assert.deepEqual(withAsked(targets, list, 1), targets);
  assert.equal(resolveTarget(withAsked(targets, list, 3), list, true, 3), 3);
  assert.deepEqual(payTargets([away], false), [3]);
  assert.deepEqual(payTargets(list, false), [1, 4]);
  assert.deepEqual(renewable(list).map((v) => v.subscription.id), [1, 4]);
  assert.equal(fullCategory(list, true, { id: 1, name: 'Тарифы', subscription_limit: 3 }).length, 3);
});

test('продлённая подписка в архиве не прячется', () => {
  assert.deepEqual(archiveOf([sub(1, { archived: true })]), []);
});

test('после архива и удаления открывается соседняя подписка', () => {
  const list = [sub(1), sub(2), away];
  assert.equal(nextAfter('deleted', list, 1, 1), 2);
  assert.equal(nextAfter('deleted', list, 2, 1), null);
  assert.equal(nextAfter('archived', [sub(1), away], 1, 1), null);
  assert.equal(nextAfter('deleted', [sub(1), away], 1, 1), 3);
  assert.equal(nextAfter('restored', list, 3, 1), 3);
  assert.equal(nextAfter('renamed', list, 1, 1), null);
});

test('о потере срока предупреждает только действующая подписка со сроком', () => {
  assert.equal(losesTerm(sub(1), false), true);
  assert.equal(losesTerm(sub(1, { expire: null }), false), false);
  assert.equal(losesTerm(sub(1), true), false);
  assert.equal(losesTerm(away, false), false);
});

test('длина названия считается по видимым знакам без крайних и двойных пробелов', () => {
  assert.equal(nameLength('  Моя   семья '), 9);
  assert.equal(nameLength('🏠'), 1);
});
