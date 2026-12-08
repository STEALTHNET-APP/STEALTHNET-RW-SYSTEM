import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanName, suggestName } from './templateName.ts';

const LONG = 'Ночью проведём плановые работы на серверах в Нидерландах, Германии и Финляндии';

test('название шаблона без лишних пробелов', () => {
  assert.equal(cleanName('  Плановые \n работы\t '), 'Плановые работы');
  assert.equal(cleanName(' \n '), '');
});

test('подсказка названия: первое предложение первой строки без разметки', () => {
  assert.equal(suggestName('\n\n<b>Запустили бота поддержки.</b> Пишите туда.\nВторая строка', null, 80), 'Запустили бота поддержки');
  assert.equal(suggestName('Цены &amp; тарифы: что нового', null, 80), 'Цены & тарифы');
  assert.equal(suggestName('   \n  ', null, 80), '');
});

test('подсказка названия: тема письма важнее текста', () => {
  assert.equal(suggestName('Текст', '  Новые   серверы ', 80), 'Новые серверы');
  assert.equal(suggestName('Текст', '   ', 80), 'Текст');
});

test('подсказка названия: длинная строка режется по слову', () => {
  assert.equal(suggestName(LONG, null, 80), 'Ночью проведём плановые работы на серверах в Нидерландах');
  assert.equal(suggestName(LONG, null, 30), 'Ночью проведём плановые');
  assert.equal(suggestName('Слово'.repeat(20), null, 80).length, 60);
});
