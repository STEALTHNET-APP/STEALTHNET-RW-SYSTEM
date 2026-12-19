import { test } from 'node:test';
import assert from 'node:assert/strict';
import { categoryOffers, categoryPick, defaultPeriod, deviceChoice, devicesNow, firstPick, flatDefault, flatFirst, flatOffers, flatPlans, flatTerm, forSale, offerCategories, offeredDevices, ownOf, planTerms, plansNote, renewsCurrent, tariffPick, targetPick, termNote, withOwnDevices } from './offers.ts';

const period = (id, months) => ({ period_id: id, months, days: months * 30 });
const offer = (id, category, included, max, periods) => ({
  category: { id: category, name: `Категория ${category}`, sort: category },
  tariff: { id, name: `Тариф ${id}`, devices: { included, extra: max === null ? null : { max } } },
  periods,
});

const first = offer(1, 10, 3, 5, [period(11, 1), period(12, 3), period(13, 12)]);
const second = offer(2, 10, 5, 5, [period(21, 1), period(22, 3), period(23, 6)]);
const other = offer(3, 20, 2, null, [period(31, 1), period(33, 12)]);
const offers = [first, second, other];
const ownSecond = { tariff_id: 2, period_days: 180, extra_devices: 2, included: 5 };

test('оба тарифа одной категории можно выбрать', () => {
  assert.deepEqual(offerCategories(offers).map((c) => c.id), [10, 20]);
  assert.deepEqual(categoryOffers(offers, 10).map((o) => o.tariff.id), [1, 2]);
  const start = firstPick(offers, null);
  assert.deepEqual(start, { tariffId: 1, periodId: 11, devices: 3 });
  assert.deepEqual(tariffPick(offers, 2, null, start), { tariffId: 2, periodId: 21, devices: 5 });
  assert.deepEqual(tariffPick(offers, 1, null, tariffPick(offers, 2, null, start)), { tariffId: 1, periodId: 11, devices: 3 });
});

test('продление второго тарифа категории оставляет второй', () => {
  assert.deepEqual(firstPick(offers, ownSecond), { tariffId: 2, periodId: 23, devices: 7 });
  assert.deepEqual(targetPick(offers, ownSecond, { tariffId: 1, periodId: 12, devices: 3 }), { tariffId: 2, periodId: 23, devices: 7 });
  assert.deepEqual(categoryPick(offers, 10, ownSecond, { tariffId: 3, periodId: 31, devices: 2 }), { tariffId: 2, periodId: 21, devices: 7 });
});

test('при возврате в категорию выбирается свой тариф', () => {
  const year = { months: 12 };
  const start = firstPick(offers, ownSecond, {}, year);
  const away = categoryPick(offers, 20, ownSecond, start, year);
  assert.deepEqual(away, { tariffId: 3, periodId: 33, devices: 2 });
  assert.deepEqual(categoryPick(offers, 10, ownSecond, away, year), { tariffId: 2, periodId: 23, devices: 7 });
  assert.deepEqual(categoryPick(offers, 10, null, away, year), { tariffId: 1, periodId: 13, devices: 3 });
  assert.deepEqual(categoryPick(offers, 20, ownSecond, start), { tariffId: 3, periodId: 31, devices: 2 });
});

test('нажатие на выбранную категорию не сбрасывает выбранный тариф', () => {
  const chosen = { tariffId: 2, periodId: 21, devices: 6 };
  assert.equal(categoryPick(offers, 10, null, chosen), chosen);
  assert.equal(tariffPick(offers, 2, null, chosen), chosen);
});

test('нынешнее число устройств переходит на другой тариф в его пределах', () => {
  const own = firstPick(offers, ownSecond);
  assert.equal(tariffPick(offers, 1, ownSecond, own).devices, 7);
  assert.equal(tariffPick(offers, 2, ownSecond, tariffPick(offers, 1, ownSecond, own)).devices, 7);
  assert.equal(categoryPick(offers, 20, ownSecond, own).devices, 2);
  assert.equal(tariffPick(offers, 1, { ...ownSecond, extra_devices: 5 }, own).devices, 8);
  assert.equal(tariffPick(offers, 1, { tariff_id: 2, period_days: 180, extra_devices: 2 }, own).devices, 3);
  assert.equal(firstPick(offers, { ...ownSecond, extra_devices: 9 }).devices, 14);
  assert.equal(firstPick([offer(4, 10, 2, null, [period(41, 1)])], { tariff_id: 4, period_days: 30, extra_devices: 3 }).devices, 5);
});

test('ручной лимит устройств виден при продлении своего тарифа', () => {
  const manual = { tariff_id: 1, period_days: 30, extra_devices: 0, device_limit: 10, included: 3 };
  assert.deepEqual(deviceChoice(first, manual), { free: 10, sellable: 5, suggested: 0 });
  assert.equal(firstPick(offers, manual).devices, 10);
  assert.deepEqual(deviceChoice(first, { ...manual, extra_devices: 2 }), { free: 8, sellable: 5, suggested: 2 });
  assert.deepEqual(deviceChoice(first, { ...manual, device_limit: 2, extra_devices: 2 }), { free: 1, sellable: 5, suggested: 1 });
  assert.equal(devicesNow(first, manual), 10);
  assert.equal(tariffPick(offers, 2, manual, firstPick(offers, manual)).devices, 10);
});

test('без продажи доп. устройств они остаются без доплаты', () => {
  const sold = (id, monthly) => ({
    category: { id: 10, name: 'Категория', sort: 1 },
    tariff: { id, name: `Тариф ${id}`, devices: { included: 3, extra: { max: 2, monthly, monthly_stars: null } }, traffic: { limit_bytes: null, reset: 'no_reset' } },
    periods: [period(id * 10, 1)],
  });
  const list = [sold(1, { rub: 9000, usd: 100 }), sold(2, { rub: 9000, usd: null })];
  assert.deepEqual(forSale(list, 'RUB', true), list);
  assert.equal(forSale(list, 'RUB', false)[0].tariff.devices.extra, null);
  assert.equal(forSale(list, 'USD', true)[0].tariff.devices.extra.max, 2);
  assert.equal(forSale(list, 'USD', true)[1].tariff.devices.extra, null);
  const off = forSale(list, 'RUB', false)[0];
  const own = { tariff_id: 1, period_days: 30, extra_devices: 7, included: 3 };
  assert.deepEqual(deviceChoice(off, own), { free: 10, sellable: 0, suggested: 0 });
  assert.equal(firstPick([off], own).devices, 10);
  assert.deepEqual(deviceChoice(list[0], own), { free: 8, sellable: 2, suggested: 2 });
  assert.equal(firstPick([list[0]], own).devices, 10);
});

test('подписка без тарифа и пробный период', () => {
  const view = (kind, tariff, hwid) => ({
    subscription: { tariff_id: tariff ? tariff.id : null, period_days: 30, extra_devices: 1, device_limit: null, kind, mirror: { hwid_limit: hwid } },
    tariff: tariff ? { devices: { included: tariff.included } } : null,
  });
  const imported = ownOf(view('paid', null, 10));
  assert.deepEqual(imported, { tariff_id: null, period_days: 30, period_id: null, extra_devices: 1, device_limit: null, trial: false, included: null, hwid_limit: 10 });
  assert.equal(firstPick(offers, imported).devices, 8);
  assert.equal(devicesNow(first, imported), 10);
  assert.equal(firstPick(offers, ownOf(view('paid', null, null))).devices, 3);
  const trial = ownOf(view('trial', null, 5));
  assert.equal(trial.trial, true);
  assert.equal(firstPick(offers, trial).devices, 3);
  assert.equal(devicesNow(first, trial), null);
  const offSale = ownOf(view('paid', { id: 77, included: 4 }, 9));
  assert.equal(devicesNow(first, offSale), 5);
  assert.equal(firstPick(offers, offSale).devices, 5);
  assert.equal(ownOf(null), null);
});

test('срок сохраняется, если у нового тарифа такой есть', () => {
  assert.equal(tariffPick(offers, 2, null, { tariffId: 1, periodId: 11, devices: 3 }).periodId, 21);
  assert.equal(tariffPick(offers, 2, null, { tariffId: 1, periodId: 12, devices: 3 }).periodId, 22);
  assert.equal(tariffPick(offers, 2, null, { tariffId: 1, periodId: 13, devices: 3 }).periodId, 21);
  assert.equal(tariffPick(offers, 2, null, { tariffId: 1, periodId: 13, devices: 3 }, { months: 6 }).periodId, 23);
  assert.equal(tariffPick(offers, 2, ownSecond, { tariffId: 1, periodId: 13, devices: 3 }).periodId, 23);
  assert.equal(categoryPick(offers, 20, null, { tariffId: 1, periodId: 13, devices: 3 }).periodId, 33);
});

test('ссылка на тариф и срок открывает именно их', () => {
  assert.deepEqual(firstPick(offers, ownSecond, { tariffId: 1, periodId: 13 }), { tariffId: 1, periodId: 13, devices: 7 });
  assert.deepEqual(firstPick(offers, null, { tariffId: 2, periodId: 99 }), { tariffId: 2, periodId: 21, devices: 5 });
  assert.deepEqual(firstPick(offers, null, { tariffId: 2, periodId: 99 }, { months: 6 }), { tariffId: 2, periodId: 23, devices: 5 });
  assert.deepEqual(firstPick(offers, null, { tariffId: 1, periodId: 13 }, { months: 3 }), { tariffId: 1, periodId: 13, devices: 3 });
  assert.deepEqual(firstPick(offers, ownSecond, { tariffId: Number.NaN }), { tariffId: 2, periodId: 23, devices: 7 });
});

test('без своего тарифа в каталоге выбор остаётся прежним', () => {
  const chosen = { tariffId: 2, periodId: 22, devices: 7 };
  assert.deepEqual(targetPick(offers, null, chosen), { tariffId: 2, periodId: 22, devices: 5 });
  assert.deepEqual(targetPick(offers, { tariff_id: 99, period_days: 30, extra_devices: 1 }, chosen), { tariffId: 2, periodId: 22, devices: 5 });
  assert.deepEqual(targetPick(offers, null, null), { tariffId: 1, periodId: 11, devices: 3 });
  assert.deepEqual(targetPick(offers, null, null, { months: 3 }), { tariffId: 1, periodId: 12, devices: 3 });
  assert.deepEqual(targetPick(offers, null, { tariffId: 2, periodId: 99, devices: 5 }, { months: 6 }), { tariffId: 2, periodId: 23, devices: 5 });
  assert.equal(firstPick([], ownSecond), null);
});

test('смену тарифа внутри категории сервер считает продлением', () => {
  assert.equal(renewsCurrent(first, second), true);
  assert.equal(renewsCurrent(second, second), true);
  assert.equal(renewsCurrent(second, other), false);
  assert.equal(renewsCurrent(null, second), null);
});

test('тарифы с одним сроком показываются сразу все, если условия одинаковые', () => {
  const single = (id, category, sort, days) => ({
    category: { id: category, name: `Категория ${category}`, sort },
    tariff: { id, name: `Тариф ${id}`, devices: { included: 7, extra: null } },
    periods: [{ period_id: id * 10, months: Math.max(1, Math.round(days / 30)), days }],
  });
  const week = single(1, 10, 1, 7);
  const month = single(2, 20, 2, 30);
  const year = single(3, 30, 3, 365);
  const terms = () => 'семь устройств';
  assert.deepEqual(flatOffers([year, week, month], terms).map((o) => o.tariff.id), [1, 2, 3]);
  assert.equal(flatOffers([week], terms), null);
  assert.equal(flatOffers([week, first], terms), null);
  assert.equal(flatOffers([week, single(4, 40, 4, 7)], terms), null);
  assert.equal(flatOffers([week, month], (o) => (o.tariff.id === 1 ? 'одно устройство' : 'семь устройств')), null);
});

test('общий список сроков в мини-приложении: выделенный или первый по умолчанию, свой при продлении, устройства сохраняются', () => {
  const term = (id, days, max) => ({
    category: { id: 10, name: 'Сроки', sort: 1 },
    tariff: {
      id,
      name: `Тариф ${id}`,
      devices: { included: 7, extra: max === null ? null : { max, monthly: { rub: 4000 }, monthly_stars: 30 } },
      traffic: { limit_bytes: null, reset: 'no_reset' },
    },
    periods: [{ period_id: id * 10, months: Math.max(1, Math.round(days / 30)), days }],
  });
  const flat = [term(1, 7, 5), term(2, 30, 5), term(3, 90, 5), term(4, 360, 5)];
  assert.deepEqual(flatFirst(flat, null), { tariffId: 1, periodId: 10, devices: 7 });
  assert.deepEqual(flatFirst(flat, null, {}, { months: 3 }), { tariffId: 3, periodId: 30, devices: 7 });
  assert.deepEqual(flatFirst(flat, null, {}, { days: 7 }), { tariffId: 1, periodId: 10, devices: 7 });
  assert.deepEqual(flatFirst(flat, null, {}, { months: 6 }), { tariffId: 1, periodId: 10, devices: 7 });
  assert.deepEqual(flatFirst(flat, { tariff_id: 4, period_days: 360, extra_devices: 2 }), { tariffId: 4, periodId: 40, devices: 9 });
  assert.deepEqual(flatFirst(flat, { tariff_id: 4, period_days: 360, extra_devices: 2 }, {}, { months: 3 }), { tariffId: 4, periodId: 40, devices: 9 });
  assert.deepEqual(flatFirst(flat, { tariff_id: 99, period_days: 30, extra_devices: 2 }), { tariffId: 1, periodId: 10, devices: 7 });
  assert.deepEqual(flatFirst(flat.slice(0, 1), null), { tariffId: 1, periodId: 10, devices: 7 });
  assert.equal(flatFirst([], null), null);
  assert.deepEqual(flatTerm(flat, 4, { tariffId: 2, periodId: 20, devices: 10 }), { tariffId: 4, periodId: 40, devices: 10 });
  assert.deepEqual(flatTerm(flat, 3, { tariffId: 2, periodId: 20, devices: 30 }), { tariffId: 3, periodId: 30, devices: 12 });
  assert.deepEqual(flatTerm(flat, 3, null), { tariffId: 3, periodId: 30, devices: 7 });
  assert.deepEqual(flatTerm(flat, 99, { tariffId: 2, periodId: 20, devices: 8 }), { tariffId: 2, periodId: 20, devices: 8 });
});

test('условия тарифа в мини-приложении: устройства, их цена и трафик', () => {
  const plan = (extra, traffic, discounts) => ({ tariff: { devices: { included: 3, extra }, traffic, device_discounts: discounts } });
  const extra = (max, rub, usd, stars) => ({ max, monthly: { rub, usd }, monthly_stars: stars });
  const open = { limit_bytes: null, reset: 'no_reset' };
  const base = planTerms(plan(extra(5, 4000, 100, 30), open, []), 'RUB');
  assert.equal(planTerms(plan(extra(5, 4000, 200, 30), open, []), 'RUB'), base);
  assert.notEqual(planTerms(plan(extra(5, 4000, 200, 30), open, []), 'USD'), planTerms(plan(extra(5, 4000, 100, 30), open, []), 'USD'));
  assert.notEqual(planTerms(plan(extra(5, 5000, 100, 30), open, []), 'RUB'), base);
  assert.notEqual(planTerms(plan(extra(4, 4000, 100, 30), open, []), 'RUB'), base);
  assert.notEqual(planTerms(plan(extra(5, 4000, 100, 40), open, []), 'RUB'), base);
  assert.notEqual(planTerms(plan(extra(5, 4000, 100, 30), open, [{ from: 2, percent: 10 }]), 'RUB'), base);
  assert.equal(planTerms(plan(null, open, []), 'RUB'), planTerms(plan(extra(0, 9000, 1, 1), { limit_bytes: 0, reset: 'month' }, [{ from: 2, percent: 10 }]), 'RUB'));
  assert.notEqual(planTerms(plan(null, { limit_bytes: 50, reset: 'month' }, []), 'RUB'), planTerms(plan(null, { limit_bytes: 50, reset: 'day' }, []), 'RUB'));
  assert.notEqual(planTerms(plan(null, open, []), 'RUB'), base);
});

test('общий список в кабинете: одна функция условий и ссылка с сайта', () => {
  const term = (id, days, rub) => ({
    category: { id: 10, name: 'Сроки', sort: 1 },
    tariff: {
      id,
      name: `Тариф ${id}`,
      devices: { included: 7, extra: { max: 5, monthly: { rub }, monthly_stars: 30 } },
      traffic: { limit_bytes: null, reset: 'no_reset' },
    },
    periods: [{ period_id: id * 10, months: Math.max(1, Math.round(days / 30)), days }],
  });
  const flat = [term(1, 7, 5000), term(2, 30, 5000), term(3, 90, 5000)];
  assert.deepEqual(flatPlans(flat, 'RUB').map((o) => o.tariff.id), [1, 2, 3]);
  assert.equal(flatPlans([term(1, 7, 5000), term(2, 30, 6000)], 'RUB'), null);
  assert.deepEqual(flatPlans([term(1, 7, 5000), term(2, 30, 6000)], 'USD').map((o) => o.tariff.id), [1, 2]);
  const own = { tariff_id: 2, period_days: 30, extra_devices: 1 };
  assert.deepEqual(flatFirst(flat, own, { tariffId: 3, periodId: 30 }), { tariffId: 3, periodId: 30, devices: 7 });
  assert.deepEqual(flatFirst(flat, { ...own, included: 7 }, { tariffId: 3, periodId: 30 }), { tariffId: 3, periodId: 30, devices: 8 });
  const manual = { tariff_id: 2, period_days: 30, extra_devices: 0, device_limit: 10, included: 7 };
  assert.deepEqual(flatTerm(flat, 2, { tariffId: 3, periodId: 30, devices: 8 }, manual), { tariffId: 2, periodId: 20, devices: 10 });
  assert.deepEqual(flatTerm(flat, 2, null, manual), { tariffId: 2, periodId: 20, devices: 10 });
  assert.deepEqual(flatFirst(flat, own, { tariffId: Number.NaN, periodId: 0 }), { tariffId: 2, periodId: 20, devices: 8 });
  assert.deepEqual(flatFirst(flat, null, { tariffId: 99 }), { tariffId: 1, periodId: 10, devices: 7 });
  assert.deepEqual(flatFirst(flat, null, { tariffId: 3, periodId: 30 }, { days: 7 }), { tariffId: 3, periodId: 30, devices: 7 });
  assert.deepEqual(flatFirst(flat, null, { tariffId: 99 }, { months: 1 }), { tariffId: 2, periodId: 20, devices: 7 });
});

test('выделенный срок оператора выбран заранее, без него первый', () => {
  const quarter = { months: 3 };
  assert.deepEqual(firstPick(offers, null, {}, quarter), { tariffId: 1, periodId: 12, devices: 3 });
  assert.deepEqual(firstPick(offers, null, {}, { months: 6 }), { tariffId: 1, periodId: 11, devices: 3 });
  assert.deepEqual(firstPick(offers, ownSecond, {}, quarter), { tariffId: 2, periodId: 23, devices: 7 });
  assert.deepEqual(firstPick(offers, { tariff_id: 1, period_days: 3, extra_devices: 0, trial: true }, {}, quarter), { tariffId: 1, periodId: 12, devices: 3 });
  assert.deepEqual(categoryPick(offers, 20, null, null, quarter), { tariffId: 3, periodId: 31, devices: 2 });
  assert.deepEqual(categoryPick(offers, 10, null, { tariffId: 3, periodId: 31, devices: 2 }, quarter), { tariffId: 1, periodId: 11, devices: 3 });
  const week = { period_id: 52, months: 0, days: 7 };
  const month = { period_id: 51, months: 1, days: 30 };
  assert.equal(defaultPeriod([month, week], { days: 7 }), week);
  assert.equal(defaultPeriod([month, week], { months: 1 }), month);
  assert.equal(defaultPeriod([month, week], { days: 30 }), month);
  assert.equal(defaultPeriod([month, week], null), month);
  assert.equal(defaultPeriod([], { days: 7 }), undefined);
  const flat = [{ periods: [month] }, { periods: [week] }];
  assert.equal(flatDefault(flat, { days: 7 }), flat[1]);
  assert.equal(flatDefault(flat, { months: 12 }), flat[0]);
  assert.equal(flatDefault([], { days: 7 }), undefined);
});

const noted = (description) => ({ tariff: { description } });

test('без плоского каталога описание тарифа стоит над сеткой, как раньше', () => {
  const one = noted('Про тариф');
  assert.equal(plansNote(null, one), 'Про тариф');
  assert.equal(termNote(null, one), '');
  assert.equal(plansNote(null, noted(null)), '');
});

test('одинаковое у всех сроков описание остаётся над сеткой', () => {
  const flat = [noted('Общее'), noted(' Общее '), noted('Общее\n')];
  for (const item of flat) {
    assert.equal(plansNote(flat, item), 'Общее');
    assert.equal(termNote(flat, item), '');
  }
  const single = [noted('Один срок')];
  assert.equal(plansNote(single, single[0]), 'Один срок');
  assert.equal(termNote(single, single[0]), '');
});

test('разные описания сроков уходят в их карточки', () => {
  const flat = [noted(''), noted('Скидка -5%'), noted(' Скидка -20% '), noted(null)];
  assert.deepEqual(flat.map((item) => plansNote(flat, item)), ['', '', '', '']);
  assert.deepEqual(flat.map((item) => termNote(flat, item)), ['', 'Скидка -5%', 'Скидка -20%', '']);
});

test('без описаний не показывается ничего', () => {
  const flat = [noted(null), noted('  '), noted('')];
  assert.deepEqual(flat.map((item) => plansNote(flat, item)), ['', '', '']);
  assert.deepEqual(flat.map((item) => termNote(flat, item)), ['', '', '']);
});

test('своя цена устройств видна только на тарифе своей подписки', () => {
  const devices = { included: 5, extra: { max: 7, monthly: { rub: 5000 }, monthly_stars: null } };
  const view = { subscription: { tariff_id: 2 }, tariff: { devices }, own_devices: { applies: true } };
  const shown = withOwnDevices(offers, view, true);
  assert.deepEqual(shown.map((o) => o.tariff.devices), [first.tariff.devices, devices, other.tariff.devices]);
  assert.equal(second.tariff.devices.extra.max, 5);
  assert.equal(withOwnDevices(offers, { ...view, own_devices: { applies: false } }, true), offers);
  assert.equal(withOwnDevices(offers, { ...view, own_devices: null }, true), offers);
  assert.equal(withOwnDevices(offers, view, false), offers);
  assert.equal(withOwnDevices(offers, null, true), offers);
});

test('без предложения новым подпискам доп. устройства убираются при новой покупке и после пробной', () => {
  const quiet = { ...first, tariff: { ...first.tariff, devices: { included: 3, extra: { max: 5, offer_new: false } } } };
  const list = [quiet, second];
  const fresh = offeredDevices(list, null, true);
  assert.equal(fresh[0].tariff.devices.extra, null);
  assert.equal(fresh[0].tariff.devices.included, 3);
  assert.equal(fresh[1], second);
  assert.deepEqual(firstPick(fresh, null), { tariffId: 1, periodId: 11, devices: 3 });
  assert.deepEqual(deviceChoice(fresh[0], null), { free: 3, sellable: 0, suggested: 0 });
  const trial = { subscription: { tariff_id: 2, kind: 'trial' }, tariff: null };
  assert.equal(offeredDevices(list, trial, true)[0].tariff.devices.extra, null);
  const paid = { subscription: { tariff_id: 1, kind: 'paid' }, tariff: null };
  assert.equal(offeredDevices(list, paid, true)[0], quiet);
  assert.equal(offeredDevices([first, second], null, true)[0], first);
});

test('при продлении выбран купленный срок, даже если сроков по 30 дней несколько', () => {
  const terms = offer(5, 10, 3, null, [period(51, 1), period(52, 1), period(53, 1), period(54, 3)]);
  const view = (period_id) => ({ subscription: { tariff_id: 5, period_days: 30, autorenew: { period_id }, extra_devices: 0, device_limit: null, kind: 'paid', mirror: { hwid_limit: null } }, tariff: null });
  assert.equal(firstPick([terms], ownOf(view(53))).periodId, 53);
  assert.equal(firstPick([terms], ownOf(view(52))).periodId, 52);
  assert.equal(firstPick([terms], ownOf(view(54))).periodId, 51);
  assert.equal(firstPick([terms], ownOf(view(null))).periodId, 51);
});
