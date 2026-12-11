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

const { historyLine } = await import('./history.ts');

const who = { clientId: 7, referrer: null };
const added = (actor_kind, details, actor_email = null) =>
  historyLine(
    { type: 'audit', at: '2026-12-09T15:53:00Z', action: 'subscription.add_days', actor_kind, actor_id: null, actor_email, module: null, entity_kind: 'subscription', entity_id: 3, details },
    0,
    who,
  );

test('дни от модуля подписаны тем, откуда они', () => {
  const roulette = added('system', { days: 1, reason: 'рулетка' });
  assert.equal(roulette.what.replaceAll('\u00a0', ' '), 'Добавлено 1 день');
  assert.equal(roulette.note, 'Рулетка');
  assert.equal(added('system', { days: 3, reason: 'промокод SPRING' }).note, 'Промокод SPRING');
});

test('без причины остаётся прежняя подпись', () => {
  assert.equal(added('system', { days: 1 }).note, 'Автоматически');
  assert.equal(added('admin', { days: 7 }, 'admin@example.com').note, 'admin@example.com');
  assert.equal(added('admin', { days: 7, reason: 'компенсация' }, 'admin@example.com').note, 'Компенсация · admin@example.com');
});
