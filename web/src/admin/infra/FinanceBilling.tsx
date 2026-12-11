import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateLong, dayLabel } from '../../lib/format';
import { Flag } from '../../lib/Flag';
import { usePhone } from '../../lib/media';
import { shortList } from '../../lib/shortList';
import { countryName } from '../home/model';
import { InfraHead } from './InfraHead';
import {
  amountInput,
  balanceLine,
  cash,
  count,
  dueNote,
  dueRows,
  everyHours,
  historyItems,
  monthLine,
  needsRates,
  parseAmount,
  parseRate,
  rateInput,
  ratesLine,
  repeatText,
  REPEATS,
  sign,
  signFirst,
  termText,
  TERMS,
  usedCurrencies,
  withChoice,
  type Account,
  type CorePayment,
  type CoreRow,
  type CoreView,
  type DueRow,
  type Expense,
  type FinView,
  type Payment,
  type Provider,
  type Tone,
} from './finance';
import '../form.css';
import './infra.css';

const BASE = '/api/admin/m/server_finance';
const HISTORY_FIRST = 6;
const HISTORY_STEP = 20;
const TONE: Record<Tone, string | undefined> = { late: 'fin-late', soon: 'fin-soon', plain: undefined };

type Open = { kind: 'paid' | 'skip' | 'term'; key: string };
type ExpenseForm = { id: number | null; title: string; payee: string; amount: string; currency: string; months: number; due: string; removing: boolean };
type ProviderForm = { uuid: string | null; name: string; url: string; hoster: string; token: string; threshold: string };
type RateForm = { currency: string; raw: string };

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function day(value: string): string {
  return dateLong(`${value}T12:00:00`);
}

function unconvertedText(n: number): string {
  const one = n % 10 === 1 && n % 100 !== 11;
  return `${count(n, 'расход', 'расхода', 'расходов')} в другой валюте ${one ? 'не вошёл' : 'не вошли'} в сумму: для ${one ? 'него' : 'них'} нет курса. Курс задаётся внизу страницы`;
}

function nodeSub(row: CoreRow | undefined): string {
  const place = row ? [row.city, countryName(row.country_code)].filter(Boolean).join(', ') : '';
  return place ? `Нода · ${place}` : 'Нода';
}

function Bar({ label, children, actions }: { label: string; children: ReactNode; actions: ReactNode }) {
  return (
    <div role="group" aria-label={label} className="bl-bar">
      <div className="cc-note">
        <span className="cc-note-text wide fin-confirm">{children}</span>
        <span className="cc-btns">{actions}</span>
      </div>
    </div>
  );
}

function AmountField({
  value,
  onChange,
  currency,
  label,
  onEnter,
  onEscape,
  busy,
}: {
  value: string;
  onChange: (value: string) => void;
  currency: string;
  label: string;
  onEnter: () => void;
  onEscape: () => void;
  busy: boolean;
}) {
  return (
    <span className="unit-field">
      {signFirst(currency) ? <span className="muted">{sign(currency)}</span> : null}
      <input
        className="field num"
        inputMode="decimal"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            onEnter();
          }
          if (e.key === 'Escape') {
            onEscape();
          }
        }}
        aria-label={label}
        autoFocus
        disabled={busy}
      />
      {signFirst(currency) ? null : <span className="muted">{sign(currency)}</span>}
    </span>
  );
}

export function FinanceBilling() {
  const [core, setCore] = useState<CoreView | null>(null);
  const [fin, setFin] = useState<FinView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState<Open | null>(null);
  const [raw, setRaw] = useState('');
  const [months, setMonths] = useState(1);
  const [expenseForm, setExpenseForm] = useState<ExpenseForm | null>(null);
  const [providerForm, setProviderForm] = useState<ProviderForm | null>(null);
  const [rateForm, setRateForm] = useState<RateForm | null>(null);
  const [moreCore, setMoreCore] = useState<CorePayment[]>([]);
  const [moreFin, setMoreFin] = useState<Payment[]>([]);
  const [shown, setShown] = useState(HISTORY_FIRST);
  const [moreBusy, setMoreBusy] = useState(false);
  const [whole, setWhole] = useState(false);
  const phone = usePhone();

  const load = useCallback(async () => {
    try {
      const [coreView, finView] = await Promise.all([api<CoreView>('/api/admin/infra/billing/view'), api<FinView>(`${BASE}/view`)]);
      setCore(coreView);
      setFin(finView);
      setMoreCore([]);
      setMoreFin([]);
      setShown(HISTORY_FIRST);
      setError(null);
    } catch (err) {
      setError(failText(err, 'Оплаты серверов не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (work: () => Promise<string | null>, fallback: string) => {
    setBusy(true);
    setNote(null);
    try {
      const done = await work();
      if (done) {
        setNote(done);
      }
      await load();
    } catch (err) {
      setNote(failText(err, fallback));
    } finally {
      setBusy(false);
    }
  };

  const panel = fin?.currency ?? 'RUB';
  const rows = core && fin ? dueRows(core, fin, nodeSub) : [];
  const visible = phone && !whole ? shortList(rows, (r) => r.daysLeft !== null && r.daysLeft <= 7) : rows;
  const line = core && fin ? monthLine(core, fin) : null;
  const today = fin ? day(fin.today) : '';

  const openPaid = (row: DueRow) => {
    setOpen({ kind: 'paid', key: row.key });
    setRaw(amountInput(row.amount));
  };

  const openTerm = (row: DueRow) => {
    setOpen({ kind: 'term', key: row.key });
    setRaw(amountInput(row.amount));
    setMonths(row.node?.months ?? 1);
  };

  const readAmount = (): number | null | 'bad' => {
    const minor = parseAmount(raw);
    if (minor === 'bad' || minor === 0) {
      setNote('Сумма — число больше нуля, до двух знаков после запятой');
      return 'bad';
    }
    return minor;
  };

  const paid = (row: DueRow) => {
    const minor = readAmount();
    if (minor === 'bad') {
      return;
    }
    void run(async () => {
      if (row.node) {
        const moved = await api<{ next_billing_at: string }>(`${BASE}/nodes/${row.node.billing_uuid}/paid`, { method: 'POST', body: { amount_minor: minor } });
        setOpen(null);
        return `Оплата ${row.title} записана, следующая — ${dateLong(moved.next_billing_at)}`;
      }
      const result = await api<{ next_due_at: string | null }>(`${BASE}/expenses/${row.expense?.id ?? 0}/paid`, { method: 'POST', body: { amount_minor: minor } });
      setOpen(null);
      return result.next_due_at ? `Оплата «${row.title}» записана, следующая — ${dateLong(result.next_due_at)}` : `Оплата «${row.title}» записана`;
    }, 'Оплата не записалась');
  };

  const skip = (row: DueRow) => {
    void run(async () => {
      const next = row.node
        ? (await api<{ next_billing_at: string }>(`${BASE}/nodes/${row.node.billing_uuid}/skip`, { method: 'POST', body: {} })).next_billing_at
        : (await api<{ next_due_at: string }>(`${BASE}/expenses/${row.expense?.id ?? 0}/skip`, { method: 'POST', body: {} })).next_due_at;
      setOpen(null);
      return `Оплата ${row.node ? row.title : `«${row.title}»`} пропущена, следующая — ${dateLong(next)}`;
    }, 'Оплата не пропустилась');
  };

  const saveTerm = (row: DueRow) => {
    const minor = readAmount();
    if (minor === 'bad' || !row.node) {
      return;
    }
    const billing = row.node.billing_uuid;
    void run(async () => {
      await api(`${BASE}/nodes/${billing}/term`, { method: 'PUT', body: { months, amount_minor: minor } });
      setOpen(null);
      return null;
    }, 'Цена не сохранилась');
  };

  const editExpense = (expense: Expense) => {
    setExpenseForm({
      id: expense.id,
      title: expense.title,
      payee: expense.payee ?? '',
      amount: amountInput(expense.amount_minor),
      currency: expense.currency,
      months: expense.months ?? 0,
      due: expense.due_on ?? '',
      removing: false,
    });
  };

  const saveExpense = () => {
    if (!expenseForm) {
      return;
    }
    const form = expenseForm;
    const minor = parseAmount(form.amount);
    if (!form.title.trim()) {
      setNote('Укажите название расхода');
      return;
    }
    if (minor === null || minor === 'bad' || minor === 0) {
      setNote('Сумма — число больше нуля, до двух знаков после запятой');
      return;
    }
    const body = {
      title: form.title.trim(),
      payee: form.payee.trim() || null,
      amount_minor: minor,
      currency: form.currency,
      months: form.months || null,
      due_on: form.due || null,
    };
    void run(async () => {
      if (form.id === null) {
        await api(`${BASE}/expenses`, { method: 'POST', body });
      } else {
        await api(`${BASE}/expenses/${form.id}`, { method: 'PUT', body });
      }
      setExpenseForm(null);
      return null;
    }, 'Расход не сохранился');
  };

  const removeExpense = () => {
    if (!expenseForm || expenseForm.id === null) {
      return;
    }
    const { id, title } = expenseForm;
    void run(async () => {
      await api(`${BASE}/expenses/${id}`, { method: 'DELETE' });
      setExpenseForm(null);
      return `Расход «${title}» удалён, оплаты в истории остались`;
    }, 'Расход не удалился');
  };

  const accountOf = (uuid: string | null): Account | undefined => (uuid ? fin?.accounts.find((a) => a.provider_uuid === uuid) : undefined);

  const editProvider = (provider: Provider) => {
    const account = accountOf(provider.uuid);
    setProviderForm({
      uuid: provider.uuid,
      name: provider.name,
      url: provider.login_url ?? '',
      hoster: account?.hoster ?? '',
      token: '',
      threshold: amountInput(account?.threshold_minor ?? null),
    });
  };

  const saveProvider = () => {
    if (!providerForm || !core) {
      return;
    }
    const form = providerForm;
    const name = form.name.trim();
    const token = form.token.trim();
    const threshold = parseAmount(form.threshold);
    const account = accountOf(form.uuid);
    if (!name) {
      setNote('Укажите название провайдера');
      return;
    }
    if (threshold === 'bad') {
      setNote('Порог — число, до двух знаков после запятой');
      return;
    }
    if (form.hoster && !token && !(account?.has_key && account.hoster === form.hoster)) {
      setNote('Вставьте ключ API — без него баланс не проверить');
      return;
    }
    void run(async () => {
      const body = { name, login_url: form.url.trim() || null };
      let uuid = form.uuid;
      if (uuid) {
        const was = core.providers.find((p) => p.provider.uuid === uuid)?.provider;
        if (!was || was.name !== body.name || (was.login_url ?? null) !== body.login_url) {
          await api(`/api/admin/infra/providers/${uuid}`, { method: 'PUT', body });
        }
      } else {
        uuid = (await api<Provider>('/api/admin/infra/providers', { method: 'POST', body })).uuid;
      }
      let done: string | null = null;
      if (form.hoster) {
        const saved = await api<Account>(`${BASE}/accounts/${uuid}`, {
          method: 'PUT',
          body: { provider: name, hoster: form.hoster, token: token || null, threshold_minor: threshold },
        });
        if (saved.problem) {
          done = `${name} сохранён, но баланс не получен: ${saved.problem}`;
        }
      } else if (account) {
        await api(`${BASE}/accounts/${uuid}`, { method: 'DELETE' });
      }
      setProviderForm(null);
      return done;
    }, 'Провайдер не сохранился');
  };

  const checkNow = (uuid: string) => {
    void run(async () => {
      const account = await api<Account>(`${BASE}/accounts/${uuid}/check`, { method: 'POST', body: {} });
      return balanceLine(account, panel).text;
    }, 'Баланс не проверился');
  };

  const pickRate = (currency: string) => {
    const rate = fin?.rates.list.find((r) => r.currency === currency);
    setRateForm({ currency, raw: rate ? rateInput(rate.rub_micro) : '' });
  };

  const editRate = () => {
    if (!fin) {
      return;
    }
    const first = fin.rates.list.find((r) => r.manual) ?? fin.rates.list[0];
    pickRate(first?.currency ?? (panel === 'RUB' ? 'USD' : panel));
  };

  const saveRate = () => {
    if (!rateForm) {
      return;
    }
    const micro = parseRate(rateForm.raw);
    if (micro === 'bad') {
      setNote('Курс — число больше нуля, до четырёх знаков после запятой');
      return;
    }
    const { currency } = rateForm;
    void run(async () => {
      await api(`${BASE}/rates/${currency}`, { method: 'PUT', body: { rub_micro: micro } });
      setRateForm(null);
      return null;
    }, 'Курс не сохранился');
  };

  const clearRate = () => {
    if (!rateForm) {
      return;
    }
    const { currency } = rateForm;
    void run(async () => {
      const reply = await api<{ problem: string | null }>(`${BASE}/rates/${currency}`, { method: 'DELETE' });
      setRateForm(null);
      return reply.problem ? `Курс ЦБ сейчас не получен: ${reply.problem}. Панель попробует ещё раз позже` : null;
    }, 'Курс ЦБ не вернулся');
  };

  const items = core && fin ? historyItems([...core.history, ...moreCore], [...fin.payments, ...moreFin]) : [];
  const coreLoaded = (core?.history.length ?? 0) + moreCore.length;
  const finLoaded = (fin?.payments.length ?? 0) + moreFin.length;
  const coreLeft = core ? core.history_total > coreLoaded : false;
  const finLeft = fin ? fin.payments_total > finLoaded : false;

  const loadMore = async () => {
    const want = shown + HISTORY_STEP;
    if (items.length >= want || (!coreLeft && !finLeft)) {
      setShown(want);
      return;
    }
    setMoreBusy(true);
    try {
      const [olderCore, olderFin] = await Promise.all([
        coreLeft
          ? api<{ records: CorePayment[] }>(`/api/admin/infra/billing/history?start=${coreLoaded}&size=${HISTORY_STEP}`).then((r) => r.records)
          : Promise.resolve<CorePayment[]>([]),
        finLeft ? api<{ items: Payment[] }>(`${BASE}/payments?offset=${finLoaded}`).then((r) => r.items) : Promise.resolve<Payment[]>([]),
      ]);
      setMoreCore((prev) => [...prev, ...olderCore]);
      setMoreFin((prev) => [...prev, ...olderFin]);
      setShown(want);
    } catch (err) {
      setNote(failText(err, 'История не загрузилась'));
    } finally {
      setMoreBusy(false);
    }
  };

  const ratesText = fin ? ratesLine(fin.rates, day) : null;
  const rateChoices = fin ? usedCurrencies(fin).filter((c) => c !== 'RUB') : [];
  const manualRate = rateForm ? Boolean(fin?.rates.list.find((r) => r.currency === rateForm.currency)?.manual) : false;

  return (
    <div className="inf">
      <InfraHead current="billing" />
      {error && !(core && fin) ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {core && fin && line ? (
        <div className="inf-col" style={{ gap: 4 }}>
          <p className="inf-summary">{line.head}</p>
          {line.share ? <span className="muted">{line.share}</span> : null}
          {line.unconverted ? <span className="cap">{unconvertedText(line.unconverted)}</span> : null}
          {core.rows.some((r) => !r.price) ? <span className="cap">Укажите цену у каждой ноды — тогда суммы за месяц будут точными</span> : null}
        </div>
      ) : null}
      {note ? (
        <p role="status" className="cap" style={{ color: 'var(--ink-2)' }}>
          {note}
        </p>
      ) : null}

      <section className="inf-card" aria-labelledby="bill-h">
        <h2 id="bill-h" className="hm-h2b bl-h">
          Ближайшие оплаты
        </h2>
        <div className="inf-scroll">
          <div role="table" aria-label="Ближайшие оплаты" className="bl-table">
            <div role="row" className="bl-row fin-row head">
              <span role="columnheader">Платёж</span>
              <span role="columnheader">Кому</span>
              <span role="columnheader" className="right">
                Сумма
              </span>
              <span role="columnheader">Следующая оплата</span>
              <span role="columnheader">
                <span className="sr-only">Действия</span>
              </span>
            </div>
            {core && fin && rows.length === 0 ? <div className="inf-empty">Оплат пока нет: откройте ноду в «Нодах», нажмите «Изменить» и укажите провайдера и дату оплаты. Или добавьте прочий расход</div> : null}
            {visible.map((row) => {
              const due = dueNote(row.daysLeft);
              const isOpen = (kind: Open['kind']) => open?.kind === kind && open.key === row.key;
              const canSkip = row.node !== null || Boolean(row.expense?.months && row.expense.due_on);
              const name = row.node ? row.title : `«${row.title}»`;
              const close = () => setOpen(null);
              const nextText = row.nextAfter
                ? `Следующая оплата — ${dateLong(row.nextAfter)}.`
                : row.expense && !row.expense.months
                  ? 'Расход разовый — после записи пропадёт из списка.'
                  : 'Дата следующей оплаты сдвинется на срок повтора.';
              return (
                <div key={row.key} className="bl-group">
                  <div role="row" className="bl-row fin-row">
                    <span role="cell" className="inf-col bl-name" style={{ minWidth: 0 }}>
                      {row.expense ? (
                        <button type="button" className="bl-price fin-name" onClick={() => row.expense && editExpense(row.expense)} disabled={busy} aria-label={`Изменить расход ${row.title}`}>
                          {row.title}
                        </button>
                      ) : (
                        <strong>
                          {row.country ? <Flag code={row.country} /> : null}
                          {row.title}
                        </strong>
                      )}
                      <span className="inf-sub sp-ell">{row.sub}</span>
                    </span>
                    <span role="cell" className="sp-ell bl-payee">
                      {row.payee && row.link ? (
                        <a className="hm-link" href={row.link} target="_blank" rel="noreferrer" aria-label={`Кабинет провайдера ${row.payee}`}>
                          {row.payee}
                        </a>
                      ) : (
                        (row.payee ?? <span className="muted">—</span>)
                      )}
                    </span>
                    <span role="cell" className="fin-amount num">
                      {row.node ? (
                        <button
                          type="button"
                          className="bl-price"
                          onClick={() => (isOpen('term') ? close() : openTerm(row))}
                          disabled={busy || !row.node.node_uuid}
                          aria-expanded={isOpen('term')}
                          aria-label={`Цена и срок оплаты ${row.title}`}
                        >
                          {row.amount !== null ? cash(row.amount, row.currency) : 'указать'}
                        </button>
                      ) : (
                        <strong>{row.amount !== null ? cash(row.amount, row.currency) : '—'}</strong>
                      )}
                      <span className="inf-sub">
                        {row.per}
                        {row.approx !== null ? ` · ≈ ${cash(row.approx, panel)}` : ''}
                      </span>
                    </span>
                    <span role="cell" className="inf-col bl-due">
                      <span className={TONE[due.tone]}>
                        {row.dueOn ? day(row.dueOn) : 'дата не задана'}
                        {due.text ? ` · ${due.text}` : ''}
                      </span>
                    </span>
                    <span role="cell" className="bl-actions fin-actions">
                      <button
                        type="button"
                        className="b34 hov"
                        aria-expanded={isOpen('paid')}
                        aria-label={`Отметить оплату ${row.title}`}
                        onClick={() => (isOpen('paid') ? close() : openPaid(row))}
                        style={isOpen('paid') ? { background: 'var(--surface-2)' } : undefined}
                        disabled={busy}
                      >
                        Оплачено
                      </button>
                      {canSkip ? (
                        <button
                          type="button"
                          className="b34 hov"
                          aria-expanded={isOpen('skip')}
                          aria-label={`Пропустить оплату ${row.title}`}
                          onClick={() => (isOpen('skip') ? close() : setOpen({ kind: 'skip', key: row.key }))}
                          style={isOpen('skip') ? { background: 'var(--surface-2)' } : undefined}
                          disabled={busy}
                        >
                          Пропустить
                        </button>
                      ) : null}
                    </span>
                  </div>
                  {isOpen('paid') ? (
                    <Bar
                      label={`Записать оплату ${row.title}`}
                      actions={
                        <>
                          <button type="button" className="b34 on-surface" onClick={() => paid(row)} disabled={busy}>
                            Записать
                          </button>
                          <button type="button" className="b34 on-surface" onClick={close} disabled={busy}>
                            Отменить
                          </button>
                        </>
                      }
                    >
                      <strong>Оплачено {name}:</strong>
                      <AmountField value={raw} onChange={setRaw} currency={row.currency} label={`Сумма оплаты ${row.title}`} onEnter={() => paid(row)} onEscape={close} busy={busy} />
                      <span>
                        сегодня, {today}. {nextText}
                      </span>
                    </Bar>
                  ) : null}
                  {isOpen('skip') ? (
                    <Bar
                      label={`Пропустить оплату ${row.title}`}
                      actions={
                        <>
                          <button type="button" className="b34 on-surface" onClick={() => skip(row)} disabled={busy}>
                            Пропустить
                          </button>
                          <button type="button" className="b34 on-surface" onClick={close} disabled={busy}>
                            Отменить
                          </button>
                        </>
                      }
                    >
                      <strong>Пропустить оплату {name}?</strong>
                      <span>В историю ничего не запишется. {row.nextAfter ? `Следующая оплата — ${dateLong(row.nextAfter)}.` : ''}</span>
                    </Bar>
                  ) : null}
                  {isOpen('term') && row.node ? (
                    <Bar
                      label={`Цена и срок оплаты ${row.title}`}
                      actions={
                        <>
                          <button type="button" className="b34 on-surface" onClick={() => saveTerm(row)} disabled={busy}>
                            Сохранить
                          </button>
                          <button type="button" className="b34 on-surface" onClick={close} disabled={busy}>
                            Отменить
                          </button>
                        </>
                      }
                    >
                      <strong>Цена {row.title}:</strong>
                      <AmountField value={raw} onChange={setRaw} currency={row.currency} label={`Цена ${row.title} за срок`} onEnter={() => saveTerm(row)} onEscape={close} busy={busy} />
                      <select className="field" value={months} onChange={(e) => setMonths(Number(e.target.value))} aria-label={`Срок оплаты ${row.title}`} disabled={busy}>
                        {withChoice(TERMS, row.node.months).map((m) => (
                          <option key={m} value={m}>
                            {termText(m)}
                          </option>
                        ))}
                      </select>
                      <span>Дата следующей оплаты сдвигается на этот срок.</span>
                    </Bar>
                  ) : null}
                </div>
              );
            })}
          </div>
        </div>
        {visible.length < rows.length ? (
          <button type="button" className="bl-add fin-addrow" onClick={() => setWhole(true)}>
            Показать все, ещё {rows.length - visible.length}
          </button>
        ) : null}
        {expenseForm ? (
          <ExpenseEditor form={expenseForm} setForm={setExpenseForm} currencies={fin ? usedCurrencies(fin) : []} busy={busy} onSave={saveExpense} onRemove={removeExpense} />
        ) : (
          <button
            type="button"
            className="bl-add fin-addrow"
            onClick={() => setExpenseForm({ id: null, title: '', payee: '', amount: '', currency: panel, months: 1, due: '', removing: false })}
            disabled={busy || !fin}
          >
            Добавить расход
          </button>
        )}
      </section>

      <div className="hm-cols" style={{ alignItems: 'stretch' }}>
        <section className="inf-card bl-box" aria-labelledby="prov-h">
          <h2 id="prov-h" className="hm-h2b" style={{ marginBottom: 10 }}>
            Провайдеры и балансы
          </h2>
          {fin
            ? core?.providers.map((p) => {
                const account = accountOf(p.provider.uuid);
                if (providerForm?.uuid === p.provider.uuid) {
                  return <ProviderEditor key={p.provider.uuid} form={providerForm} setForm={setProviderForm} fin={fin} account={account} busy={busy} onSave={saveProvider} onCheck={checkNow} />;
                }
                const balance = balanceLine(account, panel);
                return (
                  <div key={p.provider.uuid} className="bl-prov">
                    <span style={{ flex: 1, minWidth: 0 }}>
                      <strong>{p.provider.name}</strong>
                      <span style={{ color: 'var(--ink-2)' }}>
                        {' '}
                        · {count(p.nodes, 'нода', 'ноды', 'нод')}
                        {p.monthly.minor > 0 ? ` · ${cash(p.monthly.minor, panel)} в месяц` : ''}
                      </span>
                      <span className={`fin-bal ${balance.tone}`}>{balance.text}</span>
                    </span>
                    <button type="button" className="b34 hov" aria-label={`Изменить провайдера ${p.provider.name}`} onClick={() => editProvider(p.provider)} disabled={busy}>
                      Изменить
                    </button>
                  </div>
                );
              })
            : null}
          {fin && providerForm && providerForm.uuid === null ? (
            <ProviderEditor form={providerForm} setForm={setProviderForm} fin={fin} account={undefined} busy={busy} onSave={saveProvider} onCheck={checkNow} />
          ) : null}
          <button type="button" className="bl-add" onClick={() => setProviderForm({ uuid: null, name: '', url: '', hoster: '', token: '', threshold: '' })} disabled={busy || !fin}>
            Добавить провайдера
          </button>
        </section>
        <section className="inf-card bl-box" aria-labelledby="hist-h">
          <div className="hm-panehead" style={{ padding: 0, marginBottom: 10 }}>
            <h2 id="hist-h" className="hm-h2b">
              История
            </h2>
            {core && fin ? <span className="muted">С начала учёта {cash(core.spent_total.minor + fin.spent_total_minor, panel)}</span> : null}
          </div>
          {core && fin && items.length === 0 ? (
            <p className="inf-empty" style={{ padding: '11px 0' }}>
              Оплат ещё не отмечали
            </p>
          ) : null}
          {items.slice(0, shown).map((h) => (
            <div key={h.key} className="bl-hist">
              <span className="sp-small muted">{dayLabel(h.at)}</span>
              <span style={{ fontWeight: 600 }}>
                {h.title}
                {h.sub ? (
                  <span className="inf-sub" style={{ display: 'block', fontWeight: 400 }}>
                    {h.sub}
                  </span>
                ) : null}
              </span>
              <span className="num" style={{ fontWeight: 700 }}>
                {h.amount}
              </span>
            </div>
          ))}
          {items.length > shown || coreLeft || finLeft ? (
            <button type="button" className="bl-add" onClick={() => void loadMore()} disabled={moreBusy}>
              {moreBusy ? 'Загружаем…' : 'Показать ещё'}
            </button>
          ) : null}
        </section>
      </div>

      {fin && (ratesText || needsRates(fin)) ? (
        rateForm ? (
          <div className="cc-note fin-ratebar" role="group" aria-label="Курс валют">
            <span className="cc-note-text wide fin-confirm">
              <strong>Курс:</strong>
              <span>1</span>
              <select className="field" value={rateForm.currency} onChange={(e) => pickRate(e.target.value)} aria-label="Валюта" disabled={busy}>
                {rateChoices.map((c) => (
                  <option key={c} value={c}>
                    {sign(c)}
                  </option>
                ))}
              </select>
              <span>=</span>
              <input
                className="field num"
                inputMode="decimal"
                value={rateForm.raw}
                onChange={(e) => setRateForm({ ...rateForm, raw: e.target.value })}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    saveRate();
                  }
                  if (e.key === 'Escape') {
                    setRateForm(null);
                  }
                }}
                aria-label="Курс в рублях"
                autoFocus
                disabled={busy}
              />
              <span>₽ — {fin.rates.auto ? 'свой курс, ЦБ его не перезапишет, пока не нажмёте «Брать у ЦБ».' : 'курс ЦБ выключен в настройках модуля, суммы пересчитываются по этому курсу.'}</span>
            </span>
            <span className="cc-btns">
              <button type="button" className="b34 on-surface" onClick={saveRate} disabled={busy}>
                Сохранить
              </button>
              {fin.rates.auto && manualRate ? (
                <button type="button" className="b34 on-surface" onClick={clearRate} disabled={busy}>
                  Брать у ЦБ
                </button>
              ) : null}
              <button type="button" className="b34 on-surface" onClick={() => setRateForm(null)} disabled={busy}>
                Отменить
              </button>
            </span>
          </div>
        ) : (
          <p className="cap fin-rates">
            <span>{ratesText ?? 'Курса валют пока нет — суммы в другой валюте не пересчитываются'}</span>
            <button type="button" className="fin-link" onClick={editRate} disabled={busy}>
              {ratesText ? 'Изменить курс' : 'Задать курс'}
            </button>
          </p>
        )
      ) : null}
    </div>
  );
}

function ExpenseEditor({
  form,
  setForm,
  currencies,
  busy,
  onSave,
  onRemove,
}: {
  form: ExpenseForm;
  setForm: (form: ExpenseForm | null) => void;
  currencies: string[];
  busy: boolean;
  onSave: () => void;
  onRemove: () => void;
}) {
  const choices = currencies.includes(form.currency) ? currencies : [...currencies, form.currency];
  return (
    <>
      <div className="fin-form" role="group" aria-label={form.id === null ? 'Новый расход' : `Изменить расход ${form.title}`}>
        <label>
          {form.id === null ? 'Новый расход' : 'Расход'}
          <input className="field" value={form.title} maxLength={120} placeholder="Например, домен или лицензия" onChange={(e) => setForm({ ...form, title: e.target.value })} disabled={busy} autoFocus />
        </label>
        <label>
          Кому
          <input className="field" value={form.payee} maxLength={120} placeholder="Необязательно" onChange={(e) => setForm({ ...form, payee: e.target.value })} disabled={busy} />
        </label>
        <label>
          Сумма
          <input className="field num" inputMode="decimal" value={form.amount} onChange={(e) => setForm({ ...form, amount: e.target.value })} disabled={busy} />
        </label>
        <label>
          Валюта
          <select className="field" value={form.currency} onChange={(e) => setForm({ ...form, currency: e.target.value })} disabled={busy}>
            {choices.map((c) => (
              <option key={c} value={c}>
                {sign(c)}
              </option>
            ))}
          </select>
        </label>
        <label>
          Повтор
          <select className="field" value={form.months} onChange={(e) => setForm({ ...form, months: Number(e.target.value) })} disabled={busy}>
            {withChoice(REPEATS, form.months).map((m) => (
              <option key={m} value={m}>
                {repeatText(m)}
              </option>
            ))}
          </select>
        </label>
        <label>
          {form.months ? 'Следующая оплата' : 'Когда оплатить'}
          <input className="field" type="date" value={form.due} onChange={(e) => setForm({ ...form, due: e.target.value })} disabled={busy} />
        </label>
      </div>
      {form.removing ? (
        <Bar
          label={`Удалить расход ${form.title}`}
          actions={
            <>
              <button type="button" className="b34 on-surface" onClick={onRemove} disabled={busy}>
                Удалить
              </button>
              <button type="button" className="b34 on-surface" onClick={() => setForm({ ...form, removing: false })} disabled={busy}>
                Отменить
              </button>
            </>
          }
        >
          <strong>Удалить расход «{form.title}»?</strong>
          <span>Напоминаний больше не будет, оплаты в истории останутся.</span>
        </Bar>
      ) : (
        <div className="fin-formbtns">
          <button type="button" className="b34 hov" onClick={onSave} disabled={busy}>
            {form.id === null ? 'Добавить' : 'Сохранить'}
          </button>
          {form.id !== null ? (
            <button type="button" className="b34 hov" onClick={() => setForm({ ...form, removing: true })} disabled={busy}>
              Удалить
            </button>
          ) : null}
          <button type="button" className="b34 hov" onClick={() => setForm(null)} disabled={busy}>
            Отменить
          </button>
        </div>
      )}
    </>
  );
}

function ProviderEditor({
  form,
  setForm,
  fin,
  account,
  busy,
  onSave,
  onCheck,
}: {
  form: ProviderForm;
  setForm: (form: ProviderForm | null) => void;
  fin: FinView;
  account: Account | undefined;
  busy: boolean;
  onSave: () => void;
  onCheck: (uuid: string) => void;
}) {
  const hoster = fin.hosters.find((h) => h.id === form.hoster);
  const sameHoster = account !== undefined && account.hoster === form.hoster;
  const keySaved = Boolean(sameHoster && account?.has_key);
  const currency = (sameHoster ? account?.currency : null) ?? hoster?.currency ?? fin.currency;
  return (
    <div className="bl-provform">
      <input className="field" value={form.name} maxLength={60} placeholder="Название, например Hetzner" aria-label="Название провайдера" onChange={(e) => setForm({ ...form, name: e.target.value })} disabled={busy} autoFocus />
      <input className="field" value={form.url} maxLength={300} placeholder="Ссылка на кабинет, https://…" aria-label="Ссылка на кабинет провайдера" onChange={(e) => setForm({ ...form, url: e.target.value })} disabled={busy} />
      <span className="fin-label">Баланс по API</span>
      <div className="fin-keyrow">
        <select className="field" value={form.hoster} aria-label="Хостер, у которого проверять баланс" onChange={(e) => setForm({ ...form, hoster: e.target.value })} disabled={busy}>
          <option value="">Не подключать</option>
          {fin.hosters.map((h) => (
            <option key={h.id} value={h.id}>
              {h.title}
            </option>
          ))}
        </select>
        {hoster ? (
          <>
            <input
              className="field"
              type="password"
              autoComplete="off"
              data-lpignore="true"
              data-1p-ignore="true"
              value={form.token}
              placeholder={keySaved ? 'Ключ сохранён' : 'Ключ API'}
              aria-label="Ключ API"
              onChange={(e) => setForm({ ...form, token: e.target.value })}
              disabled={busy}
            />
            <span className="unit-field">
              {signFirst(currency) ? <span className="muted">{sign(currency)}</span> : null}
              <input className="field num" inputMode="decimal" value={form.threshold} placeholder="Порог" aria-label="Порог баланса для уведомления" onChange={(e) => setForm({ ...form, threshold: e.target.value })} disabled={busy} />
              {signFirst(currency) ? null : <span className="muted">{sign(currency)}</span>}
            </span>
          </>
        ) : null}
      </div>
      {hoster ? (
        <span className="cap">
          {hoster.key_hint}. Ключ хранится зашифрованным. Баланс проверяем {everyHours(fin.settings.balance_hours)}; ниже порога — сообщение в группу уведомлений (вид «Оплата серверов и балансы хостеров»), не чаще раза в сутки.
        </span>
      ) : null}
      <span className="cc-btns">
        <button type="button" className="b34 hov" onClick={onSave} disabled={busy || !form.name.trim()}>
          {form.uuid ? 'Сохранить' : 'Добавить'}
        </button>
        {form.uuid && keySaved ? (
          <button type="button" className="b34 hov" onClick={() => form.uuid && onCheck(form.uuid)} disabled={busy}>
            Проверить сейчас
          </button>
        ) : null}
        <button type="button" className="b34 hov" onClick={() => setForm(null)} disabled={busy}>
          Отменить
        </button>
      </span>
    </div>
  );
}
