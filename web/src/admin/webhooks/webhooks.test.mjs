import { test } from 'node:test';
import assert from 'node:assert/strict';
import { checkedText, eventTitles, groups, resultLine, retryPlan, stateLine } from './model.ts';

const when = (iso) => iso.slice(11, 16);

const base = {
  id: 1,
  name: 'CRM',
  url: 'https://crm.example.com/hook',
  events: ['payment_paid'],
  active: true,
  disabled_reason: null,
  disabled_at: null,
  failure_streak: 0,
  failing_since: null,
  last_success_at: null,
  last_attempt_at: null,
  last_status: null,
  last_error: null,
  created_at: '2026-12-09T10:00:00Z',
  pending: 0,
  failed: 0,
  key_hint: 'whsec_…3f9a',
};

const events = [
  { kind: 'client_registered', title: 'Клиент зарегистрировался', about: '', group: 'Клиенты', allowed: true, permission: 'Клиенты: просмотр' },
  { kind: 'payment_paid', title: 'Оплата прошла', about: '', group: 'Деньги', allowed: true, permission: 'Деньги' },
  { kind: 'payment_refunded', title: 'Оплата возвращена', about: '', group: 'Деньги', allowed: false, permission: 'Деньги' },
];

test('состояние адреса описано словами', () => {
  assert.deepEqual(stateLine(base, when), { text: 'Включён · событий ещё не было', tone: 'muted' });
  assert.deepEqual(stateLine({ ...base, last_success_at: '2026-12-09T14:02:00Z', last_status: 200, pending: 3 }, when), {
    text: 'Работает · последняя доставка 14:02, ответ 200 · в очереди 3',
    tone: 'muted',
  });
  assert.deepEqual(
    stateLine({ ...base, failure_streak: 3, failing_since: '2026-12-09T13:40:00Z', last_error: 'адрес ответил кодом 502' }, when),
    { text: 'Не доставляется: 3 ошибки подряд, первая — 13:40. Последняя — адрес ответил кодом 502. Если ошибки продлятся сутки, адрес выключится сам', tone: 'bad' },
  );
  assert.deepEqual(
    stateLine(
      { ...base, active: false, disabled_reason: 'failures', disabled_at: '2026-12-08T03:15:00Z', failure_streak: 31, last_error: 'адрес не ответил за 10 секунд' },
      when,
    ),
    { text: 'Выключен автоматически 03:15: сутки без успешной доставки, 31 ошибка подряд. Последняя — адрес не ответил за 10 секунд', tone: 'bad' },
  );
  assert.equal(stateLine({ ...base, active: false, disabled_reason: 'manual', disabled_at: '2026-12-08T09:00:00Z' }, when).tone, 'muted');
});

test('строка журнала говорит, что с доставкой и можно ли повторить', () => {
  const row = {
    id: 5,
    event_id: 48190,
    kind: 'payment_paid',
    occurred_at: '2026-12-09T13:40:00Z',
    status: 'pending',
    attempts: 2,
    next_attempt_at: '2026-12-09T14:10:00Z',
    last_attempt_at: '2026-12-09T13:42:00Z',
    http_status: 502,
    duration_ms: 120,
    error: 'адрес ответил кодом 502',
    title: 'Оплата прошла',
    max_attempts: 8,
  };
  assert.deepEqual(resultLine(row, when), { main: 'Адрес ответил кодом 502', sub: 'попытка 2 из 8, следующая 14:10', tone: 'bad', retry: false });
  assert.deepEqual(resultLine({ ...row, status: 'done', http_status: 200, error: null }, when), { main: 'Ответ 200', sub: '120 мс', tone: 'ok', retry: false });
  assert.deepEqual(resultLine({ ...row, status: 'failed', attempts: 8 }, when), {
    main: 'Адрес ответил кодом 502',
    sub: '8 попыток, больше не повторяем',
    tone: 'bad',
    retry: true,
  });
  assert.equal(resultLine({ ...row, status: 'pending', attempts: 0 }, when).main, 'В очереди');
  assert.equal(resultLine({ ...row, status: 'skipped', error: 'адрес выключен вручную' }, when).sub, 'адрес выключен вручную');
});

test('события сгруппированы, названия и проверка понятны', () => {
  assert.deepEqual(
    groups(events).map((g) => [g.title, g.items.length]),
    [
      ['Клиенты', 1],
      ['Деньги', 2],
    ],
  );
  assert.equal(eventTitles(['payment_paid', 'client_registered'], events), 'Оплата прошла, Клиент зарегистрировался');
  assert.equal(eventTitles(['client_registered', 'payment_paid', 'payment_refunded'], events), 'Все события');
  assert.equal(checkedText({ ok: true, http_status: 200, duration_ms: 182, error: null, response: null }), 'Проверка доставлена: ответ 200 за 182 мс');
  assert.equal(checkedText({ ok: false, http_status: null, duration_ms: 0, error: 'домен адреса не найден', response: null }), 'Проверка не прошла: домен адреса не найден');
  assert.equal(
    retryPlan({ endpoints_max: 20, attempts: 8, retry_seconds: [30, 120, 600, 1800, 3600, 10800, 21600], auto_off_streak: 10, auto_off_hours: 24, keep_days: 14 }),
    '30 с, 2 мин, 10 мин, 30 мин, 1 ч, 3 ч, 6 ч',
  );
});
