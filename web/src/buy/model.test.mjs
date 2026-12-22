import assert from 'node:assert/strict';
import { test } from 'node:test';
import { buyPath, emailFix, enterToken, pickFrom, pollPause } from './model.ts';

test('подсказывает правильный домен почты при опечатке', () => {
  assert.equal(emailFix('anna@gmial.com'), 'anna@gmail.com');
  assert.equal(emailFix('anna@gmal.com'), 'anna@gmail.com');
  assert.equal(emailFix('anna@gmaill.com'), 'anna@gmail.com');
  assert.equal(emailFix('anna@yandex.tu'), 'anna@yandex.ru');
  for (const fine of ['anna@gmail.com', 'anna@example.com', 'anna@bk.ru', 'anna@', '@gmial.com', 'anna']) {
    assert.equal(emailFix(fine), null, fine);
  }
});

test('тариф и срок берутся из адреса только целыми числами', () => {
  assert.deepEqual(pickFrom('?tariff=3&period=7'), { tariff: 3, period: 7 });
  for (const bad of ['', '?tariff=3', '?tariff=a&period=7', '?tariff=0&period=1', '?tariff=1.5&period=2']) {
    assert.equal(pickFrom(bad), null, bad);
  }
});

test('ссылка тарифа меняется только при включённой покупке без регистрации', () => {
  assert.equal(buyPath({ tariff: 3, period: 7 }, false), '/cabinet/pay?tariff=3&period=7');
  assert.equal(buyPath({ tariff: 3, period: 7 }, true), '/buy?tariff=3&period=7');
});

test('пропуск входа читается только из правильной ссылки', () => {
  assert.equal(enterToken(`#${'a'.repeat(64)}`), 'a'.repeat(64));
  assert.equal(enterToken('#abc'), null);
  assert.equal(enterToken(''), null);
});

test('страница заказа перестаёт опрашивать сервер, когда ждать нечего', () => {
  assert.equal(pollPause('waiting', null, 0), 3000);
  assert.equal(pollPause('preparing', null, 100), 10_000);
  assert.equal(pollPause('ready', 'queued', 1), 5000);
  assert.equal(pollPause('ready', 'sent', 1), null);
  assert.equal(pollPause('closed', null, 1), null);
});
