import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { buildBody, countsText, draftOf, friendGift, giftDetails, giftNote, giftTerms, giftText, reasonText, rewardState, switchNote } = await import('./giftModel.ts');

const plain = (text) => text.replaceAll(' ', ' ');

const DAYS = { kind: 'days', days: 30 };
const TARIFF = { kind: 'tariff', tariff_id: 7, name: 'Премиум', days: 14 };
const CUSTOM = { kind: 'custom', name: 'Друг', days: 60, devices: 2, traffic_gb: 100, traffic_reset: 'month', squads: ['a'] };

function terms(overrides = {}) {
  return { model: 'percent', gift: DAYS, skip_promo: true, since: null, tariff_missing: false, several: false, tariffs: [], ...overrides };
}

function reward(overrides = {}) {
  return {
    id: 1,
    referrer_id: 10,
    referral_id: 11,
    payment_id: 5,
    gift: DAYS,
    status: 'waiting',
    reason: null,
    error: null,
    subscription_id: null,
    order_id: null,
    created_at: '2026-12-10T10:00:00Z',
    issued_at: null,
    referrer: null,
    referral: null,
    ...overrides,
  };
}

test('проценты сохраняются без подарка, чтобы настройки подарка не потерялись', () => {
  const { body, errors } = buildBody(draftOf(terms(), 'percent'));
  assert.deepEqual(body, { model: 'percent' });
  assert.deepEqual(errors, {});
});

test('дни: от 1 до 365, по умолчанию 30 и без подарка за промокод', () => {
  const draft = draftOf(terms(), 'gift');
  assert.equal(draft.days, '30');
  assert.deepEqual(buildBody(draft).body, { model: 'gift', gift: { kind: 'days', days: 30 }, skip_promo: true });
  for (const days of ['', '0', '366', '1.5', '-3']) {
    assert.ok(buildBody({ ...draft, days }).errors.days, days);
  }
  assert.deepEqual(buildBody({ ...draft, days: '365', skipPromo: false }).body, { model: 'gift', gift: { kind: 'days', days: 365 }, skip_promo: false });
});

test('тариф: нужен выбор и срок, удалённый тариф не подставляется', () => {
  const draft = draftOf(terms({ model: 'gift', gift: TARIFF }), 'gift');
  assert.deepEqual(buildBody(draft).body.gift, { kind: 'tariff', tariff_id: 7, days: 14 });
  const gone = draftOf(terms({ model: 'gift', gift: TARIFF, tariff_missing: true }), 'gift');
  assert.equal(gone.tariff, '');
  assert.ok(buildBody(gone).errors.tariff);
});

test('свой тариф: название, сквады, трафик и устройства', () => {
  const draft = draftOf(terms({ model: 'gift', gift: CUSTOM }), 'gift');
  const { kind, ...rest } = CUSTOM;
  assert.deepEqual(buildBody(draft).body.gift, { kind, ...rest });
  const unlimited = buildBody({ ...draft, traffic: '', devices: '' });
  assert.deepEqual(unlimited.errors, {});
  assert.equal(unlimited.body.gift.traffic_gb, null);
  assert.equal(unlimited.body.gift.traffic_reset, 'no_reset');
  assert.equal(unlimited.body.gift.devices, 0);
  const empty = buildBody({ ...draft, name: ' ', squads: [], planDays: '0' }).errors;
  assert.deepEqual(Object.keys(empty).sort(), ['name', 'planDays', 'squads']);
});

test('условия подарка словами', () => {
  assert.equal(plain(giftText(DAYS)), '30 дней к подписке');
  assert.equal(plain(giftText(TARIFF)), '«Премиум» на 14 дней');
  assert.equal(plain(giftTerms(terms({ model: 'gift' }))), 'Пригласившему 30 дней к подписке за первую оплату друга. Если друг купил с промокодом или личной скидкой, подарка нет.');
  assert.equal(plain(giftTerms(terms({ model: 'gift', skip_promo: false }))), 'Пригласившему 30 дней к подписке за первую оплату друга.');
  assert.equal(giftDetails(DAYS), null);
  assert.match(plain(giftDetails(CUSTOM)), /^2 устройства, 100 ГБ трафика/);
});

test('пояснения зависят от вида подарка и от нескольких подписок', () => {
  assert.match(giftNote('days', false), /нет подписки/);
  assert.match(giftNote('tariff', false), /добавятся те же дни/);
  assert.match(giftNote('custom', true), /отдельной подпиской/);
  assert.match(switchNote('gift'), /За прошлые оплаты подарков не будет/);
  assert.match(switchNote('percent'), /заработанные подарки будут выданы/);
});

test('состояние подарка и причина', () => {
  assert.equal(rewardState(reward({ status: 'issued' })).text, 'Выдан');
  assert.equal(rewardState(reward({ status: 'failed' })).tone, 'bad');
  assert.equal(reasonText(reward()), null);
  assert.equal(reasonText(reward({ status: 'canceled', reason: 'promo' })), 'Друг купил с промокодом или личной скидкой');
  assert.equal(reasonText(reward({ status: 'failed', reason: 'days_failed', error: 'нет связи' })), 'Дни не добавились: нет связи');
  assert.equal(reasonText(reward({ status: 'waiting', reason: 'незнакомая' })), null);
});

test('подарок в карточке клиента: выданный, ждущий и отказ', () => {
  assert.equal(plain(friendGift(reward({ status: 'issued' }))), 'подарок выдан: 30 дней к подписке');
  assert.equal(plain(friendGift(reward())), 'подарок ждёт выдачи: 30 дней к подписке');
  assert.equal(friendGift(reward({ status: 'canceled', reason: 'promo' })), 'без подарка: друг купил с промокодом или личной скидкой');
  assert.equal(plain(friendGift(reward({ status: 'issued', gift: TARIFF }))), 'подарок выдан: 14 дней к подписке');
  assert.equal(plain(friendGift(reward({ status: 'issued', gift: TARIFF, order_id: 3 }))), 'подарок выдан: «Премиум» на 14 дней');
});

test('итог по подаркам', () => {
  assert.equal(countsText(undefined), '');
  assert.equal(countsText({ issued: 0, waiting: 0, failed: 0, canceled: 4 }), '');
  assert.equal(plain(countsText({ issued: 1200, waiting: 1, failed: 2, canceled: 0 })), 'Выдано 1 200, ждёт 1, с ошибкой 2');
});
