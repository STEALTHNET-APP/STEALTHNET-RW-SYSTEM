import { useEffect, useState } from 'react';
import { ApiError } from '../../lib/api';
import { count, dateLong, moneyExact } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { localToday } from '../analytics/model';
import { ConfirmDialog, Dialog, parseMinor } from '../client/dialogs';
import { budgetText, loadSpends, removeSpend, saveSpend, type Spend } from './model';

const SHOWN = 8;

type Editing = { spend: Spend | null } | null;

function SpendDialog({ link, spend, currency, onClose, onSaved }: { link: number; spend: Spend | null; currency: Currency; onClose: () => void; onSaved: (s: Spend) => void }) {
  const today = localToday();
  const [day, setDay] = useState(spend?.spent_on ?? today);
  const [amount, setAmount] = useState(budgetText(spend?.amount.minor));
  const [note, setNote] = useState(spend?.note ?? '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const minor = parseMinor(amount);
  const submit = async () => {
    if (minor === null || !day) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      onSaved(await saveSpend(link, spend?.id ?? null, { spent_on: day, amount_minor: minor, note: note.trim() || null }));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Расход не сохранился');
      setBusy(false);
    }
  };
  return (
    <Dialog title={spend ? 'Изменить расход' : 'Новый расход'} busy={busy} onClose={onClose}>
      <div className="ut-spend-form">
        <label className="field-row">
          <span>{`Сумма, ${currency === 'RUB' ? '₽' : '$'}`}</span>
          <input className="field num" inputMode="decimal" value={amount} onChange={(e) => setAmount(e.target.value)} placeholder="5000" disabled={busy} autoFocus />
        </label>
        <label className="field-row">
          <span>Дата</span>
          <input className="field" type="date" value={day} max={today} onChange={(e) => setDay(e.target.value)} disabled={busy} />
        </label>
      </div>
      <label className="field-row">
        <span>Заметка</span>
        <input className="field" value={note} maxLength={200} onChange={(e) => setNote(e.target.value)} placeholder="например, второй пост у блогера" disabled={busy} />
      </label>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void submit()} disabled={busy || minor === null || !day}>
          {busy ? 'Сохраняем…' : spend ? 'Сохранить' : 'Добавить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

export function Spends({ link, currency, phone, onChanged }: { link: number; currency: Currency; phone: boolean; onChanged: () => void }) {
  const [items, setItems] = useState<Spend[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<Editing>(null);
  const [removing, setRemoving] = useState<Spend | null>(null);
  const [whole, setWhole] = useState(false);
  const [round, setRound] = useState(0);
  useEffect(() => {
    let alive = true;
    loadSpends(link)
      .then((list) => {
        if (alive) {
          setItems(list);
          setError(null);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Не получилось загрузить расходы');
        }
      });
    return () => {
      alive = false;
    };
  }, [link, round]);
  const changed = () => {
    setRound((n) => n + 1);
    onChanged();
  };
  const shown = whole ? (items ?? []) : (items ?? []).slice(0, SHOWN);
  const rest = (items?.length ?? 0) - shown.length;
  return (
    <div className={phone ? 'ut-spends phone' : 'ut-spends'}>
      {error ? (
        <p className="ut-error" role="alert">
          {error}
        </p>
      ) : null}
      {shown.length ? (
        <ul className="ut-spend-list">
          {shown.map((s) => (
            <li key={s.id} className="ut-spend">
              <span className="ut-spend-day">{dateLong(s.spent_on)}</span>
              <strong className="num ut-spend-sum">{moneyExact(s.amount)}</strong>
              <span className="ut-spend-note">{s.note ?? ''}</span>
              <span className="ut-spend-acts">
                <button type="button" className="ut-more" onClick={() => setEditing({ spend: s })}>
                  Изменить
                </button>
                <button type="button" className="ut-more ut-spend-del" onClick={() => setRemoving(s)}>
                  Удалить
                </button>
              </span>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="ut-spend-foot">
        <button type="button" className="b36 hov" onClick={() => setEditing({ spend: null })}>
          Добавить расход
        </button>
        {rest > 0 ? (
          <button type="button" className="ut-more" onClick={() => setWhole(true)}>
            {`Показать ещё ${count(rest, 'расход', 'расхода', 'расходов')}`}
          </button>
        ) : null}
      </div>
      {editing ? (
        <SpendDialog
          link={link}
          spend={editing.spend}
          currency={currency}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            changed();
          }}
        />
      ) : null}
      {removing ? (
        <ConfirmDialog
          title="Удалить расход"
          text={`${moneyExact(removing.amount)} за ${dateLong(removing.spent_on)} больше не будут учитываться в окупаемости и марже.`}
          confirm="Удалить"
          onClose={() => setRemoving(null)}
          run={async () => {
            await removeSpend(link, removing.id);
            setRemoving(null);
            changed();
          }}
        />
      ) : null}
    </div>
  );
}
