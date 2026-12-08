import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cardsStep, NO_CARDS } from './savedCards.ts';

const card = { id: 7, provider: 'yookassa', title: 'ЮKassa' };
const other = { id: 9, provider: 'cloudpayments', title: 'CloudPayments' };

test('вопрос об отвязке открывается у одной карты и закрывается кнопкой «Оставить»', () => {
  const loaded = cardsStep(NO_CARDS, { kind: 'loaded', items: [card, other] });
  const asked = cardsStep(loaded, { kind: 'ask', id: card.id });
  assert.equal(asked.ask, card.id);
  assert.equal(cardsStep(asked, { kind: 'ask', id: null }).ask, null);
});

test('отвязанная карта пропадает из списка, остальные остаются', () => {
  let state = cardsStep(NO_CARDS, { kind: 'loaded', items: [card, other] });
  state = cardsStep(state, { kind: 'ask', id: card.id });
  state = cardsStep(state, { kind: 'start' });
  assert.equal(state.busy, true);
  state = cardsStep(state, { kind: 'unlinked', id: card.id });
  assert.deepEqual(state.items, [other]);
  assert.equal(state.ask, null);
  assert.equal(state.busy, false);
  assert.equal(state.done, true);
});

test('ошибка оставляет вопрос открытым, чтобы повторить', () => {
  let state = cardsStep(NO_CARDS, { kind: 'loaded', items: [card] });
  state = cardsStep(state, { kind: 'ask', id: card.id });
  state = cardsStep(state, { kind: 'start' });
  state = cardsStep(state, { kind: 'failed', error: 'нет связи' });
  assert.equal(state.ask, card.id);
  assert.equal(state.busy, false);
  assert.equal(state.error, 'нет связи');
  assert.equal(cardsStep(state, { kind: 'start' }).error, null);
});

test('карта, которой уже нет, не подменяется новой: вопрос закрывается до перечитывания списка', () => {
  let state = cardsStep(NO_CARDS, { kind: 'loaded', items: [card] });
  state = cardsStep(state, { kind: 'ask', id: card.id });
  state = cardsStep(state, { kind: 'start' });
  state = cardsStep(state, { kind: 'gone' });
  assert.equal(state.ask, null);
  const fresh = { ...card, id: 8 };
  state = cardsStep(state, { kind: 'loaded', items: [fresh] });
  assert.deepEqual(state.items, [fresh]);
  assert.equal(state.ask, null);
});

test('перечитанный список держит вопрос только у карты, которая в нём осталась', () => {
  let state = cardsStep(NO_CARDS, { kind: 'loaded', items: [card, other] });
  state = cardsStep(state, { kind: 'ask', id: other.id });
  assert.equal(cardsStep(state, { kind: 'loaded', items: [card, other] }).ask, other.id);
  assert.equal(cardsStep(state, { kind: 'loaded', items: [card] }).ask, null);
});
