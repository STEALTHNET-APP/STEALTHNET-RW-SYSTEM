import { test } from 'node:test';
import assert from 'node:assert/strict';
import { lastDay, strayPlace, subjectSample, textSample } from './promo.ts';

const promo = { percent: 20, days: 7, repeat_days: 90 };
const now = new Date(2026, 11, 10, 15, 30);

test('код встаёт на место подстановки и копируется нажатием', () => {
  assert.equal(textSample('Скидка {discount}: {promo}, {until}', promo, 'ru', now), 'Скидка 20%: <code>SALE-ПРИМЕР</code>, до 17 декабря');
  assert.equal(textSample('<b>{promo}</b> valid {until}', promo, 'en', now), '<b><code>SALE-EXAMPLE</code></b> valid until December 17');
  assert.equal(subjectSample('Скидка {discount} {until}', promo, 'ru', now), 'Скидка 20% до 17 декабря');
});

test('без подстановки строка с кодом добавляется в конец', () => {
  assert.equal(
    textSample('Возвращайтесь ', promo, 'ru', now),
    'Возвращайтесь\n\nВаш промокод: <code>SALE-ПРИМЕР</code> — скидка 20%, действует до 17 декабря.',
  );
  assert.equal(textSample('Come back', promo, 'en', now), 'Come back\n\nYour promo code: <code>SALE-EXAMPLE</code> — 20% off, valid until December 17.');
  assert.equal(textSample('  ', promo, 'ru', now), '  ');
});

test('внутри моноширинного текста и адреса ссылки код без своей разметки', () => {
  assert.equal(textSample('<code>{promo}</code>', promo, 'ru', now), '<code>SALE-ПРИМЕР</code>');
  assert.equal(textSample('<pre>{promo}</pre> {promo}', promo, 'ru', now), '<pre>SALE-ПРИМЕР</pre> <code>SALE-ПРИМЕР</code>');
  assert.match(textSample('<a href="https://example.com/?p={promo}">тут</a>', promo, 'ru', now), /^<a href="https:\/\/example\.com\/\?p=SALE-ПРИМЕР">тут<\/a>\n\nВаш промокод/);
  assert.equal(textSample('{promo} {имя} {code}', promo, 'ru', now), '<code>SALE-ПРИМЕР</code> {имя} {code}');
});

test('подстановка без промокода находится в любом из текстов', () => {
  assert.equal(strayPlace('Привет', 'Скидка {discount}'), '{discount}');
  assert.equal(strayPlace('Привет', '{имя}'), null);
});

test('последний день считается через конец месяца', () => {
  assert.equal(lastDay(30, 'ru', now), '9 января');
  assert.equal(lastDay(1, 'en', now), 'December 11');
});
