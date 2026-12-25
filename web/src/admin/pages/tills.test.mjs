import assert from 'node:assert/strict';
import test from 'node:test';
import { hookPath, isDraft, noPlaces, placesText, tabNotes, tillsLine, usageText } from './tills.ts';

const till = (more = {}) => ({ number: 2, enabled: true, configured: true, places: { bot: true, miniapp: true, cabinet: false }, settings: {}, ...more });

test('адрес первой кассы прежний, у второй есть номер', () => {
  assert.equal(hookPath('yookassa', 1, ''), '/api/webhooks/pay/yookassa');
  assert.equal(hookPath('cloudpayments', 1, 'check'), '/api/webhooks/pay/cloudpayments/check');
  assert.equal(hookPath('yookassa', 2, ''), '/api/webhooks/pay/yookassa/2');
  assert.equal(hookPath('cloudpayments', 3, 'check'), '/api/webhooks/pay/cloudpayments/3/check');
});

test('места касс названы словами', () => {
  const second = till();
  assert.equal(placesText(second.places, true), 'Бот, мини-приложение');
  assert.equal(placesText(second.places, false), 'Кабинет и сайт');
  assert.equal(tillsLine(second), 'Кассы: бот, мини-приложение — вторая; кабинет и сайт — первая');
  assert.equal(tillsLine(till({ enabled: false })), null);
  assert.equal(tillsLine(null), null);
  const all = { bot: true, miniapp: true, cabinet: true };
  assert.equal(tillsLine(till({ places: all })), 'Кассы: бот, мини-приложение, кабинет и сайт — вторая');
  assert.equal(tabNotes(second, all).first, 'Новых оплат нет');
  assert.equal(noPlaces({ bot: false, miniapp: false, cabinet: false }), true);
});

test('незаполненная и отключённая кассы различаются', () => {
  const draft = till({ enabled: false, configured: false });
  const off = till({ enabled: false });
  assert.equal(isDraft(draft), true);
  assert.equal(isDraft(off), false);
  assert.equal(tabNotes(draft, draft.places).second, 'Не заполнена');
  assert.equal(tabNotes(off, off.places).second, 'Отключена');
  assert.equal(tabNotes(off, off.places).first, 'Все новые оплаты');
});

test('перед удалением ключей видно, что осталось', () => {
  const text = usageText({ invoices: 2, refunds: 0, renewals: 0, cards: 5 });
  assert.match(text, /неоплаченные счета: 2, сохранённые карты: 5/);
  assert.doesNotMatch(text, /возвраты: 0/);
  assert.doesNotMatch(usageText({ invoices: 0, refunds: 0, renewals: 0, cards: 0 }), /остались/);
});
