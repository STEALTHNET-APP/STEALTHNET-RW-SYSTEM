import assert from 'node:assert/strict';
import { test } from 'node:test';
import { captions, common, fitted, focused, forecastAt, lasting, merged, ranges, sameDay, share, sinceDays, ticks, without } from './shareTime.ts';

const MINUTE = 60_000;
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

test('короткое подключение внутри нарушения тоже выделяется', () => {
  const spans = [{ from: 20, to: 30 }];
  const point = (at) => common({ from: at, to: at }, spans);
  assert.deepEqual([20, 25, 30].map((at) => point(at).length), [1, 1, 1]);
  assert.deepEqual([19, 31].map((at) => point(at).length), [0, 0]);
  assert.deepEqual(point(25), [{ from: 25, to: 25 }]);
});

test('из полосы вырезается то, что уже нарисовано другой', () => {
  const bar = { from: 10, to: 50 };
  const cut = (...spans) => without(bar, spans.map(([from, to]) => ({ from, to }))).map(({ from, to }) => [from, to]);
  assert.deepEqual(cut(), [[10, 50]]);
  assert.deepEqual(cut([20, 30]), [[10, 20], [30, 50]]);
  assert.deepEqual(cut([0, 12], [30, 40], [48, 90]), [[12, 30], [40, 48]]);
  assert.deepEqual(cut([0, 90]), []);
  assert.deepEqual(cut([0, 10], [50, 60]), [[10, 50]]);
  assert.deepEqual(without({ from: 25, to: 25 }, [{ from: 20, to: 30 }]), []);
});

test('шкала начинается незадолго до первого подключения', () => {
  const day = { from: local(9, 16), to: local(10, 16) };
  const from = (hour, minute) => fitted(day, [{ from: local(10, 15, 50), to: local(10, 16) }, { from: local(10, hour, minute), to: local(10, 15) }]);
  assert.deepEqual(from(14, 30), { from: local(10, 14, 25), to: day.to });
  const long = from(6, 0);
  assert.equal(long.from, local(10, 5, 30));
  assert.deepEqual(fitted(day, [{ from: local(10, 15, 45), to: day.to }]), { from: local(10, 15), to: day.to });
  assert.deepEqual(fitted(day, [{ from: day.from, to: day.to }]), day);
  assert.deepEqual(fitted(day, []), day);
});

test('нарушение на пятнадцать минут занимает четверть шкалы, а не её край', () => {
  const day = { from: local(9, 16), to: local(10, 16) };
  const close = focused(day, [{ from: local(10, 15, 45), to: day.to }]);
  assert.deepEqual(close, { from: local(10, 15), to: day.to });
  assert.equal(share(local(10, 15, 45), close), 75);
});

test('прошедшее нарушение видно крупно, с тем, что было до и после', () => {
  const day = { from: local(9, 16), to: local(10, 16) };
  assert.deepEqual(focused(day, [{ from: local(10, 7, 47), to: local(10, 8, 5) }]), { from: local(10, 7, 26), to: local(10, 8, 26) });
  assert.deepEqual(focused(day, [{ from: local(10, 6), to: local(10, 10) }]), { from: local(10, 5, 24), to: local(10, 10, 36) });
  assert.deepEqual(focused(day, [{ from: local(10, 13), to: local(10, 15, 20) }]), { from: local(10, 12, 39), to: day.to });
  assert.deepEqual(focused(day, [{ from: day.from, to: local(9, 16, 10) }]), { from: day.from, to: local(9, 17) });
  assert.equal(focused(day, []), null);
});

test('нарушения с перерывом до часа показаны вместе, раньше — нет', () => {
  const day = { from: local(9, 16), to: local(10, 16) };
  const starts = (...list) => focused(day, list.map(([from, to]) => ({ from: local(10, from), to: local(10, to) }))).from;
  assert.equal(starts([6, 7], [8, 9]), local(10, 5, 33));
  assert.equal(starts([2, 3], [6, 7], [8, 9]), local(10, 5, 33));
  assert.equal(starts([5, 6], [8, 9]), local(10, 7, 50));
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
      for (const span of [1, 1.5, 2, 3, 5, 9, 14, 25, 40, 72, 100, 168, 336]) {
        for (const [dated, label] of [
          [false, 49],
          [true, 84],
        ]) {
          const day = { from: local(10, hour, 7) - span * HOUR, to: local(10, hour, 7) };
          const name = `${hour} ч, за ${span} ч, ${width} точек`;
          const places = captions(day, narrow, dated).map((tick) => (share(tick.at, day) / 100) * width);
          assert.ok(places.length >= 1, name);
          assert.ok(places[0] >= (narrow ? 17 : 0), name);
          assert.ok(places[places.length - 1] + 18 <= width - label, name);
          places.slice(1).forEach((place, index) => assert.ok(place - places[index] >= 42, name));
        }
      }
    }
  }
});

test('короткая шкала размечена минутами', () => {
  const marks = (minutes, narrow) => ticks({ from: local(10, 16, 0) - minutes * MINUTE, to: local(10, 16) }, narrow).map(({ at }) => `${new Date(at).getHours()}:${new Date(at).getMinutes()}`);
  assert.deepEqual(marks(60, true), ['15:15', '15:30', '15:45']);
  assert.deepEqual(marks(60, false), ['15:0', '15:10', '15:20', '15:30', '15:40', '15:50']);
  assert.deepEqual(marks(95, true), ['14:40', '15:0', '15:20', '15:40']);
  assert.deepEqual(marks(95, false), ['14:30', '14:45', '15:0', '15:15', '15:30', '15:45']);
  assert.deepEqual(marks(300, true), ['12:0', '13:0', '14:0', '15:0']);
});

test('несколько дней размечены днями', () => {
  const three = ticks({ from: local(7, 15), to: local(10, 15) }, false);
  assert.deepEqual(three.map((t) => t.kind), ['day', 'time', 'day', 'time', 'day']);
  const two = ticks({ from: local(1, 15) - 13 * 24 * HOUR, to: local(1, 15) + 24 * HOUR }, false);
  assert.ok(two.length >= 5 && two.length <= 8);
  assert.ok(two.every((t) => t.kind === 'day' && new Date(t.at).getHours() === 0));
  assert.ok(ticks({ from: local(1, 15), to: local(15, 15) }, true).length <= 4);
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
