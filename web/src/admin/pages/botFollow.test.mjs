import assert from 'node:assert/strict';
import test from 'node:test';
import { fillDraft, putText, shownText, textBody, textChanged } from './botFollow.ts';

const common = { key: 'credit' };
const level = { key: 'level1', follows: 'credit' };
const standard = 'Начислено {amount}';

const drafts = (saved, own) => {
  const out = {};
  fillDraft(out, common, saved, standard);
  fillDraft(out, level, own, standard);
  return out;
};

test('без своего текста уровень показывает общий и не считается изменённым', () => {
  const start = drafts('Бонус {amount}', null);
  assert.equal(shownText(start, level), 'Бонус {amount}');
  assert.equal(textChanged(start, level, null, standard), false);
  const next = putText(start, common, 'Ура {amount}');
  assert.equal(shownText(next, level), 'Ура {amount}');
  assert.equal(textChanged(next, level, null, standard), false);
  assert.equal(textChanged(next, common, 'Бонус {amount}', standard), true);
  assert.equal(textBody(next, common, standard), 'Ура {amount}');
});

test('свой текст уровня живёт отдельно и сбрасывается на общий', () => {
  const own = putText(drafts(null, null), level, 'Первый {amount}');
  assert.equal(textChanged(own, level, null, standard), true);
  assert.equal(textBody(own, level, standard), 'Первый {amount}');
  assert.equal(shownText(putText(own, common, 'Ура {amount}'), level), 'Первый {amount}');
  const back = putText(own, level, standard);
  assert.equal('level1' in back, false);
  assert.equal(textChanged(back, level, null, standard), false);
  assert.equal(textChanged(back, level, 'Первый {amount}', standard), true);
  assert.equal(textBody(back, level, standard), null);
});

test('уровень может вернуться к стандартному тексту при изменённом общем', () => {
  const own = putText(drafts('Бонус {amount}', null), level, standard);
  assert.equal(textBody(own, level, standard), standard);
});

test('обычный текст сравнивается со стандартным', () => {
  const start = drafts(null, null);
  assert.equal(textChanged(start, common, null, standard), false);
  assert.equal(textBody(start, common, standard), null);
  assert.equal(textBody(putText(start, common, ''), common, standard), '');
});
