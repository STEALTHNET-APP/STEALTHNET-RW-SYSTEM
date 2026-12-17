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

const { afterTrial } = await import('./afterTrial.ts');
const { freshTrial, payTargets, resolveTarget, targetTitle } = await import('../cabinet/subs.ts');
const ready = { status: 'trial', subscription: { kind: 'trial' } };
const pending = { status: 'no_subscription', subscription: { kind: 'trial' } };

test('без настройки пробный период открывает главную, как раньше', () => {
  assert.equal(afterTrial(undefined, [], true), null);
  assert.equal(afterTrial(undefined, [pending], true), '/app');
  assert.equal(afterTrial(undefined, [ready], false), '/app');
});

test('с настройкой открывает подключение, когда подписка готова', () => {
  assert.equal(afterTrial('connect', [], true), null);
  assert.equal(afterTrial('connect', [pending], true), null);
  assert.equal(afterTrial('connect', [ready], true), '/app/connect');
});

test('если подписка так и не оформилась, клиент попадает на главную', () => {
  assert.equal(afterTrial('connect', [pending], false), '/app');
});

const paid = { status: 'active', subscription: { kind: 'paid' } };
const over = { status: 'expired', subscription: { kind: 'trial' } };

test('следующий вариант ждёт готовности и открывает выбранный экран', () => {
  for (const before of [[over], [paid], [paid, over], [pending]]) {
    assert.equal(afterTrial('connect', before, true, true), null);
    assert.equal(afterTrial(undefined, before, true, true), null);
    assert.equal(afterTrial('connect', before, false, true), '/app');
  }
  assert.equal(afterTrial('connect', [paid, ready], true, true), '/app/connect');
  assert.equal(afterTrial(undefined, [paid, ready], true, true), '/app');
  assert.equal(afterTrial('connect', [], false, true), null);
});

test('при двух пробных открывается та подписка, которой раньше не было', () => {
  const first = { status: 'trial', subscription: { id: 1, kind: 'trial' } };
  const second = { status: 'trial', subscription: { id: 2, kind: 'trial' } };
  const waiting = { status: 'no_subscription', subscription: { id: 2, kind: 'trial' } };
  assert.equal(afterTrial('connect', [first], true, true, [1]), null);
  assert.equal(afterTrial('connect', [first, waiting], true, true, [1]), null);
  assert.equal(afterTrial('connect', [first, second], true, true, [1]), '/app/connect');
  assert.equal(afterTrial('connect', [first], false, true, [1]), '/app');
  assert.equal(freshTrial([first, second], [1]).subscription.id, 2);
  assert.equal(freshTrial([first, second]).subscription.id, 1);
  assert.equal(freshTrial([first, second], [1, 2]), null);
});

const trial = (id, trial_name) => ({ status: 'trial', tariff: null, trial_name, subscription: { id, kind: 'trial' } });
const plan = { status: 'active', tariff: { name: 'Стандарт' }, subscription: { id: 3, kind: 'paid' } };
const site = { appearance: {} };

test('при двух пробных клиент выбирает, какой заменить тарифом', () => {
  const list = [plan, trial(1, 'Обычный'), trial(2, 'Мобильный')];
  assert.deepEqual(payTargets(list, true, null, true), [3, 1, 2]);
  assert.equal(resolveTarget([3, 1, 2], list, true, 2), 2);
  assert.equal(resolveTarget([1, 2], list.slice(1), true, 'new'), 2);
  assert.equal(targetTitle(list[2], list, true, site), 'Вместо пробного «Мобильный\u00a0·\u00a02»');
  assert.equal(targetTitle(list[0], list, true, site), 'Продлить «Стандарт · 3»');
  assert.equal(targetTitle(null, list, true, site), 'Оформить новую подписку');
});

test('с одной пробной или без настройки выбор прежний', () => {
  const list = [plan, trial(1), trial(2)];
  assert.deepEqual(payTargets(list, true), [3, 'new']);
  assert.deepEqual(payTargets(list.slice(0, 2), true, null, true), [3, 'new']);
  assert.deepEqual(payTargets([trial(1)], false, null, true), [1]);
  assert.equal(resolveTarget([3, 'new'], list, true, 2), 'new');
  assert.equal(targetTitle(list[1], [list[1]], false, site), 'Продлить «Пробный период»');
});

const { lastTrialName } = await import('../cabinet/trial.ts');

test('кнопка называет вариант, только если он один и настройка включена', () => {
  const one = { available: true, variants: [{ id: 1, name: ' Обычный ' }] };
  assert.equal(lastTrialName(one, true), 'Обычный');
  assert.equal(lastTrialName(one, false), null);
  assert.equal(lastTrialName({ available: true, variants: [{ id: 1, name: '' }] }, true), null);
  assert.equal(lastTrialName({ available: true, variants: [...one.variants, { id: 2, name: 'Второй' }] }, true), null);
  assert.equal(lastTrialName({ available: false, variants: one.variants }, true), null);
});
