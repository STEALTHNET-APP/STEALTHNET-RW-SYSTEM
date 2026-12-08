import { test } from 'node:test';
import assert from 'node:assert/strict';
import { archiveProblem, archiveUrl, fileSize, mainPage } from './model.ts';

const limits = { archive_bytes: 20 * 1024 * 1024, site_bytes: 20 * 1024 * 1024, files: 1000 };
const archive = { version: 'v1', name: 'site.zip', files: 3, bytes: 10, uploaded_at: '2026-12-08T10:00:00Z', skipped: [], skipped_total: 0 };

test('размер архива по-русски', () => {
  assert.equal(fileSize(512), '512 Б');
  assert.equal(fileSize(1536), '1,5 КБ');
  assert.equal(fileSize(20 * 1024 * 1024), '20 МБ');
  assert.equal(fileSize(1.25 * 1024 * 1024), '1,3 МБ');
});

test('на главной лендинг, свой сайт или кабинет', () => {
  assert.equal(mainPage(true, { enabled: true, archive }), 'landing');
  assert.equal(mainPage(false, { enabled: true, archive }), 'own');
  assert.equal(mainPage(false, { enabled: true, archive: null }), 'cabinet');
  assert.equal(mainPage(false, { enabled: false, archive }), 'cabinet');
  assert.equal(mainPage(false, null), 'cabinet');
});

test('архив проверяется до отправки', () => {
  assert.equal(archiveProblem({ name: 'site.ZIP', size: 10 }, limits), null);
  assert.match(archiveProblem({ name: 'site.rar', size: 10 }, limits), /zip-архив/);
  assert.equal(archiveProblem({ name: 'site.zip', size: 0 }, limits), 'Файл пустой');
  assert.match(archiveProblem({ name: 'site.zip', size: limits.archive_bytes + 1 }, limits), /больше 20/);
});

test('имя архива уходит в адрес закодированным', () => {
  assert.equal(archiveUrl('мой сайт&v=2.zip'), '/api/admin/settings/own-site/archive?name=%D0%BC%D0%BE%D0%B9%20%D1%81%D0%B0%D0%B9%D1%82%26v%3D2.zip');
});
