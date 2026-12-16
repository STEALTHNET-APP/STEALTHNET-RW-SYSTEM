import { test } from 'node:test';
import assert from 'node:assert/strict';
import { homeNoteOf } from './homeNote.ts';

test('главная показывает только переданное ей сообщение', () => {
  assert.equal(homeNoteOf({ note: 'Готово' }), 'Готово');
  for (const state of [null, undefined, 'Готово', {}, { note: '' }, { note: 5 }, { terms: true }]) {
    assert.equal(homeNoteOf(state), null);
  }
});
