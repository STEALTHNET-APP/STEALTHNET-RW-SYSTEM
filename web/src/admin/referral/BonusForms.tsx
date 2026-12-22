import { useId, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import type { Currency } from '../../lib/types';
import { Switch } from '../ui';
import {
  BONUS_KINDS,
  buildFirst,
  buildFriend,
  COUNTED,
  exampleText,
  firstDraft,
  friendDraft,
  friendText,
  sameDraft,
  type BonusErrors,
  type FirstDraft,
  type FriendDraft,
} from './bonusModel';
import type { Terms } from './giftModel';
import { failText } from './model';
import type { TermsState } from './useGifts';

type NumberProps = { label: string; value: string; unit?: string; error?: string; busy: boolean; onChange: (value: string) => void };

function NumberField({ label, value, unit, error, busy, onChange }: NumberProps) {
  const id = useId();
  return (
    <div className="pf-field">
      <label htmlFor={id} className="pf-label">
        {label}
      </label>
      <span className="pf-unit">
        <input
          id={id}
          className="field num"
          inputMode="numeric"
          value={value}
          maxLength={3}
          onChange={(e) => onChange(e.target.value.replace(/\D/g, ''))}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `${id}-err` : undefined}
          disabled={busy}
        />
        {unit ? <span className="muted">{unit}</span> : null}
      </span>
      {error ? (
        <span id={`${id}-err`} className="err">
          {error}
        </span>
      ) : null}
    </div>
  );
}

function useSaving(data: TermsState, onSaved: () => void) {
  const [busy, setBusy] = useState(false);
  const [errors, setErrors] = useState<BonusErrors>({});
  const [failure, setFailure] = useState<string | null>(null);
  const save = async (body: Record<string, unknown>, found: BonusErrors) => {
    setErrors(found);
    setFailure(null);
    if (Object.values(found).some(Boolean)) {
      return;
    }
    setBusy(true);
    try {
      await data.save(body);
      onSaved();
    } catch (err) {
      setFailure(failText(err, 'Условия не сохранились'));
    } finally {
      setBusy(false);
    }
  };
  const clear = () => {
    setErrors({});
    setFailure(null);
  };
  return { busy, errors, failure, save, clear };
}

type ActionsProps = { phone: boolean; busy: boolean; failure: string | null; onSave: () => void; onCancel: () => void };

function Actions({ phone, busy, failure, onSave, onCancel }: ActionsProps) {
  return (
    <>
      {failure ? (
        <p className="err" role="alert">
          {failure}
        </p>
      ) : null}
      <div className="pf-actions">
        <button type="button" className="btn-main btn" disabled={busy} onClick={onSave}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className={phone ? 'pf-quiet press' : 'b40 hov'} disabled={busy} onClick={onCancel}>
          Отменить
        </button>
      </div>
    </>
  );
}

type Props = { phone: boolean; terms: Terms; data: TermsState };

export function FirstPaymentsForm({ phone, terms, data }: Props) {
  const saved = firstDraft(terms);
  const [draft, setDraft] = useState<FirstDraft>(saved);
  const [done, setDone] = useState(false);
  const form = useSaving(data, () => setDone(true));
  const change = (next: Partial<FirstDraft>) => {
    setDone(false);
    form.clear();
    setDraft((d) => ({ ...d, ...next }));
  };
  const submit = () => {
    const built = buildFirst(draft);
    void form.save({ model: terms.model, first: built.value }, built.errors);
  };
  const general = terms.levels?.[0];
  const dirty = draft.on !== saved.on || (draft.on && !sameDraft(draft, saved));
  return (
    <div className={phone ? 'rf-bonus rf-bonus-phone rf-split' : 'rf-bonus rf-split'}>
      <div className="rf-bonus-line">
        <span>
          <b>Другой процент за первые оплаты друга</b>
          <span className="cap">{general === undefined ? 'Потом снова обычный процент.' : `Потом снова ${general}%.`} Личный процент клиента главнее, второй и третий уровни не меняются.</span>
        </span>
        <Switch on={draft.on} onToggle={() => change({ on: !draft.on })} label="Другой процент за первые оплаты друга" disabled={form.busy} />
      </div>
      {draft.on ? (
        <>
          <div className="rf-bonus-fields">
            <NumberField label="Процент" unit="%" value={draft.percent} error={form.errors.percent} busy={form.busy} onChange={(percent) => change({ percent })} />
            <NumberField label="Сколько первых оплат" value={draft.payments} error={form.errors.payments} busy={form.busy} onChange={(payments) => change({ payments })} />
          </div>
          <span className="cap">{COUNTED}</span>
        </>
      ) : null}
      {dirty ? <Actions phone={phone} busy={form.busy} failure={form.failure} onSave={submit} onCancel={() => change(saved)} /> : null}
      {done && !dirty ? <p role="status">{draft.on ? 'Сохранено.' : 'Выключено.'}</p> : null}
    </div>
  );
}

function Frame({ phone, tools, children }: { phone: boolean; tools: ReactNode; children: ReactNode }) {
  const id = useId();
  const title = 'Что получает приглашённый';
  if (phone) {
    return (
      <section className="hp-group" aria-labelledby={id}>
        <h2 id={id} className="hp-h2">
          {title}
        </h2>
        {tools}
        <div className="hp-card rf-bonus rf-bonus-phone">{children}</div>
      </section>
    );
  }
  return (
    <section className="card pr-list" aria-labelledby={id}>
      <div className="pr-top">
        <h2 id={id} className="section-title">
          {title}
        </h2>
        {tools}
      </div>
      <div className="rf-bonus">{children}</div>
    </section>
  );
}

export function FriendCard({ phone, terms, data, currency }: Props & { currency: Currency | null }) {
  const saved = friendDraft(terms);
  const [draft, setDraft] = useState<FriendDraft>(saved);
  const [done, setDone] = useState(false);
  const form = useSaving(data, () => setDone(true));
  const change = (next: Partial<FriendDraft>) => {
    setDone(false);
    form.clear();
    setDraft((d) => ({ ...d, ...next }));
  };
  const built = buildFriend(draft);
  const valid = !Object.values(built.errors).some(Boolean);
  const example = valid && currency ? exampleText(terms, built.value, currency) : null;
  const dirty = draft.kind !== saved.kind || (draft.kind !== 'none' && !sameDraft(draft, saved));
  const tools = (
    <div role="group" aria-label="Бонус приглашённому" className={phone ? 'pf-psegs' : 'segs'}>
      {BONUS_KINDS.map(([key, label]) => (
        <button key={key} type="button" aria-pressed={draft.kind === key} disabled={form.busy} onClick={() => change({ kind: key })}>
          {label}
        </button>
      ))}
    </div>
  );
  return (
    <Frame phone={phone} tools={tools}>
      {draft.kind === 'none' ? <p>{dirty ? 'Новые бонусы даваться не будут, уже полученные останутся.' : friendText(null)}</p> : null}
      {draft.kind === 'days' ? (
        <>
          <div className="rf-bonus-fields">
            <NumberField label="Сколько дней" value={draft.days} error={form.errors.days} busy={form.busy} onChange={(days) => change({ days })} />
          </div>
          <span className="cap">Один раз, после первой покупки подписки. За пополнение баланса дни не даются.</span>
        </>
      ) : null}
      {draft.kind === 'percent' ? (
        <>
          <div className="rf-bonus-fields">
            <NumberField label="Процент" unit="%" value={draft.percent} error={form.errors.percent} busy={form.busy} onChange={(percent) => change({ percent })} />
            <NumberField label="Сколько первых оплат" value={draft.payments} error={form.errors.payments} busy={form.busy} onChange={(payments) => change({ payments })} />
          </div>
          <span className="cap">{COUNTED} Бонусом можно платить за подписку, вывести его нельзя.</span>
          {example ? <p className="rf-bonus-sum">{example}</p> : null}
        </>
      ) : null}
      {draft.kind !== 'none' && terms.antibot === false ? (
        <span className="cap">
          Антибот выключен: клиент может пригласить сам себя и получить бонус. <Link to="/admin/modules/antibot">Включить антибот</Link>
        </span>
      ) : null}
      {dirty ? <Actions phone={phone} busy={form.busy} failure={form.failure} onSave={submit} onCancel={() => change(saved)} /> : null}
      {done && !dirty ? <p role="status">{draft.kind === 'none' ? 'Выключено.' : 'Сохранено.'}</p> : null}
    </Frame>
  );

  function submit() {
    void form.save({ model: terms.model, friend: built.value }, built.errors);
  }
}
