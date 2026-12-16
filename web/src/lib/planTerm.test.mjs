import { test } from 'node:test';
import assert from 'node:assert/strict';
import { daysInName, planWithTerm, sampleTitle, subscriptionTitle } from './planTerm.ts';

test('срок в названии тарифа узнаётся на русском и английском', () => {
  for (const [name, days] of [
    ['1 месяц', 30],
    ['1 мес.', 30],
    ['3 месяца', 91],
    ['Премиум 12 месяцев', 365],
    ['Три месяца', 91],
    ['Месяц', 30],
    ['VPN на год', 365],
    ['Полгода', 183],
    ['30 дней', 30],
    ['7дней', 7],
    ['2 недели', 14],
    ['1 month', 30],
    ['Pro 1 Year', 365],
  ]) {
    assert.equal(Math.round(daysInName(name) ?? 0), days, name);
  }
});

test('обычные названия тарифов сроком не считаются', () => {
  for (const name of ['Стандарт', 'Максимальный', 'Новый год', 'Тариф 3', '10 устройств', 'Семья 5', 'Хит месяца', 'Год дракона', 'Daily', '']) {
    assert.equal(daysInName(name), null, name);
  }
});

test('название подписки не повторяет срок, который уже есть в названии тарифа', () => {
  assert.equal(subscriptionTitle('1 месяц', '1 месяц'), '1 месяц');
  assert.equal(subscriptionTitle('1 месяц', '3 месяца'), '1 месяц');
  assert.equal(subscriptionTitle('Премиум 3 месяца', '3 месяца'), 'Премиум 3 месяца');
  assert.equal(subscriptionTitle('Стандарт', '1 месяц'), 'Стандарт · 1 месяц');
  assert.equal(subscriptionTitle('Стандарт', null), 'Стандарт');
});

test('в примере на лендинге тариф со своим сроком не склеивается с тремя месяцами', () => {
  assert.equal(sampleTitle('1 месяц', '3 месяца'), '3 месяца');
  assert.equal(sampleTitle('Стандарт', '3 месяца'), 'Стандарт · 3 месяца');
  assert.equal(sampleTitle(null, '3 месяца'), '3 месяца');
});

test('в оплате и истории повтор убирается, а другой срок остаётся виден', () => {
  assert.equal(planWithTerm('1 месяц', '1 месяц', 30), '1 месяц');
  assert.equal(planWithTerm('30 дней', '1 месяц', 31), '30 дней');
  assert.equal(planWithTerm('Год', '12 месяцев', 365), 'Год');
  assert.equal(planWithTerm('1 месяц', '3 месяца', 90), '1 месяц · 3 месяца');
  assert.equal(planWithTerm('Стандарт', '1 месяц', 30), 'Стандарт · 1 месяц');
  assert.equal(planWithTerm('Стандарт', null, null), 'Стандарт');
});
