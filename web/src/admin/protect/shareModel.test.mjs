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

const { decisionText, heldText, heldUntil } = await import('./shareModel.ts');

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
