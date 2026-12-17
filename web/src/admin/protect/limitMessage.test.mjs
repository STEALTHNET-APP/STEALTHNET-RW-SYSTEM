import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { commonOf, draftProblem, fillText, followCommon, messageProblem, sampleText, sampleValues, startOwn, windowEnd } = await import('./limitMessage.ts');

const vars = (...names) => names.map((name) => ({ name, hint: name }));
const WARNING = { title: 'Превышен порог трафика', ru: '{when} прошло {used}, порог {limit} {per}.', en: '{when} {used} of {limit} {per}.', vars: vars('when', 'used', 'limit', 'per') };
const PLAN = { ...WARNING, vars: [...WARNING.vars, ...vars('tariff', 'sub_index')] };
const RESTRICTED = { title: 'Доступ ограничен', ru: 'Доступ ограничен до {until}.', en: 'Restricted until {until}.', vars: vars('when', 'used', 'limit', 'per', 'until') };
const at = (text) => new Date(text);
const plain = (text) => text.replace(/\u00a0/g, ' ');

test('общий текст зависит от того, ограничивает ли правило доступ', () => {
  const texts = { warning: WARNING, restricted: RESTRICTED };
  assert.equal(commonOf(texts, 'none'), WARNING);
  assert.equal(commonOf(texts, 'disable'), RESTRICTED);
  assert.equal(commonOf(texts, 'squad'), RESTRICTED);
});

test('окно заканчивается в полночь или в понедельник по часам панели', () => {
  const day = (period, offset, now) => windowEnd(period, offset, at(now)).toISOString().slice(0, 10);
  assert.equal(day('day', 0, '2026-12-15T22:30:00Z'), '2026-12-16');
  assert.equal(day('day', 180, '2026-12-15T22:30:00Z'), '2026-12-17');
  assert.equal(day('week', 0, '2026-12-15T10:00:00Z'), '2026-12-21');
  assert.equal(day('week', 0, '2026-12-20T23:59:00Z'), '2026-12-21');
  assert.equal(day('week', 180, '2026-12-20T21:30:00Z'), '2026-12-28');
  assert.equal(day('day', 0, '2026-12-31T08:00:00Z'), '2027-01-01');
});

test('пример сообщения собирается из порога и окна правила', () => {
  const look = { period: 'day', gb: 50, offset: 0, now: at('2026-12-15T10:00:00Z') };
  const ru = sampleValues(look, 'ru');
  assert.equal(plain(fillText(WARNING.ru, ru)), 'Сегодня прошло 56 ГБ, порог 50 ГБ в сутки.');
  assert.equal(fillText(RESTRICTED.ru, ru), 'Доступ ограничен до 16.12 в 00:00.');
  const en = sampleValues({ ...look, period: 'week', gb: 2.5 }, 'en');
  assert.equal(plain(fillText(WARNING.en, en)), 'This week 2.8 GB of 2.5 GB per week.');
  assert.equal(fillText(RESTRICTED.en, en), 'Restricted until 21 December, 00:00.');
  assert.equal(plain(sampleValues({ ...look, gb: Number.NaN }, 'ru').limit), '100 ГБ');
});

test('в примере заполняются только подстановки этого сообщения', () => {
  const look = { period: 'day', gb: 100, offset: 180, now: new Date('2026-12-15T10:00:00Z') };
  const text = '{limit} {per}, снова с {until}';
  assert.equal(plain(sampleText(text, WARNING.vars, look, 'ru')), '100 ГБ в сутки, снова с {until}');
  assert.equal(sampleText('{user}, №{id}', [{ name: 'user', hint: '' }, { name: 'id', hint: '' }], look, 'ru'), '@morozov_a, №42');
  assert.equal(plain(sampleText(text, RESTRICTED.vars, look, 'ru')), '100 ГБ в сутки, снова с 16.12 в 00:00');
});

test('неизвестная подстановка остаётся видна, а проверка её называет', () => {
  assert.equal(fillText('Лимит {limit}, {foo}', { limit: '5' }), 'Лимит 5, {foo}');
  assert.equal(messageProblem('До {until}', { vars: WARNING.vars, max: 100 }), 'подстановки {until} здесь нет, можно: {when}, {used}, {limit}, {per}');
  assert.equal(messageProblem('До {until}', { vars: RESTRICTED.vars, max: 100 }), null);
  assert.equal(messageProblem('абвгд', { vars: WARNING.vars, max: 4 }), 'длиннее 4 знаков');
  assert.notEqual(messageProblem('<b>жирный', { vars: WARNING.vars, max: 100 }), null);
  assert.equal(messageProblem('<b>жирный</b>', { vars: WARNING.vars, max: 100 }), null);
});

test('свой текст обязателен на русском, а ошибка указывает язык', () => {
  const check = (draft) => draftProblem({ own: true, ru: '', en: '', ...draft }, { vars: WARNING.vars, max: 100 });
  assert.equal(check({ own: false }), null);
  assert.equal(check({ en: 'Only English' })?.lang, 'ru');
  assert.equal(check({ ru: 'Меньше качайте' }), null);
  assert.equal(check({ ru: 'До {until}' })?.lang, 'ru');
  assert.equal(check({ ru: 'Меньше качайте', en: 'Until {until}' })?.lang, 'en');
});

test('свой текст начинается с общего и меняется вместе с ним, пока его не правили', () => {
  const empty = { own: false, ru: '', en: '' };
  const started = startOwn(empty, WARNING);
  assert.deepEqual(started, { own: true, ru: WARNING.ru, en: '' });
  assert.deepEqual(startOwn({ ...empty, ru: 'Мой текст' }, WARNING), { own: true, ru: 'Мой текст', en: '' });
  assert.equal(startOwn(empty, null).ru, '');
  assert.equal(followCommon(started, WARNING, RESTRICTED).ru, RESTRICTED.ru);
  const edited = { ...started, ru: 'Мой текст' };
  assert.equal(followCommon(edited, WARNING, RESTRICTED), edited);
});

test('со своим сроком пример называет время через столько часов', () => {
  const look = { period: 'week', gb: 50, offset: 180, now: at('2026-12-15T10:30:00Z'), hold: 72 };
  assert.equal(sampleValues(look, 'ru').until, '18.12 в 13:30');
  assert.equal(sampleValues({ ...look, hold: null }, 'ru').until, '21.12 в 00:00');
});

test('название тарифа и номер подписки видны в примере и проходят проверку', () => {
  const look = { period: 'day', gb: 50, offset: 0, now: at('2026-12-15T10:00:00Z') };
  const text = '<b>{tariff}</b>, подписка №{sub_index}: {used}';
  assert.equal(messageProblem(text, { vars: PLAN.vars, max: 100 }), null);
  assert.equal(plain(sampleText(text, PLAN.vars, look, 'ru')), '<b>🚀 Стандарт</b>, подписка №1: 56 ГБ');
  assert.equal(sampleText('{tariff} #{sub_index}', PLAN.vars, look, 'en'), '🚀 Standard #1');
});
