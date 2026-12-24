import { test } from 'node:test';
import assert from 'node:assert/strict';
import { counterProblem, countersBody, countersChanged, countersForm, countersProblem } from './counterForm.ts';

const EMPTY = { metrika: { id: '', landing: true, cabinet: true }, google: { id: '', landing: true, cabinet: true }, ask_consent: false, own_site: false };

test('форма принимает те же номера, что и сервер', () => {
  for (const id of ['', ' 98765432 ', '1', '123456789012']) {
    assert.equal(counterProblem('metrika', id), null, id);
  }
  for (const id of ['0', '012', '1234567890123', '12 34', 'G-ABCD12', '<script>', 'https://mc.yandex.ru/watch/1']) {
    assert.ok(counterProblem('metrika', id), id);
  }
  for (const id of ['', 'g-example123', 'G-ABCD']) {
    assert.equal(counterProblem('google', id), null, id);
  }
  for (const id of ['UA-12345-1', 'GTM-ABCD12', 'G-', 'G-ABC', 'G-ABCD"><script>', '98765432']) {
    assert.ok(counterProblem('google', id), id);
  }
});

test('изменения видны только по смыслу', () => {
  const form = countersForm(EMPTY);
  assert.equal(countersChanged(form, EMPTY), false);
  assert.equal(countersChanged({ ...form, metrika: { ...form.metrika, landing: false } }, EMPTY), false);
  const next = { ...form, google: { id: ' g-example123 ', landing: true, cabinet: false } };
  assert.equal(countersChanged(next, EMPTY), true);
  assert.equal(countersProblem(next), null);
  assert.deepEqual(countersBody(next).google, { id: 'G-EXAMPLE123', landing: true, cabinet: false });
  assert.equal(countersChanged(null, EMPTY), false);
});
