import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  addButton,
  addScreen,
  cleanSchema,
  copyScreen,
  firstFree,
  keyRows,
  removeButton,
  removeScreen,
  sameSchema,
  setSupport,
  sources,
  topNumber,
  uniqueName,
  withKeyRows,
} from './screens.ts';

function sample() {
  return {
    screens: [
      {
        id: 's1',
        name: 'Помощь',
        text: 'Пишите нам',
        rows: [
          [{ id: 'b2', text: 'Правила', action: { kind: 'screen', screen: 's3' } }],
          [{ id: 'b5', text: 'В меню', action: { kind: 'menu' } }],
        ],
      },
      { id: 's3', name: 'Документы', text: 'Документы', rows: [[{ id: 'b4', text: 'Назад', action: { kind: 'back' } }]] },
    ],
    entries: { support: 's1' },
  };
}

test('номера экранов и кнопок идут после самого большого', () => {
  assert.equal(topNumber(sample()), 5);
  assert.equal(firstFree(2, sample()), 6);
  assert.equal(firstFree(9, sample()), 9);
  assert.equal(topNumber({ screens: [{ id: 'x1', name: '', text: '', rows: [] }], entries: {} }), 0);
});

test('новый экран получает свободные номера и кнопку в меню', () => {
  const made = addScreen(sample(), 7);
  assert.equal(made.id, 's7');
  assert.equal(made.next, 9);
  const screen = made.schema.screens.at(-1);
  assert.equal(screen.name, 'Новый экран');
  assert.deepEqual(keyRows(screen), [['b8']]);
  assert.equal(screen.rows[0][0].action.kind, 'menu');
  const again = addScreen(made.schema, made.next);
  assert.equal(again.schema.screens.at(-1).name, 'Новый экран 2');
});

test('копия экрана с новыми номерами стоит сразу после исходного', () => {
  const made = copyScreen(sample(), 's1', 1);
  assert.equal(made.id, 's6');
  assert.deepEqual(
    made.schema.screens.map((s) => s.id),
    ['s1', 's6', 's3'],
  );
  const copy = made.schema.screens[1];
  assert.equal(copy.name, 'Помощь (копия)');
  assert.deepEqual(keyRows(copy), [['b7'], ['b8']]);
  assert.equal(made.next, 9);
  assert.equal(made.schema.entries.support, 's1');
  assert.equal(copyScreen(sample(), 's404', 1), null);
});

test('удалённый экран снимается с «Поддержки»', () => {
  const left = removeScreen(sample(), 's1');
  assert.deepEqual(
    left.screens.map((s) => s.id),
    ['s3'],
  );
  assert.equal(left.entries.support, null);
  assert.equal(removeScreen(sample(), 's3').entries.support, 's1');
});

test('кнопки добавляются отдельным рядом и удаляются без пустых рядов', () => {
  const made = addButton(sample(), 's3', 1);
  assert.equal(made.id, 'b6');
  assert.deepEqual(keyRows(made.schema.screens[1]), [['b4'], ['b6']]);
  const left = removeButton(made.schema, 's3', 'b4');
  assert.deepEqual(keyRows(left.screens[1]), [['b6']]);
});

test('перестановка рядов сохраняет кнопки и убирает пустые ряды', () => {
  const rows = withKeyRows(sample(), 's1', [['b5', 'b2'], []]);
  assert.deepEqual(keyRows(rows.screens[0]), [['b5', 'b2']]);
  assert.equal(rows.screens[0].rows[0][1].text, 'Правила');
});

test('пустые необязательные поля не считаются изменением', () => {
  const a = sample();
  const b = sample();
  b.screens[0].text_en = '';
  b.screens[0].rows[0][0].show = { when: 'always' };
  b.screens[0].rows[0][0].style = null;
  b.screens[0].rows[0][0].emoji_id = '';
  assert.ok(sameSchema(a, b));
  b.screens[0].rows[0][0].show = { when: 'active' };
  assert.ok(!sameSchema(a, b));
  const clean = cleanSchema(b);
  assert.deepEqual(clean.screens[0].rows[0][0], { id: 'b2', text: 'Правила', action: { kind: 'screen', screen: 's3' }, show: { when: 'active' } });
  assert.deepEqual(cleanSchema(setSupport(sample(), null)).entries, {});
});

test('имя экрана не повторяется и не длиннее 48 знаков', () => {
  const long = 'Очень длинное название экрана для проверки обрезки строки';
  const schema = { screens: [{ id: 's1', name: [...long].slice(0, 48).join(''), text: '', rows: [] }], entries: {} };
  const name = uniqueName(schema, long);
  assert.ok([...name].length <= 48);
  assert.ok(name.endsWith(' 2'));
});

test('откуда открывается экран', () => {
  assert.deepEqual(sources(sample(), 's3'), ['с экрана «Помощь» кнопкой «Правила»']);
  assert.deepEqual(sources(sample(), 's1'), ['кнопкой «Поддержка» в главном меню и командой /support']);
});
