import { test } from 'node:test';
import assert from 'node:assert/strict';
import { hasTariff, subjectFor, tariffProblem, tariffSubject, tariffText, textFor } from './promo.ts';

const promo = { percent: 20, days: 7, repeat_days: 90 };

test('название тарифа встаёт в текст и тему на языке сообщения', () => {
  assert.equal(tariffText('Тариф <b>{tariff}</b> закончился, {tariff}', 'ru'), 'Тариф <b>🚀 Стандарт</b> закончился, 🚀 Стандарт');
  assert.equal(tariffText('Your {tariff} plan', 'en'), 'Your 🚀 Standard plan');
  assert.equal(tariffSubject('{tariff} закончился', 'ru'), '🚀 Стандарт закончился');
  assert.equal(tariffText('Без подстановки {tarif}', 'ru'), 'Без подстановки {tarif}');
});

test('в адресе ссылки название закодировано', () => {
  assert.equal(
    tariffText('<a href="https://example.com/?t={tariff}">{tariff}</a>', 'en'),
    '<a href="https://example.com/?t=%F0%9F%9A%80%20Standard">🚀 Standard</a>',
  );
});

test('тариф и промокод подставляются вместе', () => {
  const sample = { promo, tariff: true, locale: 'ru' };
  assert.equal(textFor('{tariff}: {promo}', sample), '🚀 Стандарт: <code>SALE-ПРИМЕР</code>');
  assert.equal(subjectFor('{tariff} −{discount}', sample), '🚀 Стандарт −20%');
  assert.equal(textFor('{tariff}', { promo: null, tariff: true, locale: 'ru' }), '🚀 Стандарт');
  assert.equal(textFor('{tariff}', { promo: null, tariff: false, locale: 'ru' }), '{tariff}');
});

test('у события без подписки подстановка не годится', () => {
  assert.equal(tariffProblem(true, 'Тема', '{tariff}'), null);
  assert.equal(tariffProblem(false, 'Тема', 'Текст'), null);
  assert.match(tariffProblem(false, '{tariff}', 'Текст'), /нет подписки/);
  assert.ok(hasTariff('', 'Про {tariff}'));
});
