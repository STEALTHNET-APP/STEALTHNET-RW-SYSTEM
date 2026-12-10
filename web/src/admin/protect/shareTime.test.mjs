import assert from 'node:assert/strict';
import { test } from 'node:test';
import { captions, common, forecastAt, lasting, merged, ranges, sameDay, share, sinceDays, ticks } from './shareTime.ts';

const HOUR = 3_600_000;
const local = (day, hour, minute = 0) => new Date(2026, 11, day, hour, minute).getTime();
const hours = (list) => list.map((t) => new Date(t.at).getHours());

test('место на шкале считается от краёв и не выходит за них', () => {
  const range = { from: 0, to: 200 };
  assert.deepEqual([-50, 0, 50, 200, 900].map((at) => share(at, range)), [0, 0, 25, 100, 100]);
  assert.equal(share(5, { from: 10, to: 10 }), 0);
});

test('пересекающиеся промежутки склеиваются', () => {
  assert.deepEqual(
    merged([
      { from: 50, to: 60 },
      { from: 10, to: 30 },
      { from: 20, to: 25 },
      { from: 30, to: 40 },
    ]),
    [
      { from: 10, to: 40 },
      { from: 50, to: 60 },
    ],
  );
  const source = [{ from: 1, to: 2 }, { from: 2, to: 9 }];
  merged(source);
  assert.deepEqual(source[0], { from: 1, to: 2 });
});

test('от полосы выделяется только общая с нарушением часть', () => {
  assert.deepEqual(
    common({ from: 10, to: 50 }, [
      { from: 0, to: 12 },
      { from: 20, to: 30 },
      { from: 50, to: 90 },
    ]),
    [
      { from: 10, to: 12 },
      { from: 20, to: 30 },
    ],
  );
});

test('сутки размечены по три часа, на телефоне по шесть', () => {
  const range = { from: local(9, 21, 40), to: local(10, 21, 40) };
  assert.deepEqual(hours(ticks(range, false)), [0, 3, 6, 9, 12, 15, 18]);
  assert.deepEqual(hours(ticks(range, true)), [0, 6, 12]);
  assert.ok(ticks(range, false).every((t) => t.kind === 'time'));
});

test('подпись не налезает на «сейчас»', () => {
  const range = { from: local(9, 18, 10), to: local(10, 18, 10) };
  assert.ok(!hours(ticks(range, false)).includes(18));
  for (const [narrow, width] of [
    [true, 256],
    [false, 368],
  ]) {
    for (let hour = 0; hour < 24; hour += 1) {
      for (const span of [1, 3, 14]) {
        const day = { from: local(10, hour) - span * 24 * HOUR, to: local(10, hour) };
        const shown = captions(day, narrow);
        assert.ok(shown.length >= 1, `${hour} ч, ${span} дн`);
        for (const tick of shown) {
          const right = (share(tick.at, day) / 100) * width + 18;
          assert.ok(right <= width - 49, `${hour} ч, ${span} дн, ${width} точек`);
        }
      }
    }
  }
});

test('несколько дней размечены днями', () => {
  const three = ticks({ from: local(7, 15), to: local(10, 15) }, false);
  assert.deepEqual(three.map((t) => t.kind), ['day', 'time', 'day', 'time', 'day']);
  const two = ticks({ from: local(1, 15) - 13 * 24 * HOUR, to: local(1, 15) + 24 * HOUR }, false);
  assert.ok(two.length >= 5 && two.length <= 8);
  assert.ok(two.every((t) => t.kind === 'day' && new Date(t.at).getHours() === 0));
  assert.ok(ticks({ from: local(1, 15), to: local(15, 15) }, true).length <= 3);
  assert.deepEqual(ticks({ from: 5, to: 5 }, false), []);
});

test('длительность сказана словами', () => {
  assert.equal(lasting(20_000), 'меньше минуты');
  assert.equal(lasting(25 * 60_000), '25 мин');
  assert.equal(lasting(200 * 60_000), '3 ч 20 мин');
  assert.equal(lasting(2 * HOUR), '2 ч');
  assert.equal(lasting(30 * HOUR), 'больше суток');
  assert.equal(lasting(80 * HOUR), 'больше 3 суток');
});

test('один день определяется по местному времени', () => {
  assert.equal(sameDay(local(9, 0), local(9, 23, 59)), true);
  assert.equal(sameDay(local(9, 23, 59), local(10, 0)), false);
});

test('выбор промежутка не длиннее срока хранения', () => {
  assert.deepEqual(ranges(14).map((r) => r.days), [1, 3, 14]);
  assert.deepEqual(ranges(30).map((r) => r.days), [1, 3, 14]);
  assert.deepEqual(ranges(7).map((r) => r.days), [1, 3, 7]);
  assert.deepEqual(ranges(2).map((r) => r.days), [1, 2]);
  assert.deepEqual(ranges(1).map((r) => r.hours), [24]);
});

test('предпросмотр берёт ближайший порог', () => {
  const list = [
    { threshold: 45, clients: 9, paying: 5 },
    { threshold: 50, clients: 4, paying: 3 },
  ];
  assert.equal(forecastAt(list, 50)?.clients, 4);
  assert.equal(forecastAt(list, 52)?.clients, 4);
  assert.equal(forecastAt(list, 46)?.clients, 9);
  assert.equal(forecastAt([], 50), null);
});

test('сколько дней модуль собирает данные', () => {
  const now = Date.parse('2026-12-10T12:00:00Z');
  assert.equal(sinceDays('2026-12-08T12:00:00Z', now), 2);
  assert.equal(sinceDays('2026-12-11T12:00:00Z', now), 0);
  assert.equal(sinceDays(null, now), null);
  assert.equal(sinceDays('когда-то', now), null);
});
