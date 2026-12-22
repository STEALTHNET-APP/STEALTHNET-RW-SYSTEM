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

const { barWidth, limitText, listPath, nextSort, notes, periodOf, sortOf, summary, tariffText, totalText } = await import('./trafficList.ts');

const GB = 1024 ** 3;
const plain = (text) => text.replaceAll('\u00a0', ' ');
const row = {
  client: { id: 1, name: 'Анна', telegram_id: null, telegram_username: null, email: null },
  tariff_name: 'Стандарт',
  subscriptions: 1,
  period_bytes: 50 * GB,
  total_bytes: 400 * GB,
  total_partial: false,
  used_bytes: 96 * GB,
  limit_bytes: 100 * GB,
  read_at: null,
};
const page = {
  period: '30',
  items: [row],
  clients: 2,
  bytes: 70 * GB,
  top_bytes: 50 * GB,
  since: '2026-11-22T10:00:00Z',
  fresh_at: new Date().toISOString(),
  live: 2,
  waiting: 0,
  next: null,
};

test('период и порядок берутся из адреса, неизвестные значения не ломают список', () => {
  const at = (text) => new URLSearchParams(text);
  assert.equal(periodOf(at('period=7')), '7');
  assert.equal(periodOf(at('period=99')), null);
  assert.deepEqual(sortOf(at('sort=-total')), { sort: 'total', up: false });
  assert.deepEqual(sortOf(at('sort=zzz')), { sort: 'period', up: false });
  assert.equal(nextSort({ sort: 'period', up: false }, 'limit'), '-limit');
  assert.equal(nextSort({ sort: 'limit', up: false }, 'limit'), 'limit');
  assert.equal(nextSort({ sort: 'limit', up: true }, 'period'), null);
  assert.equal(nextSort({ sort: 'period', up: false }, 'period'), 'period');
  assert.equal(listPath(at('period=7&q= анна &x=1'), 50, 50), `/api/admin/traffic?period=7&q=${encodeURIComponent('анна')}&limit=50&after=50`);
});

test('процент лимита — от текущего срока, а не от выбранного периода', () => {
  assert.equal(plain(limitText(row)), '96 % из 100 ГБ');
  assert.equal(limitText({ ...row, limit_bytes: null }), 'без лимита');
  assert.equal(limitText({ ...row, subscriptions: 0, limit_bytes: null }), 'нет подписки');
});

test('неполный итог, несколько подписок и полоса', () => {
  assert.equal(plain(totalText(row)), '400 ГБ');
  assert.equal(plain(totalText({ ...row, total_partial: true })), 'от 400 ГБ');
  assert.equal(tariffText({ ...row, subscriptions: 3 }), 'Стандарт и ещё 2');
  assert.equal(barWidth(row, 100 * GB), 50);
  assert.equal(barWidth(row, 0), 0);
});

test('подпись честно говорит, с какого дня счёт и насколько свежие данные', () => {
  assert.equal(plain(summary(page)), 'За 30 дней 2 клиента израсходовали 70 ГБ');
  const soon = Date.parse('2026-11-25T10:00:00Z');
  const fresh = { ...page, fresh_at: '2026-11-25T09:50:00Z' };
  assert.match(plain(notes(fresh, soon)[0]), /считает с 22 ноября/);
  assert.equal(notes(fresh, soon).length, 2);
  assert.equal(notes({ ...page, since: '2026-01-01T00:00:00Z' }).length, 1);
  assert.equal(notes({ ...fresh, period: 'today' }, soon).length, 1);
  assert.match(plain(notes({ ...page, since: '2026-01-01T00:00:00Z', fresh_at: new Date(Date.now() - 5 * 3600_000).toISOString() })[0]), /5 часов назад/);
  assert.match(plain(notes({ ...fresh, waiting: 1 }, soon)[1]), /1 из 2/);
  assert.match(notes({ ...page, since: null })[0], /после первой сверки/);
  assert.match(notes({ ...page, period: 'all' })[0], /Remnawave/);
});
