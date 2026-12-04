import { test } from 'node:test';
import assert from 'node:assert/strict';
import { insertReply } from './replyInsert.ts';

test('заготовка встаёт в пустое поле целиком', () => {
  assert.deepEqual(insertReply('', 'Проверьте дату.', 0, 0, 4000), { value: 'Проверьте дату.', caret: 15 });
});

test('заготовка встаёт туда, где курсор, и не стирает набранное', () => {
  assert.deepEqual(insertReply('Здравствуйте!', 'Проверьте дату.', 13, 13, 4000), {
    value: 'Здравствуйте! Проверьте дату.',
    caret: 29,
  });
  assert.deepEqual(insertReply('Привет,спасибо', 'Иван', 7, 7, 4000), { value: 'Привет, Иван спасибо', caret: 12 });
  assert.deepEqual(insertReply('Привет старое слово', 'новое', 7, 13, 4000), { value: 'Привет новое слово', caret: 12 });
});

test('вставка не выходит за предел длины ответа', () => {
  const out = insertReply('12345', 'абвгд', 5, 5, 8);
  assert.equal(out.value, '12345 аб');
  assert.equal(out.value.length, 8);
});
