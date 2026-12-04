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

const { afterNote } = await import('./landingModel.ts');

test('точка перед «Во всех вариантах» ставится, только если описание не кончается знаком', () => {
  const stop = [
    'Скидка -5%',
    '<b>Скидка -20%</b>',
    'Тариф «Семья»',
    'Оплата в <a href="https://t.me/bot">боте</a>',
    'Версия <code>2.1</code>',
  ];
  for (const note of stop) {
    assert.equal(afterNote(note), '. ', note);
  }
  const ended = [
    'Оплата в боте.',
    'Скидка!',
    'Подходит для семьи?',
    'И это не всё…',
    'Подробнее в боте...',
    '<b>Скидка -20%!</b>',
    'Оплата в <a href="https://t.me/bot">боте</a>.',
    '<i>Подарок. </i>',
    'Пишите «спасибо».',
    'Он ответил: «Спасибо.»',
    '(Только для новых клиентов.)',
    'Отзыв: «Это „лучший“ тариф!»',
    '&quot;Готово.&quot;',
  ];
  for (const note of ended) {
    assert.equal(afterNote(note), ' ', note);
  }
});
