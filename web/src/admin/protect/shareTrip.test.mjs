import assert from 'node:assert/strict';
import { test } from 'node:test';
import { trip } from './shareTrip.ts';

test('переезд назван словами', () => {
  assert.equal(trip(['KZ', 'TR']), 'Из Казахстана в Турцию');
  assert.equal(trip(['ru', 'cy']), 'Из России на Кипр');
  assert.equal(trip(['CY', 'FR']), 'С Кипра во Францию');
});

test('незнакомая страна не выдумывается', () => {
  assert.equal(trip(['RU', 'ZZ']), null);
  assert.equal(trip(['RU']), null);
  assert.equal(trip([]), null);
});
