import assert from 'node:assert/strict';
import { test } from 'node:test';
import { arrival, leftBehind, otherLogins, ownerLine, ownerOf, ownerTitle, subscriptionLines, telegramReady } from './loginOwner.ts';

const NOW = new Date('2026-12-01T12:00:00Z');

const owner = (patch = {}) => ({
  client_id: 2817,
  name: 'Алексей М.',
  telegram_id: '7712093344',
  telegram_username: 'alex_new',
  email: null,
  created_at: '2026-11-28T10:00:00Z',
  blocked: false,
  subscriptions: [],
  other_logins: [],
  closes: false,
  ...patch,
});

test('Telegram ID — только число до 52 бит', () => {
  assert.equal(telegramReady(' 5093118422 '), true);
  assert.equal(telegramReady('4503599627370495'), true);
  assert.equal(telegramReady('4503599627370496'), false);
  assert.equal(telegramReady('0'), false);
  assert.equal(telegramReady('@alex_new'), false);
  assert.equal(telegramReady('12 34'), false);
  assert.equal(telegramReady(''), false);
});

test('заголовок и строка владельца', () => {
  assert.equal(ownerTitle(owner()), 'Алексей М.');
  assert.equal(ownerTitle(owner({ name: '  ' })), 'Клиент №2817');
  assert.equal(ownerTitle(owner({ name: null, email: 'kireevigor13@gmail.com' })), 'kireevigor13');
  assert.equal(ownerLine(owner(), NOW), '@alex_new · №2817 · с 28 ноября');
  assert.equal(ownerLine(owner({ telegram_username: null, created_at: '2025-03-02T10:00:00Z', blocked: true }), NOW), '№2817 · с 2 марта 2025 · заблокирован');
});

test('подписки владельца по статусам', () => {
  const lines = subscriptionLines(
    owner({
      subscriptions: [
        { id: 1, tariff_name: 'Пробный', kind: 'trial', status: 'trial', expire_at: '2026-12-03T10:00:00Z' },
        { id: 2, tariff_name: 'Стандарт', kind: 'paid', status: 'active', expire_at: '2027-01-19T10:00:00Z' },
        { id: 3, tariff_name: null, kind: 'paid', status: 'expired', expire_at: '2026-11-02T10:00:00Z' },
        { id: 4, tariff_name: 'Макс', kind: 'paid', status: 'limited', expire_at: null },
      ],
    }),
    NOW,
  );
  assert.deepEqual(lines, ['пробный период до 3 декабря', 'Стандарт до 19 января 2027', 'Подписка, истекла 2 ноября', 'Макс, трафик исчерпан']);
});

test('что останется у второго аккаунта', () => {
  assert.deepEqual(leftBehind(owner({ closes: true }), 'telegram'), {
    text: 'Кроме этого Telegram у аккаунта №2817 ничего нет: после переноса он закроется.',
    warn: false,
  });
  assert.equal(leftBehind(owner(), 'email').warn, true);
  assert.match(leftBehind(owner(), 'email').text, /войти будет нельзя/);
  const kept = leftBehind(owner({ other_logins: ['email', 'google'] }), 'telegram');
  assert.equal(kept.warn, false);
  assert.match(kept.text, /входить в него можно будет по почте или через Google\.$/);
  assert.equal(otherLogins(owner({ other_logins: ['telegram', 'apple'] })), 'Telegram, Apple');
});

test('куда переедет вход', () => {
  assert.match(arrival('telegram', 'Алексей Морозов'), /^Бот и мини-приложение под этим Telegram откроют аккаунт «Алексей Морозов»\./);
  assert.match(arrival('email', 'Алексей Морозов'), /Пароль для сайта переедет вместе с почтой/);
});

test('владелец из ответа 409', () => {
  assert.equal(ownerOf({ client_id: 5 }), null);
  assert.equal(ownerOf({ owner: { client_id: 5 } }), null);
  assert.equal(ownerOf({ owner: owner() })?.client_id, 2817);
});
