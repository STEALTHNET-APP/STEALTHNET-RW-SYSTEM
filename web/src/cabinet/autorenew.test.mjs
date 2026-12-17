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

const { dateLong, money } = await import('../lib/format.ts');
const { autoRenewOf, renewalOf } = await import('./autorenew.ts');

const NOW = Date.parse('2026-03-01T12:00:00Z');
const DAY = 86_400_000;
const EXPIRE = new Date(NOW + 20 * DAY).toISOString();
const CHARGE = new Date(NOW + 19 * DAY).toISOString();
const rub = (minor) => ({ minor, currency: 'RUB' });
const catalog = { tariffs: [{ tariff: { id: 5 }, periods: [{ period_id: 1, days: 30, price: rub(19_900) }, { period_id: 2, days: 90, price: rub(49_900) }] }] };

function view(autorenew, more = {}) {
  return {
    status: 'active',
    subscription: { id: 1, tariff_id: 5, period_days: 30, autorenew: { enabled: true, period_id: null, ...autorenew }, mirror: { expire_at: EXPIRE } },
    ...more,
  };
}

function me(more = {}) {
  return { client: { status: 'active' }, balance: rub(0), balance_enabled: true, ...more };
}

const of = (facts) => autoRenewOf({ me: me(), catalog, now: NOW, ...facts });

test('включённое автопродление называет сумму и дату списания', () => {
  const date = dateLong(CHARGE, false);
  assert.deepEqual(of({ view: view() }), { on: true, locked: false, text: `${date} спишем ${money(rub(19_900))}`, renewal: null });
  assert.equal(of({ view: view(), short: true }).text, `Спишем ${money(rub(19_900))} ${date}`);
  assert.equal(of({ view: view({ period_id: 2 }), short: true }).text, `Спишем ${money(rub(49_900))} ${date}`);
  assert.equal(of({ view: view(), catalog: null }).text, 'Спишем с баланса перед окончанием');
});

test('выключенное автопродление обещает напоминание только у живой подписки', () => {
  assert.equal(of({ view: view({ enabled: false }) }).text, 'Выключено, напомним за 3 дня');
  assert.equal(of({ view: view({ enabled: false }, { status: 'expired' }) }).text, 'Выключено');
  assert.equal(of({ view: view({ enabled: false }) }).on, false);
});

test('при блокировке переключатель неактивен', () => {
  const blocked = me({ client: { status: 'blocked' } });
  assert.deepEqual(of({ view: view(), me: blocked }), { on: true, locked: true, text: 'На время блокировки не списываем', renewal: null });
  assert.equal(of({ view: view({ enabled: false }), me: blocked }).text, 'Выключено');
});

test('без баланса и карты списывать нечем', () => {
  const off = me({ balance_enabled: false });
  assert.equal(of({ view: view(), me: off }).text, `Напомним продлить ${dateLong(CHARGE, false)}`);
  assert.equal(of({ view: view({}, { status: 'expired' }), me: off }).text, 'Продлите подписку вручную');
  assert.equal(of({ view: view(), me: { ...off, autorenew_card: true }, short: true }).text, `Спишем ${money(rub(19_900))} ${dateLong(CHARGE, false)}`);
  assert.equal(of({ view: view({}, { status: 'expired' }) }).text, `Спишем ${money(rub(19_900))}, когда хватит баланса`);
});

test('к концу акции названа полная цена', () => {
  const sale = (ends) => ({ tariffs: [{ tariff: { id: 5 }, periods: [{ period_id: 1, days: 30, price: rub(9_900), promotion: { ends_at: ends, full_price: rub(19_900) } }] }] });
  const date = dateLong(CHARGE, false);
  assert.equal(of({ view: view(), short: true, catalog: sale(new Date(NOW + DAY).toISOString()) }).text, `Спишем ${money(rub(19_900))} ${date}`);
  assert.equal(of({ view: view(), short: true, catalog: sale(null) }).text, `Спишем ${money(rub(9_900))} ${date}`);
});

test('подписка платёжной системы главнее своей настройки', () => {
  const renewal = { title: 'Lava', status: 'active', amount: rub(19_900), next_charge_at: CHARGE };
  const active = of({ view: view({ enabled: false }, { renewal }) });
  assert.equal(active.on, true);
  assert.equal(active.text, `Lava спишет ${money(rub(19_900))} около ${dateLong(CHARGE, false)}`);
  const cancelling = of({ view: view({}, { renewal: { ...renewal, status: 'cancelling' } }) });
  assert.deepEqual([cancelling.on, cancelling.locked], [false, true]);
  assert.equal(renewalOf(view({}, { renewal: { ...renewal, status: 'cancelled' } })), null);
});

test('со своей ценой устройств показана сумма, которую посчитал сервер', () => {
  const own = { own_devices: { price: rub(5_000), applies: true, renewal: rub(29_900) } };
  assert.equal(of({ view: view({}, own), short: true }).text, `Спишем ${money(rub(29_900))} ${dateLong(CHARGE, false)}`);
  const silent = { own_devices: { price: rub(5_000), applies: false } };
  assert.equal(of({ view: view({}, silent), short: true }).text, `Спишем ${money(rub(19_900))} ${dateLong(CHARGE, false)}`);
});

test('докупленные устройства входят в сумму списания', () => {
  const paid = { next_charge: rub(25_900) };
  assert.equal(of({ view: view({}, paid), short: true }).text, `Спишем ${money(rub(25_900))} ${dateLong(CHARGE, false)}`);
  assert.equal(of({ view: view({}, paid), me: me({ balance_enabled: false, balance: rub(20_000) }) }).text, `Напомним продлить ${dateLong(CHARGE, false)}`);
});

test('запрещённый тариф не обещает списание', () => {
  const blocked = { tariff_blocked: 'Тариф «Стандарт» для вас недоступен.' };
  assert.equal(of({ view: view({}, blocked) }).text, 'Не спишем: тариф вам недоступен');
  assert.equal(of({ view: view({ enabled: false }, blocked) }).text, 'Выключено, напомним за 3 дня');
});
