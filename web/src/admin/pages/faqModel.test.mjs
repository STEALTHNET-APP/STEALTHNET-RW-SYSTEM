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

const { blankQuestion, canonical, questionProblem, sameFaq, setWords, untranslated } = await import('./faqModel.ts');

const limits = { items: 50, question: 200, answer: 2000 };
const item = (question, answer, on = true) => ({ on, question, answer });

test('пустой перевод не считается изменением', () => {
  const saved = { on: true, items: [item({ ru: 'Цена?' }, { ru: 'Сто' })] };
  const draft = { on: true, items: [item({ ru: 'Цена?', en: ' ' }, { ru: 'Сто', en: '' })] };
  assert.equal(sameFaq(saved, draft), true);
  assert.deepEqual(canonical(draft), saved);
});

test('порядок, видимость и выключатель считаются изменением', () => {
  const a = item({ ru: 'А' }, { ru: '1' });
  const b = item({ ru: 'Б' }, { ru: '2' });
  const saved = { on: false, items: [a, b] };
  assert.equal(sameFaq(saved, { on: false, items: [b, a] }), false);
  assert.equal(sameFaq(saved, { on: false, items: [a, { ...b, on: false }] }), false);
  assert.equal(sameFaq(saved, { on: true, items: [a, b] }), false);
});

test('незаполненный вопрос называется по месту', () => {
  assert.equal(questionProblem(blankQuestion(), limits), 'напишите вопрос');
  assert.equal(questionProblem(item({ ru: 'Есть' }, { ru: '<b> </b>' }), limits), 'напишите ответ');
  assert.equal(questionProblem(item({ ru: '', en: 'Price?' }, { ru: 'Сто' }), limits), 'напишите вопрос и на русском');
  assert.equal(questionProblem(item({ ru: 'Есть' }, { ru: '<b>Да' }), limits), 'в разметке ответа ошибка');
  assert.equal(questionProblem(item({ ru: 'Есть' }, { ru: 'Да', en: 'a'.repeat(2001) }), limits), 'английский: ответ слишком длинный');
  assert.equal(questionProblem(item({ ru: 'ж'.repeat(201) }, { ru: 'Да' }), limits), 'вопрос длиннее 200 знаков');
  assert.equal(questionProblem(item({ ru: 'Есть' }, { ru: '<b>Да</b>' }), limits), null);
});

test('перевод пишется рядом с русским текстом', () => {
  const words = setWords({ ru: 'Цена?' }, 'en', 'Price?');
  assert.deepEqual(words, { ru: 'Цена?', en: 'Price?' });
  assert.equal(untranslated(item(words, { ru: 'Сто' })), true);
  assert.equal(untranslated(item(words, { ru: 'Сто', en: 'Hundred' })), false);
});
