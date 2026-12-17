import { test } from 'node:test';
import assert from 'node:assert/strict';
import { attach, build, canOpen, fit, fold, freeArea, hiddenKids, keepPlace, labels, nearest, plan, reveal, spread, zoomAt } from './layout.ts';

const node = (client_id, parent, invited = 0) => ({ client_id, parent, invited, name: `Клиент ${client_id}`, telegram_username: null, joined_at: '2026-12-01T00:00:00Z', state: 'active', deleted: false });

function sample(first = 12, second = 6, third = 3) {
  const nodes = [node(1, null, first + 6)];
  const loaded = { 1: first };
  let id = 1;
  for (let a = 0; a < first; a += 1) {
    const one = (id += 1);
    nodes.push(node(one, 1, second + (a % 3)));
    loaded[one] = second;
    for (let b = 0; b < second; b += 1) {
      const two = (id += 1);
      nodes.push(node(two, one, third));
      loaded[two] = third;
      for (let c = 0; c < third; c += 1) {
        nodes.push(node((id += 1), two, c));
      }
    }
  }
  return { root: 1, above: [], above_more: false, looped: false, nodes, loaded };
}

function clash(items) {
  let met = 0;
  for (let i = 0; i < items.length; i += 1) {
    for (let j = i + 1; j < items.length; j += 1) {
      if (Math.hypot(items[i].x - items[j].x, items[i].y - items[j].y) < items[i].r + items[j].r) {
        met += 1;
      }
    }
  }
  return met;
}

const cross = (a, b) => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
const around = (item, scale) => ({ left: item.x * scale - item.r * scale, right: item.x * scale + item.r * scale, top: item.y * scale - item.r * scale, bottom: item.y * scale + item.r * scale });

test('кружки не наезжают друг на друга ни в маленькой, ни в большой сети', () => {
  for (const shape of [[1, 1, 1], [2, 6, 0], [12, 6, 3], [1, 40, 0], [60, 0, 0], [3, 130, 0], [2, 3, 70], [30, 2, 0]]) {
    const drawn = plan(build(sample(...shape)));
    assert.equal(clash(drawn.items), 0, shape.join('×'));
  }
});

test('кружок «ещё» не раздвигает ближний круг большой сети', () => {
  const data = sample(12, 7, 0);
  data.nodes[0].invited = 640;
  const drawn = plan(build(data));
  assert.equal(clash(drawn.items), 0);
  assert.ok(drawn.rings[0] < 260, String(drawn.rings[0]));
  assert.ok(drawn.rings[1] < 700, String(drawn.rings[1]));
});

test('подписи не прячутся под кружками и друг под другом', () => {
  const { items } = plan(build(sample()));
  for (const scale of [0.3, 0.6, 1, 2]) {
    const shown = labels(items, scale, () => 90, new Set());
    for (let i = 0; i < shown.length; i += 1) {
      assert.ok(!items.some((item) => cross(shown[i].box, around(item, scale))), 'под кружком');
      for (let j = i + 1; j < shown.length; j += 1) {
        assert.ok(!cross(shown[i].box, shown[j].box), 'подписи пересеклись');
      }
    }
  }
  const near = labels(items, 2.5, () => 90, new Set()).length;
  const far = labels(items, 0.3, () => 90, new Set()).length;
  assert.ok(near > far, 'ближе видно больше имён');
  const chosen = items.filter((item) => item.more === 0).at(-1).key;
  assert.ok(labels(items, 0.1, () => 90, new Set([chosen])).some((label) => label.key === chosen), 'имя выбранного видно всегда');
});

test('ветка догружается частями и без повторов', () => {
  const net = build({ ...sample(2, 0, 0), nodes: [node(1, null, 120), node(2, 1, 0), node(3, 1, 0)], loaded: { 1: 2 } });
  assert.equal(hiddenKids(net, 1), 118);
  const more = plan(net).items.find((item) => item.more > 0);
  assert.equal(more.more, 118);
  const page = Array.from({ length: 50 }, (_, i) => node(i + 3, 1));
  const next = attach(net, 1, page, 52);
  assert.equal(next.kids.get(1).length, 51);
  assert.equal(hiddenKids(next, 1), 68);
  assert.equal(net.kids.get(1).length, 2, 'прежняя сеть не меняется');
});

test('свёрнутая ветка не рисуется, числа остаются', () => {
  const net = build(sample(2, 3, 0));
  const closed = plan(fold(net, 2, true));
  assert.equal(closed.items.filter((item) => item.more === 0).length, 6);
  assert.equal(plan(fold(fold(net, 2, true), 2, false)).items.length, plan(net).items.length);
});

test('замкнутый круг не предлагает открыть то, что уже показано', () => {
  const net = build({ root: 1, above: [], above_more: false, looped: true, nodes: [node(1, null, 1), node(2, 1, 1)], loaded: { 1: 1, 2: 1 } });
  assert.equal(canOpen(net, 2), false);
  assert.equal(plan(net).items.length, 2);
  const far = build({ root: 1, above: [], above_more: false, looped: false, nodes: [node(1, null, 1), node(2, 1, 4)], loaded: { 1: 1 } });
  assert.equal(canOpen(far, 2), true);
});

test('сотни друзей у одного человека раскладываются быстро', () => {
  const nodes = [node(1, null, 900), ...Array.from({ length: 900 }, (_, i) => node(i + 2, 1, i % 40))];
  const net = build({ root: 1, above: [], above_more: false, looped: false, nodes, loaded: { 1: 900 } });
  const from = performance.now();
  const drawn = plan(net);
  assert.ok(drawn.bounds.right - drawn.bounds.left < 6000, 'друзья встают в несколько рядов');
  labels(drawn.items, 0.4, () => 90, new Set());
  assert.ok(performance.now() - from < 400);
  assert.equal(clash(drawn.items), 0);
});

test('масштаб держится за точку под пальцами, раскладка — за выбранный кружок', () => {
  const view = { x: 100, y: 50, scale: 1 };
  const next = zoomAt(view, 2, 300, 200);
  assert.equal((300 - next.x) / next.scale, 200);
  assert.equal((200 - next.y) / next.scale, 150);
  assert.equal(zoomAt(view, 1000, 0, 0).scale, 2.5);
  const kept = keepPlace(next, [{ key: 'more-1', x: 5, y: 5 }, { key: 'c-1', x: 10, y: 20 }], [{ key: 'c-1', x: 40, y: 0 }]);
  assert.equal(40 * kept.scale + kept.x, 10 * next.scale + next.x);
  const bounds = { left: -100, right: 500, top: -300, bottom: 300 };
  const whole = fit(bounds, { width: 358, height: 420 });
  assert.ok(bounds.left * whole.scale + whole.x >= 0 && bounds.right * whole.scale + whole.x <= 358);
  assert.ok(bounds.top * whole.scale + whole.y >= 0 && bounds.bottom * whole.scale + whole.y <= 420);
  assert.deepEqual(fit(bounds, { width: 358, height: 420 }, 0.6), { x: 179, y: 210, scale: 0.6 });
});

test('карточка человека не закрывает выбранный кружок и его друзей', () => {
  const net = build(sample(3, 4, 0));
  const drawn = plan(net);
  const seen = (view, box, free) => box.left * view.scale + view.x >= free.left && box.right * view.scale + view.x <= free.right && box.top * view.scale + view.y >= free.top && box.bottom * view.scale + view.y <= free.bottom;
  const phone = freeArea({ width: 358, height: 480 }, { left: 10, top: 320, right: 348, bottom: 470 });
  assert.deepEqual(phone, { left: 0, top: 0, right: 358, bottom: 320 });
  const wide = freeArea({ width: 1300, height: 740 }, { left: 1000, top: 16, right: 1284, bottom: 380 });
  assert.deepEqual(wide, { left: 0, top: 0, right: 1000, bottom: 740 });
  for (const id of net.kids.get(1)) {
    const { item, branch } = spread(drawn, net, id);
    for (const free of [phone, wide]) {
      const view = reveal({ x: 900, y: 600, scale: 0.6 }, [branch, item], free);
      assert.ok(seen(view, item, free));
      assert.ok(seen(view, branch, free), 'ветка видна целиком');
      const close = reveal({ x: 900, y: 600, scale: 2.5 }, [branch, item], free);
      assert.ok(seen(close, item, free), 'если ветка не влезает, виден сам кружок');
    }
  }
  const still = { x: 179, y: 160, scale: 0.4 };
  assert.equal(reveal(still, [spread(drawn, net, 1).item], phone), still);
});

test('палец находит ближайший кружок, даже маленький', () => {
  const { items } = plan(build(sample(3, 0, 0)));
  const view = { x: 0, y: 0, scale: 0.3 };
  const target = items[1];
  assert.equal(nearest(items, view, target.x * 0.3 + 14, target.y * 0.3, 18)?.key, target.key);
  assert.equal(nearest(items, view, 5000, 5000, 18), null);
});
