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

const { buildBody, createdText, EMPTY_DRAFT, limitsText, purposeText } = await import('../admin/promo/model.ts');
const { promoLine } = await import('../admin/client/history.ts');
const { giftItem } = await import('../cabinet/gifting.ts');
const { promoFor } = await import('../cabinet/promo.ts');

const flat = (text) => text.replace(/[\u00a0\u202f]/g, ' ');
const draft = { ...EMPTY_DRAFT, code: 'NEWGIFT', value: '30' };
const code = { code: 'NEWGIFT', kind: { type: 'percent', percent: 30 }, max_uses: null, per_client: 1, first_purchase_only: false, tariff_ids: [] };

test('обычный промокод отправляется без области действия', () => {
  const { body, errors } = buildBody(draft, 'RUB');
  assert.deepEqual(errors, {});
  assert.equal('scope' in body, false);
  assert.equal('others_only' in body, false);
});

test('код на подарки уходит с областью и запретом, а код на дни без них', () => {
  const gift = { ...draft, scope: 'gift', othersOnly: true };
  assert.equal(buildBody(gift, 'RUB').body.scope, 'gift');
  assert.equal(buildBody(gift, 'RUB').body.others_only, true);
  assert.equal('others_only' in buildBody({ ...gift, scope: 'own' }, 'RUB').body, false);
  assert.equal('scope' in buildBody({ ...gift, kind: 'days' }, 'RUB').body, false);
});

test('список промокодов называет область действия', () => {
  assert.equal(purposeText(code), 'скидка при оплате');
  assert.equal(purposeText({ ...code, scope: 'gift' }), 'скидка на подарок');
  assert.equal(purposeText({ ...code, scope: 'all' }), 'скидка себе и на подарок');
  assert.ok(limitsText({ ...code, others_only: true }, null).includes('покупатель сам не активирует'));
  assert.ok(!limitsText(code, null).includes('не активирует'));
  assert.equal(createdText(code), 'Клиенты вводят его при оплате.');
});

test('у платежа видны промокод, скидка и цена без неё', () => {
  const rub = (minor) => ({ minor, currency: 'RUB' });
  const order = { promo: { code: 'NEWGIFT', discount: rub(30_000), full: rub(100_000), stars: { discount: 150, full: 500 } } };
  assert.equal(flat(promoLine(order, rub(70_000))), 'Промокод NEWGIFT, скидка 300 ₽ из 1 000 ₽');
  assert.equal(flat(promoLine(order, { minor: 350, currency: 'XTR' })), 'Промокод NEWGIFT, скидка 150 звёзд из 500 звёзд');
  assert.equal(promoLine({}, rub(1)), null);
  assert.equal(promoLine(null, rub(1)), null);
});

test('подарок без промокода заказывается как раньше', () => {
  assert.deepEqual(giftItem(1, 2), { module: 'gifts', kind: 'gift', payload: { tariff_id: 1, period_id: 2 } });
  assert.equal(giftItem(1, 2, 'NEWGIFT').promo_code, 'NEWGIFT');
});

test('введённый код ведёт туда, где он действует', () => {
  assert.deepEqual(promoFor({}), { own: true, gift: false });
  assert.deepEqual(promoFor({ scope: 'gift' }), { own: false, gift: true });
  assert.deepEqual(promoFor({ scope: 'all' }), { own: true, gift: true });
});
