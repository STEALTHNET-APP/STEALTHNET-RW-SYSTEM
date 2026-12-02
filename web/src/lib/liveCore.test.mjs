import { test } from 'node:test';
import assert from 'node:assert/strict';
import { onSight, parseChanges, retryDelay, serial, sseFrames } from './liveCore.ts';

test('события потока собираются из кусков, пинги пропускаются', () => {
  const first = sseFrames('event: ready\ndata: {}\n\n: ping\n\nevent: tick');
  assert.deepEqual(first.frames, [{ event: 'ready', data: '{}' }]);
  const second = sseFrames(`${first.rest}ets\ndata: [{"id":5,"kind":"message"}]\r\n\r\nevent: resync\ndata: {}\n`);
  assert.deepEqual(second.frames, [{ event: 'tickets', data: '[{"id":5,"kind":"message"}]' }]);
  assert.equal(second.rest, 'event: resync\ndata: {}\n');
  const third = sseFrames(`${second.rest}\n`);
  assert.deepEqual(third.frames, [{ event: 'resync', data: '{}' }]);
  assert.equal(third.rest, '');
  assert.deepEqual(sseFrames('data: a\ndata: b\n\n').frames, [{ event: 'message', data: 'a\nb' }]);
  assert.deepEqual(sseFrames(':ping\n\n:ping\n\n').frames, []);
});

test('из события берутся только номер и вид обращения', () => {
  assert.deepEqual(parseChanges('[{"id":5,"kind":"message"},{"id":6,"kind":"deleted"}]'), [
    { id: 5, kind: 'message' },
    { id: 6, kind: 'deleted' },
  ]);
  assert.deepEqual(parseChanges('[{"id":"5","kind":"message"},{"id":7,"kind":"typing"},null,{"id":1.5,"kind":"new"}]'), []);
  assert.deepEqual(parseChanges('{"id":5}'), []);
  assert.deepEqual(parseChanges('не json'), []);
});

test('повторы подключения растут и не бывают мгновенными', () => {
  assert.equal(retryDelay(0, 0), 750);
  assert.equal(retryDelay(0, 1), 1250);
  assert.equal(retryDelay(1, 0.5), 3000);
  assert.equal(retryDelay(2, 0.5), 10000);
  assert.equal(retryDelay(9, 0.5), 60000);
  assert.equal(retryDelay(-1, 7), 1250);
});

function fakePage(visible) {
  const listeners = new Set();
  return {
    visibilityState: visible ? 'visible' : 'hidden',
    addEventListener: (_name, fn) => listeners.add(fn),
    removeEventListener: (_name, fn) => listeners.delete(fn),
    show() {
      this.visibilityState = 'visible';
      for (const fn of listeners) fn();
    },
    hide() {
      this.visibilityState = 'hidden';
      for (const fn of listeners) fn();
    },
    listeners,
  };
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

test('скрытая вкладка не перечитывает, пока её не откроют, а частые события склеиваются', async () => {
  const page = fakePage(false);
  let runs = 0;
  const poke = onSight(() => (runs += 1), 10, page);
  poke.poke();
  poke.poke();
  await sleep(30);
  assert.equal(runs, 0);
  page.show();
  await sleep(30);
  assert.equal(runs, 1);
  poke.poke();
  poke.poke();
  poke.poke();
  await sleep(30);
  assert.equal(runs, 2);
  poke.poke();
  page.hide();
  await sleep(30);
  assert.equal(runs, 2);
  page.show();
  await sleep(30);
  assert.equal(runs, 3);
  poke.cancel();
  poke.poke();
  page.show();
  await sleep(30);
  assert.equal(runs, 3);
  assert.equal(page.listeners.size, 0);
});

test('перечитывание не идёт в два запроса, а событие во время запроса не теряется', async () => {
  let active = 0;
  let most = 0;
  let runs = 0;
  let fail = true;
  const go = serial(async () => {
    active += 1;
    most = Math.max(most, active);
    runs += 1;
    await sleep(10);
    active -= 1;
    if (fail) {
      fail = false;
      throw new Error('сбой');
    }
  });
  const first = go();
  go();
  go();
  await first;
  assert.equal(runs, 2);
  assert.equal(most, 1);
  await go();
  assert.equal(runs, 3);
});
