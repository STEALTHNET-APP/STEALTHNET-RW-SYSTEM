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

const { anyOn, fieldProblem, hoursText, leadText, monthText, nowText, numberOf, offText, people, rulesOf, resumeText, scoreText, stepNote, stepTitle } =
  await import('./shareMeasures.ts');

const plain = (text) => text?.replaceAll('\u00a0', ' ');
const rules = (over = {}) => ({ score: 80, warn: false, drop: false, suspend: false, hours: 24, pause_hours: 24, spare_paying: true, hourly: 20, ...over });
const preview = (over = {}) => ({ confirm: true, now: 0, now_paying: 0, month: 0, month_paying: 0, clients: [], ...over });

test('сроки пишутся по-русски', () => {
  assert.deepEqual([1, 12, 24, 48, 120, 36].map((h) => plain(hoursText(h))), ['1 час', '12 часов', 'сутки', '2 дня', '5 дней', '36 часов']);
});

test('подпись объясняет, когда действуют меры', () => {
  assert.equal(anyOn(rules()), false);
  assert.equal(leadText(rules()), 'Пока ничего: панель только показывает подозрения');
  assert.equal(plain(leadText(rules({ warn: true }))), 'Для подписок, у которых 80 баллов и больше');
  assert.equal(plain(leadText(rules({ drop: true, score: 51 }))), 'Для подписок, у которых 51 балл и больше');
});

test('ступень знает, что было перед ней', () => {
  assert.equal(stepNote('warn', rules()), 'Сообщение в бот или на почту');
  assert.equal(stepNote('drop', rules()), 'Сразу, без предупреждения');
  assert.equal(stepNote('drop', rules({ warn: true })), 'Если через сутки после предупреждения повторится');
  assert.equal(plain(stepNote('suspend', rules({ warn: true, pause_hours: 72 }))), 'Если через 3 дня после предупреждения повторится. Потом доступ вернётся сам');
  assert.equal(stepNote('suspend', rules({ warn: true, drop: true })), 'Если через сутки после сброса повторится. Потом доступ вернётся сам');
  assert.equal(stepNote('suspend', rules()), 'Сразу, без предупреждения. Потом доступ вернётся сам');
  assert.equal(plain(stepTitle('suspend', rules({ hours: 12 }))), 'Выключить подписку на 12 часов');
});

test('вопрос называет число клиентов и платящих', () => {
  assert.equal(nowText(preview()), 'Прямо сейчас никого не заденет.');
  assert.equal(plain(nowText(preview({ now: 3, now_paying: 2 }))), 'Прямо сейчас заденет 3 клиентов, из них платят 2');
  assert.equal(plain(nowText(preview({ now: 3 }))), 'Прямо сейчас заденет 3 клиентов, платящих среди них нет');
  assert.equal(plain(nowText(preview({ now: 2, now_paying: 2 }))), 'Прямо сейчас заденет 2 клиентов, все платят');
  assert.equal(plain(nowText(preview({ now: 1 }))), 'Прямо сейчас заденет 1 клиента на пробном периоде');
  assert.equal(plain(nowText(preview({ now: 1, now_paying: 1 }))), 'Прямо сейчас заденет 1 клиента, который платит');
  assert.equal(monthText(preview()), 'За 30 дней таких клиентов не было.');
  assert.equal(plain(monthText(preview({ month: 21, month_paying: 1 }))), 'За 30 дней мера коснулась бы 21 клиента, из них платит 1.');
});

test('клиента с двумя подписками называем один раз', () => {
  const target = (subscription_id, client_id) => ({ subscription_id, client_id, client: null, score: 90, paying: true });
  const found = people(preview({ now: 4, clients: [target(1, 7), target(2, 7), target(3, 8), target(4, 9)] }), 2);
  assert.deepEqual(found.list.map((t) => t.client_id), [7, 8]);
  assert.equal(found.more, 2);
});

test('выключенные подписки и очередь', () => {
  assert.equal(offText({ ...rules(), suspended: 0 }), null);
  assert.equal(plain(offText({ ...rules(), suspended: 1 })), 'Сейчас выключена 1 подписка: доступ вернётся в течение пары минут.');
  assert.equal(plain(offText({ ...rules(), suspended: 3 })), 'Сейчас выключено 3 подписки: доступ вернётся в течение пары минут.');
  assert.equal(plain(resumeText(21)), 'При следующей проверке они коснутся 21 клиента.');
  assert.equal(resumeText(0), 'Сейчас они никого не коснутся.');
});

test('порог показывает, сколько клиентов его набрали', () => {
  const list = [
    { threshold: 75, clients: 4, paying: 3 },
    { threshold: 80, clients: 1, paying: 0 },
    { threshold: 85, clients: 0, paying: 0 },
  ];
  assert.equal(plain(scoreText(list, 75)), 'За 30 дней столько баллов набрали 4 клиента, из них платят 3');
  assert.equal(plain(scoreText(list, 80)), 'За 30 дней столько баллов набрал 1 клиент на пробном периоде');
  assert.equal(scoreText(list, 85), 'За 30 дней столько баллов никто не набрал');
});

test('поля принимают только числа из пределов', () => {
  assert.deepEqual([' 24 ', '', '2.5', '-1', '12345'].map(numberOf), [24, null, null, null, null]);
  assert.equal(fieldProblem('hours', 24), null);
  assert.equal(fieldProblem('hours', 721), '«На сколько выключать»: целое число от 1 до 720');
  assert.equal(fieldProblem('hourly', null), '«Новых нарушителей в час»: целое число от 1 до 500');
});

test('в сохранение уходят только правила', () => {
  assert.deepEqual(rulesOf({ ...rules({ warn: true }), halted_at: null, waiting: 0, suspended: 2, month: [], since: null }), rules({ warn: true }));
});
