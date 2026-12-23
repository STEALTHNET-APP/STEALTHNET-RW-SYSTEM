import assert from 'node:assert/strict';
import { test } from 'node:test';
import { personalText, revealText, rowText } from './viewModel.ts';

test('строка в карточке клиента', () => {
  assert.deepEqual(rowText({ personal: null, general: 'none', reveals: [] }), { title: 'Ничего нового', note: 'как у всех' });
  assert.deepEqual(rowText({ personal: 'list', general: 'none', reveals: [] }), { title: 'Сводка и список', note: 'лично, у остальных ничего нового' });
});

test('предупреждение о текстах бота', () => {
  assert.equal(revealText([]), null);
  assert.match(revealText([{ title: 'Новый реферал', on: true }]), /«Новый реферал».*видит/);
  assert.match(revealText([{ title: 'Новый реферал', on: false }]), /выключено/);
});

test('число личных настроек', () => {
  assert.doesNotMatch(personalText(0), /сейчас/);
  assert.match(personalText(3), /: 3\./);
});
