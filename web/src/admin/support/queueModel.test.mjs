import assert from 'node:assert/strict';
import { test } from 'node:test';
import { adminName, claimWho, dayShift, slashMatches, slashToken, urgency, wholeMinutes } from './queueModel.ts';

const NOW = Date.parse('2026-12-09T18:00:00Z');
const at = (minutes) => new Date(NOW + minutes * 60_000).toISOString();

test('имя сотрудника — часть почты до собаки', () => {
  assert.equal(adminName('anna@example.com'), 'anna');
  assert.equal(adminName('без-почты'), 'без-почты');
  assert.equal(adminName('@example.com'), '@example.com');
});

test('у кого обращение: у вас или у другого сотрудника', () => {
  assert.equal(claimWho(null, 1), null);
  assert.equal(claimWho({ id: 1, email: 'owner@example.com' }, 1), 'вас');
  assert.equal(claimWho({ id: 2, email: 'anna@example.com' }, 1), 'anna');
});

test('срочность по сроку ответа', () => {
  assert.equal(urgency({ due_at: null, late: false }, 60, NOW), null);
  assert.equal(urgency({ due_at: at(-1), late: false }, 60, NOW), 'late');
  assert.equal(urgency({ due_at: at(0), late: false }, 60, NOW), 'late');
  assert.equal(urgency({ due_at: at(30), late: true }, 60, NOW), 'late');
  assert.equal(urgency({ due_at: at(15), late: false }, 60, NOW), 'soon');
  assert.equal(urgency({ due_at: at(16), late: false }, 60, NOW), 'calm');
  assert.equal(urgency({ due_at: at(300), late: false }, 1440, NOW), 'soon');
  assert.equal(urgency({ due_at: 'не дата', late: false }, 60, NOW), null);
});

test('целые минуты не уходят в минус', () => {
  assert.equal(wholeMinutes(NOW, NOW + 119_000), 1);
  assert.equal(wholeMinutes(NOW + 60_000, NOW), 0);
});

test('сдвиг в днях по местному календарю', () => {
  const base = new Date(2026, 11, 9, 23, 30).getTime();
  assert.equal(dayShift(new Date(2026, 11, 9, 0, 5).toISOString(), base), 0);
  assert.equal(dayShift(new Date(2026, 11, 10, 0, 5).toISOString(), base), 1);
  assert.equal(dayShift(new Date(2026, 11, 8, 23, 59).toISOString(), base), -1);
});

test('слово после косой черты ищется у курсора', () => {
  assert.deepEqual(slashToken('/', 1), { start: 0, end: 1, query: '' });
  assert.deepEqual(slashToken('Здравствуйте! /обн', 18), { start: 14, end: 18, query: 'обн' });
  assert.deepEqual(slashToken('строка\n/по', 10), { start: 7, end: 10, query: 'по' });
  assert.equal(slashToken('https://example.com', 19), null);
  assert.equal(slashToken('и/или', 5), null);
  assert.equal(slashToken('/по слово', 9), null);
  assert.equal(slashToken('/по', 0), null);
  assert.deepEqual(slashToken('/по слово', 3), { start: 0, end: 3, query: 'по' });
});

test('заготовки ищутся по названию, иначе по тексту', () => {
  const items = [
    { title: 'Обновите подписку', text: 'Обновите подписку в приложении. Если не поможет, напишите.' },
    { title: 'Подключитесь заново', text: 'Отключили все устройства.' },
    { title: 'Дата и время', text: 'Проверьте дату и время на телефоне. Если не поможет, напишите.' },
  ];
  assert.deepEqual(
    slashMatches(items, 'по').map((item) => item.title),
    ['Обновите подписку', 'Подключитесь заново'],
  );
  assert.deepEqual(
    slashMatches(items, 'телеф').map((item) => item.title),
    ['Дата и время'],
  );
  assert.deepEqual(
    slashMatches(items, 'ДАТА').map((item) => item.title),
    ['Дата и время'],
  );
  assert.equal(slashMatches(items, '').length, 3);
  assert.equal(slashMatches(items, '', 2).length, 2);
  assert.deepEqual(slashMatches([{ title: 'Ещё раз', text: '' }], 'еще').length, 1);
  assert.deepEqual(slashMatches(items, 'ничего'), []);
});
