import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (err) {
      if (specifier.startsWith('.')) {
        return next(`${specifier}.ts`, context);
      }
      throw err;
    }
  },
});

const { answeredText, blankDraft, botView, draftProblem, exportUrl, freshKey, kindText, resultText, tryCard, whenText, withKind, writeTo } = await import('./survey.ts');

const limits = { questions: 5, options_min: 2, options_max: 8, question: 300, note: 300, option: 64, thanks: 500, title: 80, days: 365, pause: 365, answer_days: 14, words: 1000 };
const text = (ru, en = '') => ({ ru, en });
const choice = (key, ru) => ({ key, title: text(ru) });
const body = () => ({
  questions: [
    { key: 'a', kind: 'single', text: text('Оценка?', 'Score?'), note: text('5 — отлично'), options: ['1', '2', '3'].map((n) => choice(`s${n}`, n)), required: true },
    { key: 'b', kind: 'multi', text: text('Что нравится?'), note: text(''), options: [choice('x', 'Скорость'), choice('y', 'Цена')], required: false },
    { key: 'c', kind: 'text', text: text('Что улучшить?'), note: text(''), options: [], required: false },
  ],
  thanks: text('Спасибо'),
});
const draft = () => ({ title: 'Первый месяц', occasion: 'first_purchase', days: 30, body: body() });

test('новый опрос сразу можно сохранить', () => {
  assert.equal(draftProblem(blankDraft(), limits), null);
});

test('ключи вопросов и вариантов не повторяются и годятся серверу', () => {
  const keys = Array.from({ length: 200 }, freshKey);
  assert.equal(new Set(keys).size, 200);
  assert.ok(keys.every((key) => /^[a-z0-9_]{1,16}$/.test(key)));
});

test('подсказка называет вопрос, в котором ошибка', () => {
  assert.equal(draftProblem(draft(), limits), null);
  assert.deepEqual(draftProblem({ ...draft(), title: ' ' }, limits), { text: 'Напишите название', question: null });
  assert.match(draftProblem({ ...draft(), days: Number.NaN }, limits).text, /от 1 до 365/);
  assert.equal(draftProblem({ ...draft(), days: Number.NaN, occasion: 'manual' }, limits), null);
  const same = draft();
  same.body.questions[1].options[1].title.ru = ' скорость ';
  assert.deepEqual(draftProblem(same, limits), { text: 'Вопрос 2: варианты ответа повторяются', question: 1 });
  const empty = draft();
  empty.body.questions[2].text.ru = '';
  assert.deepEqual(draftProblem(empty, limits), { text: 'Вопрос 3: напишите текст', question: 2 });
});

test('в боте короткие варианты стоят в один ряд, отказ есть только у первого вопроса', () => {
  const first = botView(body(), 0, 'ru');
  assert.deepEqual(first.rows, [['1', '2', '3'], ['Не сейчас'], ['Больше не присылать опросы']]);
  const second = botView(body(), 1, 'ru');
  assert.deepEqual(second.rows, [['Скорость'], ['Цена'], ['Готово'], ['Пропустить']]);
  assert.equal(second.note, 'Можно выбрать несколько.');
  assert.deepEqual(botView(body(), 2, 'ru').rows, [['Пропустить']]);
  assert.equal(botView(body(), 0, 'en').text, 'Score?');
});

test('проверка на себе идёт по вопросам и кончается', () => {
  assert.equal(tryCard(body(), 0, 'ru', 1000).row, true);
  assert.equal(tryCard(body(), 1, 'ru', 1000).number, 2);
  assert.equal(tryCard(body(), 3, 'ru', 1000), null);
});

test('смена вида ответа не оставляет вопрос без вариантов', () => {
  const question = body().questions[2];
  assert.equal(withKind(question, 'multi').options.length, 2);
  assert.equal(withKind(body().questions[1], 'text').options.length, 0);
});

test('итоги объясняют сумму больше ста процентов', () => {
  const count = (kind, answered, counts) => ({ key: 'a', kind, text: '', answered, removed: false, options: counts.map((n, i) => ({ key: `k${i}`, title: '', count: n, removed: false })) });
  assert.equal(answeredText(count('single', 37, [30, 7])), 'Ответили 37');
  assert.match(answeredText(count('multi', 33, [21, 18])), /больше 100 %/);
  assert.equal(answeredText(count('text', 12, [])), 'Написали 12');
  assert.equal(answeredText(count('text', 0, [])), 'Ответов пока нет');
});

test('список подписан словами', () => {
  assert.equal(whenText({ occasion: 'first_purchase', days: 21 }).replace(/\u00a0/g, ' '), 'Через 21 день после первой покупки');
  assert.equal(resultText(120, 37, true), 'Ответили 37 из 120');
  assert.equal(resultText(0, 0, false), 'Черновик');
  assert.equal(kindText({ kind: 'multi', required: true }), 'Несколько вариантов, обязательный');
});

test('ссылки ведут в файл и в рассылку', () => {
  assert.equal(exportUrl(4, '90'), '/api/admin/m/leaving/surveys/4/export?days=90');
  assert.equal(exportUrl(4, ''), '/api/admin/m/leaving/surveys/4/export');
  const link = new URL(writeTo(4, 'a', 's1', 'Плохо & дорого'), 'https://example.com');
  assert.equal(link.pathname, '/admin/m/broadcast/new');
  assert.equal(link.searchParams.get('reason'), 'Плохо & дорого');
});
