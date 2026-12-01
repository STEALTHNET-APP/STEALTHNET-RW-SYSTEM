import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CHUNK, chunks, combine, confirmLabel, facts, headline, lead, lost, merge, reasons, remaining } from './bulkDelete.ts';

const rub = (minor) => ({ minor, currency: 'RUB' });
const fmt = (value) => `${value.minor / 100} ₽`;

const preview = {
  requested: 12,
  found: 12,
  missing: [],
  remna_users: 4,
  active: 3,
  active_trial: 2,
  balance_clients: 1,
  balance: rub(15_000),
  paid_clients: 3,
  paid: rub(179_400),
  autorenew: 1,
};

test('отмеченные уходят на сервер частями не больше предела', () => {
  const ids = Array.from({ length: 60 }, (_, i) => i + 1);
  assert.deepEqual(
    chunks(ids).map((part) => part.length),
    [CHUNK, CHUNK, 10],
  );
  assert.deepEqual(chunks(ids).flat(), ids);
  assert.deepEqual(chunks([]), []);
  assert.deepEqual(chunks([1, 2, 3], 2), [[1, 2], [3]]);
});

test('итоги частей складываются, оборванная часть целиком не удалась', () => {
  const first = { deleted: [1, 2], failed: [{ id: 3, code: 'remnawave.unavailable', message: 'Remnawave недоступна' }] };
  const second = lost([4, 5], 'связь с панелью прервалась, проверьте список');
  const all = merge(first, second);
  assert.deepEqual(all.deleted, [1, 2]);
  assert.deepEqual(
    all.failed.map((fail) => [fail.id, fail.code]),
    [
      [3, 'remnawave.unavailable'],
      [4, 'request'],
      [5, 'request'],
    ],
  );
  assert.deepEqual(remaining([1, 2, 3, 4, 5, 9], all), [3, 4, 5, 9]);
});

test('сводка окна: сначала подписки и деньги, нули не показываются', () => {
  const list = facts(preview, fmt);
  assert.deepEqual(
    list.map((fact) => [fact.key, fact.value, fact.warn]),
    [
      ['active', 3, true],
      ['balance', 1, true],
      ['remna', 4, false],
      ['paid', 3, false],
      ['autorenew', 1, false],
    ],
  );
  assert.equal(list[0].note, 'из них пробная у 2');
  assert.equal(list[1].note, '150 ₽ пропадут вместе с клиентами');
  assert.equal(list[3].note, 'всего 1794 ₽, оплаты останутся в отчётах');
  const quiet = facts({ ...preview, active: 0, active_trial: 0, balance_clients: 0, remna_users: 0, paid_clients: 0, autorenew: 0 }, fmt);
  assert.deepEqual(quiet, []);
  assert.equal(facts({ ...preview, active_trial: 0 }, fmt)[0].note, 'подписка перестанет работать');
});

test('первая строка окна и кнопка склоняются по числу', () => {
  assert.equal(lead(preview), 'Удалятся 12 клиентов, вернуть их будет нельзя.');
  assert.equal(lead({ ...preview, found: 1 }), 'Удалится 1 клиент, вернуть его будет нельзя.');
  assert.equal(lead({ ...preview, found: 3, missing: [7, 8] }), 'Удалятся 3 клиента, вернуть их будет нельзя. Ещё 2 уже удалены или не найдены.');
  assert.equal(lead({ ...preview, found: 0, missing: [7] }), 'Отмеченные клиенты уже удалены или не найдены.');
  assert.equal(confirmLabel(1), 'Удалить 1 клиента');
  assert.equal(confirmLabel(3), 'Удалить 3 клиентов');
  assert.equal(confirmLabel(12), 'Удалить 12 клиентов');
  assert.equal(confirmLabel(21), 'Удалить 21 клиента');
});

test('сводки по тысяче отмеченных складываются в одну', () => {
  const second = { ...preview, requested: 2, found: 1, missing: [99], active: 1, active_trial: 0, balance: rub(500), paid: rub(100) };
  const sum = combine([preview, second]);
  assert.equal(sum.requested, 14);
  assert.equal(sum.found, 13);
  assert.deepEqual(sum.missing, [99]);
  assert.equal(sum.active, 4);
  assert.equal(sum.active_trial, 2);
  assert.deepEqual(sum.balance, rub(15_500));
  assert.deepEqual(sum.paid, rub(179_500));
  assert.equal(combine([]), null);
  assert.equal(combine([preview]), preview);
});

test('итог: сколько удалено и почему остальные остались', () => {
  assert.equal(headline({ deleted: [1, 2, 3], failed: [] }, 3), 'Удалено 3 клиента');
  assert.equal(headline({ deleted: [1], failed: [] }, 1), 'Удалён 1 клиент');
  assert.equal(headline({ deleted: Array.from({ length: 12 }, (_, i) => i), failed: [] }, 12), 'Удалено 12 клиентов');
  const outcome = {
    deleted: [1, 2, 3, 4, 5, 6, 7, 8],
    failed: [
      { id: 9, code: 'remnawave.unavailable', message: 'Remnawave не ответила вовремя' },
      { id: 10, code: 'client.remna_skipped', message: 'не удаляли: Remnawave не ответила вовремя' },
      { id: 11, code: 'client.remna_skipped', message: 'не удаляли: Remnawave не ответила вовремя' },
      { id: 12, code: 'not_found', message: 'не найдено: клиент' },
    ],
  };
  assert.equal(headline(outcome, 12), 'Удалено 8 из 12. Остальные 4 по-прежнему отмечены.');
  assert.equal(headline({ deleted: [], failed: outcome.failed.slice(0, 2) }, 2), 'Никого не удалили, все 2 по-прежнему отмечены.');
  assert.equal(headline({ deleted: [], failed: outcome.failed.slice(0, 1) }, 1), 'Клиента удалить не получилось, он по-прежнему отмечен.');
  const names = { 9: 'Дина', 10: 'Мила', 11: 'Тест', 12: 'Вера' };
  assert.deepEqual(reasons(outcome, (id) => names[id]), [
    { names: 'Дина', why: 'не удалось: Remnawave не ответила вовремя' },
    { names: 'Мила, Тест', why: 'не удаляли: Remnawave не ответила вовремя' },
    { names: 'Вера', why: 'уже удалён или не найден' },
  ]);
  const many = { deleted: [], failed: Array.from({ length: 7 }, (_, i) => ({ id: i, code: 'internal', message: 'внутренняя ошибка' })) };
  assert.deepEqual(reasons(many, (id) => `Клиент ${id}`), [
    { names: 'Клиент 0, Клиент 1, Клиент 2, Клиент 3, Клиент 4 и ещё 2', why: 'не удалось: внутренняя ошибка' },
  ]);
});
