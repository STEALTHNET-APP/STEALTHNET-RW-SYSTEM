import { test } from 'node:test';
import assert from 'node:assert/strict';
import { graceOf, paidUntil } from './grace.ts';

const now = Date.parse('2026-12-03T12:00:00Z');
const grace = { ended_at: '2026-12-02T10:00:00Z', until: '2026-12-05T10:00:00Z', days: 3 };
const view = (status, value) => ({ status, grace: value });

test('отсрочка видна, пока она идёт', () => {
  assert.equal(graceOf(view('expiring', grace), now), grace);
  assert.equal(graceOf(view('active', grace), now), grace);
  assert.equal(graceOf(view('limited', grace), now), grace);
});

test('после конца отсрочки, у заблокированной и без отсрочки её нет', () => {
  assert.equal(graceOf(view('expiring', grace), Date.parse('2026-12-05T10:00:01Z')), null);
  assert.equal(graceOf(view('expired', grace), now), null);
  assert.equal(graceOf(view('blocked', grace), now), null);
  assert.equal(graceOf(view('active', null), now), null);
  assert.equal(graceOf(view('active', undefined), now), null);
  assert.equal(graceOf(null, now), null);
});

test('списание считается от исходного окончания, пока идёт отсрочка', () => {
  assert.equal(paidUntil(view('expiring', grace), grace.until, now), grace.ended_at);
  assert.equal(paidUntil(view('active', null), '2027-01-01T00:00:00Z', now), '2027-01-01T00:00:00Z');
  assert.equal(paidUntil(view('expired', grace), grace.until, now), grace.until);
  assert.equal(paidUntil(null, null, now), null);
});
