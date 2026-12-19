import assert from 'node:assert/strict';
import { test } from 'node:test';
import { autoRenewChange, autoRenewChoices, autoRenewFact } from './autoRenew.ts';

const PERIODS = [
  { id: 3, title: '30 дней · 50 ГБ · 199 ₽', offered: true },
  { id: 12, title: '30 дней · 100 ГБ · 299 ₽', offered: true },
  { id: 7, title: '90 дней · 300 ГБ · 799 ₽', offered: false },
];

test('строка показывает состояние и выбранный срок', () => {
  assert.deepEqual(autoRenewFact({ enabled: true, period_id: 3, pinned: false }, PERIODS), {
    line: 'включено, 30\u00a0дней\u00a0·\u00a050\u00a0ГБ\u00a0·\u00a0199\u00a0₽',
    notes: [],
  });
  assert.deepEqual(autoRenewFact({ enabled: false, period_id: null }, PERIODS), { line: 'выключено', notes: [] });
});

test('закреплённый и снятый с продажи срок поясняются', () => {
  assert.deepEqual(autoRenewFact({ enabled: true, period_id: 3, pinned: true }, PERIODS).notes, ['срок закреплён: покупка другого срока его не меняет']);
  assert.deepEqual(autoRenewFact({ enabled: true, period_id: 7, pinned: true }, PERIODS).notes, [
    'этот срок снят с продажи, продлим ближайшим из продающихся',
    'срок закреплён: покупка другого срока его не меняет',
  ]);
});

test('в выборе только продающиеся сроки и нынешний', () => {
  assert.deepEqual(
    autoRenewChoices({ enabled: true, period_id: 3 }, PERIODS).map((p) => p.id),
    [3, 12],
  );
  assert.deepEqual(
    autoRenewChoices({ enabled: true, period_id: 7 }, PERIODS).map((p) => p.id),
    [3, 12, 7],
  );
});

test('без изменений запрос не нужен, без срока закрепления нет', () => {
  const before = { enabled: true, period_id: 3, pinned: false };
  assert.equal(autoRenewChange(before, true, 3, false), null);
  assert.equal(autoRenewChange({ enabled: true, period_id: 3 }, true, 3, false), null);
  assert.deepEqual(autoRenewChange(before, true, 3, true), { enabled: true, period_id: 3, pinned: true });
  assert.deepEqual(autoRenewChange(before, false, 12, true), { enabled: false, period_id: 12, pinned: true });
  assert.deepEqual(autoRenewChange({ enabled: false, period_id: null }, true, null, true), { enabled: true, period_id: null, pinned: false });
});
