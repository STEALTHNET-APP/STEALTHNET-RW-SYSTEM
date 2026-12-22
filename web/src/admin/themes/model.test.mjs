import assert from 'node:assert/strict';
import { test } from 'node:test';
import { rejectionOf } from '../rejection.ts';
import { shownTheme, zipProblem } from './model.ts';

const limits = { archive_bytes: 10 * 1024 * 1024 };
const current = { id: 'now', scope: 'mini' };

test('превью показывает новую тему или то, что видят клиенты', () => {
  const view = { draft: { id: 'new' }, current, previous: null, limits };
  assert.equal(shownTheme(view, true, 'pay'), 'new');
  assert.equal(shownTheme(view, false, 'pay'), 'none');
  assert.equal(shownTheme(view, false, 'mini'), 'now');
  assert.equal(shownTheme({ ...view, current: { ...current, scope: 'all' } }, false, 'pay'), 'now');
  assert.equal(shownTheme({ ...view, draft: null, current: null }, true, 'mini'), 'none');
});

test('архив проверяется до загрузки', () => {
  assert.equal(zipProblem({ name: 'Тема.ZIP', size: 10 }, limits.archive_bytes), null);
  assert.match(zipProblem({ name: 'theme.rar', size: 10 }, limits.archive_bytes), /ZIP/);
  assert.match(zipProblem({ name: 'a.zip', size: 0 }, limits.archive_bytes), /пустой/);
  assert.match(zipProblem({ name: 'a.zip', size: limits.archive_bytes + 1 }, limits.archive_bytes), /10/);
});

test('список ошибок разбирается из ответа', () => {
  const problems = [{ file: 'theme.json', place: 'name', text: 'x' }, { file: 1 }, null];
  assert.deepEqual(rejectionOf({ problems, total: 30 }, 'a.zip'), { archive: 'a.zip', problems: [problems[0]], total: 30 });
  assert.equal(rejectionOf({}, 'a.zip'), null);
});
