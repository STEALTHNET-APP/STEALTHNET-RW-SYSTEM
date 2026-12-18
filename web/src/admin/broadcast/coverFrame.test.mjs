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

const { atQuery, coverAt, coverLine, coverSize, firstFrame, savedAt } = await import('./coverFrame.ts');

test('first frame is one second in, or the middle of a very short clip', () => {
  assert.equal(firstFrame(42), 1);
  assert.equal(firstFrame(2), 1);
  assert.equal(firstFrame(1), 0.5);
  assert.equal(firstFrame(0), 0);
  assert.equal(firstFrame(null), 0);
});

test('chosen moment stays inside the clip', () => {
  assert.equal(coverAt(12, 42), 12);
  assert.equal(coverAt(50, 42), 42);
  assert.equal(coverAt(-3, 42), 0);
  assert.equal(coverAt(Number.NaN, 42), 0);
});

test('cover is scaled down to 1280 wide and keeps its shape', () => {
  assert.deepEqual(coverSize(1920, 1080), { width: 1280, height: 720 });
  assert.deepEqual(coverSize(720, 1280), { width: 720, height: 1280 });
  assert.deepEqual(coverSize(0, 720), { width: 0, height: 0 });
});

test('line under the cover says which frame or own picture', () => {
  assert.equal(coverLine(12, 42), 'Кадр 0:12 из 0:42');
  assert.equal(coverLine(null, 42), 'Своя картинка');
});

test('saved moment comes in milliseconds and goes back the same way', () => {
  assert.equal(savedAt(12500), 12.5);
  assert.equal(savedAt(null), null);
  assert.equal(savedAt(undefined), null);
  assert.equal(atQuery(12.5), '?at=12500');
  assert.equal(atQuery(null), '');
});
