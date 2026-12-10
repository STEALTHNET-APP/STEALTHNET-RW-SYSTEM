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

const { chartOf } = await import('./shareLanes.ts');
const { barTip, drawn, legendOf, lengthText, momentAt, momentTip, nearest, placed, spanText, timeAt, whenText } = await import('./shareTip.ts');

const local = (hour, minute = 0, day = 10) => new Date(2026, 11, day, hour, minute).getTime();
const iso = (at) => new Date(at).toISOString();
const span = (from, to) => ({ from, to });
const plain = (text) => text.replaceAll(' ', ' ');
const WHOLE = span(local(18, 0, 9), local(18));

const bar = (from, to, counted = true) => ({ from: iso(from), to: iso(to), counted });
const lane = (name, bars, change = {}) => ({ name, country: 'RU', kind: 'home', mark: 'counted', counted: true, ips: ['192.0.2.1'], bars, ...change });
const mobile = (name, bars) => lane(name, bars, { kind: 'mobile', mark: 'mobile' });
const hot = (from, to, kind = 'networks') => ({ from: iso(from), to: iso(to), kind });
const evidence = (change = {}) => ({ from: iso(WHOLE.from), to: iso(WHOLE.to), lanes: [], more_lanes: 0, hot: [], addresses: [], more_addresses: 0, ...change });
const day = (found) => chartOf(found, false);
const tips = (found, index = 0) => {
  const strip = day(found).strips[index];
  return strip.pieces.map((piece) => barTip(strip, piece, found)).map((tip) => [tip.look, plain(tip.when), plain(tip.text)]);
};

const BUSY = evidence({
  hot: [hot(local(15, 52), local(16, 50))],
  lanes: [
    lane('Первая', [bar(local(15, 23), local(17, 10))], { ips: ['192.0.2.1', '192.0.2.2', '192.0.2.3', '192.0.2.4'] }),
    lane('Вторая', [bar(local(16, 5), local(16, 50))], { country: 'KZ' }),
    lane('Третья', [bar(local(15, 52), local(16, 30))]),
    mobile('Четвёртая', [bar(local(16), local(16, 40), false)]),
    lane('Пятая', [bar(local(16), local(16, 40), false)], { kind: 'hosting', mark: 'hosting' }),
    lane('Шестая', [bar(local(16), local(16, 40), false)], { mark: 'shared' }),
  ],
});

test('время пишется коротко, а дата появляется, только когда день другой', () => {
  const text = (from, to) => plain(spanText(span(from, to), WHOLE));
  assert.equal(text(local(16, 5), local(16, 50)), '16:05–16:50');
  assert.equal(text(local(16, 5), local(16, 5)), '16:05');
  assert.equal(text(local(16, 5), WHOLE.to), 'с 16:05');
  assert.equal(text(local(21, 0, 9), local(23, 30, 9)), '9 декабря, 21:00–23:30');
  assert.equal(text(local(23, 0, 9), local(1)), '9 декабря, 23:00 – 10 декабря, 01:00');
  assert.equal(text(local(21, 0, 9), WHOLE.to), 'с 9 декабря, 21:00');
});

test('у полосы, обрезанной краем шкалы, начало не называется', () => {
  assert.equal(plain(spanText(span(WHOLE.from, local(3)), WHOLE)), 'до 03:00');
  assert.equal(spanText(WHOLE, WHOLE), '');
  assert.equal(plain(whenText(span(WHOLE.from, local(3)), WHOLE)), 'До 03:00, подключение началось раньше');
  assert.equal(whenText(WHOLE, WHOLE), 'Больше суток, до сих пор');
});

test('длительность сходится с часами на шкале', () => {
  const length = (from, to) => plain(lengthText(span(from, to)));
  assert.equal(length(local(16, 5) + 59_000, local(16, 50)), '45 минут');
  assert.equal(length(local(15), local(16)), '1 час');
  assert.equal(length(local(15, 23), local(16, 52)), '1 час 29 минут');
  assert.equal(length(local(15, 0, 8), local(18)), '2 дня 3 часа');
  assert.equal(length(local(16, 5), local(16, 5) + 20_000), '');
  assert.equal(plain(whenText(span(local(16, 5), local(16, 5)), WHOLE)), '16:05, замечена один раз');
  assert.equal(plain(whenText(span(local(17, 15), WHOLE.to), WHOLE)), 'С 17:15 до сих пор, 45 минут');
});

test('подсказка на полосе говорит, что это за сеть и что значит её вид', () => {
  const strip = day(BUSY).strips[0];
  const tip = barTip(strip, strip.pieces[1], BUSY);
  assert.deepEqual([tip.title, plain(tip.sub)], ['Первая', 'Россия, 4 адреса']);
  assert.deepEqual(tips(BUSY, 0), [
    ['calm', '15:23–17:10, 1 час 47 минут', '15:23–15:52 без нарушения'],
    ['hot', '15:23–17:10, 1 час 47 минут', 'Нарушение 15:52–16:50: сетей больше, чем устройств в тарифе'],
    ['calm', '15:23–17:10, 1 час 47 минут', '16:50–17:10 без нарушения'],
  ]);
  assert.deepEqual(tips(BUSY, 1), [['hot', '16:05–16:50, 45 минут', 'Нарушение 15:52–16:50: сетей больше, чем устройств в тарифе']]);
  assert.deepEqual(tips(evidence({ lanes: [lane('Одна', [bar(local(15), local(16))])] })), [['calm', '15:00–16:00, 1 час', 'Без нарушения']]);
});

test('у сети не в счёт сказано, почему', () => {
  assert.deepEqual(
    [3, 4, 5].map((index) => tips(BUSY, index)[0][2]),
    ['Не в счёт: мобильный интернет, это может быть тот же телефон', 'Не в счёт: хостинг или другой VPN', 'Не в счёт: общий адрес, с него выходят и другие клиенты'],
  );
  const cdn = evidence({ lanes: [lane('Служебная', [bar(local(16), local(17), false)], { mark: 'cdn' })] });
  assert.deepEqual(tips(cdn), [['weak', '16:00–17:00, 1 час', 'Не в счёт: служебный адрес']]);
  const both = evidence({ lanes: [mobile('Смешанная', [bar(local(15), local(16)), bar(local(16, 30), local(17), false)])] });
  assert.deepEqual(
    tips(both).map(([look]) => look),
    ['calm', 'weak'],
  );
});

test('нарушение по странам не выдаётся за лишние сети', () => {
  const one = (...list) => tips(evidence({ hot: list, lanes: [lane('Одна', [bar(local(16), local(17))])] }))[0][2];
  const lands = hot(local(16), local(17), 'countries');
  assert.equal(one(lands), 'Нарушение 16:00–17:00: подключения сразу из разных стран');
  assert.equal(one(lands, hot(local(16), local(17))), 'Нарушение 16:00–17:00: сетей больше, чем устройств в тарифе, и страны разные');
  assert.equal(one(hot(local(16), local(17), 'unheard')), 'Нарушение 16:00–17:00');
});

test('нарушение, которое идёт сейчас, без времени конца', () => {
  const found = evidence({ hot: [hot(local(17), WHOLE.to)], lanes: [lane('Одна', [bar(local(17), WHOLE.to)])] });
  assert.deepEqual(tips(found), [['hot', 'С 17:00 до сих пор, 1 час', 'Нарушение с 17:00: сетей больше, чем устройств в тарифе']]);
});

const moment = (found, at, limit = 1) => momentTip(momentAt(day(found), at), found, limit);

test('на фоне видно, какие сети подключены в этот момент', () => {
  const tip = moment(BUSY, local(16, 20));
  assert.equal(tip.title, 'Подключены в 16:20');
  assert.deepEqual(
    tip.lanes.map(({ name, sub }) => [name, sub]),
    [
      ['Первая', 'Россия'],
      ['Вторая', 'Казахстан'],
      ['Третья', 'Россия'],
    ],
  );
  assert.equal(tip.weak, 'Не в счёт: Четвёртая, мобильная; Пятая; Шестая');
  assert.equal(tip.text, 'Нарушение 15:52–16:50: сетей больше, чем устройств в тарифе');
  assert.deepEqual(tip.notes, []);
  assert.deepEqual([moment(BUSY, local(17)).text, moment(BUSY, local(17)).lanes.length], ['', 1]);
  assert.equal(plain(moment(BUSY, local(20, 0, 9)).title), '9 декабря в 20:00 подключений не видно');
});

test('у каждого нарушения своё время и своя причина', () => {
  const extra = 'сетей больше, чем устройств в тарифе';
  const abroad = 'подключения сразу из разных стран';
  const found = evidence({
    hot: [hot(local(9), local(10)), hot(local(14), local(15, 30), 'countries'), hot(local(15), local(17))],
    lanes: [lane('Одна', [bar(local(9), local(10)), bar(local(14), local(14, 30)), bar(local(15, 40), local(17))])],
  });
  assert.deepEqual(
    tips(found).map(([, , text]) => text),
    [`Нарушение 09:00–10:00: ${extra}`, `Нарушение 14:00–17:00: ${abroad}`, `Нарушение 14:00–17:00: ${extra}`],
  );
  assert.deepEqual(
    [local(9, 30), local(14, 40), local(15, 10), local(16)].map((at) => moment(found, at).text),
    [`Нарушение 09:00–10:00: ${extra}`, `Нарушение 14:00–17:00: ${abroad}`, `Нарушение 14:00–17:00: ${extra}, и страны разные`, `Нарушение 14:00–17:00: ${extra}`],
  );
});

test('если подключены только сети не в счёт, это видно', () => {
  const tip = moment(evidence({ lanes: [mobile('Одна', [bar(local(16), local(17), false)])] }), local(16, 30));
  assert.deepEqual([tip.title, tip.lanes, tip.weak], ['Подключены в 16:30', [], 'Не в счёт: Одна, мобильная']);
  const both = moment(evidence({ lanes: [mobile('Одна', [bar(local(15), local(16)), bar(local(16), local(17), false)])] }), local(16));
  assert.deepEqual([both.lanes.length, both.weak], [1, '']);
});

test('минута без превышения внутри нарушения объясняется', () => {
  const found = (change = {}) =>
    evidence({
      hot: [hot(local(15), local(16))],
      lanes: [lane('Первая', [bar(local(15), local(16))]), lane('Вторая', [bar(local(15), local(15, 20)), bar(local(15, 40), local(16))])],
      ...change,
    });
  const pause = 'Перерывы короче получаса нарушение не прерывают';
  const notes = (at, limit, change) => moment(found(change), at, limit).notes;
  assert.deepEqual(notes(local(15, 30), 1), [pause]);
  assert.deepEqual(notes(local(15, 10), 1), []);
  assert.deepEqual(notes(local(15, 10), 2), [pause]);
  assert.deepEqual(notes(local(17), 1), []);
  assert.deepEqual(notes(local(15, 10), 1, { more_lanes: 2 }), ['Показаны не все сети']);
  assert.deepEqual(notes(local(15, 30), 1, { more_lanes: 2 }), [pause, 'Показаны не все сети']);
  const lands = { hot: [hot(local(15), local(16), 'countries')] };
  assert.deepEqual(notes(local(15, 10), 5, lands), [pause]);
  assert.deepEqual(notes(local(15, 10), 1, lands), [pause]);
  const abroad = [lane('Первая', [bar(local(15), local(16))]), lane('Вторая', [bar(local(15), local(16))], { country: 'KZ' })];
  assert.deepEqual(notes(local(15, 10), 5, { ...lands, lanes: abroad }), []);
  assert.deepEqual(notes(local(15, 10), 5, { lanes: abroad }), [pause]);
});

test('две квартиры одного оператора в подсказке различимы', () => {
  const found = evidence({ lanes: [lane('Одна', [bar(local(16), local(17))]), lane('Одна', [bar(local(16), local(17))], { ips: ['198.51.100.9'] })] });
  assert.deepEqual(
    moment(found, local(16, 30)).lanes.map(({ sub }) => plain(sub)),
    ['Россия, 192.0.2.1', 'Россия, 198.51.100.9'],
  );
});

test('короткая полоса нарисована шире, чем длилась, но время называется верное', () => {
  const found = evidence({ lanes: [lane('Одна', [bar(local(16), local(16))]), lane('Другая', [bar(WHOLE.to, WHOLE.to)])] });
  const at = (time) => momentAt(day(found), time, 10 * 60_000);
  assert.deepEqual([at(local(16, 8)).at, at(local(16, 8)).lanes.length], [local(16), 1]);
  assert.deepEqual([at(local(16, 12)).at, at(local(16, 12)).lanes.length], [local(16, 12), 0]);
  assert.deepEqual([at(local(17, 55)).at, at(local(17, 55)).lanes.length], [WHOLE.to, 1]);
  const long = evidence({ lanes: [lane('Длинная', [bar(local(15), local(16))])] });
  assert.deepEqual(momentAt(day(long), local(16, 5), 10 * 60_000).lanes, []);
  const pair = evidence({ lanes: [lane('Раз', [bar(local(16), local(16))]), lane('Два', [bar(local(16, 3), local(16, 3))])] });
  assert.deepEqual(
    momentAt(day(pair), local(16, 8), 10 * 60_000).lanes.map(({ name }) => name),
    ['Два'],
  );
});

test('легенда называет только то, что есть на шкале', () => {
  const legend = (found, phone = false) => legendOf(day(found), found, phone).map(({ look, text }) => [look, text]);
  assert.deepEqual(legend(BUSY), [
    ['hot', 'нарушение: сетей больше, чем устройств'],
    ['back', 'всё время нарушения'],
    ['calm', 'без нарушения'],
    ['weak', 'не в счёт'],
  ]);
  assert.deepEqual(
    legend(BUSY, true).map(([look]) => look),
    ['hot', 'calm', 'weak'],
  );
  const lands = evidence({ hot: [hot(local(16), local(17), 'countries')], lanes: [lane('Одна', [bar(local(16), local(17))])] });
  assert.deepEqual(legend(lands)[0], ['hot', 'нарушение: разные страны в одно время']);
  const both = { ...lands, hot: [...lands.hot, hot(local(16), local(17))] };
  assert.equal(legend(both)[0][1], 'нарушение: сетей больше, чем устройств, или разные страны в одно время');
  const apart = evidence({ hot: [hot(local(9), local(10)), ...lands.hot], lanes: [lane('Одна', [bar(local(9), local(17))])] });
  assert.equal(legend(apart)[0][1], 'нарушение: сетей больше, чем устройств, или разные страны в одно время');
  assert.equal(legendOf(chartOf(apart, true), apart, false)[0].text, 'нарушение: разные страны в одно время');
  const alone = evidence({ hot: [hot(local(16), local(17))], lanes: [mobile('Одна', [bar(local(16), local(17), false)])] });
  assert.deepEqual(legend(alone), [
    ['back', 'нарушение: сетей больше, чем устройств'],
    ['weak', 'не в счёт'],
  ]);
  assert.deepEqual(legend(evidence()), []);
});

test('под курсором находится ближняя полоса, а край не мешает попасть в узкую', () => {
  const range = span(0, 1000);
  const piece = (from, to, look = 'calm') => ({ from, to, look, bar: span(from, to) });
  const list = [piece(100, 400), piece(400, 600, 'hot'), piece(900, 900), piece(1000, 1000)];
  const at = (x, reach = 5) => {
    const found = nearest(list, range, 500, x, reach);
    return found && [list.indexOf(found.piece), found.at, found.x];
  };
  assert.deepEqual(at(60), [0, 120, 60]);
  assert.deepEqual(at(200), [1, 400, 200]);
  assert.deepEqual(at(304), [1, 600, 300]);
  assert.equal(at(320), null);
  assert.deepEqual(at(452), [2, 900, 452]);
  assert.deepEqual(at(499), [3, 1000, 499]);
  assert.deepEqual(at(0, Infinity), [0, 100, 50]);
  assert.equal(at(200, -1), null);
  const edge = [piece(0, 400, 'hot'), piece(400, 800)];
  assert.equal(nearest(edge, range, 500, 200, 5).piece, edge[0]);
  assert.deepEqual(drawn(span(1000, 1000), range, 500), { left: 496, right: 500 });
  assert.deepEqual([timeAt(-20, range, 500), timeAt(250, range, 500), timeAt(900, range, 500)], [0, 500, 1000]);
});

test('подсказка не выходит за карточку и не закрывает полосу', () => {
  const room = { left: 0, top: 0, right: 600, bottom: 400 };
  const size = { width: 200, height: 100 };
  const put = (x, top, bottom, moment = false, area = room) => placed({ x, top, bottom }, size, area, moment, false);
  assert.deepEqual(put(300, 200, 216), { left: 200, top: 88 });
  assert.deepEqual(put(10, 200, 216), { left: 0, top: 88 });
  assert.deepEqual(put(590, 200, 216), { left: 400, top: 88 });
  assert.deepEqual(put(300, 60, 76), { left: 200, top: 88 });
  assert.deepEqual(put(300, 200, 200, true), { left: 312, top: 150 });
  assert.deepEqual(put(500, 390, 390, true), { left: 288, top: 300 });
  assert.deepEqual(put(150, 200, 216, true, { ...room, right: 300 }), { left: 50, top: 88 });
  assert.deepEqual(placed({ x: 110, top: 200, bottom: 216 }, size, room, true, true), { left: 10, top: 88 });
});

test('если места нет ни сверху, ни снизу, полоса остаётся видна, а фон можно закрыть', () => {
  const put = (top, bottom, moment) => placed({ x: 100, top, bottom }, { width: 200, height: 100 }, { left: 0, top: 0, right: 300, bottom: 150 }, moment, true).top;
  assert.deepEqual([put(80, 96, false), put(40, 56, false)], [-32, 68]);
  assert.deepEqual([put(80, 96, true), put(40, 56, true)], [0, 50]);
});
