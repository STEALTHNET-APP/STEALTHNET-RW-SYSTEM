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

const { promoQuoteNote, promoTitle } = await import('./promo.ts');
const { isPersonal } = await import('../cabinet/model.ts');

const sale = { id: 4, name: 'Осенняя распродажа', percent: 20, ends_at: '2026-11-30T21:00:00Z', until: 'до 30 ноября', applied: true, code_skipped: false };
const personal = { id: 7, name: 'Личная скидка', percent: 15, ends_at: null, until: '', applied: true, code_skipped: false, personal: true };

test('скидка без срока показана одним названием', () => {
  assert.equal(promoTitle(sale), 'Осенняя распродажа до 30 ноября');
  assert.equal(promoTitle(personal), 'Личная скидка');
  assert.equal(promoTitle({ ...personal, until: 'до 24 декабря' }), 'Личная скидка до 24 декабря');
});

test('пояснение про промокод называет то, с чем его сравнили', () => {
  assert.equal(promoQuoteNote(null), null);
  assert.equal(promoQuoteNote(personal), null);
  assert.equal(promoQuoteNote({ ...sale, code_skipped: true }), 'Промокод не применён: скидка по акции «Осенняя распродажа» больше.');
  assert.equal(promoQuoteNote({ ...sale, applied: false }), 'Применён промокод: он выгоднее акции «Осенняя распродажа».');
  assert.equal(promoQuoteNote({ ...personal, code_skipped: true }), 'Промокод не применён: личная скидка больше.');
  assert.equal(promoQuoteNote({ ...personal, applied: false }), 'Применён промокод: он выгоднее личной скидки.');
});

test('строка личной скидки в счёте отличается от промокода', () => {
  const line = (source) => ({ kind: { type: 'adjustment', source }, label: '', amount: { minor: -1000, currency: 'RUB' }, stars: null });
  assert.equal(isPersonal(line({ type: 'personal_discount', discount_id: 7, percent: 15 })), true);
  assert.equal(isPersonal(line({ type: 'promo', code: 'A', promo_id: 1 })), false);
  assert.equal(isPersonal({ kind: { type: 'promotion' }, label: '', amount: { minor: -1000, currency: 'RUB' }, stars: null }), false);
});
