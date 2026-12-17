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

const { answerTargets, askedState, askedSub, asksFirst, buyStep, cameFromAsk, earlierSearch, mayAsk, payingSearch, renewable, renewListPath, renewPath, startOffers, stepKey, waySearch } = await import('./buyAsk.ts');
const { fullCategory, resolveTarget } = await import('./subs.ts');
const { firstPick } = await import('../lib/offers.ts');

const sub = (id, over = {}) => ({
  status: over.status ?? 'active',
  tariff: over.category === undefined ? null : { category_id: over.category },
  subscription: { id, kind: over.kind ?? 'paid', tariff_id: over.tariff ?? null, ended_at: null, mirror: { expire_at: '2027-02-19T00:00:00Z' } },
});
const category = (id, limit = null) => ({ id, name: `Категория ${id}`, sort: id, subscription_limit: limit });
const offer = (id, group) => ({ category: group, tariff: { id, devices: { included: 3, extra: null } }, periods: [{ period_id: id * 10, months: 1, days: 30 }, { period_id: id * 10 + 1, months: 3, days: 90 }] });
const me = (over = {}) => ({ buy_ask: true, multi_subscriptions: true, client: { status: 'active' }, ...over });

const open = [offer(1, category(1)), offer(2, category(1))];
const paid = [sub(5, { category: 1 })];
const two = [sub(5, { category: 1 }), sub(7, { category: 1 })];
const trial = sub(9, { kind: 'trial', status: 'trial' });
const at = (search, list = two, offers = open, who = me(), held = false) => buyStep(who, list, offers, new URLSearchParams(search), held);

test('вопрос показывается, только когда есть из чего выбирать', () => {
  const full = category(1, 1);
  const roomy = category(2, 3);
  const cases = [
    ['подписка есть, новую оформить можно', me(), paid, open, true],
    ['подписок несколько', me(), two, open, true],
    ['подписка закончилась', me(), [sub(5, { status: 'expired', category: 1 })], open, true],
    ['рядом с подпиской есть пробный период', me(), [sub(5, { category: 1 }), trial], open, true],
    ['настройка выключена', me({ buy_ask: false }), paid, open, false],
    ['панель ещё не знает про настройку', me({ buy_ask: undefined }), paid, open, false],
    ['у клиента может быть одна подписка', me({ multi_subscriptions: false }), paid, open, false],
    ['подписок нет', me(), [], open, false],
    ['есть только пробный период', me(), [trial], open, false],
    ['клиент заблокирован', me({ client: { status: 'blocked' } }), paid, open, false],
    ['тарифов на продаже нет', me(), paid, [], false],
    ['в единственной категории достигнут предел', me(), paid, [offer(1, full)], false],
    ['в одной категории предел, в другой место есть', me(), paid, [offer(1, full), offer(3, roomy)], true],
    ['предел больше числа подписок', me(), paid, [offer(1, category(1, 2))], true],
  ];
  for (const [name, who, list, offers, expected] of cases) {
    assert.equal(asksFirst(who, list, offers), expected, name);
    assert.equal(at('', list, offers, who).at, expected ? 'ask' : 'plain', name);
  }
});

test('с самой подписки, с «Оформить новую» и с ожидания оплаты вопроса нет', () => {
  assert.deepEqual(at('?sub=5'), { at: 'plain' });
  assert.deepEqual(at('?sub=new'), { at: 'plain' });
  assert.deepEqual(at('?sub=9', [sub(5), trial]), { at: 'plain' });
  assert.deepEqual(at('?payment=31', two, open, me(), true), { at: 'plain' });
  assert.deepEqual(at('?step=pay', two, open, me(), true), { at: 'plain' });
  assert.deepEqual(at('?sub=77'), { at: 'ask' });
  assert.deepEqual(at('?tariff=2&period=21'), { at: 'ask' });
});

test('«Продлить»: одна подписка сразу, при нескольких клиент выбирает из своих', () => {
  assert.deepEqual(at('?ask=renew', paid), { at: 'plans', answer: 5 });
  assert.deepEqual(at('?ask=renew', [...paid, trial]), { at: 'plans', answer: 5 });
  assert.deepEqual(at('?ask=renew'), { at: 'which' });
  assert.deepEqual(at('?ask=renew&sub=7'), { at: 'plans', answer: 7 });
  assert.deepEqual(at('?ask=renew&sub=77'), { at: 'which' });
  assert.deepEqual(renewable([...two, trial]).map((v) => v.subscription.id), [5, 7]);
});

test('«Продлить» из письма открывает подписку из письма', () => {
  const full = [offer(1, category(1, 1))];
  assert.deepEqual(at('?ask=renew&sub=5'), { at: 'plans', answer: 5 });
  assert.deepEqual(at('?ask=renew&sub=7'), { at: 'plans', answer: 7 });
  assert.deepEqual(at('?ask=renew&sub=5', paid), { at: 'plans', answer: 5 });
  for (const list of [[...paid, trial], [...two, trial]]) {
    assert.deepEqual(at('?ask=renew&sub=9', list), at('?sub=9', list), 'пробный период продлевается как с самой подписки');
    assert.deepEqual(at('?ask=renew&sub=9', list), { at: 'plain' });
  }
  for (const list of [[], [trial]]) {
    assert.deepEqual(at('?ask=renew&sub=9', list), { at: 'plain' });
    assert.deepEqual(at('?ask=renew&sub=77', list), { at: 'plain' });
  }
  assert.deepEqual(at('?ask=renew&sub=5', paid, full), { at: 'plain' });
  assert.deepEqual(at('?ask=renew&sub=5', paid, []), { at: 'plain' });
  assert.deepEqual(at('?ask=renew&sub=5', two, open, me({ client: { status: 'blocked' } })), { at: 'plain' });
});

test('подписки из письма у клиента уже нет: он выбирает из своих', () => {
  for (const sub of ['77', 'нет', '', '0', '-5', '5.5']) {
    assert.deepEqual(at(`?ask=renew&sub=${sub}`), { at: 'which' }, sub);
    assert.deepEqual(at(`?ask=renew&sub=${sub}`, paid), { at: 'plans', answer: 5 }, sub);
  }
});

test('«Оформить новую» сразу открывает тарифы, а без места вопроса уже нет', () => {
  assert.deepEqual(at('?ask=new'), { at: 'plans', answer: 'new' });
  assert.deepEqual(at('?ask=new', paid, [offer(1, category(1, 1))]), { at: 'plain' });
  assert.deepEqual(at('?ask=new', [], open), { at: 'plain' });
});

test('без настройки адрес с шагом ничего не меняет', () => {
  for (const search of ['', '?ask=renew', '?ask=new', '?ask=renew&sub=7', '?sub=5']) {
    assert.deepEqual(at(search, two, open, me({ buy_ask: false })), { at: 'plain' }, search);
  }
});

test('шаг живёт в адресе вместе с тарифом из ссылки', () => {
  assert.equal(waySearch('?tariff=2&period=21', 'renew'), '?tariff=2&period=21&ask=renew');
  assert.equal(waySearch('?tariff=2&period=21&ask=renew', 7), '?tariff=2&period=21&ask=renew&sub=7');
  assert.equal(waySearch('?sub=77&step=pay', 'new'), '?ask=new');
  assert.equal(waySearch('?ask=renew&sub=7&tariff=2', 'ask'), '?tariff=2');
  assert.equal(waySearch('', 'ask'), '');
});

test('«Назад» возвращает на шаг раньше', () => {
  assert.equal(earlierSearch('?ask=renew&sub=7'), '?ask=renew');
  assert.equal(earlierSearch('?ask=renew&sub=7', false), '');
  assert.equal(earlierSearch('?ask=renew'), '');
  assert.equal(earlierSearch('?ask=new'), '');
  assert.equal(earlierSearch('?ask=new&tariff=2&period=21'), '?tariff=2&period=21');
  assert.equal(earlierSearch('?sub=7'), null);
  assert.equal(earlierSearch(''), null);
  assert.equal(cameFromAsk(askedState({ promo: 'SALE' })), true);
  assert.equal(cameFromAsk({ promo: 'SALE' }), false);
  assert.equal(cameFromAsk(null), false);
});

test('промокод с другого экрана доходит до тарифов', () => {
  assert.deepEqual(askedState({ promo: 'SALE' }), { promo: 'SALE', asked: true });
  assert.deepEqual(askedState(null), { asked: true });
});

test('шаг оплаты в мини-приложении помнит ответ, а без ответа адрес прежний', () => {
  assert.equal(payingSearch('', 'pay'), '?step=pay');
  assert.equal(payingSearch('?step=pay', null), '');
  assert.equal(payingSearch('?ask=renew&sub=7', 'pay'), '?ask=renew&sub=7&step=pay');
  assert.equal(payingSearch('?ask=renew&sub=7&step=pay', null), '?ask=renew&sub=7');
  assert.equal(askedSub('?sub=7&step=pay'), 7);
  assert.equal(askedSub('?sub=new'), 'new');
  assert.equal(askedSub('?sub=нет'), null);
  assert.equal(askedSub(''), null);
});

test('«Продлить» на подписке минует вопрос, без настройки адрес прежний', () => {
  const off = me({ buy_ask: false });
  assert.equal(renewPath('/app/plans', me(), two[0]), '/app/plans?sub=5');
  assert.equal(renewPath('/app/plans', me(), null), '/app/plans');
  assert.equal(renewPath('/app/plans', off, two[0]), '/app/plans');
  assert.equal(renewPath('/app/plans', me({ multi_subscriptions: false }), two[0]), '/app/plans');
  assert.equal(renewListPath('/app/plans', me()), '/app/plans?ask=renew');
  assert.equal(renewListPath('/app/plans', off), '/app/plans');
  assert.equal(mayAsk(off), false);
});

test('после ответа оплачивается только выбранное', () => {
  const list = [...two, trial];
  assert.deepEqual(answerTargets(list, null, false, 7), [7]);
  assert.deepEqual(answerTargets(list, null, false, 'new'), ['new']);
  assert.deepEqual(answerTargets(list, null, true, 'new'), ['new']);
  const trials = [...list, sub(10, { kind: 'trial', status: 'trial' })];
  assert.deepEqual(answerTargets(trials, null, true, 'new'), [9, 10]);
  assert.deepEqual(answerTargets(trials, null, true, 7), [7]);
  assert.equal(resolveTarget([7], list, true, 7), 7);
  assert.equal(resolveTarget(['new'], list, true, 'new'), 'new');
});

test('предел подписок в категории по-прежнему ведёт к продлению', () => {
  const full = [two[0]];
  assert.deepEqual(answerTargets(two, full, false, 'new'), [5]);
  assert.deepEqual(answerTargets(two, full, false, 7), [5]);
  assert.deepEqual(answerTargets(two, two, false, 'new'), [5, 7]);
  assert.deepEqual(answerTargets(two, two, false, 7), [7]);
});

test('новая подписка начинается с тарифа, который можно оформить', () => {
  const offers = [offer(1, category(1, 1)), offer(3, category(2))];
  const first = (answer, tariffId = null) => firstPick(startOffers(paid, offers, answer, tariffId), null, { tariffId })?.tariffId;
  assert.equal(first('new'), 3);
  assert.equal(first('new', 1), 1);
  assert.equal(first(5), 1);
  assert.equal(first(null), 1);
  assert.deepEqual(startOffers(paid, [offers[0]], 'new', null), [offers[0]]);
});

test('продление начинается со своей категории и не уходит в заполненную чужой подпиской', () => {
  const crowded = category(1, 1);
  const offers = [offer(1, crowded), offer(3, category(2)), offer(4, category(3))];
  const first = (list, answer, tariffId = null) => {
    const own = list.find((v) => v.subscription.id === answer)?.subscription.tariff_id;
    return firstPick(startOffers(list, offers, answer, tariffId), own ? { tariff_id: own, months: null, devices: 0 } : null, { tariffId })?.tariffId;
  };
  const held = sub(5, { category: 1, tariff: 1 });
  assert.equal(first([held, sub(7)], 7), 3);
  assert.equal(first([held, sub(7, { category: 3, tariff: 44 })], 7), 4);
  assert.equal(first([held, sub(7, { category: 3, tariff: 4 })], 7), 4);
  assert.equal(first([held, sub(7, { category: 8, tariff: 80 })], 7), 3);
  assert.equal(first([held, sub(7)], 5), 1);
  assert.equal(first([held, sub(7)], 7, 1), 1);
});

test('оплата без выбора тарифа всегда за ту подписку, которую назвал клиент', () => {
  const kinds = [{}, { category: 1, tariff: 1 }, { category: 1, tariff: 11 }, { category: 2, tariff: 3 }, { category: 2, tariff: 33 }, { category: 9, tariff: 90 }];
  let asked = 0;
  for (const limits of [[null, null], [1, null], [null, 1], [1, 1], [2, 1], [1, 2]]) {
    const offers = [offer(1, category(1, limits[0])), offer(2, category(1, limits[0])), offer(3, category(2, limits[1]))];
    for (const a of kinds) {
      for (const b of kinds) {
        const list = [sub(5, a), sub(7, b)];
        if (!asksFirst(me(), list, offers)) {
          continue;
        }
        for (const answer of [5, 7, 'new']) {
          asked += 1;
          const tariff = list.find((v) => v.subscription.id === answer)?.subscription.tariff_id;
          const start = firstPick(startOffers(list, offers, answer, null), tariff ? { tariff_id: tariff, months: null, devices: 0 } : null);
          const full = fullCategory(list, true, offers.find((o) => o.tariff.id === start.tariffId).category);
          assert.deepEqual(answerTargets(list, full, false, answer), [answer], JSON.stringify([limits, a, b, answer, start]));
        }
      }
    }
  }
  assert.ok(asked > 300, String(asked));
});

test('у каждого шага свой ключ, чтобы выбор не переехал на другую подписку', () => {
  const keys = [null, { at: 'plain' }, { at: 'ask' }, { at: 'which' }, { at: 'plans', answer: 5 }, { at: 'plans', answer: 7 }, { at: 'plans', answer: 'new' }].map(stepKey);
  assert.equal(new Set(keys).size, keys.length);
  assert.equal(keys[0], '');
});
