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

const { foundBy, foundClients, listFacts, listFileProblem, missingText } = await import('./listFile.ts');

const limits = { list_rows: 50_000, list_bytes: 5_000_000 };
const loaded = {
  list_id: 7,
  total: 3,
  rows: 8,
  by: { telegram: 2, email: 1, client: 0 },
  duplicates: 2,
  blocked: 0,
  missing: 2,
  missing_values: ['100200', 'nobody@example.com'],
  unread: 1,
  numeric: false,
};

test('список берётся из .csv и .txt в пределах размера', () => {
  assert.equal(listFileProblem({ name: 'clients.csv', size: 5_000_000 }, limits), null);
  assert.equal(listFileProblem({ name: 'Клиенты.TXT', size: 10 }, limits), null);
  assert.match(listFileProblem({ name: 'clients.csv', size: 5_000_001 }, limits), /^Файл больше 5 МБ/);
  assert.match(listFileProblem({ name: 'clients.xlsx', size: 10 }, limits), /CSV/);
  assert.match(listFileProblem({ name: 'photo.png', size: 10 }, limits), /\.csv или \.txt/);
  assert.match(listFileProblem({ name: 'clients.csv', size: 0 }, limits), /пустой/);
});

test('итог списка показывает найденных, повторы и ненайденных', () => {
  assert.deepEqual(
    listFacts(loaded).map((fact) => [fact.title, fact.value]),
    [
      ['Найдено', 3],
      ['Не найдено', 2],
      ['Повторы', 2],
      ['Не прочитано', 1],
    ],
  );
  assert.equal(listFacts({ ...loaded, unread: 0 }).length, 3);
  assert.equal(foundBy(loaded), 'Найдено по Telegram ID 2, по почте 1');
  assert.equal(foundBy({ ...loaded, by: { telegram: 0, email: 0, client: 0 } }), null);
  assert.equal(foundClients(21), '21 клиент');
  assert.equal(missingText(loaded.missing_values), '100200\nnobody@example.com');
});
