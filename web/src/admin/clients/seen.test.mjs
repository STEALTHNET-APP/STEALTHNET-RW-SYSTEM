import { test } from 'node:test';
import assert from 'node:assert/strict';
import { lastSeen, seenLine } from './seen.ts';

const NBSP = String.fromCharCode(160);
const now = new Date(2026, 11, 1, 15, 20);
const at = (...parts) => new Date(...parts).toISOString();
const live = { ended_at: null };
const plain = (text) => text.replaceAll(NBSP, ' ');
const shown = (row) => {
  const line = seenLine(row, now);
  return line ? { ...line, text: plain(line.text) } : line;
};

test('время последнего подключения: сегодня, вчера, дата и год', () => {
  assert.equal(plain(lastSeen(at(2026, 11, 1, 11, 57), now)), 'Сегодня, 11:57');
  assert.equal(plain(lastSeen(at(2026, 11, 1, 0, 5), now)), 'Сегодня, 00:05');
  assert.equal(plain(lastSeen(at(2026, 10, 30, 23, 5), now)), 'Вчера, 23:05');
  assert.equal(plain(lastSeen(at(2026, 10, 17, 20, 40), now)), '17 ноября, 20:40');
  assert.equal(plain(lastSeen(at(2025, 11, 31, 9, 3), now)), '31 декабря 2025, 09:03');
  assert.equal(plain(lastSeen(at(2026, 11, 1, 15, 25), now)), 'Сегодня, 15:25');
  assert.equal(lastSeen('не дата', now), '');
});

test('строка переносится только после «Последний раз:», дата и время не разрываются', () => {
  const parts = seenLine({ online: false, seen_at: at(2025, 8, 28, 17, 58), subscription: live }, now).text.split(' ');
  assert.deepEqual(parts.map(plain), ['Последний раз:', '28 сентября 2025, 17:58']);
});

test('строка под именем: онлайн, последний раз, без подключений, без подписки', () => {
  assert.deepEqual(shown({ online: true, seen_at: at(2026, 11, 1, 15, 10), subscription: live }), { text: 'Онлайн', online: true });
  assert.deepEqual(shown({ online: false, seen_at: at(2026, 11, 1, 11, 57), subscription: live }), {
    text: 'Последний раз: Сегодня, 11:57',
    online: false,
  });
  assert.deepEqual(shown({ online: false, seen_at: at(2026, 10, 17, 20, 40), subscription: null }), {
    text: 'Последний раз: 17 ноября, 20:40',
    online: false,
  });
  assert.deepEqual(shown({ online: false, seen_at: null, subscription: live }), { text: 'Подключений ещё не было', online: false });
  assert.equal(shown({ online: false, seen_at: null, subscription: { ended_at: '2026-11-01T10:00:00Z' } }), null);
  assert.equal(shown({ online: false, seen_at: null, subscription: null }), null);
  assert.equal(shown({ subscription: null }), null);
});
