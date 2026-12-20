import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { dateLong, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { clientMoney } from '../cabinet/clientMoney';
import type { PayoutOption, Referral, ReferralTransfer, TransferDone, Withdrawal } from '../cabinet/model';
import { amountBody, refHistory, requestId, TRANSFER_NOTE, wholeAmount } from '../cabinet/transfers';
import { EMPTY_PAYOUT, firstPayout, payoutFields, payoutLabel, payoutProblem, payoutTarget, payoutTo, WITHDRAWAL_STATUS } from '../cabinet/withdrawals';
import { BackHead, useMini } from './MiniApp';

type Status = { text: string } | null;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function TransferBlock({ balance, onDone }: { balance: Money; onDone: (text: string) => Promise<void> }) {
  const money = clientMoney(useMini().site);
  const [amount, setAmount] = useState('');
  const [key, setKey] = useState(requestId);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>(null);

  const submit = async () => {
    if (busy) {
      return;
    }
    if (!amount.trim()) {
      setStatus({ text: t('Укажите сумму') });
      return;
    }
    setBusy(true);
    setStatus(null);
    try {
      const done = await api<TransferDone>('/api/client/m/referral/transfers', { method: 'POST', body: { amount: amountBody(amount), request_id: key } });
      setAmount('');
      setKey(requestId());
      await onDone(t('Готово: {amount} на основном балансе, теперь там {balance}.', { amount: money(done.transfer.amount), balance: money(done.balance) }));
    } catch (err) {
      setStatus({ text: failText(err, t('Перевод не прошёл')) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <p className="mn-notes">{t(TRANSFER_NOTE)}</p>
      <div className="mn-field">
        <input value={amount} onChange={(e) => setAmount(e.target.value)} inputMode="decimal" placeholder={t('Сумма')} aria-label={t('Сумма перевода')} maxLength={12} disabled={busy} />
        <button type="button" className="mn-link press" onClick={() => setAmount(wholeAmount(balance))} disabled={busy || balance.minor <= 0}>
          {t('Перевести всё')}
        </button>
      </div>
      {status ? (
        <p className="mn-error" role="alert">
          {status.text}
        </p>
      ) : null}
      <button type="button" className="mn-main mn-paybtn press" onClick={() => void submit()} disabled={busy}>
        {busy ? t('Переводим…') : t('Перевести на баланс')}
      </button>
    </>
  );
}

function TransferRow({ transfer }: { transfer: ReferralTransfer }) {
  const money = clientMoney(useMini().site);
  return (
    <li className="mn-payrow">
      <span className="mn-payrow-main">
        <strong>{t('На основной баланс')}</strong>
        <span>{dateLong(transfer.created_at, true)}</span>
      </span>
      <span className="mn-payrow-side">
        <strong className="num">{money(transfer.amount)}</strong>
        <span className="mn-tone ok">{t('Переведено')}</span>
      </span>
    </li>
  );
}

function WithdrawBlock({ balance, methods, onDone }: { balance: Money; methods: PayoutOption[]; onDone: (text: string) => Promise<void> }) {
  const { me, site } = useMini();
  const money = clientMoney(site);
  const [amount, setAmount] = useState('');
  const [method, setMethod] = useState('');
  const [form, setForm] = useState(EMPTY_PAYOUT);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>(null);
  const chosen = methods.find((m) => m.id === method) ?? methods.find((m) => m.id === firstPayout(methods, me.currency)) ?? null;

  const submit = async () => {
    if (busy) {
      return;
    }
    if (!chosen) {
      setStatus({ text: t('Выберите, куда вывести') });
      return;
    }
    const problem = payoutProblem(chosen, amount, form);
    if (problem) {
      setStatus({ text: problem });
      return;
    }
    setBusy(true);
    setStatus(null);
    try {
      await api('/api/client/m/referral/withdrawals', { method: 'POST', body: { amount: amountBody(amount), ...payoutFields(chosen, form) } });
      setAmount('');
      setForm(EMPTY_PAYOUT);
      await onDone(t('Заявка отправлена. Деньги придут после проверки, статус виден ниже.'));
    } catch (err) {
      setStatus({ text: failText(err, t('Заявка не отправилась')) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <p className="mn-notes">{chosen?.min ? t('Минимум — {min}. Заявку проверяют вручную, обычно за день-два.', { min: money(chosen.min) }) : t('Заявку проверяют вручную, обычно за день-два.')}</p>
      <div className="mn-field">
        <input value={amount} onChange={(e) => setAmount(e.target.value)} inputMode="decimal" placeholder={t('Сумма')} aria-label={t('Сумма вывода')} maxLength={12} disabled={busy} />
        <button type="button" className="mn-link press" onClick={() => setAmount(wholeAmount(balance))} disabled={busy}>
          {t('Вывести всё')}
        </button>
      </div>
      <div role="radiogroup" aria-label={t('Куда вывести')} className="mn-chips">
        {methods.map((m) => (
          <button key={m.id} type="button" role="radio" aria-checked={chosen?.id === m.id} className="mn-chip press" onClick={() => setMethod(m.id)} disabled={busy}>
            {m.title}
          </button>
        ))}
      </div>
      {chosen?.recipient ? (
        <>
          <div className="mn-field">
            <input value={form.bank} onChange={(e) => setForm({ ...form, bank: e.target.value })} placeholder={t('Банк')} aria-label={t('Банк')} maxLength={60} disabled={busy} />
          </div>
          <div className="mn-field">
            <input value={form.recipient} onChange={(e) => setForm({ ...form, recipient: e.target.value })} placeholder={t('Имя получателя')} aria-label={t('Имя получателя')} autoComplete="name" maxLength={100} disabled={busy} />
          </div>
        </>
      ) : null}
      <div className="mn-field">
        <input value={form.details} onChange={(e) => setForm({ ...form, details: e.target.value })} placeholder={chosen?.hint || t('Реквизиты')} aria-label={t('Реквизиты')} maxLength={200} disabled={busy} />
      </div>
      {status ? (
        <p className="mn-error" role="alert">
          {status.text}
        </p>
      ) : null}
      <button type="button" className="mn-main mn-paybtn press" onClick={() => void submit()} disabled={busy}>
        {busy ? t('Отправляем…') : t('Отправить заявку')}
      </button>
    </>
  );
}

function WithdrawalRow({ w, busy, onCancel }: { w: Withdrawal; busy: boolean; onCancel: (w: Withdrawal) => void }) {
  const money = clientMoney(useMini().site);
  const st = WITHDRAWAL_STATUS[w.status];
  const open = w.status === 'holding' || w.status === 'pending';
  return (
    <li className="mn-payrow">
      <span className="mn-payrow-main">
        <strong>
          {payoutLabel(w)} · {payoutTarget(w)}
        </strong>
        {payoutTo(w) ? <span>{payoutTo(w)}</span> : null}
        <span>
          {dateLong(w.created_at, true)}
          {w.comment ? ` · ${w.comment}` : ''}
        </span>
      </span>
      <span className="mn-payrow-side">
        <strong className="num">{money(w.amount)}</strong>
        <span className={`mn-tone ${st.tone}`}>{t(st.text)}</span>
      </span>
      {open ? (
        <button type="button" className="mn-link press mn-payrow-pay" onClick={() => onCancel(w)} disabled={busy}>
          {t('Отменить заявку')}
        </button>
      ) : null}
    </li>
  );
}

export function MiniWithdraw() {
  const { reload, site } = useMini();
  const money = clientMoney(site);
  const [data, setData] = useState<Referral | null | undefined>(undefined);
  const [busy, setBusy] = useState(false);
  const [mode, setMode] = useState<'transfer' | 'withdraw'>('transfer');
  const [status, setStatus] = useState<{ text: string; bad: boolean } | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<Referral>('/api/client/m/referral/me'));
    } catch {
      setData(null);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const refresh = useCallback(
    async (text: string) => {
      setStatus({ text, bad: false });
      await Promise.all([load(), reload().catch(() => undefined)]);
    },
    [load, reload],
  );

  if (data === undefined) {
    return (
      <main className="mn-page">
        <BackHead title={t('Заработанное')} />
        <p className="mn-muted">{t('Загружаем…')}</p>
      </main>
    );
  }

  const balance = data?.balance && data.balance.minor > 0 ? data.balance : null;
  const methods = data?.payout_methods ?? [];
  const canWithdraw = data?.withdrawals_enabled === true && methods.length > 0;
  const history = data ? refHistory(data) : [];
  const shown = canWithdraw ? mode : 'transfer';

  const cancel = async (item: Withdrawal) => {
    setBusy(true);
    setStatus(null);
    try {
      await api(`/api/client/m/referral/withdrawals/${item.id}/cancel`, { method: 'POST', body: {} });
      await load();
    } catch (err) {
      setStatus({ text: failText(err, t('Заявка не отменилась')), bad: true });
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="mn-page withdraw">
      <BackHead title={t('Заработанное')} />
      {data === null ? <p className="mn-note">{t('Приглашать друзей сейчас нельзя.')}</p> : null}
      {balance ? (
        <>
          <p className="mn-notes">
            <span className="mn-notes-strong">{t('На реферальном балансе {amount}', { amount: money(balance) })}</span>
          </p>
          {canWithdraw ? (
            <div className="mn-seg" role="group" aria-label={t('Что сделать с деньгами')}>
              <button type="button" aria-pressed={shown === 'transfer'} onClick={() => setMode('transfer')}>
                {t('На основной баланс')}
              </button>
              <button type="button" aria-pressed={shown === 'withdraw'} onClick={() => setMode('withdraw')}>
                {t('Вывести')}
              </button>
            </div>
          ) : null}
          {shown === 'transfer' ? <TransferBlock balance={balance} onDone={refresh} /> : <WithdrawBlock balance={balance} methods={methods} onDone={refresh} />}
        </>
      ) : data && !data.gift && !status ? (
        <p className="mn-notes">{t('Здесь пока пусто: деньги появятся, когда приглашённые друзья оплатят подписку.')}</p>
      ) : null}
      {data?.gift && !balance && !history.length && !status ? <p className="mn-notes">{t('Здесь пока пусто.')}</p> : null}
      {status ? (
        <p className={status.bad ? 'mn-error' : 'mn-note'} role={status.bad ? 'alert' : 'status'}>
          {status.text}
        </p>
      ) : null}
      {history.length > 0 ? (
        <ul className="mn-list mn-payrows" aria-label={t('История')}>
          {history.map((item) =>
            item.kind === 'transfer' ? <TransferRow key={`t${item.transfer.id}`} transfer={item.transfer} /> : <WithdrawalRow key={`w${item.withdrawal.id}`} w={item.withdrawal} busy={busy} onCancel={(w) => void cancel(w)} />,
          )}
        </ul>
      ) : null}
    </main>
  );
}
