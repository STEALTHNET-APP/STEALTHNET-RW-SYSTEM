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

const { long, pace } = await import('./pace.ts');

test('время отправки округляется до минут, часов или дней', () => {
  assert.equal(long(0), '1 минуту');
  assert.equal(long(21), '21 минуту');
  assert.equal(long(45), '45 минут');
  assert.equal(long(60), '1 час');
  assert.equal(long(125), '2 часа');
  assert.equal(long(47 * 60), '47 часов');
  assert.equal(long(72 * 60), '3 дня');
});

test('отправка в одну проверку не называется постепенной', () => {
  assert.equal(pace(5, 5), 'в ближайшие 5 минут');
  assert.equal(pace(10, 5), 'постепенно, примерно за 10 минут');
  assert.equal(pace(130, 5), 'постепенно, примерно за 2 часа');
});
