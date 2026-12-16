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

const { afterTrial } = await import('./afterTrial.ts');
const ready = { status: 'trial', subscription: { kind: 'trial' } };
const pending = { status: 'no_subscription', subscription: { kind: 'trial' } };

test('без настройки пробный период открывает главную, как раньше', () => {
  assert.equal(afterTrial(undefined, [], true), null);
  assert.equal(afterTrial(undefined, [pending], true), '/app');
  assert.equal(afterTrial(undefined, [ready], false), '/app');
});

test('с настройкой открывает подключение, когда подписка готова', () => {
  assert.equal(afterTrial('connect', [], true), null);
  assert.equal(afterTrial('connect', [pending], true), null);
  assert.equal(afterTrial('connect', [ready], true), '/app/connect');
});

test('если подписка так и не оформилась, клиент попадает на главную', () => {
  assert.equal(afterTrial('connect', [pending], false), '/app');
});
