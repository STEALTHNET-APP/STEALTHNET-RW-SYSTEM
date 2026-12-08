import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DEFAULT_SORT, SORTS, allowed, dirsOf, nextSort, parseSort, sortText, sortValue, writeSort } from './sort.ts';
import { readParams, writeParams } from './filters.ts';

const full = { balance: true, money: true };
const support = { balance: true, money: false };
const reader = { balance: false, money: false };

test('порядок читается из адреса и пишется обратно', () => {
  for (const def of SORTS) {
    for (const dir of ['asc', 'desc']) {
      const sort = { key: def.key, dir };
      const value = sortValue(sort);
      assert.deepEqual(parseSort(value, full), value ? sort : DEFAULT_SORT);
    }
  }
  assert.deepEqual(parseSort(' days_left_asc ', full), { key: 'days_left', dir: 'asc' });
  assert.equal(sortValue(DEFAULT_SORT), null);
});

test('мусор и чужие столбцы дают порядок по умолчанию', () => {
  for (const raw of [null, '', 'paid', 'paid_up', 'name_desc', '_desc', 'PAID_DESC']) {
    assert.deepEqual(parseSort(raw, full), DEFAULT_SORT, String(raw));
  }
  assert.deepEqual(parseSort('paid_desc', support), DEFAULT_SORT);
  assert.deepEqual(parseSort('balance_desc', support), { key: 'balance', dir: 'desc' });
  assert.deepEqual(parseSort('balance_desc', reader), DEFAULT_SORT);
  assert.equal(allowed('paid', support), false);
  assert.equal(allowed('devices', reader), true);
});

test('первое нажатие ставит привычное направление, второе переворачивает', () => {
  assert.deepEqual(nextSort(DEFAULT_SORT, 'created'), { key: 'created', dir: 'asc' });
  assert.deepEqual(nextSort(DEFAULT_SORT, 'paid'), { key: 'paid', dir: 'desc' });
  assert.deepEqual(nextSort({ key: 'paid', dir: 'desc' }, 'paid'), { key: 'paid', dir: 'asc' });
  assert.deepEqual(nextSort({ key: 'paid', dir: 'asc' }, 'subscription'), { key: 'subscription', dir: 'asc' });
  assert.deepEqual(nextSort(DEFAULT_SORT, 'days_left'), { key: 'days_left', dir: 'asc' });
  assert.deepEqual(dirsOf('subscription'), ['asc', 'desc']);
  assert.deepEqual(dirsOf('balance'), ['desc', 'asc']);
  assert.equal(sortText({ key: 'paid', dir: 'desc' }), 'Оплачено: больше сверху');
  assert.equal(sortText({ key: 'subscription', dir: 'desc' }), 'Подписка: без подписки сверху');
});

test('порядок живёт рядом с условиями, но в рассылку не попадает', () => {
  const params = new URLSearchParams('status=active&paid=yes&q=иван&sort=paid_desc');
  const cond = readParams(params);
  const page = writeParams({ ...cond, status: 'expired' }, params);
  assert.equal(page.get('sort'), 'paid_desc');
  assert.equal(page.get('status'), 'expired');
  const mail = writeParams(cond, new URLSearchParams());
  assert.equal(mail.get('sort'), null);
  assert.equal(mail.get('status'), 'active');
  const reset = writeSort(DEFAULT_SORT, params);
  assert.equal(reset.get('sort'), null);
  assert.equal(reset.get('q'), 'иван');
  assert.equal(writeSort({ key: 'devices', dir: 'asc' }, new URLSearchParams()).toString(), 'sort=devices_asc');
});
