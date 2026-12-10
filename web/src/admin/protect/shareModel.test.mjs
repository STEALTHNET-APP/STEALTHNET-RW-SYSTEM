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

const { closeHours, decisionText, heldText, heldUntil, limitOf } = await import('./shareModel.ts');

const HOUR = 3_600_000;
const at = (ms) => new Date(ms).toISOString();
const ahead = () => at(Date.now() + 5 * HOUR);
const measure = (change = {}) => ({ id: 7, step: 'warn', at: at(Date.now() - HOUR), done: true, until: null, closed_at: at(Date.now() - HOUR), close_reason: null, ...change });
const found = (change = {}) => ({ decision: 'measured', decided_at: at(Date.now() - HOUR), quiet_until: ahead(), measure: null, ...change });

test('видно, какую меру применила панель и когда подозрение вернётся', () => {
  const warned = decisionText(found({ measure: measure() }));
  assert.equal(warned.title, 'Панель предупредила клиента');
  assert.match(warned.note, /^вернётся .+, если не прекратится$/);
  assert.equal(decisionText(found({ measure: measure({ step: 'drop' }) })).title, 'Панель сбросила подключения');
});

test('выключенная подписка показывает, когда вернётся доступ', () => {
  const item = found({ measure: measure({ step: 'suspend', until: ahead(), closed_at: null }) });
  assert.equal(heldUntil(item), item.measure.until);
  const { title, note } = decisionText(item);
  assert.equal(title, 'Панель выключила подписку');
  assert.match(note, /^доступ вернётся /);
  assert.equal(heldText(at(Date.now() - HOUR)), 'доступ вернётся через пару минут');
});

test('после возврата доступа сказано, почему он вернулся', () => {
  const done = (close_reason) => decisionText(found({ measure: measure({ step: 'suspend', close_reason }) }));
  for (const [reason, note] of [
    ['changed', 'её уже меняли вручную'],
    ['blocked', 'клиент заблокирован'],
    ['ended', 'за это время она закончилась'],
  ]) {
    assert.deepEqual(done(reason), { title: 'Панель выключала подписку', note });
  }
  assert.match(done('time').note, /^доступ вернулся /);
  assert.equal(heldUntil(found({ measure: measure({ step: 'suspend' }) })), null);
});

test('решения администратора подписаны отдельно от мер', () => {
  const title = (decision) => decisionText(found({ decision })).title;
  assert.deepEqual(['warned', 'dismissed', 'skipped'].map(title), ['Клиенту написали', 'Не нарушение', 'Клиент не проверяется']);
});

test('крупный план берёт самый короткий срок, в который нарушение попадает', () => {
  const now = Date.parse('2026-12-10T12:00:00Z');
  const hours = (ago, change = {}) =>
    closeHours({ keep_days: 14, current_since: null, last_from: at(now - ago * HOUR), last_at: at(now - ago * HOUR + HOUR), reasons: [{ kind: 'networks' }], ...change }, now);
  assert.deepEqual([1, 9, 23].map((ago) => hours(ago)), [24, 24, 24]);
  assert.deepEqual([24, 48, 71].map((ago) => hours(ago)), [72, 72, 72]);
  assert.deepEqual([72, 240].map((ago) => hours(ago)), [336, 336]);
  assert.equal(hours(340), null);
  assert.equal(hours(48, { keep_days: 1 }), null);
  assert.equal(hours(60, { current_since: at(now - 60 * HOUR) }), 24);
  assert.equal(hours(30, { last_from: null }), 72);
  assert.equal(hours(9, { reasons: [{ kind: 'device' }, { kind: 'countries' }] }), 24);
  assert.equal(hours(9, { reasons: [{ kind: 'device' }, { kind: 'travel' }] }), null);
  assert.equal(hours(9, { reasons: [] }), null);
});

test('сколько устройств разрешено, берётся из самого нарушения', () => {
  const networks = { kind: 'networks', points: 46, text: '', details: { places: 4, limit: 2 } };
  const device = { kind: 'device', points: 40, text: '', details: {} };
  assert.equal(limitOf({ reasons: [device, networks], limit: 5 }), 2);
  assert.equal(limitOf({ reasons: [device], limit: 5 }), 5);
  assert.equal(limitOf({ reasons: [], limit: null }), 1);
});
