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

const NOW = Date.parse('2026-12-10T16:00:00Z');
const at = (minutes) => new Date(NOW - minutes * 60_000).toISOString();
const bar = (from, to, counted = true) => ({ from: at(from), to: at(to), counted });
const lane = (name, ...bars) => ({ name, country: 'RU', kind: 'home', counted: true, ips: ['192.0.2.1'], bars });
const hot = (from, to) => ({ from: at(from), to: at(to), kind: 'networks' });
const evidence = (change = {}) => ({ from: at(1440), to: at(0), lanes: [], more_lanes: 0, hot: [], addresses: [], more_addresses: 0, ...change });
const ago = (ms) => (NOW - ms) / 60_000;
const names = (chart) => chart.strips.map((strip) => strip.lane.name);

test('крупный план показывает только сети, которые были в сети во время нарушения', () => {
  const found = evidence({
    hot: [hot(500, 480)],
    lanes: [lane('Утром и вечером', bar(520, 470), bar(60, 0)), lane('Только вечером', bar(90, 0)), lane('Вчера', bar(1400, 1300)), lane('Рядом', bar(475, 400))],
  });
  const close = chartOf(found, true);
  assert.deepEqual([ago(close.range.from), ago(close.range.to), close.now], [520, 460, false]);
  assert.deepEqual(names(close), ['Утром и вечером', 'Рядом']);
  assert.deepEqual(close.strips[0].bars.map(({ from, to }) => [ago(from), ago(to)]), [[520, 470]]);
  assert.equal(close.hot.length, 1);

  const whole = chartOf(found, false);
  assert.deepEqual(names(whole), ['Утром и вечером', 'Только вечером', 'Вчера', 'Рядом']);
  assert.deepEqual([ago(whole.range.to), whole.now], [0, true]);
  assert.equal(whole.strips[0].bars.length, 2);
});

test('нарушение, которое идёт сейчас, показано до конца шкалы', () => {
  const chart = chartOf(evidence({ hot: [hot(15, 0)], lanes: [lane('Одна', bar(300, 0)), lane('Другая', bar(15, 0))] }), true);
  assert.deepEqual([ago(chart.range.from), ago(chart.range.to), chart.now], [60, 0, true]);
});

test('без нарушения крупный план показывает всё, что есть', () => {
  const found = evidence({ lanes: [lane('Одна', bar(200, 100))] });
  assert.deepEqual(chartOf(found, true), chartOf(found, false));
  assert.deepEqual([ago(chartOf(found, true).range.from), chartOf(found, true).now], [210, true]);
  const lost = evidence({ hot: [hot(900, 890)], lanes: [lane('Одна', bar(200, 100))] });
  assert.deepEqual(names(chartOf(lost, true)), ['Одна']);
  assert.equal(ago(chartOf(lost, true).range.from), 945);
});

test('сети не в счёт стоят последними', () => {
  const chart = chartOf(evidence({ lanes: [lane('Не в счёт', bar(90, 10, false)), lane('В счёт', bar(60, 50)), lane('Пустая')] }), false);
  assert.deepEqual(names(chart), ['В счёт', 'Не в счёт']);
  assert.deepEqual(chart.strips.map((strip) => [strip.bars.length, strip.weak.length]), [
    [1, 0],
    [0, 1],
  ]);
});

test('контур «не в счёт» не ложится поверх полосы той же сети', () => {
  const [strip] = chartOf(evidence({ lanes: [lane('Смешанная', bar(80, 20, false), bar(60, 40))] }), false).strips;
  assert.deepEqual(strip.weak.map(({ from, to }) => [ago(from), ago(to)]), [
    [80, 60],
    [40, 20],
  ]);
});

test('на крупном плане только те куски полос, что на нём видны', () => {
  const found = evidence({ hot: [hot(1100, 1050), hot(500, 480)], lanes: [lane('Одна', bar(1200, 470)), lane('Другая', bar(1200, 900), bar(1200, 470, false))] });
  const cut = (chart) => chart.strips.map((strip) => strip.pieces.map(({ from, to, look }) => [look, ago(from), ago(to)]));
  assert.deepEqual(cut(chartOf(found, true)), [
    [
      ['calm', 1050, 500],
      ['hot', 500, 480],
      ['calm', 480, 470],
    ],
    [['weak', 900, 470]],
  ]);
  assert.deepEqual(
    chartOf(found, false).strips.map((strip) => strip.pieces.length),
    [5, 4],
  );
  assert.deepEqual([chartOf(found, true).hot.length, chartOf(found, false).hot.length], [1, 2]);
});

test('два признака нарушения подряд — одна подложка', () => {
  const chart = chartOf(evidence({ hot: [hot(60, 30), { ...hot(45, 10), kind: 'countries' }], lanes: [lane('Одна', bar(60, 0))] }), true);
  assert.deepEqual(chart.hot.map(({ from, to }) => [ago(from), ago(to)]), [[60, 10]]);
});
