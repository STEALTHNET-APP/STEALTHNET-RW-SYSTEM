import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  amountInput,
  balanceLine,
  cash,
  dueNote,
  dueRows,
  everyHours,
  historyItems,
  hoursText,
  monthLine,
  needsRates,
  parseAmount,
  parseRate,
  perText,
  rateInput,
  ratesLine,
  rateText,
  repeatText,
  termText,
  withChoice,
} from './finance.ts';

const NB = ' ';

const provider = (uuid, name, login_url = null) => ({ uuid, name, login_url });

function core(patch = {}) {
  return {
    rows: [
      { uuid: 'b1', node_uuid: 'n1', node_name: 'DE-1', country_code: 'DE', city: 'Франкфурт', provider: provider('p1', 'Hetzner', 'https://hetzner.example'), next_billing_at: '2026-12-09T09:00:00Z', price: { minor: 3900, currency: 'USD' } },
      { uuid: 'b2', node_uuid: 'n2', node_name: 'NL-2', country_code: 'NL', city: null, provider: provider('p2', 'Aeza'), next_billing_at: '2026-12-12T09:00:00Z', price: { minor: 3200, currency: 'USD' } },
    ],
    providers: [],
    history: [],
    history_total: 0,
    month_total: { minor: 7100, currency: 'USD' },
    month_paid: { minor: 3900, currency: 'USD' },
    spent_total: { minor: 100_000, currency: 'USD' },
    revenue_30d: { minor: 100_000, currency: 'USD' },
    ...patch,
  };
}

const node = (billing_uuid, name, due_on, days_left, months = 1, amount_minor = 3900) => ({
  billing_uuid,
  node_uuid: null,
  name,
  provider_uuid: 'p1',
  provider: 'Hetzner',
  next_billing_at: `${due_on}T09:00:00Z`,
  due_on,
  days_left,
  months,
  amount_minor,
  monthly_minor: amount_minor,
  next_after: `${due_on}T09:00:00Z`,
});

function fin(patch = {}) {
  return {
    currency: 'USD',
    today: '2026-12-09',
    nodes: [node('b2', 'NL-2', '2026-12-12', 3, 3, 9600), node('b1', 'DE-1', '2026-12-09', 0)],
    nodes_problem: null,
    expenses: [
      { id: 7, title: 'Домен', payee: 'Namecheap', amount_minor: 1290, currency: 'EUR', months: 12, due_at: null, due_on: '2026-12-20', days_left: 11, panel_minor: 1399, next_after: null },
      { id: 8, title: 'Реклама', payee: null, amount_minor: 12_000, currency: 'USD', months: null, due_at: null, due_on: null, days_left: null, panel_minor: 12_000, next_after: null },
      { id: 9, title: 'Аудит', payee: null, amount_minor: 500, currency: 'USD', months: 1, due_at: null, due_on: '2026-12-09', days_left: 0, panel_minor: 500, next_after: null },
    ],
    accounts: [],
    hosters: [],
    rates: { auto: true, list: [] },
    payments: [],
    payments_total: 0,
    spent_total_minor: 0,
    month: { year: 2026, month: 12, expenses_minor: 1899, expenses_count: 2, expenses_unconverted: 0, expenses_paid_minor: 500, expenses_paid_count: 1, expenses_monthly_minor: 616 },
    settings: { remind_days: [7, 3, 1], remind_hour: 10, overdue_daily: true, balance_hours: 6 },
    ...patch,
  };
}

const account = (patch = {}) => ({
  provider_uuid: 'p1',
  provider: 'Timeweb',
  hoster: 'timeweb',
  threshold_minor: 100_000,
  balance_minor: 81_240,
  currency: 'RUB',
  hours_left: 10,
  checked_at: '2026-12-09T09:00:00Z',
  problem: null,
  hoster_title: 'Timeweb Cloud',
  has_key: true,
  available_minor: 81_240,
  hours_left_estimate: null,
  panel_minor: 981,
  low: true,
  ...patch,
});

test('суммы пишутся так же, как в остальной панели', () => {
  assert.equal(cash(3900, 'USD'), '$39');
  assert.equal(cash(3950, 'USD'), '$39.50');
  assert.equal(cash(129_000, 'RUB'), `1${NB}290${NB}₽`);
  assert.equal(cash(129_050, 'RUB'), `1${NB}290,50${NB}₽`);
  assert.equal(cash(4120, 'EUR'), '€41.20');
  assert.equal(cash(-100, 'USD'), '−$1');
  assert.equal(cash(123_456_789, 'KZT'), `1${NB}234${NB}567.89${NB}KZT`);
});

test('сумма вводится с запятой или точкой, до копеек', () => {
  assert.equal(parseAmount('39'), 3900);
  assert.equal(parseAmount('39,5'), 3950);
  assert.equal(parseAmount(' 1 290.05 '), 129_005);
  assert.equal(parseAmount(''), null);
  assert.equal(parseAmount('39,555'), 'bad');
  assert.equal(parseAmount('-1'), 'bad');
  assert.equal(parseAmount('1e3'), 'bad');
  assert.equal(parseAmount('2000000000'), 'bad');
  assert.equal(amountInput(3900), '39');
  assert.equal(amountInput(3905), '39,05');
  assert.equal(amountInput(null), '');
  assert.equal(parseAmount(amountInput(129_050)), 129_050);
});

test('курс вводится до четырёх знаков и не бывает нулевым', () => {
  assert.equal(parseRate('82,80'), 82_800_000);
  assert.equal(parseRate('0.1712'), 171_200);
  assert.equal(parseRate('0'), 'bad');
  assert.equal(parseRate('82,12345'), 'bad');
  assert.equal(rateInput(82_800_000), '82,80');
  assert.equal(rateInput(171_200), '0,1712');
});

test('срок и повтор называются по-русски', () => {
  assert.equal(termText(1), 'в месяц');
  assert.equal(termText(3), 'за 3 месяца');
  assert.equal(termText(6), 'за полгода');
  assert.equal(termText(12), 'за год');
  assert.equal(termText(24), 'за 2 года');
  assert.equal(termText(5), 'за 5 месяцев');
  assert.equal(perText(null), 'разово');
  assert.equal(perText(12), 'в год');
  assert.equal(perText(3), 'за 3 месяца');
  assert.equal(repeatText(0), 'Разово');
  assert.equal(repeatText(12), 'Раз в год');
  assert.equal(repeatText(3), 'Раз в 3 месяца');
  assert.equal(repeatText(24), 'Раз в 2 года');
  assert.deepEqual(withChoice([0, 1, 3], 2), [0, 1, 2, 3]);
  assert.deepEqual(withChoice([0, 1, 3], null), [0, 1, 3]);
  assert.equal(everyHours(1), 'раз в час');
  assert.equal(everyHours(6), 'раз в 6 часов');
});

test('срок оплаты подсвечивается за неделю, просрочка отдельно', () => {
  assert.deepEqual(dueNote(-2), { text: 'просрочено на 2 дня', tone: 'late' });
  assert.deepEqual(dueNote(0), { text: 'сегодня', tone: 'soon' });
  assert.deepEqual(dueNote(1), { text: 'завтра', tone: 'soon' });
  assert.deepEqual(dueNote(3), { text: 'через 3 дня', tone: 'soon' });
  assert.deepEqual(dueNote(8), { text: '', tone: 'plain' });
  assert.deepEqual(dueNote(null), { text: '', tone: 'plain' });
  assert.equal(hoursText(0), 'меньше чем на час');
  assert.equal(hoursText(10), 'примерно на 10 часов');
  assert.equal(hoursText(73), 'примерно на 3 дня');
});

test('баланс у хостера: не подключён, ниже порога, в другой валюте, с ошибкой', () => {
  assert.deepEqual(balanceLine(undefined, 'USD'), { text: 'Баланс по API не подключён', tone: 'muted' });
  assert.deepEqual(balanceLine(account({ has_key: false }), 'USD'), { text: 'Timeweb Cloud: ключ API не задан', tone: 'warn' });
  assert.deepEqual(balanceLine(account(), 'USD'), {
    text: `На счёте 812,40${NB}₽ ≈ $9.81 — меньше порога 1${NB}000${NB}₽, хватит примерно на 10${NB}часов`,
    tone: 'warn',
  });
  assert.deepEqual(balanceLine(account(), 'RUB'), {
    text: `На счёте 812,40${NB}₽ — меньше порога 1${NB}000${NB}₽, хватит примерно на 10${NB}часов`,
    tone: 'warn',
  });
  assert.deepEqual(balanceLine(account({ low: false, hours_left: null, hours_left_estimate: 480, currency: 'USD', available_minor: 4030, panel_minor: 4030 }), 'USD'), {
    text: `На счёте $40.30, хватит примерно на 20${NB}дней`,
    tone: 'muted',
  });
  assert.deepEqual(balanceLine(account({ available_minor: null, balance_minor: null, currency: null, problem: 'хостер не принял ключ API' }), 'USD'), {
    text: 'Баланс не получен: хостер не принял ключ API',
    tone: 'bad',
  });
  assert.equal(balanceLine(account({ problem: 'хостер ответил 500' }), 'USD').tone, 'bad');
});

test('ноды и прочие расходы идут одним списком по дате, без даты — в конце', () => {
  const rows = dueRows(core(), fin(), (row) => (row ? `Нода · ${row.country_code}` : 'Нода'));
  assert.deepEqual(
    rows.map((r) => r.key),
    ['expense:9', 'node:b1', 'node:b2', 'expense:7', 'expense:8'],
  );
  const de = rows[1];
  assert.equal(de.title, 'DE-1');
  assert.equal(de.sub, 'Нода · DE');
  assert.equal(de.link, 'https://hetzner.example');
  assert.equal(de.per, 'в месяц');
  assert.equal(rows[2].per, 'за 3 месяца');
  assert.equal(rows[2].amount, 9600);
  const domain = rows[3];
  assert.equal(domain.sub, 'Прочий расход');
  assert.equal(domain.currency, 'EUR');
  assert.equal(domain.approx, 1399);
  assert.equal(domain.per, 'в год');
  assert.equal(rows[4].sub, 'Прочий расход, разовый');
  assert.equal(rows[4].approx, null);
  assert.equal(rows[4].per, 'разово');
});

test('сводка месяца складывает ноды и прочие расходы', () => {
  const line = monthLine(core(), fin());
  assert.equal(line.head, `Декабрь: $89.99 за 2${NB}ноды и 2${NB}прочих расхода, оплачено $44`);
  assert.equal(line.share, 'Расходы — 7,7% выручки за 30 дней');
  const paid = monthLine(core({ month_paid: { minor: 7100, currency: 'USD' } }), fin({ month: { ...fin().month, expenses_paid_minor: 1899 } }));
  assert.equal(paid.head, `Декабрь: $89.99 за 2${NB}ноды и 2${NB}прочих расхода, всё оплачено`);
  const empty = monthLine(core({ rows: [], month_total: { minor: 0, currency: 'USD' }, month_paid: { minor: 0, currency: 'USD' }, revenue_30d: null }), fin({ month: { ...fin().month, expenses_count: 0, expenses_minor: 0, expenses_paid_minor: 0 } }));
  assert.equal(empty.head, 'Декабрь: оплат пока нет');
  assert.equal(empty.share, null);
});

test('история объединяет оплаты нод и прочих расходов, новые сверху', () => {
  const items = historyItems(
    [{ provider: 'Hetzner', nodes: ['DE-1'], amount: { minor: 3900, currency: 'USD' }, billed_at: '2026-12-09T10:00:00Z' }],
    [
      { id: 2, title: 'Сервер панели', payee: 'Timeweb Cloud', amount_minor: 129_000, currency: 'RUB', rate_micro: 12_077, panel_minor: 1558, panel_currency: 'USD', paid_at: '2026-12-05T10:00:00Z' },
      { id: 3, title: 'Лицензия', payee: null, amount_minor: 1000, currency: 'KZT', rate_micro: null, panel_minor: null, panel_currency: 'USD', paid_at: '2026-12-10T10:00:00Z' },
    ],
  );
  assert.deepEqual(
    items.map((i) => [i.title, i.amount, i.sub]),
    [
      ['Лицензия', `10${NB}KZT`, 'курса не было — в итоги не вошло'],
      ['Hetzner · DE-1', '$39', null],
      ['Timeweb Cloud · Сервер панели', '$15.58', `1${NB}290${NB}₽ по курсу 1${NB}$ = 82,80${NB}₽`],
    ],
  );
});

test('курс пишется от рубля, свой курс помечен', () => {
  assert.equal(rateText('EUR', 'USD', 1_084_541), `1${NB}€ = 1,0845${NB}$`);
  assert.equal(rateText('RUB', 'USD', 12_077), `1${NB}$ = 82,80${NB}₽`);
  const list = [
    { currency: 'EUR', rub_micro: 91_000_000, manual: true, rate_date: null },
    { currency: 'USD', rub_micro: 82_800_000, manual: false, rate_date: '2026-12-10' },
  ];
  assert.equal(ratesLine({ auto: true, list }, (d) => `[${d}]`), `Курс ЦБ на [2026-12-10]: 1${NB}€ = 91,00${NB}₽ (свой), 1${NB}$ = 82,80${NB}₽`);
  assert.equal(ratesLine({ auto: false, list }, (d) => d), `Курс: 1${NB}€ = 91,00${NB}₽ (свой), 1${NB}$ = 82,80${NB}₽`);
  assert.equal(ratesLine({ auto: true, list: [] }, (d) => d), null);
  assert.equal(needsRates(fin()), true);
  assert.equal(needsRates(fin({ currency: 'RUB', expenses: [], accounts: [account()] })), false);
});
