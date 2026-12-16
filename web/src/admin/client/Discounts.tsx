import { useCallback, useEffect, useId, useMemo, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { NBSP } from '../../lib/format';
import { useSession } from '../session';
import { Dialog } from './dialogs';
import {
  blankDraft,
  contractsNote,
  draftBody,
  draftPercent,
  draftProblem,
  originText,
  ownReason,
  PERCENT_MAX,
  REASON_MAX,
  splitDiscounts,
  stateText,
  tariffsText,
  termsText,
  type Discount,
  type DiscountDraft,
  type DiscountsView,
  type Term,
} from './discountModel';
import { newKey } from './RefundDialog';

const TERMS: Array<[Term, string]> = [
  ['none', 'Без срока'],
  ['week', `7${NBSP}дней`],
  ['month', `30${NBSP}дней`],
  ['date', 'До даты'],
];

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

type DialogProps = {
  clientId: number;
  view: DiscountsView;
  botNote: string | null;
  onClose: () => void;
  onDone: (next: DiscountsView, percent: number) => void;
};

export function DiscountDialog({ clientId, view, botNote, onClose, onDone }: DialogProps) {
  const [draft, setDraft] = useState<DiscountDraft>(blankDraft);
  const [notify, setNotify] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useMemo(() => newKey(), []);
  const ids = useId();
  const patch = (change: Partial<DiscountDraft>) => setDraft((d) => ({ ...d, ...change }));
  const percent = draftPercent(draft);
  const problem = draftProblem(draft, view);
  const note = contractsNote(view.contracts);

  const save = async () => {
    if (problem || percent === null || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const next = await api<DiscountsView>(`/api/admin/clients/${clientId}/discounts`, {
        method: 'POST',
        body: draftBody(draft, view, key, notify && !botNote),
      });
      onDone(next, percent);
    } catch (err) {
      setError(failText(err, 'Скидка не выдалась, попробуйте ещё раз'));
      setBusy(false);
    }
  };

  return (
    <Dialog title="Личная скидка" busy={busy} onClose={onClose} wide>
      <div className="field-row">
        <label htmlFor={`${ids}-p`}>Размер, %</label>
        <input
          id={`${ids}-p`}
          className="field num dsc-percent"
          inputMode="numeric"
          value={draft.percent}
          placeholder="20"
          onChange={(event) => patch({ percent: event.target.value.replace(/\D/g, '').slice(0, 2) })}
          aria-invalid={(draft.percent !== '' && percent === null) || undefined}
          disabled={busy}
          autoFocus
        />
        <span className={draft.percent !== '' && percent === null ? 'cap err' : 'cap'}>
          От 1 до {PERCENT_MAX}
          {NBSP}%, с тарифа и дополнительных устройств. С акцией и промокодом не складывается: клиент получает большую скидку.
        </span>
      </div>
      <div className="field-row">
        <span className="dsc-label">Сколько раз</span>
        <div role="group" aria-label="Сколько раз действует" className="segs dsc-segs">
          <button type="button" aria-pressed={draft.once} onClick={() => patch({ once: true })} disabled={busy}>
            На одну оплату
          </button>
          <button type="button" aria-pressed={!draft.once} onClick={() => patch({ once: false })} disabled={busy}>
            На все оплаты
          </button>
        </div>
      </div>
      <div className="field-row">
        <span className="dsc-label">Срок</span>
        <div role="group" aria-label="Срок скидки" className="segs dsc-segs">
          {TERMS.map(([term, label]) => (
            <button key={term} type="button" aria-pressed={draft.term === term} onClick={() => patch({ term })} disabled={busy}>
              {label}
            </button>
          ))}
        </div>
        {draft.term === 'date' ? (
          <input type="date" aria-label="Последний день скидки" className="field dsc-date" value={draft.date} onChange={(event) => patch({ date: event.target.value })} disabled={busy} />
        ) : null}
      </div>
      {view.tariffs.length > 1 ? (
        <div className="field-row">
          <span className="dsc-label">Тарифы</span>
          <div role="group" aria-label="На какие тарифы" className="segs dsc-segs">
            <button type="button" aria-pressed={!draft.picked} onClick={() => patch({ picked: false })} disabled={busy}>
              Все
            </button>
            <button type="button" aria-pressed={draft.picked} onClick={() => patch({ picked: true })} disabled={busy}>
              Выбранные
            </button>
          </div>
          {draft.picked ? (
            <div role="group" aria-label="Тарифы со скидкой" className="chips">
              {view.tariffs.map((tariff) => {
                const on = draft.tariffs.includes(tariff.id);
                return (
                  <button
                    key={tariff.id}
                    type="button"
                    className="chip"
                    aria-pressed={on}
                    onClick={() => patch({ tariffs: on ? draft.tariffs.filter((id) => id !== tariff.id) : [...draft.tariffs, tariff.id] })}
                    disabled={busy}
                  >
                    <span>{tariff.name}</span>
                    {tariff.on_sale ? null : <span className="chip-n">снят с продажи</span>}
                  </button>
                );
              })}
            </div>
          ) : null}
        </div>
      ) : null}
      <div className="field-row">
        <label htmlFor={`${ids}-r`}>Причина, если нужна</label>
        <input
          id={`${ids}-r`}
          className="field"
          value={draft.reason}
          maxLength={REASON_MAX}
          placeholder="Например: сбой 12 ноября"
          onChange={(event) => patch({ reason: event.target.value })}
          disabled={busy}
        />
        <span className="cap">Увидят администраторы в карточке и в журнале действий</span>
      </div>
      {botNote ? (
        <p className="cap">{botNote}</p>
      ) : (
        <label className="rfb-check" htmlFor={`${ids}-n`}>
          <input id={`${ids}-n`} type="checkbox" checked={notify} onChange={(event) => setNotify(event.target.checked)} disabled={busy} />
          <span>
            Написать клиенту в бот
            <span className="cap">Клиент увидит размер, срок и тарифы, причину — нет</span>
          </span>
        </label>
      )}
      {note ? <p className="cap">{note}</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={problem !== null || busy}>
          {busy ? 'Сохраняем…' : percent === null ? 'Выдать скидку' : `Выдать скидку ${percent}${NBSP}%`}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

export function useDiscounts(clientId: number) {
  const [view, setView] = useState<DiscountsView | null>(null);
  const load = useCallback(async () => {
    try {
      setView(await api<DiscountsView>(`/api/admin/clients/${clientId}/discounts`));
    } catch {
      setView(null);
    }
  }, [clientId]);
  useEffect(() => {
    setView(null);
    void load();
  }, [load]);
  return { view, setView };
}

type Props = {
  clientId: number;
  view: DiscountsView | null;
  phone?: boolean;
  onGrant: () => void;
  onView: (next: DiscountsView) => void;
  onChanged: (text: string) => void;
};

export function ClientDiscounts({ clientId, view, phone = false, onGrant, onView, onChanged }: Props) {
  const { can } = useSession();
  const editable = can('discounts');
  const [all, setAll] = useState(false);
  const [asking, setAsking] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setAll(false);
    setAsking(null);
    setError(null);
  }, [clientId]);

  if (!view || (view.discounts.length === 0 && (!editable || phone))) {
    return null;
  }
  const { active, past } = splitDiscounts(view);

  const revoke = async (discount: Discount) => {
    setBusy(true);
    setError(null);
    try {
      onView(await api<DiscountsView>(`/api/admin/clients/${clientId}/discounts/${discount.id}`, { method: 'DELETE' }));
      setAsking(null);
      onChanged(`Скидка ${discount.percent}${NBSP}% отозвана`);
    } catch (err) {
      setError(failText(err, 'Скидка не отозвалась, попробуйте ещё раз'));
    } finally {
      setBusy(false);
    }
  };

  const row = (discount: Discount) => {
    const tariffs = tariffsText(discount, view.tariffs);
    const state = stateText(discount, view);
    const live = discount.state === 'active';
    return (
      <div key={discount.id} className={live ? 'dsc-row' : 'dsc-row past'}>
        <span className="dsc-main">
          <span className="dsc-text">
            <span>
              <b className="num">
                {discount.percent}
                {NBSP}%
              </b>{' '}
              {termsText(discount, view)}
            </span>
            {tariffs ? <span className="cc-small muted">{tariffs}</span> : null}
            {state ? <span className="cc-small muted">{state}</span> : null}
            {ownReason(discount) ? <span className="cc-small muted">{ownReason(discount)}</span> : null}
            <span className="cc-small muted">{originText(discount, view)}</span>
          </span>
          {live && editable && asking !== discount.id ? (
            <button type="button" className={phone ? 'pc-text press' : 'b34 hov'} onClick={() => setAsking(discount.id)} disabled={busy}>
              Отозвать
            </button>
          ) : null}
        </span>
        {asking === discount.id ? (
          <span role="status" className="dsc-ask">
            <span>
              <b>
                Отозвать скидку {discount.percent}
                {NBSP}%?
              </b>{' '}
              {discount.held > 0 ? 'Уже выставленный счёт останется со скидкой.' : 'Клиент снова увидит обычные цены.'}
            </span>
            <span className="dsc-acts">
              <button type="button" className={phone ? 'pc-ok press' : 'b34 bad hov'} onClick={() => void revoke(discount)} disabled={busy}>
                {busy ? 'Отзываем…' : 'Отозвать'}
              </button>
              <button type="button" className={phone ? 'pc-cancel press' : 'b34 hov'} onClick={() => setAsking(null)} disabled={busy}>
                Оставить
              </button>
            </span>
          </span>
        ) : null}
      </div>
    );
  };

  const body = (
    <>
      {active.length === 0 ? <p className="dsc-none muted">Действующих скидок нет</p> : null}
      {active.map(row)}
      {all ? past.map(row) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {past.length ? (
        <button type="button" className={phone ? 'pc-text press dsc-more' : 'cc-more dsc-more'} aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? 'Скрыть прошлые' : `Прошлые скидки, ${past.length}`}
        </button>
      ) : null}
    </>
  );

  if (phone) {
    return (
      <section className="pc-group" aria-labelledby="pc-disc">
        <h2 id="pc-disc" className="hp-h2">
          Личные скидки
        </h2>
        <div className="pc-card dsc dsc-phone">{body}</div>
      </section>
    );
  }
  return (
    <section aria-labelledby="disc-h" className="cc-sec cc-box dsc">
      <div className="dsc-head">
        <h2 id="disc-h" className="cc-h2">
          Личные скидки
        </h2>
        {editable ? (
          <button type="button" className="b36 hov" onClick={onGrant}>
            Выдать
          </button>
        ) : null}
      </div>
      {body}
    </section>
  );
}
