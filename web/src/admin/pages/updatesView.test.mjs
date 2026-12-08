import assert from 'node:assert/strict';
import { test } from 'node:test';
import { CHECK_GAP, NOTES_SHOWN, checkFailedNote, checkLabel, notesShown, readyAt, secondsLeft, shown, statusKind } from './updatesView.ts';

const base = {
  owner: true,
  update: null,
  hidden: null,
  offline: false,
  latest: true,
  check: { allowed: true, state: 'ok' },
};

test('кнопку обновления даёт только удачная проверка', () => {
  assert.equal(statusKind(base), 'available');
  assert.equal(statusKind({ ...base, check: { allowed: true, state: 'unreachable' } }), 'quiet');
  assert.equal(statusKind({ ...base, check: { allowed: true, state: 'invalid' } }), 'quiet');
  assert.equal(statusKind({ ...base, check: { allowed: false, state: 'ok' } }), 'quiet');
  assert.equal(statusKind({ ...base, owner: false }), 'quiet');
  assert.equal(statusKind({ ...base, latest: false }), 'quiet');
});

test('ошибка обновления видна, пока её не скрыли или сервер не перестал её отдавать', () => {
  const failed = { id: 'a', state: 'failed' };
  assert.equal(statusKind({ ...base, update: failed }), 'failed');
  assert.equal(statusKind({ ...base, update: { id: 'a', state: 'rolled_back' } }), 'failed');
  assert.equal(statusKind({ ...base, update: failed, hidden: 'a' }), 'available');
  assert.equal(statusKind({ ...base, update: failed, hidden: 'b' }), 'failed');
  assert.equal(statusKind({ ...base, update: { id: 'b', state: 'done' } }), 'available');
  assert.equal(statusKind({ ...base, update: { id: 'b', state: 'running' } }), 'running');
  assert.equal(statusKind({ ...base, update: { id: 'b', state: 'requested' }, offline: true }), 'restarting');
  assert.equal(shown({ id: 'a' }, 'a'), null);
  assert.deepEqual(shown({ id: 'a' }, null), { id: 'a' });
});

test('«Проверить сейчас» снова доступна через столько секунд, сколько назвал сервер', () => {
  const at = Date.parse('2026-12-01T10:00:00Z');
  const ready = readyAt(at, 60);
  assert.equal(secondsLeft(ready, at), 60);
  assert.equal(secondsLeft(ready, at + 500), 60);
  assert.equal(secondsLeft(ready, at + 59_001), 1);
  assert.equal(secondsLeft(ready, at + 60_000), 0);
  assert.equal(secondsLeft(ready, at + 90_000), 0);
  assert.equal(secondsLeft(readyAt(at, 0), at), 0);
  assert.equal(secondsLeft(readyAt(at, -5), at), 0);
  assert.equal(checkLabel(false, 0), 'Проверить сейчас');
  assert.equal(checkLabel(false, 42), 'Проверить через 42 с');
  assert.equal(checkLabel(true, 42), 'Проверяю…');
  const room = checkLabel(false, CHECK_GAP).length;
  for (const left of [0, 1, 9, 10, CHECK_GAP]) {
    assert.ok(checkLabel(false, left).length <= room, String(left));
  }
  assert.ok(checkLabel(true, 0).length <= room);
});

test('если реестр не ответил на проверку из окна ошибки, это сказано отдельно', () => {
  assert.equal(checkFailedNote('failed', 'unreachable'), 'Реестр сборок не ответил. Проверьте ещё раз через минуту.');
  assert.equal(checkFailedNote('failed', 'invalid'), 'Реестр сборок не ответил. Проверьте ещё раз через минуту.');
  assert.equal(checkFailedNote('failed', 'ok'), null);
  assert.equal(checkFailedNote('quiet', 'unreachable'), null);
  assert.equal(checkFailedNote('available', 'ok'), null);
});

test('описания версий: сначала три, одну лишнюю не прячут за кнопку', () => {
  const list = (n) => Array.from({ length: n }, (_, i) => ({ label: `0.1.${100 - i}` }));
  assert.equal(NOTES_SHOWN, 3);
  assert.deepEqual(notesShown([], false), { visible: [], hidden: 0 });
  assert.deepEqual(notesShown(list(3), false), { visible: list(3), hidden: 0 });
  assert.deepEqual(notesShown(list(4), false), { visible: list(4), hidden: 0 });
  assert.deepEqual(notesShown(list(7), false), { visible: list(3), hidden: 4 });
  assert.deepEqual(notesShown(list(7), true), { visible: list(7), hidden: 0 });
});
