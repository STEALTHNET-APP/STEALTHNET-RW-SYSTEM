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

const { bodyOf, flipped, groupCount, moreText, openFirst, shownKinds } = await import('./noticeChoice.ts');

const kind = (id, on = false, pop = false) => ({ id, title: id, caption: '', on, pop });

const view = (groups) => ({ groups, site: { enabled: true, since: null } });

const fresh = view([
  { key: 'referral', title: 'Рефералы', kinds: [kind('referral_joined'), kind('referral_level1'), kind('referral_level2')] },
  { key: 'traffic', title: 'Трафик и ограничения', kinds: [kind('traffic_restricted')] },
  { key: 'support', title: 'Поддержка', kinds: [kind('support_reply')] },
]);

test('по умолчанию всё выключено и открыты рефералы и трафик', () => {
  assert.deepEqual(bodyOf(fresh), { on: [], pop: [] });
  assert.deepEqual(openFirst(fresh), ['referral', 'traffic']);
  assert.equal(groupCount(fresh.groups[0]), 'включено 0 из 3');
});

test('уровни бонусов переключаются раздельно', () => {
  const second = flipped(fresh, 'referral_level2', 'on');
  assert.deepEqual(second, { on: ['referral_level2'], pop: [] });
});

test('всплывать можно только включённому, при выключении карточка тоже уходит', () => {
  const on = view([{ key: 'traffic', title: 'Трафик', kinds: [kind('traffic_restricted', true, true), kind('traffic_lifted')] }]);
  assert.deepEqual(flipped(on, 'traffic_lifted', 'pop'), { on: ['traffic_restricted'], pop: ['traffic_restricted'] });
  assert.deepEqual(flipped(on, 'traffic_restricted', 'on'), { on: [], pop: [] });
  assert.equal(groupCount(on.groups[0]), 'включено 1 из 2');
  assert.deepEqual(openFirst(on), ['traffic']);
});

test('в группе видны первые пункты и все включённые, остальные под ссылкой «Ещё»', () => {
  const ids = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i'];
  const group = { key: 'referral', title: 'Рефералы', kinds: ids.map((id) => ({ ...kind(id, id === 'h'), title: `Пункт ${id}` })) };
  const { shown, rest } = shownKinds(group, false);
  assert.deepEqual(shown.map((k) => k.id), ['a', 'b', 'c', 'd', 'e', 'h']);
  assert.deepEqual(rest.map((k) => k.id), ['f', 'g', 'i']);
  assert.equal(moreText(rest), 'Ещё 3: пункт f, пункт g, пункт i');
  assert.equal(moreText(group.kinds.slice(0, 4)), 'Ещё 4: пункт a, пункт b, пункт c и другие');
  assert.deepEqual(shownKinds(group, true).rest, []);
});
