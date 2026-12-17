import assert from 'node:assert/strict';
import { test } from 'node:test';
import { askedSubscription, keepPicked, newSubscriptionId, shownSubscription, subscriptionTabs } from './subscriptionPick.ts';

const byPriority = [{ id: 31 }, { id: 7 }, { id: 18 }];

test('кнопки подписок идут по порядку выдачи, как на компьютере', () => {
  assert.deepEqual(
    subscriptionTabs(byPriority).map((s) => s.id),
    [7, 18, 31],
  );
  assert.deepEqual(
    byPriority.map((s) => s.id),
    [31, 7, 18],
  );
});

test('показана выбранная подписка, без выбора — первая по сроку', () => {
  assert.equal(shownSubscription(byPriority, 18)?.id, 18);
  assert.equal(shownSubscription(byPriority, null)?.id, 31);
  assert.equal(shownSubscription(byPriority, 99)?.id, 31);
  assert.equal(shownSubscription([], null), null);
});

test('при первой загрузке выбирается первая по сроку подписка', () => {
  assert.equal(keepPicked(null, byPriority), 31);
  assert.equal(keepPicked(null, []), null);
});

test('выбор не перескакивает, когда после действия меняется порядок подписок', () => {
  const afterRemoveDays = [{ id: 7 }, { id: 18 }, { id: 31 }];
  assert.equal(keepPicked(31, afterRemoveDays), 31);
  assert.equal(shownSubscription(afterRemoveDays, keepPicked(31, afterRemoveDays))?.id, 31);
});

test('если выбранную подписку удалили, выбирается первая из оставшихся', () => {
  assert.equal(keepPicked(31, [{ id: 18 }, { id: 7 }]), 18);
  assert.equal(keepPicked(31, []), null);
});

test('после выдачи находится новая подписка', () => {
  assert.equal(newSubscriptionId([7, 18], [{ id: 40 }, { id: 18 }, { id: 7 }]), 40);
  assert.equal(newSubscriptionId([7, 18, 40], [{ id: 52 }, { id: 41 }, { id: 18 }]), 52);
});

test('смена тарифа и продление новой подписки не дают', () => {
  assert.equal(newSubscriptionId([7, 18], [{ id: 18 }, { id: 7 }]), null);
  assert.equal(newSubscriptionId([7, 18], [{ id: 18 }]), null);
});

test('карточка открывается на подписке из адреса, чужое значение не мешает', () => {
  const live = [{ id: 7 }, { id: 18 }];
  const asked = (query) => askedSubscription(new URLSearchParams(query));
  assert.equal(shownSubscription(live, asked('?sub=18'))?.id, 18);
  assert.equal(keepPicked(asked('?sub=18'), live), 18);
  assert.equal(shownSubscription(live, asked('?sub=99'))?.id, 7);
  assert.equal(asked('?sub=abc'), null);
  assert.equal(asked('?sub=-3'), null);
  assert.equal(asked(''), null);
});
