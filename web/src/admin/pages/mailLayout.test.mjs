import { test } from 'node:test';
import assert from 'node:assert/strict';
import { backdropColor, layoutChanges, layoutProblem, normalizeColor, sendable, themed } from './mailLayout.ts';

const saved = {
  header: 'logo_name',
  button: 'brand',
  button_color: null,
  backdrop: 'gray',
  backdrop_color: null,
  corners: 'round',
  font: 'sans',
};

test('цвет приводится к виду #rrggbb, неверный не принимается', () => {
  assert.equal(normalizeColor('#FF4D79'), '#ff4d79');
  assert.equal(normalizeColor(' abc '), '#aabbcc');
  assert.equal(normalizeColor('#12345'), null);
  assert.equal(normalizeColor('красный'), null);
});

test('изменения считаются по настройкам, свой цвет без выбора «Свой» не считается', () => {
  assert.equal(layoutChanges(saved, saved), 0);
  assert.equal(layoutChanges({ ...saved, button_color: '#0f766e' }, saved), 0);
  assert.equal(layoutChanges({ ...saved, button: 'custom', button_color: '#0f766e' }, saved), 1);
  const custom = { ...saved, button: 'custom', button_color: '#0f766e' };
  assert.equal(layoutChanges({ ...custom, button_color: '#0F766E' }, custom), 0);
  assert.equal(layoutChanges({ ...custom, button_color: '#0f7660' }, custom), 1);
  assert.equal(layoutChanges({ ...saved, header: 'none', corners: 'square', font: 'serif', backdrop: 'white' }, saved), 4);
});

test('свой цвет без значения — ошибка, при отправке цвета нормализуются', () => {
  assert.equal(layoutProblem({ ...saved, button: 'custom', button_color: '#12' }), 'Цвет кнопок: нужен цвет в виде #RRGGBB');
  assert.equal(layoutProblem({ ...saved, backdrop: 'custom', backdrop_color: null }), 'Фон вокруг письма: нужен цвет в виде #RRGGBB');
  assert.equal(layoutProblem({ ...saved, button: 'custom', button_color: 'FFD400' }), null);
  assert.deepEqual(sendable({ ...saved, button_color: 'FFD400', backdrop_color: 'плохой' }), { ...saved, button_color: '#ffd400', backdrop_color: null });
});

test('фон вокруг письма для образца цвета', () => {
  assert.equal(backdropColor(saved), '#f2f4f7');
  assert.equal(backdropColor({ ...saved, backdrop: 'white' }), '#ffffff');
  assert.equal(backdropColor({ ...saved, backdrop: 'custom', backdrop_color: '#E8EEF5' }), '#e8eef5');
  assert.equal(backdropColor({ ...saved, backdrop: 'custom', backdrop_color: 'нет' }), '#f2f4f7');
});

test('тема предпросмотра включается подменой условия тёмной темы', () => {
  const html = '<style>@media (prefers-color-scheme: dark){.a{color:#fff}}</style>';
  assert.equal(themed(html, 'dark'), '<style>@media all{.a{color:#fff}}</style>');
  assert.equal(themed(html, 'light'), '<style>@media not all{.a{color:#fff}}</style>');
});
