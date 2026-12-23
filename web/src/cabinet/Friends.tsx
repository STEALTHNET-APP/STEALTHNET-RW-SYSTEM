import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { dateLong, type Money } from '../lib/format';
import { t } from '../lib/i18n';
import { friendBonusText, giftTerms, inviteShareUrl, inviteSheet, levelRows, siteInviteLink } from '../lib/referral';
import { clientMoney } from './clientMoney';
import { Card, useCabinet, useFriendsName } from './CabinetApp';
import { InvitedCards } from './Invited';
import { ReferralQr } from './ReferralQr';
import type { PayoutOption, Referral, TransferDone, Withdrawal } from './model';
import { amountBody, refHistory, requestId, TRANSFER_NOTE, wholeAmount } from './transfers';
import { EMPTY_PAYOUT, firstPayout, payoutFields, payoutLabel as methodLabel, payoutProblem, payoutTarget, payoutTo, WITHDRAWAL_STATUS as STATUS } from './withdrawals';

type Status = { text: string; bad: boolean } | null;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function StatusLine({ status }: { status: Status }) {
  if (!status) {
    return null;
  }
  return (
    <p className={status.bad ? 'cb-error' : 'cb-small cb-muted'} role={status.bad ? 'alert' : 'status'}>
      {status.text}
    </p>
  );
}

function TransferForm({ balance, onDone }: { balance: Money; onDone: (text: string) => Promise<void> }) {
  const money = clientMoney(useCabinet().site);
  const [amount, setAmount] = useState('');
  const [key, setKey] = useState(requestId);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>(null);

  const submit = async () => {
    if (busy) {
      return;
    }
    if (!amount.trim()) {
      setStatus({ text: t('Укажите сумму'), bad: true });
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
      setStatus({ text: failText(err, t('Перевод не прошёл')), bad: true });
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <p className="cb-small cb-muted">{t(TRANSFER_NOTE)}</p>
      <label className="cb-field">
        {t('Сумма')}
        <span className="cb-wamount">
          <input inputMode="decimal" value={amount} onChange={(e) => setAmount(e.target.value)} placeholder="0" disabled={busy} />
          <button type="button" className="cb-text" onClick={() => setAmount(wholeAmount(balance))} disabled={busy || balance.minor <= 0}>
            {t('Всё')}
          </button>
        </span>
      </label>
      <StatusLine status={status} />
      <div className="cb-btns">
        <button type="button" className="cb-main" onClick={() => void submit()} disabled={busy}>
          {busy ? t('Переводим…') : t('Перевести на баланс')}
        </button>
      </div>
    </>
  );
}

function WithdrawForm({ balance, methods, onDone }: { balance: Money; methods: PayoutOption[]; onDone: (text: string) => Promise<void> }) {
  const { me, site } = useCabinet();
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
      setStatus({ text: t('Выберите, куда вывести'), bad: true });
      return;
    }
    const problem = payoutProblem(chosen, amount, form);
    if (problem) {
      setStatus({ text: problem, bad: true });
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
      setStatus({ text: failText(err, t('Заявка не отправилась')), bad: true });
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      {chosen?.min ? <p className="cb-small cb-muted">{t('От {amount}. Заявку проверяют вручную, обычно за день-два.', { amount: money(chosen.min) })}</p> : null}
      <label className="cb-field">
        {t('Сумма')}
        <span className="cb-wamount">
          <input inputMode="decimal" value={amount} onChange={(e) => setAmount(e.target.value)} placeholder="0" disabled={busy} />
          <button type="button" className="cb-text" onClick={() => setAmount(wholeAmount(balance))} disabled={busy || balance.minor <= 0}>
            {t('Всё')}
          </button>
        </span>
      </label>
      <span className="cb-field">
        {t('Куда')}
        <span role="group" aria-label={t('Способ вывода')} className="cb-seg cb-seg-wrap">
          {methods.map((m) => (
            <button key={m.id} type="button" aria-pressed={chosen?.id === m.id} onClick={() => setMethod(m.id)} disabled={busy}>
              {m.title}
            </button>
          ))}
        </span>
      </span>
      {chosen?.recipient ? (
        <>
          <label className="cb-field">
            {t('Банк')}
            <input value={form.bank} onChange={(e) => setForm({ ...form, bank: e.target.value })} placeholder={t('Какой банк выпустил карту')} maxLength={60} disabled={busy} />
          </label>
          <label className="cb-field">
            {t('Имя получателя')}
            <input value={form.recipient} onChange={(e) => setForm({ ...form, recipient: e.target.value })} placeholder={t('Как в банке')} autoComplete="name" maxLength={100} disabled={busy} />
          </label>
        </>
      ) : null}
      <label className="cb-field">
        {t('Реквизиты')}
        <input value={form.details} onChange={(e) => setForm({ ...form, details: e.target.value })} placeholder={chosen?.hint ?? ''} maxLength={200} disabled={busy} />
      </label>
      <StatusLine status={status} />
      <div className="cb-btns">
        <button type="button" className="cb-main" onClick={() => void submit()} disabled={busy}>
          {busy ? t('Отправляем…') : t('Отправить заявку')}
        </button>
      </div>
    </>
  );
}

function MoneyCard({ balance, methods, canWithdraw, onDone }: { balance: Money; methods: PayoutOption[]; canWithdraw: boolean; onDone: (text: string) => Promise<void> }) {
  const money = clientMoney(useCabinet().site);
  const [mode, setMode] = useState<'transfer' | 'withdraw'>('transfer');
  if (balance.minor <= 0) {
    return null;
  }
  const shown = canWithdraw ? mode : 'transfer';
  return (
    <Card className="cb-withdraw" label={t('Реферальный баланс')}>
      <div className="cb-rbal">
        <h2 className="cb-h2">{t('Реферальный баланс')}</h2>
        <strong className="num">{money(balance)}</strong>
      </div>
      {canWithdraw ? (
        <span role="group" aria-label={t('Что сделать с деньгами')} className="cb-seg">
          <button type="button" aria-pressed={shown === 'transfer'} onClick={() => setMode('transfer')}>
            {t('На основной баланс')}
          </button>
          <button type="button" aria-pressed={shown === 'withdraw'} onClick={() => setMode('withdraw')}>
            {t('Вывести')}
          </button>
        </span>
      ) : null}
      {shown === 'transfer' ? <TransferForm balance={balance} onDone={onDone} /> : <WithdrawForm balance={balance} methods={methods} onDone={onDone} />}
    </Card>
  );
}

export function FriendsPage() {
  const { site, me, reload } = useCabinet();
  const title = useFriendsName();
  const money = clientMoney(site);
  const [data, setData] = useState<Referral | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [qr, setQr] = useState<'site' | 'bot' | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<Referral>('/api/client/m/referral/me'));
      setError(null);
    } catch (err) {
      if (err instanceof ApiError && (err.status === 404 || err.status === 403)) {
        setData(null);
      } else {
        setError(failText(err, t('Программа приглашений не загрузилась')));
        setData((d) => (d === undefined ? null : d));
      }
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const refresh = useCallback(
    async (text: string) => {
      setNotice(text);
      await Promise.all([load(), reload().catch(() => undefined)]);
    },
    [load, reload],
  );

  const copy = async (text: string, key: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(key);
      window.setTimeout(() => setCopied(null), 2000);
    } catch {
      setError(t('Браузер не дал скопировать: выделите ссылку вручную'));
    }
  };

  if (data === undefined) {
    return <p className="cb-muted cb-pad">{t('Загружаем…')}</p>;
  }

  if (data === null) {
    return (
      <div className="cb-history">
        <header className="cb-pay-head">
          <h1 className="cb-title">{title}</h1>
        </header>
        {error ? (
          <p className="cb-error" role="alert">
            {error}
          </p>
        ) : (
          <Card label={title}>
            <p className="cb-ink2">{t('Программа приглашений сейчас не работает.')}</p>
          </Card>
        )}
      </div>
    );
  }

  const rows = levelRows(data.levels, data.first);
  const siteLink = siteInviteLink(data.code);
  const balance = data.balance ?? me.referral_balance;
  const methods = data.payout_methods ?? [];
  const canWithdraw = data.withdrawals_enabled === true && methods.length > 0;
  const history = refHistory(data);
  const transferred = data.transferred && data.transferred.minor > 0 ? data.transferred : null;
  const gift = data.gift ?? null;
  const levelsTitle = data.first ? t('Ваш процент с оплат') : t('Ваш процент с каждой оплаты');
  const sheet = inviteSheet(site.brand_name, data.code, siteLink, data.bot_link);

  const cancel = async (item: Withdrawal) => {
    setBusy(true);
    try {
      await api(`/api/client/m/referral/withdrawals/${item.id}/cancel`, { method: 'POST', body: {} });
      await load();
    } catch (err) {
      setError(failText(err, t('Заявка не отменилась')));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <h1 className="cb-title">{title}</h1>
        {rows.length || gift ? null : <p className="cb-lead muted">{t('Пригласите друга по своей ссылке.')}</p>}
      </header>
      {error ? (
        <p className="cb-error" role="alert">
          {error}
        </p>
      ) : null}

      {gift ? (
        <Card label={t('Подарок за друга')}>
          <h2 className="cb-h2">{t('Подарок за друга')}</h2>
          <p className="cb-ink2">{giftTerms(gift)}</p>
          {data.friend ? <p className="cb-ink2">{friendBonusText(data.friend)}</p> : null}
        </Card>
      ) : rows.length ? (
        <Card className="cb-levels" label={levelsTitle}>
          <h2 className="cb-h2">{levelsTitle}</h2>
          <dl className="cb-levels-list">
            {rows.map((row) => (
              <div key={row.label}>
                <dt>{row.label}</dt>
                <dd className="num">{row.percent}%</dd>
              </div>
            ))}
          </dl>
          {data.friend ? <p className="cb-ink2">{friendBonusText(data.friend)}</p> : null}
        </Card>
      ) : data.friend ? (
        <Card label={t('Бонус другу')}>
          <p className="cb-ink2">{friendBonusText(data.friend)}</p>
        </Card>
      ) : null}

      <Card className="cb-friends" label={t('Ссылки для приглашения')}>
        <h2 className="cb-h2">{t('Ваша ссылка')}</h2>
        <span className="cb-small cb-muted">{t('На сайт')}</span>
        <div className="cb-linkrow">
          <span className="cb-link mono">{siteLink.replace(/^https?:\/\//, '')}</span>
          <button type="button" className="cb-second" onClick={() => void copy(siteLink, 'site')}>
            {copied === 'site' ? t('Скопировано') : t('Скопировать')}
          </button>
          <button type="button" className="cb-second" aria-expanded={qr === 'site'} onClick={() => setQr(qr === 'site' ? null : 'site')}>
            {t('QR-код')}
          </button>
        </div>
        {qr === 'site' ? <ReferralQr link={siteLink} kind="site" code={data.code} sheet={sheet} /> : null}
        {data.bot_link ? (
          <>
            <span className="cb-small cb-muted">{t('В Telegram-бота')}</span>
            <div className="cb-linkrow">
              <span className="cb-link mono">{data.bot_link.replace(/^https:\/\//, '')}</span>
              <button type="button" className="cb-second" onClick={() => void copy(data.bot_link ?? '', 'bot')}>
                {copied === 'bot' ? t('Скопировано') : t('Скопировать')}
              </button>
              <button type="button" className="cb-second" aria-expanded={qr === 'bot'} onClick={() => setQr(qr === 'bot' ? null : 'bot')}>
                {t('QR-код')}
              </button>
            </div>
            {qr === 'bot' ? <ReferralQr link={data.bot_link} kind="bot" code={data.code} sheet={sheet} /> : null}
          </>
        ) : null}
        <div className="cb-btns">
          <a className="cb-second" href={inviteShareUrl(data.bot_link ?? siteLink, site.brand_name)} target="_blank" rel="noreferrer">
            {t('Отправить в Telegram')}
          </a>
        </div>
      </Card>

      <Card className="cb-refstats" label={t('Итоги')}>
        <dl className="cb-facts">
          <div>
            <dt>{t('Пришли по ссылке')}</dt>
            <dd className="num">{data.invited}</dd>
          </div>
          {gift ? (
            <>
              <div>
                <dt>{t('Получено подарков')}</dt>
                <dd className="num">{gift.received}</dd>
              </div>
              {gift.waiting > 0 ? (
                <div>
                  <dt>{t('Ждут выдачи')}</dt>
                  <dd className="num">{gift.waiting}</dd>
                </div>
              ) : null}
            </>
          ) : (
            <div>
              <dt>{t('Заработано')}</dt>
              <dd className="num">{money(data.earned)}</dd>
            </div>
          )}
          {!gift || balance.minor > 0 ? (
            <div>
              <dt>{t('На реферальном балансе')}</dt>
              <dd className="num">{money(balance)}</dd>
            </div>
          ) : null}
        </dl>
        {transferred ? <p className="cb-small cb-muted">{t('Переведено на основной баланс: {amount}', { amount: money(transferred) })}</p> : null}
      </Card>

      <InvitedCards />

      <MoneyCard balance={balance} methods={methods} canWithdraw={canWithdraw} onDone={refresh} />
      {notice ? (
        <p className="cb-small cb-muted" role="status">
          {notice}
        </p>
      ) : null}

      {history.length > 0 ? (
        <Card className="cb-paylist" label={t('История')}>
          <h2 className="cb-h2 cb-refhist-h">{t('История')}</h2>
          <ul className="cb-payrows">
            {history.map((item) => {
              if (item.kind === 'transfer') {
                return (
                  <li key={`t${item.transfer.id}`} className="cb-payrow">
                    <span className="cb-payrow-main">
                      <strong>{t('На основной баланс')}</strong>
                      <span className="cb-small cb-muted">{dateLong(item.transfer.created_at, true)}</span>
                    </span>
                    <span className="cb-payrow-side">
                      <strong className="num">{money(item.transfer.amount)}</strong>
                      <span className="cb-small cb-status ok">{t('Переведено')}</span>
                    </span>
                  </li>
                );
              }
              const w = item.withdrawal;
              const st = STATUS[w.status];
              const open = w.status === 'holding' || w.status === 'pending';
              return (
                <li key={`w${w.id}`} className="cb-payrow">
                  <span className="cb-payrow-main">
                    <strong>
                      {methodLabel(w)} · {payoutTarget(w)}
                    </strong>
                    {payoutTo(w) ? <span className="cb-small">{payoutTo(w)}</span> : null}
                    <span className="cb-small cb-muted">
                      {dateLong(w.created_at, true)}
                      {w.comment ? ` · ${w.comment}` : ''}
                    </span>
                  </span>
                  <span className="cb-payrow-side">
                    <strong className="num">{money(w.amount)}</strong>
                    <span className={`cb-small cb-status ${st.tone}`}>{t(st.text)}</span>
                    {open ? (
                      <button type="button" className="cb-text" onClick={() => void cancel(w)} disabled={busy}>
                        {t('Отменить')}
                      </button>
                    ) : null}
                  </span>
                </li>
              );
            })}
          </ul>
        </Card>
      ) : null}
    </div>
  );
}
