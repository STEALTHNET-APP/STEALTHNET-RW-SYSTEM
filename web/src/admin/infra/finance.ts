import type { Currency } from '../../lib/types';

export type Money = { minor: number; currency: Currency };
export type Provider = { uuid: string; name: string; login_url: string | null };
export type CoreRow = {
  uuid: string;
  node_uuid: string | null;
  node_name: string;
  country_code: string;
  city: string | null;
  provider: Provider;
  next_billing_at: string;
  price: Money | null;
};
export type CorePayment = { provider: string; nodes: string[]; amount: Money; billed_at: string };
export type CoreView = {
  rows: CoreRow[];
  providers: Array<{ provider: Provider; nodes: number; monthly: Money }>;
  history: CorePayment[];
  history_total: number;
  month_total: Money;
  month_paid: Money;
  spent_total: Money;
  revenue_30d: Money | null;
};

export type FinNode = {
  billing_uuid: string;
  node_uuid: string | null;
  name: string;
  provider_uuid: string;
  provider: string;
  next_billing_at: string;
  due_on: string;
  days_left: number;
  months: number;
  amount_minor: number | null;
  monthly_minor: number | null;
  next_after: string;
};
export type Expense = {
  id: number;
  title: string;
  payee: string | null;
  amount_minor: number;
  currency: string;
  months: number | null;
  due_at: string | null;
  due_on: string | null;
  days_left: number | null;
  panel_minor: number | null;
  next_after: string | null;
};
export type Account = {
  provider_uuid: string;
  provider: string;
  hoster: string;
  threshold_minor: number | null;
  balance_minor: number | null;
  currency: string | null;
  hours_left: number | null;
  checked_at: string | null;
  problem: string | null;
  hoster_title: string;
  has_key: boolean;
  available_minor: number | null;
  hours_left_estimate: number | null;
  panel_minor: number | null;
  low: boolean;
};
export type Hoster = { id: string; title: string; key_hint: string; currency: string };
export type Rate = { currency: string; rub_micro: number; manual: boolean; rate_date: string | null };
export type Payment = {
  id: number;
  title: string;
  payee: string | null;
  amount_minor: number;
  currency: string;
  rate_micro: number | null;
  panel_minor: number | null;
  panel_currency: string;
  paid_at: string;
};
export type FinView = {
  currency: Currency;
  today: string;
  nodes: FinNode[];
  nodes_problem: string | null;
  expenses: Expense[];
  accounts: Account[];
  hosters: Hoster[];
  rates: { auto: boolean; list: Rate[] };
  payments: Payment[];
  payments_total: number;
  spent_total_minor: number;
  month: {
    year: number;
    month: number;
    expenses_minor: number;
    expenses_count: number;
    expenses_unconverted: number;
    expenses_paid_minor: number;
    expenses_paid_count: number;
    expenses_monthly_minor: number;
  };
  settings: { remind_days: number[]; remind_hour: number; overdue_daily: boolean; balance_hours: number };
};

export const NBSP = ' ';
const MINUS = '−';
const AMOUNT_MAX = 100_000_000_000;
const SIGNS: Record<string, string> = { RUB: '₽', USD: '$', EUR: '€' };
export const MONTHS = ['Январь', 'Февраль', 'Март', 'Апрель', 'Май', 'Июнь', 'Июль', 'Август', 'Сентябрь', 'Октябрь', 'Ноябрь', 'Декабрь'];
export const TERMS = [1, 2, 3, 6, 12, 24, 36];
export const REPEATS = [0, 1, 3, 6, 12, 24];
export const CURRENCIES = ['RUB', 'USD', 'EUR'];

export function plural(n: number, one: string, few: string, many: string): string {
  const abs = Math.abs(n);
  const mod10 = abs % 10;
  const mod100 = abs % 100;
  if (mod10 === 1 && mod100 !== 11) {
    return one;
  }
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) {
    return few;
  }
  return many;
}

function group(n: number): string {
  return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, NBSP);
}

export function count(n: number, one: string, few: string, many: string): string {
  return `${group(n)}${NBSP}${plural(n, one, few, many)}`;
}

export function sign(code: string): string {
  return SIGNS[code] ?? code;
}

export function signFirst(code: string): boolean {
  return code === 'USD' || code === 'EUR';
}

export function cash(minor: number, code: string): string {
  const negative = minor < 0 ? MINUS : '';
  const abs = Math.abs(Math.round(minor));
  const whole = group(Math.floor(abs / 100));
  const cents = abs % 100;
  const tail = (separator: string) => (cents ? `${separator}${String(cents).padStart(2, '0')}` : '');
  if (signFirst(code)) {
    return `${negative}${sign(code)}${whole}${tail('.')}`;
  }
  if (code === 'RUB') {
    return `${negative}${whole}${tail(',')}${NBSP}₽`;
  }
  return `${negative}${whole}${tail('.')}${NBSP}${code}`;
}

export function parseAmount(raw: string): number | null | 'bad' {
  const clean = raw.replace(/[\s ]/g, '').replace(',', '.');
  if (!clean) {
    return null;
  }
  const match = /^(\d+)(?:\.(\d{1,2}))?$/.exec(clean);
  if (!match) {
    return 'bad';
  }
  const minor = Number(match[1]) * 100 + Number((match[2] ?? '').padEnd(2, '0'));
  return minor > AMOUNT_MAX ? 'bad' : minor;
}

export function amountInput(minor: number | null): string {
  if (minor === null) {
    return '';
  }
  const cents = minor % 100;
  const whole = Math.floor(minor / 100);
  return cents ? `${whole},${String(cents).padStart(2, '0')}` : String(whole);
}

export function parseRate(raw: string): number | 'bad' {
  const clean = raw.replace(/[\s ]/g, '').replace(',', '.');
  const match = /^(\d+)(?:\.(\d{1,4}))?$/.exec(clean);
  if (!match) {
    return 'bad';
  }
  const micro = Number(match[1]) * 1_000_000 + Number((match[2] ?? '').padEnd(6, '0'));
  return micro > 0 && micro <= 1_000_000_000_000 ? micro : 'bad';
}

export function decimal(value: number): string {
  return value.toFixed(value >= 10 ? 2 : 4).replace('.', ',');
}

export function rateInput(rubMicro: number): string {
  return decimal(rubMicro / 1_000_000);
}

export function termText(months: number): string {
  if (months === 1) {
    return 'в месяц';
  }
  if (months === 6) {
    return 'за полгода';
  }
  if (months === 12) {
    return 'за год';
  }
  if (months % 12 === 0) {
    return `за ${count(months / 12, 'год', 'года', 'лет')}`;
  }
  return `за ${count(months, 'месяц', 'месяца', 'месяцев')}`;
}

export function perText(months: number | null): string {
  if (!months) {
    return 'разово';
  }
  return months === 12 ? 'в год' : termText(months);
}

export function repeatText(months: number | null): string {
  if (!months) {
    return 'Разово';
  }
  if (months === 1) {
    return 'Раз в месяц';
  }
  if (months === 6) {
    return 'Раз в полгода';
  }
  if (months === 12) {
    return 'Раз в год';
  }
  if (months % 12 === 0) {
    return `Раз в ${count(months / 12, 'год', 'года', 'лет')}`;
  }
  return `Раз в ${count(months, 'месяц', 'месяца', 'месяцев')}`;
}

export function withChoice(list: number[], value: number | null): number[] {
  const months = value ?? 0;
  return list.includes(months) ? list : [...list, months].sort((a, b) => a - b);
}

export type Tone = 'late' | 'soon' | 'plain';

export function dueNote(daysLeft: number | null): { text: string; tone: Tone } {
  if (daysLeft === null) {
    return { text: '', tone: 'plain' };
  }
  if (daysLeft < 0) {
    return { text: `просрочено на ${count(-daysLeft, 'день', 'дня', 'дней')}`, tone: 'late' };
  }
  if (daysLeft === 0) {
    return { text: 'сегодня', tone: 'soon' };
  }
  if (daysLeft === 1) {
    return { text: 'завтра', tone: 'soon' };
  }
  if (daysLeft <= 7) {
    return { text: `через ${count(daysLeft, 'день', 'дня', 'дней')}`, tone: 'soon' };
  }
  return { text: '', tone: 'plain' };
}

export function hoursText(hours: number): string {
  if (hours < 1) {
    return 'меньше чем на час';
  }
  if (hours < 48) {
    return `примерно на ${count(hours, 'час', 'часа', 'часов')}`;
  }
  return `примерно на ${count(Math.floor(hours / 24), 'день', 'дня', 'дней')}`;
}

export function everyHours(hours: number): string {
  return hours === 1 ? 'раз в час' : `раз в ${count(hours, 'час', 'часа', 'часов')}`;
}

export type BalanceLine = { text: string; tone: 'muted' | 'warn' | 'bad' };

export function balanceLine(account: Account | undefined, panel: string): BalanceLine {
  if (!account) {
    return { text: 'Баланс по API не подключён', tone: 'muted' };
  }
  if (!account.has_key) {
    return { text: `${account.hoster_title}: ключ API не задан`, tone: 'warn' };
  }
  if (account.available_minor === null || !account.currency) {
    return account.problem ? { text: `Баланс не получен: ${account.problem}`, tone: 'bad' } : { text: 'Баланс ещё не проверяли', tone: 'muted' };
  }
  const currency = account.currency;
  let text = `На счёте ${cash(account.available_minor, currency)}`;
  if (currency !== panel && account.panel_minor !== null) {
    text += ` ≈ ${cash(account.panel_minor, panel)}`;
  }
  if (account.low && account.threshold_minor !== null) {
    text += ` — меньше порога ${cash(account.threshold_minor, currency)}`;
  }
  const hours = account.hours_left ?? account.hours_left_estimate;
  if (hours !== null) {
    text += `, хватит ${hoursText(hours)}`;
  }
  if (account.problem) {
    return { text: `${text}. Последняя проверка не удалась: ${account.problem}`, tone: 'bad' };
  }
  return { text, tone: account.low ? 'warn' : 'muted' };
}

export type DueRow = {
  key: string;
  title: string;
  sub: string;
  country: string | null;
  payee: string | null;
  link: string | null;
  amount: number | null;
  currency: string;
  per: string;
  approx: number | null;
  dueOn: string | null;
  daysLeft: number | null;
  nextAfter: string | null;
  node: FinNode | null;
  expense: Expense | null;
};

export function dueRows(core: CoreView, fin: FinView, nodeSub: (row: CoreRow | undefined) => string): DueRow[] {
  const nodes: DueRow[] = fin.nodes.map((node) => {
    const row = core.rows.find((r) => r.uuid === node.billing_uuid);
    return {
      key: `node:${node.billing_uuid}`,
      title: row?.node_name ?? node.name,
      sub: nodeSub(row),
      country: row?.country_code ?? null,
      payee: node.provider || null,
      link: row?.provider.login_url ?? null,
      amount: node.amount_minor,
      currency: fin.currency,
      per: perText(node.months),
      approx: null,
      dueOn: node.due_on,
      daysLeft: node.days_left,
      nextAfter: node.next_after,
      node,
      expense: null,
    };
  });
  const expenses: DueRow[] = fin.expenses.map((expense) => ({
    key: `expense:${expense.id}`,
    title: expense.title,
    sub: expense.months ? 'Прочий расход' : 'Прочий расход, разовый',
    country: null,
    payee: expense.payee,
    link: null,
    amount: expense.amount_minor,
    currency: expense.currency,
    per: perText(expense.months),
    approx: expense.currency !== fin.currency ? expense.panel_minor : null,
    dueOn: expense.due_on,
    daysLeft: expense.days_left,
    nextAfter: expense.next_after,
    node: null,
    expense,
  }));
  return [...nodes, ...expenses].sort((a, b) => {
    if (a.dueOn !== b.dueOn) {
      if (a.dueOn === null) {
        return 1;
      }
      if (b.dueOn === null) {
        return -1;
      }
      return a.dueOn < b.dueOn ? -1 : 1;
    }
    return a.title.localeCompare(b.title, 'ru');
  });
}

export type MonthLine = { head: string; share: string | null; unconverted: number };

export function monthLine(core: CoreView, fin: FinView): MonthLine {
  const panel = fin.currency;
  const total = core.month_total.minor + fin.month.expenses_minor;
  const paid = core.month_paid.minor + fin.month.expenses_paid_minor;
  const parts: string[] = [];
  if (core.rows.length) {
    parts.push(count(core.rows.length, 'ноду', 'ноды', 'нод'));
  }
  if (fin.month.expenses_count) {
    parts.push(count(fin.month.expenses_count, 'прочий расход', 'прочих расхода', 'прочих расходов'));
  }
  const month = MONTHS[fin.month.month - 1] ?? '';
  const done = total > 0 && paid >= total;
  const head = parts.length
    ? `${month}: ${cash(total, panel)} за ${parts.join(' и ')}, ${done ? 'всё оплачено' : `оплачено ${cash(paid, panel)}`}`
    : `${month}: оплат пока нет${paid > 0 ? `, оплачено ${cash(paid, panel)}` : ''}`;
  const costs = core.month_total.minor + fin.month.expenses_monthly_minor;
  const revenue = core.revenue_30d?.minor ?? 0;
  const share = revenue > 0 && costs > 0 ? `Расходы — ${((costs / revenue) * 100).toFixed(1).replace('.', ',')}% выручки за 30 дней` : null;
  return { head, share, unconverted: fin.month.expenses_unconverted };
}

export function rateText(from: string, to: string, rateMicro: number): string {
  if (rateMicro >= 1_000_000) {
    return `1${NBSP}${sign(from)} = ${decimal(rateMicro / 1_000_000)}${NBSP}${sign(to)}`;
  }
  return `1${NBSP}${sign(to)} = ${decimal(1_000_000 / rateMicro)}${NBSP}${sign(from)}`;
}

export type HistoryItem = { key: string; at: string; title: string; sub: string | null; amount: string };

export function historyItems(core: CorePayment[], fin: Payment[]): HistoryItem[] {
  const fromCore: HistoryItem[] = core.map((h, i) => ({
    key: `core:${h.billed_at}:${i}`,
    at: h.billed_at,
    title: [h.provider || 'Провайдер', h.nodes.join(', ')].filter(Boolean).join(' · '),
    sub: null,
    amount: cash(h.amount.minor, h.amount.currency),
  }));
  const fromFin: HistoryItem[] = fin.map((p) => {
    const foreign = p.currency !== p.panel_currency;
    const converted = p.panel_minor !== null;
    let sub: string | null = null;
    if (foreign && converted && p.rate_micro) {
      sub = `${cash(p.amount_minor, p.currency)} по курсу ${rateText(p.currency, p.panel_currency, p.rate_micro)}`;
    } else if (foreign && !converted) {
      sub = 'курса не было — в итоги не вошло';
    }
    return {
      key: `fin:${p.id}`,
      at: p.paid_at,
      title: [p.payee, p.title].filter(Boolean).join(' · '),
      sub,
      amount: converted && p.panel_minor !== null ? cash(p.panel_minor, p.panel_currency) : cash(p.amount_minor, p.currency),
    };
  });
  return [...fromCore, ...fromFin].sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
}

export function ratesLine(rates: FinView['rates'], dateText: (day: string) => string): string | null {
  if (!rates.list.length) {
    return null;
  }
  const parts = rates.list.map((r) => `1${NBSP}${sign(r.currency)} = ${decimal(r.rub_micro / 1_000_000)}${NBSP}₽${r.manual ? ' (свой)' : ''}`);
  const dates = rates.list.filter((r) => !r.manual && r.rate_date).map((r) => r.rate_date as string);
  const latest = dates.sort().at(-1);
  const head = rates.auto && latest ? `Курс ЦБ на ${dateText(latest)}` : 'Курс';
  return `${head}: ${parts.join(', ')}`;
}

export function usedCurrencies(fin: FinView): string[] {
  const used = new Set(CURRENCIES);
  for (const e of fin.expenses) {
    used.add(e.currency);
  }
  for (const a of fin.accounts) {
    if (a.currency) {
      used.add(a.currency);
    }
  }
  return [...used];
}

export function needsRates(fin: FinView): boolean {
  const panel = fin.currency;
  return fin.expenses.some((e) => e.currency !== panel) || fin.accounts.some((a) => a.currency !== null && a.currency !== panel);
}
