import assert from 'node:assert/strict';
import test from 'node:test';
import { PROMO_CODE_RULE, cleanPromoCode } from './promoCode.ts';

test('код промокода принимает русские буквы, включая «Ё», без учёта регистра', () => {
  assert.equal(cleanPromoCode('ЛЁТО20'), 'ЛЁТО20');
  assert.equal(cleanPromoCode(' лёто20 '), 'ЛЁТО20');
  assert.equal(cleanPromoCode('лето20'), 'ЛЕТО20');
  assert.notEqual(cleanPromoCode('лёто20'), cleanPromoCode('лето20'));
  assert.equal(cleanPromoCode('Spring-25_x'), 'SPRING-25_X');
  assert.equal(cleanPromoCode('Ж'.repeat(32)), 'Ж'.repeat(32));
  assert.equal(cleanPromoCode('ЁЖИ'), 'ЁЖИ');
});

test('код промокода вне правила не принимается', () => {
  assert.equal(cleanPromoCode('Ж'.repeat(33)), null);
  assert.equal(cleanPromoCode('ЁЖ'), null);
  assert.equal(cleanPromoCode('ЛЕТО 20'), null);
  assert.equal(cleanPromoCode('ЇЖАК'), null);
  assert.equal(cleanPromoCode('%ЗИМА%'), null);
  assert.match(PROMO_CODE_RULE, /русские/);
});
