import { test } from 'node:test';
import assert from 'node:assert/strict';
import { providerOf, shownProviders } from './oauthProviders.ts';

test('возврат с ?oauth= узнаёт только известных провайдеров', () => {
  for (const provider of ['google', 'apple', 'yandex']) {
    assert.equal(providerOf(provider), provider);
  }
  for (const raw of [null, undefined, '', 'vk', 'Yandex', ' yandex', 'yandex ', 'telegram']) {
    assert.equal(providerOf(raw), null, String(raw));
  }
});

test('кнопки входа только у провайдеров, которые включил сервер', () => {
  assert.deepEqual(shownProviders({ google: true, apple: false, yandex: true }), ['google', 'yandex']);
  assert.deepEqual(shownProviders({ google: false, apple: false, yandex: false }), []);
  assert.deepEqual(shownProviders({ google: true, apple: true }), ['google', 'apple']);
  assert.deepEqual(shownProviders(undefined), []);
});
