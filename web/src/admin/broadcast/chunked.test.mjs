import { test } from 'node:test';
import assert from 'node:assert/strict';
import { pause, transient, uploadInParts } from './chunked.ts';

function server(size, { received = 0, drops = [], fatal = null } = {}) {
  const state = { key: 'k1', size, received };
  const log = [];
  let calls = 0;
  const io = {
    begin: async () => {
      log.push(`begin ${state.received}`);
      return { ...state };
    },
    status: async () => {
      log.push(`status ${state.received}`);
      return { ...state };
    },
    put: async (key, at, part, onSent) => {
      calls += 1;
      const length = part.end - part.start;
      if (fatal && calls === fatal.at) {
        throw fatal.error;
      }
      if (drops.includes(calls)) {
        log.push(`drop ${at}`);
        throw Object.assign(new Error('Нет связи'), { status: 0 });
      }
      if (at !== state.received) {
        log.push(`skip ${at}`);
        return { ...state };
      }
      onSent(length);
      state.received = at + length;
      log.push(`put ${at}-${state.received}`);
      return { ...state };
    },
    finish: async (key) => {
      log.push(`finish ${key}`);
      return { id: 7, size: state.received };
    },
    wait: async (ms) => {
      log.push(`wait ${ms}`);
    },
  };
  return { io, log, state };
}

const file = { slice: (start, end) => ({ start, end }) };

test('ролик уходит частями и собирается целиком', async () => {
  const { io, log } = server(25);
  const seen = [];
  const done = await uploadInParts(file, 10, io, (progress) => seen.push(progress));
  assert.deepEqual(done, { id: 7, size: 25 });
  assert.deepEqual(log, ['begin 0', 'put 0-10', 'put 10-20', 'put 20-25', 'finish k1']);
  assert.deepEqual(seen.at(-1), { loaded: 25, total: 25, waiting: false });
});

test('после обрыва загрузка продолжается с того места, что сервер уже принял', async () => {
  const { io, log } = server(30, { drops: [2] });
  const seen = [];
  await uploadInParts(file, 10, io, (progress) => seen.push(progress));
  assert.deepEqual(log, ['begin 0', 'put 0-10', 'drop 10', 'wait 2000', 'status 10', 'put 10-20', 'put 20-30', 'finish k1']);
  assert.ok(seen.some((progress) => progress.waiting));
});

test('начатую раньше загрузку сервер продолжает, а не начинает заново', async () => {
  const { io, log } = server(30, { received: 20 });
  await uploadInParts(file, 10, io, () => {});
  assert.deepEqual(log, ['begin 20', 'put 20-30', 'finish k1']);
});

test('отказ сервера не повторяется, а сразу показывается', async () => {
  const full = Object.assign(new Error('На диске панели не хватает места: нужно 912 МБ, свободно 300 МБ'), { status: 409 });
  const { io, log } = server(30, { fatal: { at: 2, error: full } });
  await assert.rejects(uploadInParts(file, 10, io, () => {}), /не хватает места/);
  assert.deepEqual(log, ['begin 0', 'put 0-10']);
});

test('повторять стоит только обрыв связи и перезапуск сервера', () => {
  assert.equal(transient({ status: 0 }), true);
  assert.equal(transient({ status: 502 }), true);
  assert.equal(transient({ status: 409 }), false);
  assert.equal(transient(new Error('x')), false);
  assert.deepEqual([1, 2, 3, 4, 5, 9].map(pause), [2000, 4000, 8000, 15000, 15000, 15000]);
});
