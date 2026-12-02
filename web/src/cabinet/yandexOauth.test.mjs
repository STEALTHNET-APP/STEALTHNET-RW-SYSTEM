import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = (name) => readFileSync(new URL(name, import.meta.url), 'utf8');

test('возврат с ?oauth=yandex распознаётся, чужой провайдер — нет', () => {
  const oauth = source('./oauth.tsx');
  const returned = oauth.match(/export function returnedProvider\(\)[^{]*\{([\s\S]*?)\n\}/);
  assert.ok(returned, 'returnedProvider на месте');
  assert.match(returned[1], /value === 'yandex'/);
  assert.match(returned[1], /\? value : null/, 'неизвестный провайдер отбрасывается');
});

test('кнопка Яндекса на входе только когда сервер её включил', () => {
  const login = source('./Login.tsx');
  assert.match(login, /\(\['google', 'apple', 'yandex'\] as const\)\.filter\(\(p\) => site\.oauth\?\.\[p\]\)/);
});

test('сервер сообщает кабинету, включён ли Яндекс', () => {
  assert.match(source('../lib/types.ts'), /oauth\?: \{ google: boolean; apple: boolean; yandex\?: boolean \}/);
});
