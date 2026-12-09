import { test } from 'node:test';
import assert from 'node:assert/strict';
import { activeView, changedView, cleanViewName, exportFileName, exportPath, viewQuery } from './viewQuery.ts';

const view = (id, query) => ({ id, name: `Набор ${id}`, query, created_at: '', updated_at: '' });

test('набор узнаётся при любом порядке условий в адресе', () => {
  const views = [view(1, 'ends=7&autorenew=no&sort=days_left_asc'), view(2, 'status=active')];
  assert.equal(activeView(views, new URLSearchParams('sort=days_left_asc&autorenew=no&ends=7'))?.id, 1);
  assert.equal(activeView(views, new URLSearchParams('status=active&q=')), views[1]);
  assert.equal(activeView(views, new URLSearchParams('status=active&ends=7')), null);
  assert.equal(activeView(views, new URLSearchParams('')), null);
  assert.equal(viewQuery(new URLSearchParams('q=%D0%98%D0%B2%D0%B0%D0%BD&b=2&a=1')), 'a=1&b=2&q=%D0%98%D0%B2%D0%B0%D0%BD');
});

test('изменённый после выбора набор замечается', () => {
  const base = view(3, 'ends=7');
  assert.equal(changedView(base, new URLSearchParams('ends=7')), false);
  assert.equal(changedView(base, new URLSearchParams('ends=14')), true);
  assert.equal(changedView(null, new URLSearchParams('ends=14')), false);
});

test('название набора без лишних пробелов и не длиннее 60 символов', () => {
  assert.equal(cleanViewName('  Истекают   без\tавтопродления '), 'Истекают без автопродления');
  assert.equal(cleanViewName('я'.repeat(80)).length, 60);
});

test('выгрузка берёт отбор списка без постраничных полей', () => {
  const search = new URLSearchParams('limit=50&after=10&after_key=3&q=ivan&status=active&from=2026-12-01T00%3A00%3A00.000Z');
  assert.equal(exportPath('csv', search), '/api/admin/clients/export?q=ivan&status=active&from=2026-12-01T00%3A00%3A00.000Z&format=csv');
  assert.equal(exportPath('json', new URLSearchParams('format=csv')), '/api/admin/clients/export?format=json');
  assert.equal(exportFileName('json', new Date(2026, 11, 9, 23, 30)), 'clients-2026-12-09.json');
});
