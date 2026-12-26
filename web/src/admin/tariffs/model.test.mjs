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

const { appliedText, blankDraft, botDescription, categoryTitle, draftOf, dropPlace, hasBotTexts, hasText, inputOf, moveItem, nextSort, notesOf, otherExample, removalPath, renewalExample, saleBody, saleNote, saleOf, SALES, sortPeriodsByDays, textsOf } = await import('./model.ts');

test('moveItem переставляет элементы и не меняет исходный список', () => {
  const source = ['a', 'b', 'c', 'd'];
  assert.deepEqual(moveItem(source, 2, 1), ['a', 'c', 'b', 'd']);
  assert.deepEqual(moveItem(source, 0, 3), ['b', 'c', 'd', 'a']);
  assert.deepEqual(moveItem(source, 0, -1), source);
  assert.deepEqual(moveItem(source, 3, 4), source);
  assert.deepEqual(source, ['a', 'b', 'c', 'd']);
});

test('dropPlace ставит перетащенное до или после соседа', () => {
  const ids = [11, 22, 33, 44];
  assert.deepEqual(dropPlace(ids, 33, { id: 11, after: false }), [2, 0]);
  assert.deepEqual(dropPlace(ids, 33, { id: 11, after: true }), [2, 1]);
  assert.deepEqual(dropPlace(ids, 11, { id: 33, after: true }), [0, 2]);
  assert.deepEqual(dropPlace(ids, 11, { id: 33, after: false }), [0, 1]);
  assert.deepEqual(dropPlace(ids, 11, { id: 44, after: true }), [0, 3]);
  assert.deepEqual(dropPlace(ids, 44, { id: 33, after: true }), [3, 3]);
  assert.equal(dropPlace(ids, 22, { id: 22, after: true }), null);
  assert.equal(dropPlace(ids, 99, { id: 22, after: false }), null);
  assert.equal(dropPlace(ids, 22, { id: 99, after: false }), null);
});

test('sortPeriodsByDays сортирует сроки по возрастанию, оставляя пустые в конце', () => {
  const mk = (key, days) => ({ key, id: null, days, price: '100', stars: '', other: null, sort: 0, active: true });
  const input = [mk('p1', '30'), mk('p2', ''), mk('p3', '7'), mk('p4', '1'), mk('p5', '0'), mk('p6', '365')];
  const sorted = sortPeriodsByDays(input);
  assert.deepEqual(
    sorted.map((p) => p.key),
    ['p4', 'p3', 'p1', 'p6', 'p2', 'p5'],
  );
});

test('inputOf проставляет sort по текущему порядку сроков после перестановки', () => {
  const draft = blankDraft(1, [{ uuid: '00000000-0000-0000-0000-000000000001', name: 'EU', nodes: 1 }], 'RUB', 3);
  draft.name = 'Стандарт';
  draft.periods = [
    { key: 'a', id: 10, days: '30', price: '199', stars: '', other: null, sort: 0, active: true },
    { key: 'b', id: 11, days: '7', price: '79', stars: '', other: null, sort: 1, active: true },
    { key: 'c', id: null, days: '1', price: '19', stars: '', other: null, sort: 2, active: true },
  ];
  draft.periods = sortPeriodsByDays(draft.periods);
  const { body, error } = inputOf(draft, 'RUB');
  assert.equal(error, null);
  assert.equal(body.sort, 3);
  assert.deepEqual(
    body.periods.map((p) => ({ days: p.days, sort: p.sort })),
    [
      { days: 1, sort: 0 },
      { days: 7, sort: 1 },
      { days: 30, sort: 2 },
    ],
  );
});

test('removalPath называет категорию для тарифов, только когда её выбрали', () => {
  assert.equal(removalPath(7, null), '/api/admin/categories/7');
  assert.equal(removalPath(7, 12), '/api/admin/categories/7?move_to=12');
});

test('hasBotTexts видит описание категории и пояснения на любом языке', () => {
  const menu = (patch) => ({ enabled: true, show_price: false, text: '', text_en: '', ...patch });
  assert.equal(hasBotTexts(undefined), false);
  assert.equal(hasBotTexts(menu({ text: '  ' })), false);
  assert.equal(hasBotTexts(menu({ text: 'Для дома' })), true);
  assert.equal(hasBotTexts(menu({ text_en: 'For home' })), true);
  assert.equal(hasBotTexts(menu({ notes: { 4: { text: '', text_en: ' ' } } })), false);
  assert.equal(hasBotTexts(menu({ notes: { 4: { text: 'Три устройства', text_en: '' } } })), true);
});

test('nextSort ставит тариф в конец своей категории', () => {
  const tariffs = [
    { category_id: 1, sort: 0 },
    { category_id: 2, sort: 9 },
    { category_id: 1, sort: 3 },
  ];
  assert.equal(nextSort(tariffs, 1), 4);
  assert.equal(nextSort(tariffs, 2), 10);
  assert.equal(nextSort(tariffs, 3), 0);
});

test('categoryTitle предупреждает о скрытой категории', () => {
  const category = { id: 1, name: 'Старая', sort: 0, subscription_limit: null };
  assert.equal(categoryTitle({ ...category, visible: true }), 'Старая');
  assert.equal(categoryTitle({ ...category, visible: false }), 'Старая · скрыта от клиентов');
});

test('новый тариф сохраняется с прежними правилами продления', () => {
  const draft = { ...blankDraft(1, [{ uuid: 'a', name: 'EU', nodes: 1 }], 'RUB'), name: 'Стандарт' };
  draft.periods[0].price = '199';
  assert.deepEqual(inputOf(draft, 'RUB').body.renewal, { traffic: 'grow', after_end: 'keep', from_other: false });
});

test('правила продления проходят форму туда и обратно', () => {
  const draft = { ...blankDraft(1, [{ uuid: 'a', name: 'EU', nodes: 1 }], 'RUB'), name: 'Стандарт', gb: '100', renewalTraffic: 'transfer', afterEnd: 'burn', minDays: '10' };
  draft.periods[0].price = '199';
  const { body } = inputOf(draft, 'RUB');
  assert.deepEqual(body.renewal, { traffic: 'transfer', after_end: 'burn', from_other: false, min_days: 10 });
  const opened = draftOf({ ...body, id: 5, periods: body.periods.map((p, id) => ({ ...p, id })) }, { bot: true, cabinet: true, miniapp: true }, 'RUB');
  assert.deepEqual([opened.renewalTraffic, opened.afterEnd, opened.minDays], ['transfer', 'burn', '10']);
  const old = draftOf({ ...body, renewal: undefined, id: 5, periods: [] }, { bot: true, cabinet: true, miniapp: true }, 'RUB');
  assert.deepEqual([old.renewalTraffic, old.afterEnd, old.minDays], ['grow', 'keep', '']);
});

test('предложение доп. устройств новой подписке проходит форму туда и обратно', () => {
  const draft = { ...blankDraft(1, [{ uuid: 'a', name: 'EU', nodes: 1 }], 'RUB'), name: 'Стандарт', extraOn: true, extraPrice: '49' };
  draft.periods[0].price = '199';
  assert.equal(draft.offerNew, true);
  assert.equal(inputOf(draft, 'RUB').body.devices.extra.offer_new, true);
  const { body } = inputOf({ ...draft, offerNew: false }, 'RUB');
  assert.equal(body.devices.extra.offer_new, false);
  const channels = { bot: true, cabinet: true, miniapp: true };
  assert.equal(draftOf({ ...body, id: 5, periods: [] }, channels, 'RUB').offerNew, false);
  const { offer_new: _, ...older } = body.devices.extra;
  assert.equal(draftOf({ ...body, devices: { ...body.devices, extra: older }, id: 5, periods: [] }, channels, 'RUB').offerNew, true);
  assert.equal(draftOf({ ...body, devices: { included: 3, extra: null }, id: 5, periods: [] }, channels, 'RUB').offerNew, true);
});

test('перенос с другого тарифа сохраняется только вместе с переносом остатка', () => {
  const draft = { ...blankDraft(1, [{ uuid: 'a', name: 'EU', nodes: 1 }], 'RUB'), name: 'Стандарт', gb: '90', fromOther: true };
  draft.periods[0].price = '199';
  assert.equal(inputOf(draft, 'RUB').body.renewal.from_other, false);
  const { body } = inputOf({ ...draft, renewalTraffic: 'transfer' }, 'RUB');
  assert.equal(body.renewal.from_other, true);
  const opened = draftOf({ ...body, id: 5, periods: [] }, { bot: true, cabinet: true, miniapp: true }, 'RUB');
  assert.equal(opened.fromOther, true);
  assert.match(otherExample('90'), /осталось 3.ГБ, клиент купил 90. Станет 0 из 93/);
});

test('перерыв между продлениями короче самого короткого срока', () => {
  const draft = { ...blankDraft(1, [{ uuid: 'a', name: 'EU', nodes: 1 }], 'RUB'), name: 'Стандарт' };
  draft.periods[0].price = '199';
  for (const minDays of ['30', '45', '0', '5000']) {
    assert.match(inputOf({ ...draft, minDays }, 'RUB').error, /Продлевать не чаще/);
  }
  assert.equal(inputOf({ ...draft, minDays: '29' }, 'RUB').error, null);
});

test('пример остатка считается от лимита тарифа', () => {
  assert.match(renewalExample('100', 'transfer'), /0 из 160/);
  assert.match(renewalExample('100', 'grow'), /40 из 200/);
  assert.match(renewalExample('', 'transfer'), /0 из 160/);
});

test('подписи кнопок уходят для всех тарифов, даже пустые', () => {
  const notes = notesOf({ 4: { text: ' Надолго ', text_en: '', label: ' 100 ГБ ' }, 9: { text: 'чужой', text_en: '' } }, [{ id: 4 }, { id: 5 }]);
  assert.deepEqual(notes, {
    4: { text: 'Надолго', text_en: '', label: '100 ГБ', label_en: '' },
    5: { text: '', text_en: '', label: '', label_en: '' },
  });
});

test('textsOf дополняет сохранённые тексты пустыми полями', () => {
  const empty = { ru: '', en: '' };
  assert.deepEqual(textsOf(undefined), { bot: empty, site: empty, locations: empty });
  assert.deepEqual(textsOf({ site: { en: 'For the site' } }), { bot: empty, site: { ru: '', en: 'For the site' }, locations: empty });
});

test('hasText учитывает перевод, только когда включён второй язык', () => {
  assert.equal(hasText({ ru: ' ', en: '' }, true), false);
  assert.equal(hasText({ ru: 'Хельсинки', en: '' }, false), true);
  assert.equal(hasText({ ru: '', en: 'Helsinki' }, false), false);
  assert.equal(hasText({ ru: '', en: 'Helsinki' }, true), true);
});

test('botDescription берёт текст бота, а без него общее описание', () => {
  const tariff = { description: 'Общее' };
  assert.equal(botDescription(tariff, undefined, 'ru'), 'Общее');
  assert.equal(botDescription(tariff, { site: { ru: 'Сайт' } }, 'ru'), 'Общее');
  assert.equal(botDescription(tariff, { bot: { ru: 'Бот', en: 'Bot' } }, 'ru'), 'Бот');
  assert.equal(botDescription(tariff, { bot: { ru: 'Бот', en: 'Bot' } }, 'en'), 'Bot');
  assert.equal(botDescription(tariff, { bot: { ru: 'Бот' } }, 'en'), 'Бот');
  assert.equal(botDescription({ description: null }, { bot: { en: 'Bot' } }, 'ru'), '');
});

test('у срока свой трафик: пустое поле — общий лимит, одинаковые сроки различаются трафиком', () => {
  const GIB = 1024 ** 3;
  const base = { ...blankDraft(1, [{ uuid: 'a', name: 'EU', nodes: 1 }], 'RUB'), name: 'Стандарт', gb: '100', reset: 'month' };
  const term = (key, gb, id = null) => ({ ...base.periods[0], key, id, days: '30', price: '199', gb });
  const ok = inputOf({ ...base, periods: [term('a', '50', 7), term('b', '')] }, 'RUB');
  assert.equal(ok.error, null);
  assert.deepEqual(
    ok.body.periods.map((p) => [p.id, p.traffic_limit_bytes]),
    [
      [7, 50 * GIB],
      [undefined, undefined],
    ],
  );
  assert.match(inputOf({ ...base, periods: [term('a', '100'), term('b', '')] }, 'RUB').error, /Два срока по 30 дн. с одинаковым трафиком/);
  assert.match(inputOf({ ...base, periods: [term('a', ''), term('b', '')] }, 'RUB').error, /Срок 30 дн. указан дважды/);
  assert.match(inputOf({ ...base, periods: [term('a', '0')] }, 'RUB').error, /Трафик срока 30 дн./);
  const opened = draftOf({ ...ok.body, id: 5, periods: [{ ...ok.body.periods[0], id: 7, traffic_limit_bytes: 50 * GIB + 1 }] }, { bot: true, cabinet: true, miniapp: true }, 'RUB');
  assert.equal(opened.periods[0].gb, '50');
  assert.equal(inputOf(opened, 'RUB').body.periods[0].traffic_limit_bytes, 50 * GIB + 1);
  const plain = inputOf({ ...base, periods: [term('a', '')] }, 'RUB');
  assert.equal('traffic_limit_bytes' in plain.body.periods[0], false);
  assert.equal('id' in plain.body.periods[0], false);
});

test('три состояния продажи читаются и отправляются', () => {
  assert.equal(saleOf({ on_sale: true, renewal: {} }), 'sale');
  assert.equal(saleOf({ on_sale: false, renewal: { when_hidden: true } }), 'renew');
  assert.equal(saleOf({ on_sale: false, renewal: {} }), 'off');
  assert.equal(saleOf({ on_sale: false }), 'off');
  assert.deepEqual(SALES.map(({ value }) => saleBody(value)), [
    { on_sale: true, when_hidden: false },
    { on_sale: false, when_hidden: true },
    { on_sale: false, when_hidden: false },
  ]);
  assert.equal(saleNote('sale'), null);
  assert.match(saleNote('renew'), /нынешние продлевают сами/);
  assert.match(saleNote('off'), /автопродление работает/);
});

test('после сохранения видно, сколько подписок изменилось и у скольких остался свой объём', () => {
  const nbsp = '\u00a0';
  const applied = { users: 12, failed: 0, squads: false, traffic: true, devices: false, own_traffic: 0 };
  assert.equal(appliedText(null), 'Сохранено.');
  assert.equal(appliedText({ ...applied, traffic: false }), 'Сохранено.');
  assert.equal(appliedText(applied), `Сохранено. Изменения для текущих подписчиков отправлены в Remnawave: 12${nbsp}подписок`);
  assert.equal(appliedText({ ...applied, own_traffic: undefined }), appliedText(applied));
  assert.equal(appliedText({ ...applied, users: 0 }), 'Сохранено. Текущих подписчиков на тарифе нет');
  assert.equal(
    appliedText({ ...applied, users: 1, own_traffic: 3 }),
    `Сохранено. Изменения для текущих подписчиков отправлены в Remnawave: 1${nbsp}подписка. Свой объём трафика не изменился: 3${nbsp}подписки`,
  );
  assert.equal(appliedText({ ...applied, users: 0, own_traffic: 1 }), `Сохранено. Свой объём трафика не изменился: 1${nbsp}подписка`);
  assert.equal(
    appliedText({ ...applied, failed: 2, own_traffic: 5 }),
    `Сохранено, но у 2 из 12 подписок Remnawave не принял изменения. Повторите сохранение позже. Свой объём трафика не изменился: 5${nbsp}подписок`,
  );
});

test('повторное сохранение говорит, скольким дослано и сколько ещё ждут', () => {
  const nbsp = '\u00a0';
  const same = { users: 0, failed: 0, squads: false, traffic: false, devices: false, external: false, own_traffic: 0 };
  assert.equal(appliedText(same), 'Сохранено.');
  assert.equal(appliedText({ ...same, users: 3, resent: 3 }), `Сохранено. Дослано то, что не дошло раньше: 3${nbsp}подписки`);
  assert.equal(
    appliedText({ ...same, users: 5, failed: 2, resent: 3 }),
    `Сохранено, но у 2 из 5 подписок Remnawave не принял изменения. Повторите сохранение позже. Дослано то, что не дошло раньше: 3${nbsp}подписки`,
  );
  assert.equal(
    appliedText({ ...same, users: 5, failed: 5 }),
    'Сохранено, но у 5 из 5 подписок Remnawave не принял изменения. Повторите сохранение позже',
  );
  assert.equal(
    appliedText({ ...same, devices: true, users: 12, resent: 1 }),
    `Сохранено. Изменения для текущих подписчиков отправлены в Remnawave: 12${nbsp}подписок. Дослано то, что не дошло раньше: 1${nbsp}подписка`,
  );
  assert.equal(
    appliedText({ ...same, traffic: true, users: 12, failed: 4, resent: 2, own_traffic: 5 }),
    `Сохранено, но у 4 из 12 подписок Remnawave не принял изменения. Повторите сохранение позже. Дослано то, что не дошло раньше: 2${nbsp}подписки. Свой объём трафика не изменился: 5${nbsp}подписок`,
  );
});
