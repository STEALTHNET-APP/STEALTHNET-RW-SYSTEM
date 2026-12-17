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

const { mayPrice, ownPrice, parsePrice, priceNotes, priceText, tariffPrice } = await import('./devicePriceModel.ts');

const tariff = { id: 1, name: 'Стандарт', on_sale: true, devices: { included: 3, extra: { max: 5, monthly: { rub: 10000, usd: 150 }, monthly_stars: 60 } }, traffic: {} };
const notes = (extra) => priceNotes({ price: 5000, extra: 2, tariff, currency: 'RUB', options: true, stale: null, ...extra }).join(' ').replaceAll(' ', ' ');

test('пусто — цена тарифа, ноль — бесплатно, мусор не проходит', () => {
  assert.equal(parsePrice('', 'RUB'), null);
  assert.equal(parsePrice(' ', 'RUB'), null);
  assert.equal(parsePrice('0', 'RUB'), 0);
  assert.equal(parsePrice('1 250', 'RUB'), 125000);
  assert.equal(parsePrice('49.50', 'RUB'), undefined);
  assert.equal(parsePrice('1,5', 'USD'), 150);
  assert.equal(parsePrice('1.555', 'USD'), undefined);
  assert.equal(parsePrice('-5', 'RUB'), undefined);
  assert.equal(parsePrice('abc', 'USD'), undefined);
  assert.equal(parsePrice('99999999999', 'RUB'), undefined);
});

test('поле заполнено только ценой в валюте панели', () => {
  assert.equal(priceText({ minor: 5000, currency: 'RUB' }, 'RUB'), '50');
  assert.equal(priceText({ minor: 0, currency: 'RUB' }, 'RUB'), '0');
  assert.equal(priceText({ minor: 150, currency: 'USD' }, 'USD'), '1.50');
  assert.equal(priceText({ minor: 150, currency: 'USD' }, 'RUB'), '');
  assert.equal(ownPrice({ device_price: { minor: 150, currency: 'USD' } }, 'RUB'), null);
  assert.deepEqual(tariffPrice(tariff, 'USD'), { minor: 150, currency: 'USD' });
});

test('пробной подписке и подписке без тарифа цену не ставим', () => {
  assert.equal(mayPrice({ kind: 'paid' }, tariff), true);
  assert.equal(mayPrice({ kind: 'trial' }, tariff), false);
  assert.equal(mayPrice({ kind: 'paid' }, null), false);
});

test('подсказка говорит о доплате, звёздах и смене тарифа', () => {
  const text = notes();
  assert.match(text, /цена тарифа, 100 ₽/);
  assert.match(text, /За 2 доп\. устройства к продлению прибавится 100 ₽ за месяц/);
  assert.match(text, /Звёздами/);
  assert.match(text, /При смене тарифа своя цена сбросится/);
  assert.match(notes({ price: 0 }), /2 доп\. устройства продлятся без доплаты/);
  assert.match(notes({ extra: 0 }), /Сейчас доп\. устройств нет/);
  assert.match(notes({ options: false }), /выключен/);
  assert.doesNotMatch(notes({ price: null }), /сбросится/);
  assert.match(notes({ price: undefined }), /целыми рублями/);
  assert.match(notes({ price: null, stale: { minor: 150, currency: 'USD' } }), /\$1\.50, и сейчас не действует/);
});
