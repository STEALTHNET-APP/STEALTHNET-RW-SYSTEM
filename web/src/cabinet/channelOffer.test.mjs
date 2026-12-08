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

const { BONUS_START, bonusStep, bonusText, showsSubscribe, watchStep } = await import('./channelOffer.ts');

const amount = { minor: 5000, currency: 'RUB' };
const offer = { amount, name: 'Новости сервиса', url: 'https://t.me/service_news', member: false };
const member = { ...offer, member: true };
const outside = { result: 'outside' };

test('тому, кого бот уже видел в канале, карточка предлагает только «Получить»', () => {
  assert.equal(showsSubscribe(member, BONUS_START), false);
  assert.match(bonusText(member, false), /^Вы уже в нашем канале «Новости сервиса»/);
  assert.equal(showsSubscribe(offer, BONUS_START), true);
  assert.match(bonusText(offer, true), /^Подпишитесь на наш канал «Новости сервиса»/);
});

test('если Telegram не видит подписку, снова видна кнопка «Подписаться»', () => {
  let state = bonusStep(BONUS_START, { kind: 'start', quiet: false });
  assert.equal(state.busy, true);
  state = bonusStep(state, { kind: 'answer', claim: outside, quiet: false });
  assert.equal(state.busy, false);
  assert.equal(showsSubscribe(member, state), true);
  assert.match(state.problem, /^Подписка пока не видна/);
  state = bonusStep(state, { kind: 'answer', claim: { result: 'unknown' }, quiet: false });
  assert.equal(showsSubscribe(member, state), true, 'ответ «не удалось проверить» кнопку не прячет');
});

test('проверка после возврата на страницу молчит, пока подписки нет', () => {
  const asked = bonusStep(BONUS_START, { kind: 'answer', claim: outside, quiet: false });
  let state = bonusStep(asked, { kind: 'start', quiet: true });
  assert.equal(state.problem, asked.problem, 'прежняя подсказка остаётся');
  state = bonusStep(state, { kind: 'answer', claim: { result: 'unknown' }, quiet: true });
  assert.equal(state.problem, asked.problem);
  state = bonusStep(state, { kind: 'failed', text: 'Слишком много попыток', quiet: true });
  assert.equal(state.problem, asked.problem);
  assert.equal(state.busy, false);
  assert.equal(bonusStep(BONUS_START, { kind: 'answer', claim: outside, quiet: true }).problem, null);
  assert.equal(bonusStep(BONUS_START, { kind: 'failed', text: 'Слишком много попыток', quiet: false }).problem, 'Слишком много попыток');
});

test('проверка после возврата начисляет бонус, если подписка уже видна', () => {
  const state = bonusStep(bonusStep(BONUS_START, { kind: 'start', quiet: true }), {
    kind: 'answer',
    claim: { result: 'granted', amount },
    quiet: true,
  });
  assert.match(state.done, /^Подписка подтверждена/);
  assert.equal(state.problem, null);
  assert.equal(state.busy, false);
});

test('подписку проверяем один раз и только после того, как клиент уходил со страницы', () => {
  assert.deepEqual(watchStep('off', 'leave'), { watch: 'off', check: false });
  assert.deepEqual(watchStep('off', 'back'), { watch: 'off', check: false });
  let step = watchStep('off', 'follow');
  step = watchStep(step.watch, 'back');
  assert.deepEqual(step, { watch: 'opened', check: false }, 'страницу ещё не покидали');
  step = watchStep(step.watch, 'leave');
  assert.equal(step.watch, 'away');
  step = watchStep(watchStep(step.watch, 'leave').watch, 'back');
  assert.deepEqual(step, { watch: 'off', check: true });
  assert.deepEqual(watchStep(step.watch, 'back'), { watch: 'off', check: false }, 'второй раз не проверяем');
});
