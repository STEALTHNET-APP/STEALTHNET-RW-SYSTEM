import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  EMPTY,
  SUB_CHUNK,
  appended,
  clientPath,
  conditionsText,
  deleteAll,
  deleteLabel,
  endedAgo,
  filledPercent,
  filtered,
  flipped,
  handleOf,
  headerSort,
  listPath,
  patched,
  previewFacts,
  previewLead,
  previewSum,
  reportHead,
  renewWord,
  reportReasons,
  sortOf,
  stillPicked,
  termOf,
} from './subscriptionList.ts';

const preview = { requested: 3, found: 3, missing: [], clients: 2, active: 2, paid: 2, paid_active: 1, autorenew: 1 };

test('отбор живёт в адресе, чужие и пустые параметры на сервер не уходят', () => {
  const params = new URLSearchParams('q=%20anna%20&status=expired&kind=&foo=1&sort=created');
  assert.equal(listPath(params, null, 50), '/api/admin/subscriptions?q=anna&status=expired&sort=created&limit=50');
  assert.equal(listPath(new URLSearchParams(), '9_15_7', 50), '/api/admin/subscriptions?sort=expire&limit=50&after=9_15_7');
  assert.equal(filtered(params), true);
  assert.equal(filtered(new URLSearchParams('sort=expire&q=')), false);
  assert.equal(sortOf(new URLSearchParams('sort=traffic')), 'expire');
});

test('смена отбора не теряет остальное, обычный порядок в адрес не пишется', () => {
  const params = new URLSearchParams('q=anna&sort=created');
  assert.equal(patched(params, { status: 'limited' }).toString(), 'q=anna&sort=created&status=limited');
  assert.equal(patched(params, { q: null, sort: 'expire' }).toString(), '');
  assert.equal(params.toString(), 'q=anna&sort=created');
});

test('следующая страница не повторяет строк, строка ведёт на свою подписку', () => {
  const row = (id) => ({ id, client: { id: 70 + id } });
  assert.deepEqual(
    appended([row(3), row(2)], [row(2), row(1)]).map((r) => r.id),
    [3, 2, 1],
  );
  assert.equal(clientPath(row(5)), '/admin/clients/75?sub=5');
});

test('удаление идёт порциями и складывает итоги', async () => {
  const ids = Array.from({ length: SUB_CHUNK * 2 + 3 }, (_, i) => i + 1);
  const sent = [];
  const seen = [];
  const outcome = await deleteAll(
    ids,
    async (part) => {
      sent.push(part.length);
      return { ...EMPTY, deleted: part };
    },
    String,
    (done) => seen.push(done),
  );
  assert.deepEqual(sent, [SUB_CHUNK, SUB_CHUNK, 3]);
  assert.deepEqual(seen, [SUB_CHUNK, SUB_CHUNK * 2, ids.length]);
  assert.deepEqual(outcome.deleted, ids);
  assert.equal(outcome.stopped, false);
  assert.deepEqual(EMPTY, { deleted: [], already: [], failed: [], stopped: false });
});

test('Remnawave не ответила: следующие порции не отправляются и остаются отмеченными', async () => {
  const ids = Array.from({ length: SUB_CHUNK + 2 }, (_, i) => i + 1);
  let calls = 0;
  const outcome = await deleteAll(
    ids,
    async (part) => {
      calls += 1;
      const [first, second, ...rest] = part;
      return {
        deleted: [first],
        already: [second],
        failed: rest.map((id) => ({ id, code: 'remnawave.unavailable', message: 'Remnawave не отвечает' })),
        stopped: true,
      };
    },
    String,
    () => undefined,
  );
  assert.equal(calls, 1);
  assert.equal(outcome.stopped, true);
  assert.deepEqual(stillPicked(ids, outcome), ids.slice(2));
});

test('обрыв связи на одной порции не останавливает остальные', async () => {
  const ids = Array.from({ length: SUB_CHUNK + 1 }, (_, i) => i + 1);
  let calls = 0;
  const outcome = await deleteAll(
    ids,
    async (part) => {
      calls += 1;
      if (calls === 1) {
        throw new Error('связь прервалась');
      }
      return { ...EMPTY, deleted: part };
    },
    (err) => err.message,
    () => undefined,
  );
  assert.deepEqual(outcome.deleted, [SUB_CHUNK + 1]);
  assert.equal(outcome.failed.length, SUB_CHUNK);
  assert.equal(outcome.failed[0].message, 'связь прервалась');
});

test('сводка перед удалением', () => {
  assert.equal(previewLead(preview), 'Удалятся 3 подписки, вернуть их будет нельзя.');
  assert.equal(previewLead({ ...preview, found: 1, missing: [4, 5] }), 'Удалится 1 подписка, вернуть её будет нельзя. Ещё 2 уже удалены.');
  assert.equal(previewLead({ ...preview, found: 0, missing: [4] }), 'Отмеченные подписки уже удалены.');
  assert.deepEqual(
    previewFacts(preview).map((fact) => [fact.key, fact.value, fact.warn]),
    [
      ['active', 2, true],
      ['paid', 2, true],
      ['autorenew', 1, false],
    ],
  );
  assert.deepEqual(previewFacts({ ...preview, active: 0, paid: 0, autorenew: 0 }), []);
  assert.equal(previewSum([preview, { ...preview, missing: [9] }]).active, 4);
  assert.equal(previewSum([]), null);
  assert.equal(deleteLabel(1), 'Удалить 1 подписку');
  assert.equal(deleteLabel(22), 'Удалить 22 подписки');
  assert.equal(deleteLabel(11), 'Удалить 11 подписок');
});

test('отчёт: удалённые, удалённые раньше и причины отказа', () => {
  const failed = [1, 2, 3, 4, 5, 6].map((id) => ({ id, code: 'x', message: 'Remnawave не отвечает' }));
  assert.equal(reportHead({ ...EMPTY, deleted: [1] }), 'Удалена 1 подписка.');
  assert.equal(reportHead({ ...EMPTY, already: [1, 2] }), '2 подписки были удалены раньше.');
  assert.equal(
    reportHead({ deleted: [7, 8], already: [9], failed: failed.slice(0, 1), stopped: true }),
    'Удалены 2 подписки. Ещё 1 подписка была удалена раньше. Не удалось удалить: 1, она по-прежнему отмечена.',
  );
  assert.deepEqual(
    reportReasons({ ...EMPTY, failed }, (id) => `№${id}`),
    [{ names: '№1, №2, №3, №4, №5 и ещё 1', why: 'Remnawave не отвечает' }],
  );
});

test('включённый отбор описан словами для пустого списка', () => {
  const tariffs = [{ id: 4, name: 'Стандарт', deleted: false }];
  const params = new URLSearchParams('q=anna&status=missing&tariff=4,none,9&kind=trial&ended=30&autorenew=no');
  assert.deepEqual(conditionsText(params, tariffs), [
    'Поиск: «anna»',
    'Статус: нет в Remnawave',
    'Тариф: Стандарт и ещё 2',
    'Вид: пробная',
    'Закончились за 30 дней',
    'Без автопродления',
  ]);
  assert.deepEqual(conditionsText(new URLSearchParams('sort=expire'), tariffs), []);
  assert.equal(termOf(new URLSearchParams('ends=-1')), null);
});

test('галочки отбора добавляются и снимаются', () => {
  assert.equal(flipped([], 'paid'), 'paid');
  assert.equal(flipped(['paid', 'trial'], 'paid'), 'trial');
  assert.equal(flipped(['paid'], 'paid'), null);
});

test('заголовок меняет порядок туда и обратно', () => {
  assert.equal(headerSort('-created', 'expire'), 'expire');
  assert.equal(headerSort('expire', 'expire'), '-expire');
  assert.equal(headerSort('expire', 'created'), '-created');
  assert.equal(headerSort('-created', 'created'), 'created');
});

test('автопродление, подпись клиента и доля трафика', () => {
  const row = (autorenew, client = {}) => ({ autorenew, client: { id: 8, telegram_username: null, telegram_id: null, email: null, ...client } });
  assert.equal(renewWord(row({ enabled: false, provider: null, cancelling: false })), 'Нет');
  assert.equal(renewWord(row({ enabled: true, provider: null, cancelling: false })), 'С баланса');
  assert.equal(renewWord(row({ enabled: true, provider: 'Карта', cancelling: false })), 'Карта');
  assert.equal(renewWord(row({ enabled: true, provider: 'Карта', cancelling: true })), 'Отключается');
  assert.equal(handleOf(row({}, { telegram_username: 'anna', email: 'a@example.com' })), '@anna');
  assert.equal(handleOf(row({}, { email: 'a@example.com' })), 'a@example.com');
  assert.equal(handleOf(row({}, { name: 'Анна', telegram_id: '77' })), 'id 77');
  assert.equal(handleOf(row({}, { telegram_id: '77' })), '№8');
  assert.equal(handleOf(row({})), '№8');
  assert.equal(filledPercent(5, 0), null);
  assert.equal(filledPercent(null, 10), 0);
  assert.equal(filledPercent(50, 10), 100);
});

test('у закончившейся видно, сколько прошло', () => {
  const now = new Date(2026, 11, 17, 12, 0).getTime();
  const ago = (...at) => endedAgo(new Date(...at).toISOString(), now);
  assert.equal(ago(2026, 11, 17, 9, 0), 'Сегодня');
  assert.equal(ago(2026, 11, 16, 20, 0), 'Вчера');
  assert.equal(ago(2026, 11, 16, 9, 0), '1 день назад');
  assert.equal(ago(2026, 11, 10, 10, 0), '7 дней назад');
  assert.equal(ago(2026, 10, 25, 10, 0), '22 дня назад');
});
