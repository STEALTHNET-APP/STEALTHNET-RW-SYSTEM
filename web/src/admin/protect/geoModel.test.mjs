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

const { bridgeLikely, frameOf, headText, hostedText, lostText, operatorNote, operatorsIn, periods, placeName, plan, settled, shareText } = await import('./geoModel.ts');
const { LAND, PLACES, WORLD } = await import('./geoLand.ts');

const NOW = Date.UTC(2026, 11, 10, 12);
const DAY = 86_400_000;
const ago = (days) => new Date(NOW - days * DAY).toISOString();
const plain = (text) => text.replaceAll(' ', ' ');
const found = (change = {}) => ({
  clients: 3186,
  hosted: 142,
  lost: 0,
  countries: [
    { code: 'RU', clients: 2701 },
    { code: 'DE', clients: 164 },
  ],
  operators: [],
  hosts: [],
  since: ago(40),
  keep_days: 14,
  ready: true,
  problem: null,
  ...change,
});

test('периоды не длиннее срока хранения адресов', () => {
  const labels = (keep) => periods(keep).map((choice) => plain(choice.label));
  assert.deepEqual(labels(14), ['Сутки', 'Неделя', '14 дней']);
  assert.deepEqual(labels(21), ['Сутки', 'Неделя', '21 день']);
  assert.deepEqual(labels(7), ['Сутки', '7 дней']);
  assert.deepEqual(labels(2), ['Сутки', '2 дня']);
  assert.deepEqual(labels(1), ['Сутки']);
  assert.equal(settled('week', 14), 'week');
  assert.equal(settled('week', 7), 'all');
  assert.equal(settled('week', 1), 'day');
  assert.equal(settled('all', 1), 'day');
});

test('заголовок говорит, сколько клиентов и за какое время', () => {
  const head = (change, period) => plain(headText(found(change), period, NOW));
  assert.equal(head({}, 'week'), 'За неделю подключались 3 186 клиентов из 2 стран');
  assert.equal(head({ clients: 21, countries: [{ code: 'RU', clients: 21 }] }, 'day'), 'За сутки подключался 21 клиент из 1 страны');
  assert.equal(head({ clients: 2, countries: [] }, 'all'), 'За 14 дней подключались 2 клиента');
  assert.equal(head({ clients: 0, countries: [] }, 'day'), 'За сутки никто не подключался');
  assert.equal(head({ clients: 0, countries: [], since: null }, 'week'), 'Пока пусто: адреса появятся после первой проверки');
});

test('если сбор начался недавно, срок считается от его начала', () => {
  const head = (since, period) => plain(headText(found({ since: ago(since) }), period, NOW));
  assert.match(head(3, 'week'), /^С \d+ декабря.* подключались /);
  assert.match(head(3, 'all'), /^С \d+ декабря.* подключались /);
  assert.match(head(3, 'day'), /^За сутки /);
  assert.match(head(10, 'week'), /^За неделю /);
  assert.match(head(10, 'all'), /^С \d+ .* подключались /);
  assert.match(plain(headText(found({ since: ago(3), keep_days: 2 }), 'week', NOW)), /^За 2 дня /);
});

test('доля меньше процента не превращается в ноль', () => {
  const text = (clients, of) => plain(shareText(clients, of));
  assert.equal(text(2701, 3186), '85 %');
  assert.equal(text(1, 3186), '<1 %');
  assert.equal(text(0, 3186), '0 %');
  assert.equal(text(5, 0), '0 %');
  assert.equal(text(7, 7), '100 %');
});

test('подписи склоняются по числу клиентов', () => {
  assert.equal(plain(lostText(1)), 'У 1 клиента страна не определилась');
  assert.equal(plain(lostText(12)), 'У 12 клиентов страна не определилась');
  assert.equal(plain(hostedText(142)), '142 клиента. Откуда такие подключения на самом деле, не видно');
  assert.equal(placeName('RU'), 'Россия');
  assert.equal(placeName('US'), 'США');
  assert.equal(placeName('ZA'), 'ЮАР');
  assert.equal(placeName('?'), '?');
});

test('страна у оператора названа, если она не главная', () => {
  const operator = (change) => ({ name: 'Связь', country: 'RU', kind: 'home', clients: 1, ...change });
  assert.equal(operatorNote(operator({}), 'RU'), 'домашний');
  assert.equal(operatorNote(operator({ kind: 'mobile', country: 'DE' }), 'RU'), 'мобильный, Германия');
  assert.equal(operatorNote(operator({ kind: 'unknown', country: 'DE' }), 'RU'), 'Германия');
  assert.equal(operatorNote(operator({ kind: 'unknown', country: null }), 'RU'), '');
  const all = found({ operators: [operator({}), operator({ country: 'DE' }), operator({ country: null })] });
  assert.equal(operatorsIn(all, null).length, 3);
  assert.deepEqual(operatorsIn(all, 'DE').map((one) => one.country), ['DE']);
});

test('про свой мост подсказываем, когда через хостинги идёт заметная часть клиентов', () => {
  assert.equal(bridgeLikely(found({})), false);
  assert.equal(bridgeLikely(found({ hosted: 900 })), true);
  assert.equal(bridgeLikely(found({ clients: 5, hosted: 5 })), false);
});

test('точки всех стран лежат на карте', () => {
  for (const [code, [x, y]] of Object.entries(PLACES)) {
    assert.ok(x >= 0 && x <= WORLD.width && y >= 0 && y <= WORLD.height, code);
  }
  assert.ok(Object.keys(PLACES).length > 240);
  assert.match(LAND, /^M\d/);
});

test('кадр вмещает все точки и не выходит за карту', () => {
  const inside = (codes) => {
    const spots = codes.map((code) => ({ x: PLACES[code][0], y: PLACES[code][1] }));
    const frame = frameOf(spots);
    assert.ok(frame.x >= 0 && frame.y >= 0, codes.join());
    assert.ok(frame.x + frame.width <= WORLD.width + 0.01 && frame.y + frame.height <= WORLD.height + 0.01, codes.join());
    for (const spot of spots) {
      assert.ok(spot.x >= frame.x && spot.x <= frame.x + frame.width && spot.y >= frame.y && spot.y <= frame.y + frame.height, codes.join());
    }
    return frame;
  };
  assert.equal(inside(['RU']).width, 900);
  assert.equal(inside(['RU', 'DE', 'KZ']).width, 900);
  assert.ok(inside(['RU', 'US', 'TH']).width > 1200);
  assert.ok(inside(['US', 'NZ', 'RU']).width > 1600);
  inside(['FJ', 'TO']);
  inside(['SJ', 'FK']);
  inside(['AR']);
  assert.deepEqual(frameOf([]), { x: 0, y: 0, ...WORLD });
});

test('площадь кружка растёт с числом клиентов, страна без места на карте не рисуется', () => {
  const { dots, unit } = plan(
    [
      { code: 'RU', clients: 2701 },
      { code: 'DE', clients: 164 },
      { code: 'ID', clients: 1 },
      { code: 'EU', clients: 40 },
    ],
    890,
  );
  assert.deepEqual(dots.map((dot) => dot.code), ['RU', 'DE', 'ID']);
  const [ru, de, id] = dots.map((dot) => dot.r / unit);
  assert.ok(Math.abs(ru - 38) < 0.01);
  assert.ok(de > 10 && de < 13);
  assert.ok(id > 2.8 && id < 4);
  const few = plan([{ code: 'RU', clients: 2 }], 890);
  assert.ok(few.dots[0].r / few.unit < 8);
  assert.deepEqual(plan([], 890).dots, []);
});

test('подписи на карте не налезают друг на друга и на чужие кружки', () => {
  const codes = ['RU', 'DE', 'KZ', 'TR', 'BY', 'NL', 'GE', 'RS', 'AE', 'TH', 'US', 'FI', 'AM', 'UZ', 'PL', 'ES', 'IL', 'VN', 'ID'];
  const numbers = [2701, 164, 121, 83, 64, 47, 41, 36, 29, 22, 18, 14, 12, 11, 9, 8, 7, 5, 4];
  for (const [px, most] of [
    [890, 8],
    [326, 4],
  ]) {
    const { labels, dots, frame, unit, font } = plan(codes.map((code, i) => ({ code, clients: numbers[i] })), px);
    assert.ok(labels.length > 2 && labels.length <= most, `${px}: ${labels.length}`);
    assert.equal(labels[0].code, 'RU');
    const boxes = labels.map((label) => {
      const wide = label.text.length * font * 0.5 * unit;
      const left = label.anchor === 'start' ? label.x : label.anchor === 'end' ? label.x - wide : label.x - wide / 2;
      return { code: label.code, left, right: left + wide, top: label.y - font * 0.4 * unit, bottom: label.y + font * 0.4 * unit };
    });
    for (const [i, a] of boxes.entries()) {
      assert.ok(a.left >= frame.x && a.right <= frame.x + frame.width, a.code);
      for (const b of boxes.slice(i + 1)) {
        assert.ok(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top, `${a.code} и ${b.code}`);
      }
      for (const dot of dots.filter((one) => one.code !== a.code)) {
        assert.ok(dot.x + dot.r <= a.left || dot.x - dot.r >= a.right || dot.y + dot.r <= a.top || dot.y - dot.r >= a.bottom, `${a.code} и кружок ${dot.code}`);
      }
    }
  }
});
