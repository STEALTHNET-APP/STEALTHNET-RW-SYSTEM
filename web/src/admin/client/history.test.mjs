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

const { historyLine } = await import('./history.ts');

const who = { clientId: 7, referrer: null };
const added = (actor_kind, details, actor_email = null) =>
  historyLine(
    { type: 'audit', at: '2026-12-09T15:53:00Z', action: 'subscription.add_days', actor_kind, actor_id: null, actor_email, module: null, entity_kind: 'subscription', entity_id: 3, details },
    0,
    who,
  );

test('дни от модуля подписаны тем, откуда они', () => {
  const roulette = added('system', { days: 1, reason: 'рулетка' });
  assert.equal(roulette.what.replaceAll('\u00a0', ' '), 'Добавлено 1 день');
  assert.equal(roulette.note, 'Рулетка');
  assert.equal(added('system', { days: 3, reason: 'промокод SPRING' }).note, 'Промокод SPRING');
});

test('без причины остаётся прежняя подпись', () => {
  assert.equal(added('system', { days: 1 }).note, 'Автоматически');
  assert.equal(added('admin', { days: 7 }, 'admin@example.com').note, 'admin@example.com');
  assert.equal(added('admin', { days: 7, reason: 'компенсация' }, 'admin@example.com').note, 'Компенсация · admin@example.com');
});

const purse = (action, details) =>
  historyLine(
    { type: 'audit', at: '2026-12-13T15:53:00Z', action, actor_kind: 'admin', actor_id: 1, actor_email: 'owner@example.com', module: null, entity_kind: 'client', entity_id: 7, details },
    0,
    who,
  );

test('ручное начисление и списание реферального баланса видны с суммой и причиной', () => {
  const flat = (text) => text.replaceAll(' ', ' ').replaceAll('−', '-');
  const credit = purse('client.referral_credited', { amount: { minor: 30000, currency: 'RUB' }, reason: 'Бонус за обзор на канале', balance: { minor: 105000, currency: 'RUB' }, notified: true });
  assert.equal(credit.what, 'Начислено на реферальный баланс');
  assert.equal(credit.note, 'owner@example.com: «Бонус за обзор на канале»');
  assert.equal(flat(credit.sum), '+300 ₽');
  const debit = purse('client.referral_debited', { amount: { minor: 15050, currency: 'RUB' }, reason: 'Ошибочное начисление', balance: { minor: 89950, currency: 'RUB' } });
  assert.equal(debit.what, 'Списано с реферального баланса');
  assert.equal(flat(debit.sum), '-150,50 ₽');
  assert.equal(purse('client.referral_credited', { amount: { minor: 500, currency: 'USD' } }).note, 'owner@example.com');
});

test('личная скидка в истории говорит об условиях и причине', () => {
  const flat = (text) => text.replaceAll(' ', ' ');
  const granted = purse('client.discount_granted', { discount_id: 3, percent: 20, once: true, tariffs: ['Стандарт', 'Безлимит'], ends_at: '24.12.2026 23:59 (UTC+3)', reason: 'Сбой 12 ноября', notified: true });
  assert.equal(flat(granted.what), 'Выдана личная скидка 20 %, на одну оплату, до 24.12.2026, тарифы Стандарт, Безлимит');
  assert.equal(granted.note, 'owner@example.com: «Сбой 12 ноября»');
  const revoked = purse('client.discount_revoked', { discount_id: 3, percent: 15, once: false });
  assert.equal(flat(revoked.what), 'Отозвана личная скидка 15 %, на все оплаты');
  assert.equal(revoked.note, 'owner@example.com');
});

const credited = (referral) =>
  historyLine(
    {
      type: 'event',
      at: '2026-12-13T15:53:00Z',
      kind: 'balance_changed',
      event: { type: 'balance_changed', wallet: 'referral', kind: 'referral_credit', delta: { minor: 300, currency: 'USD' } },
      ticket: null,
      ...(referral ? { referral } : {}),
    },
    0,
    who,
  );

const credit = {
  level: 1,
  percent: 30,
  client: { client_id: 12, name: 'Вера', telegram_username: null },
  payment: { id: 'x', number: 81, status: 'paid', amount: { minor: 1000, currency: 'USD' }, provider: 'cryptopay', method: null },
  paid_at: '2026-12-12T10:00:00Z',
  order: { kind: 'renewal', tariff_name: 'Стандарт', days: 30, label: null },
};

test('начисление называет друга, платёж и процент', () => {
  const flat = (text) => text.replaceAll('\u00a0', ' ');
  const line = credited(credit);
  assert.equal(line.what, 'Начислено за приглашённого друга');
  assert.deepEqual(line.from, { clientId: 12, name: 'Вера', payment: 81, date: line.from.date });
  assert.match(line.from.date, /12/);
  assert.match(flat(line.note), /^Оплата «Стандарт» на .*, \$10(\.00)? · 30% на реферальный баланс$/);
  assert.match(flat(line.sum), /^\+\$3/);
  assert.match(credited({ ...credit, level: 2 }).what, /второй уровень/);
  assert.match(credited({ ...credit, level: 3 }).what, /третий уровень/);
});

test('старое начисление без связи выглядит как раньше', () => {
  const line = credited(null);
  assert.equal(line.what, 'Начислено за приглашённого друга');
  assert.equal(line.note, 'Реферальный баланс');
  assert.equal(line.from, undefined);
});

test('смена личного процента видна в истории', () => {
  const set = purse('client.referral_percent', { from: null, to: 45 });
  assert.equal(set.what, 'Личный реферальный процент 45%');
  assert.equal(set.note, 'owner@example.com: был общий');
  const reset = purse('client.referral_percent', { from: 45, to: null });
  assert.equal(reset.what, 'Реферальный процент снова общий');
  assert.equal(reset.note, 'owner@example.com: было 45%');
});

test('скидка приглашённым видна в истории словами', () => {
  const set = purse('client.referral_friends', { from: null, to: '10% на первые 3 оплаты подписки', invited: true, granted: 2, changed: 1, revoked: 0 });
  assert.equal(set.what, 'Скидка приглашённым 10% на первые 3 оплаты подписки');
  assert.equal(set.note, 'owner@example.com: скидки не было, изменено у приглашённых: 3');
  assert.equal(purse('client.referral_friends', { from: '10%', to: null }).what, 'Скидка приглашённым убрана');
  const revoked = purse('client.discount_revoked', { percent: 10, payments: 3, invitation: true, reason: 'Пригласивший изменён' });
  assert.equal(revoked.what.replaceAll('\u00a0', ' '), 'Отозвана скидка по приглашению 10 %, на 3 оплаты');
});

test('операция с балансом нескольких клиентов и её отмена видны с суммой и причиной', () => {
  const flat = (text) => text.replaceAll('\u00a0', ' ').replaceAll('−', '-');
  const details = { amount: { minor: 50000, currency: 'RUB' }, reason: 'Сбой 12 ноября', balance: { minor: 50000, currency: 'RUB' } };
  const rows = ['client.balance_credited', 'client.balance_credit_undone', 'client.balance_debited', 'client.balance_debit_undone'].map((action) => purse(action, details));
  assert.deepEqual(
    rows.map((row) => flat(row.sum)),
    ['+500 ₽', '-500 ₽', '-500 ₽', '+500 ₽'],
  );
  assert.equal(rows[0].what, 'Начислено на баланс, операция по нескольким клиентам');
  assert.equal(rows[1].note, 'owner@example.com: «Сбой 12 ноября»');
});

test('выключенное автопродление объясняет, почему больше не спишет', () => {
  const refunded = purse('subscription.autorenew_stopped', { reason: 'refund', payment_id: 5, client_id: 7 });
  assert.equal(refunded.what, 'Автопродление выключено');
  assert.equal(refunded.note, 'owner@example.com: возврат денег');
  const disputed = historyLine(
    { type: 'audit', at: '2026-12-13T15:53:00Z', action: 'subscription.autorenew_stopped', actor_kind: 'system', actor_id: null, actor_email: null, module: null, entity_kind: 'subscription', entity_id: 3, details: { reason: 'chargeback' } },
    0,
    who,
  );
  assert.equal(disputed.note, 'После чарджбэка');
});

test('смена срока автопродления видна со сроками и закреплением', () => {
  const pinned = purse('subscription.autorenew_period', {
    enabled: true,
    was_enabled: true,
    from: '30 дней · 100 ГБ · 299 ₽',
    to: '30 дней · 50 ГБ · 199 ₽',
    pinned: true,
    was_pinned: false,
  });
  assert.equal(pinned.what, 'Автопродление изменено');
  assert.equal(pinned.note, 'owner@example.com, срок 30 дней · 50 ГБ · 199 ₽, было 30 дней · 100 ГБ · 299 ₽, срок закреплён');
  const off = purse('subscription.autorenew_period', { enabled: false, was_enabled: true, from: '30 дней', to: '30 дней', pinned: false, was_pinned: false });
  assert.equal(off.what, 'Автопродление выключено');
  assert.equal(off.note, 'owner@example.com');
  const unpinned = purse('subscription.autorenew_period', { enabled: true, was_enabled: false, from: null, to: '30 дней', pinned: false, was_pinned: true });
  assert.equal(unpinned.what, 'Автопродление включено');
  assert.equal(unpinned.note, 'owner@example.com, срок 30 дней, закрепление снято');
});

test('перевод с основного баланса на реферальный виден с суммой, администратором и причиной', () => {
  const flat = (text) => text.replaceAll(' ', ' ');
  const row = purse('client.referral_from_main', {
    amount: { minor: 80000, currency: 'RUB' },
    reason: 'Бонусы из старой панели',
    from: { main: { minor: 120000, currency: 'RUB' }, referral: { minor: 0, currency: 'RUB' } },
    to: { main: { minor: 40000, currency: 'RUB' }, referral: { minor: 80000, currency: 'RUB' } },
  });
  assert.equal(row.what, 'Переведено с основного баланса на реферальный');
  assert.equal(row.note, 'owner@example.com: «Бонусы из старой панели»');
  assert.equal(flat(row.sum), '800 ₽');
});

test('награда модуля называет личную скидку и промокод', () => {
  const reward = (details) =>
    historyLine(
      { type: 'audit', at: '2026-12-18T15:53:00Z', action: 'ext_module.reward', actor_kind: 'system', actor_id: null, actor_email: null, module: 'Бонус-игра', entity_kind: 'client', entity_id: 7, details },
      0,
      who,
    );
  assert.equal(reward({ kind: 'discount', percent: 5, discount_id: 3 }).what, 'Личная скидка 5% на одну оплату');
  assert.equal(reward({ kind: 'promo', percent: 5, code: 'WIN-AB12' }).what, 'Личный промокод WIN-AB12 на скидку 5%');
  assert.equal(reward({ kind: 'days', days: 3 }).what, 'Награда от модуля');
});

const grantLine = (order) =>
  historyLine(
    {
      type: 'order',
      at: '2026-12-20T10:00:00Z',
      order: { id: 'a1', kind: 'admin_grant', status: 'fulfilled', label: 'Базовый · 7 дней', tariff_id: 4, tariff_name: 'Базовый', days: 7, months: null, extra_devices: 0, total: { minor: 0, currency: 'RUB' }, ...order },
    },
    0,
    who,
  );

test('выдача администратором показывает объём, только если трафик ограничен', () => {
  const flat = (text) => text.replaceAll(' ', ' ');
  assert.equal(flat(grantLine({ traffic_limit_bytes: 37 * 1024 ** 3 }).what), 'Выдана «Базовый» на 7 дней · 37 ГБ');
  assert.equal(flat(grantLine({ traffic_limit_bytes: null }).what), 'Выдана «Базовый» на 7 дней');
  assert.equal(flat(grantLine({}).what), 'Выдана «Базовый» на 7 дней');
  assert.equal(grantLine({}).note, 'Без оплаты, администратор');
});

const about = (subscription, action = 'subscription.add_days', details = { days: 2 }, title) =>
  historyLine(
    { type: 'audit', at: '2026-12-26T10:00:00Z', action, title, actor_kind: 'system', actor_id: null, actor_email: null, module: null, entity_kind: 'subscription', entity_id: 3, details, subscription },
    0,
    who,
  );
const plan = (over = {}) => ({ id: 3, kind: 'paid', tariff_name: 'Стандарт', closed: false, ...over });

test('действие с подпиской называет её тариф и номер', () => {
  assert.equal(about(plan()).sub, 'Подписка «Стандарт»');
  assert.equal(about(plan({ number: 2 })).sub, 'Подписка 2 «Стандарт»');
  assert.equal(about(plan({ closed: true })).sub, 'Подписка «Стандарт», завершена');
  assert.equal(about(plan({ number: 1, client_name: 'Дом' })).sub, 'Подписка 1 «Стандарт», у клиента «Дом»');
  assert.equal(about(plan({ kind: 'trial' })).sub, 'Пробная подписка «Стандарт»');
  assert.equal(about(plan({ kind: 'trial', tariff_name: 'Пробный период' })).sub, 'Пробная подписка');
});

test('подписка без тарифа названа именем в Remnawave, а без него строки нет', () => {
  assert.equal(about(plan({ tariff_name: null, username: 'user_7' })).sub, 'Подписка user_7');
  assert.equal(about(plan({ tariff_name: null, username: 'user_7', number: 2 })).sub, 'Подписка 2');
  assert.equal(about(plan({ tariff_name: null })).sub, '');
  assert.equal(about(undefined).sub, '');
});

test('окончание срока говорит, какая подписка истекла', () => {
  const line = historyLine(
    { type: 'event', at: '2026-12-28T17:00:00Z', kind: 'subscription_status_changed', event: { type: 'subscription_status_changed', to: 'expired' }, ticket: null, subscription: plan() },
    0,
    who,
  );
  assert.equal(line.what, 'Подписка истекла');
  assert.equal(line.sub, 'Подписка «Стандарт»');
});

test('завершение подписки написано словами', () => {
  const line = about(plan({ closed: true }), 'subscription.ended', { ended_after_days: 90 });
  assert.equal(line.what.replaceAll('\u00a0', ' '), 'Подписка завершена: 90 дней без продления');
  assert.equal(line.sub, 'Подписка «Стандарт»');
  assert.equal(about(plan(), 'subscription.ended', {}).what, 'Подписка завершена');
});

test('действие без своей строки берёт подпись из журнала', () => {
  assert.equal(about(plan(), 'subscription.module_grant', {}, 'Подписка выдана модулем').what, 'Подписка выдана модулем');
  assert.equal(about(plan(), 'subscription.unknown', {}).what, 'Действие: subscription.unknown');
});

test('оплата не повторяет тариф, но говорит номер подписки', () => {
  const paid = (order, subscription) =>
    historyLine(
      { type: 'payment', at: '2026-12-25T10:00:00Z', payment: { id: 'x', number: 5, status: 'paid', amount: { minor: 30000, currency: 'RUB' }, provider: 'yookassa', method: null }, order: { kind: 'renewal', tariff_name: 'Стандарт', days: 30, ...order }, subscription },
      0,
      who,
    ).sub;
  assert.equal(paid({}, plan()), '');
  assert.equal(paid({}, plan({ number: 2 })), 'Подписка 2');
  assert.equal(paid({ tariff_name: null }, plan()), 'Подписка «Стандарт»');
  assert.equal(paid({}, undefined), '');
});
