import { test } from 'node:test';
import assert from 'node:assert/strict';
import { lines, merged, runLabel, summary, targets } from './reissueAll.ts';

const rows = [
  { id: 4, tariff: 'Стандарт', current: 'a', problem: null },
  { id: 7, tariff: null, current: 'b', problem: null },
  { id: 9, tariff: 'Премиум', current: null, problem: 'нет пользователя Remnawave' },
];
const result = (id, status, extra = {}) => ({ id, status, url: status === 'changed' ? `https://example.com/${id}` : null, problem: null, sent: false, ...extra });

test('сначала меняем все, где известна нынешняя ссылка', () => {
  assert.deepEqual(targets(rows, []), [
    { id: 4, current: 'a' },
    { id: 7, current: 'b' },
  ]);
  assert.equal(runLabel(2, false), 'Выпустить 2 новые ссылки');
  assert.equal(runLabel(0, false), 'Выпустить новые ссылки');
  assert.deepEqual(
    lines(rows, []).map((line) => [line.title, line.text, line.tone]),
    [
      ['Подписка 1 · Стандарт', 'ссылка сменится', 'muted'],
      ['Подписка 2', 'ссылка сменится', 'muted'],
      ['Подписка 3 · Премиум', 'нет пользователя Remnawave', 'warn'],
    ],
  );
});

test('повтор берёт только несменившиеся и дополняет отчёт', () => {
  const first = [result(4, 'changed', { sent: true }), result(7, 'failed', { problem: 'Remnawave не отвечает' })];
  assert.deepEqual(targets(rows, first), [{ id: 7, current: 'b' }]);
  assert.equal(runLabel(1, true), 'Повторить для оставшихся (1)');
  assert.equal(summary(first, 1), 'Сменилось: 1, осталось: 1. У оставшихся старые ссылки пока работают.');
  assert.deepEqual(
    lines(rows, first).map((line) => [line.title, line.text]),
    [
      ['Подписка 2', 'не сменилась: Remnawave не отвечает'],
      ['Подписка 3 · Премиум', 'нет пользователя Remnawave'],
      ['Подписка 1 · Стандарт', 'новая ссылка выпущена, отправлена клиенту'],
    ],
  );
  const all = merged(first, [result(7, 'already')]);
  assert.deepEqual(targets(rows, all), []);
  assert.equal(all.length, 2);
  assert.equal(summary(all, 0), 'Готово: 2 подписки с новыми ссылками.');
});

test('сменившаяся без отключения устройств считается сменившейся', () => {
  const partly = [result(4, 'changed_partly', { problem: 'нет ответа' })];
  assert.deepEqual(targets(rows, partly), [{ id: 7, current: 'b' }]);
  assert.equal(lines(rows, partly)[0].tone, 'warn');
});
