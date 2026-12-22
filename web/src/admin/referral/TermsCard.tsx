import { useEffect, useId, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import type { Currency } from '../../lib/types';
import { FirstPaymentsForm, FriendCard } from './BonusForms';
import { failText } from './model';
import {
  buildBody,
  draftOf,
  GIFT_RESETS,
  giftDetails,
  giftNote,
  GIFTS,
  giftTerms,
  MODELS,
  switchNote,
  type Draft,
  type DraftErrors,
  type Model,
  type Terms,
} from './giftModel';
import type { TermsState } from './useGifts';

type FieldProps = { id: string; label: string; hint?: string; error?: string; children: ReactNode };

function Field({ id, label, hint, error, children }: FieldProps) {
  return (
    <div className="pf-field">
      <label htmlFor={id} className="pf-label">
        {label}
      </label>
      {children}
      {error ? (
        <span id={`${id}-err`} className="err">
          {error}
        </span>
      ) : hint ? (
        <span id={`${id}-hint`} className="cap">
          {hint}
        </span>
      ) : null}
    </div>
  );
}

type NumberProps = {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  hint?: string;
  error?: string;
  max: number;
  busy: boolean;
};

function NumberField({ id, label, value, onChange, hint, error, max, busy }: NumberProps) {
  return (
    <Field id={id} label={label} hint={hint} error={error}>
      <input
        id={id}
        className="field num"
        inputMode="numeric"
        value={value}
        onChange={(e) => onChange(e.target.value.replace(/\D/g, ''))}
        maxLength={max}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? `${id}-err` : hint ? `${id}-hint` : undefined}
        disabled={busy}
      />
    </Field>
  );
}

type FormProps = {
  phone: boolean;
  terms: Terms;
  model: Model;
  data: TermsState;
  onCancel: () => void;
  onSaved: (saved: Terms) => void;
};

function TermsForm({ phone, terms, model, data, onCancel, onSaved }: FormProps) {
  const base = useId();
  const [draft, setDraft] = useState<Draft>(() => draftOf(terms, model));
  const [errors, setErrors] = useState<DraftErrors>({});
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const { squads, loadSquads } = data;
  const custom = model === 'gift' && draft.kind === 'custom';

  useEffect(() => {
    if (custom && squads === null) {
      loadSquads();
    }
  }, [custom, squads, loadSquads]);

  const set = <K extends keyof Draft>(key: K, value: Draft[K]) => {
    setDraft((d) => ({ ...d, [key]: value }));
    if (key in errors) {
      setErrors((e) => ({ ...e, [key]: undefined }));
    }
  };

  const submit = async () => {
    const built = buildBody({ ...draft, model });
    const found = Object.values(built.errors).some(Boolean);
    setErrors(built.errors);
    setFailure(found ? 'Исправьте отмеченные поля' : null);
    if (found) {
      return;
    }
    setBusy(true);
    try {
      onSaved(await data.save(built.body));
    } catch (err) {
      setFailure(failText(err, 'Условия не сохранились'));
      setBusy(false);
    }
  };

  const ids = {
    kind: `${base}-kind`,
    days: `${base}-days`,
    tariff: `${base}-tariff`,
    tariffDays: `${base}-tariff-days`,
    name: `${base}-name`,
    planDays: `${base}-plan-days`,
    devices: `${base}-devices`,
    traffic: `${base}-traffic`,
    reset: `${base}-reset`,
  };
  const switching = terms.model !== model;
  const chosen = terms.tariffs.find((t) => String(t.id) === draft.tariff);
  const limited = draft.traffic.trim() !== '' && draft.traffic.trim() !== '0';
  const pickTariff = (id: string) => {
    const found = terms.tariffs.find((t) => String(t.id) === id);
    set('tariff', id);
    if (found && found.days.length && !found.days.includes(Number(draft.tariffDays))) {
      set('tariffDays', String(found.days[0]));
    }
  };
  const toggleSquad = (uuid: string) => set('squads', draft.squads.includes(uuid) ? draft.squads.filter((s) => s !== uuid) : [...draft.squads, uuid]);

  return (
    <form
      className={phone ? 'pf pf-phone rf-form' : 'pf rf-form'}
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      {model === 'gift' ? (
        <>
          <div className="pf-field pf-kind">
            <span className="pf-label" id={ids.kind}>
              Подарок
            </span>
            <div role="group" aria-labelledby={ids.kind} className={phone ? 'pf-psegs' : 'segs'}>
              {GIFTS.map(([key, label]) => (
                <button key={key} type="button" aria-pressed={draft.kind === key} onClick={() => set('kind', key)} disabled={busy}>
                  {label}
                </button>
              ))}
            </div>
            <span className="cap">{giftNote(draft.kind, terms.several)}</span>
          </div>

          {draft.kind === 'days' ? (
            <div className="pf-grid pf-three">
              <NumberField id={ids.days} label="Сколько дней" value={draft.days} onChange={(v) => set('days', v)} error={errors.days} max={3} busy={busy} />
            </div>
          ) : null}

          {draft.kind === 'tariff' ? (
            <div className="pf-grid">
              <Field id={ids.tariff} label="Тариф" error={errors.tariff} hint={terms.tariffs.length ? undefined : 'Тарифов пока нет: создайте тариф в разделе «Тарифы»'}>
                <select
                  id={ids.tariff}
                  className="field"
                  value={draft.tariff}
                  onChange={(e) => pickTariff(e.target.value)}
                  aria-invalid={errors.tariff ? true : undefined}
                  disabled={busy || !terms.tariffs.length}
                >
                  <option value="" disabled>
                    Выберите тариф
                  </option>
                  {terms.tariffs.map((t) => (
                    <option key={t.id} value={t.id} disabled={!t.ready}>
                      {t.name}
                      {t.ready ? (t.on_sale ? '' : ', скрыт') : ', нет сквадов или сроков'}
                    </option>
                  ))}
                </select>
              </Field>
              <NumberField
                id={ids.tariffDays}
                label="На сколько дней"
                value={draft.tariffDays}
                onChange={(v) => set('tariffDays', v)}
                error={errors.tariffDays}
                hint={chosen && chosen.days.length ? `Сроки тарифа: ${chosen.days.join(', ')}. Можно любой другой` : undefined}
                max={4}
                busy={busy}
              />
            </div>
          ) : null}

          {draft.kind === 'custom' ? (
            <>
              <Field id={ids.name} label="Название" error={errors.name} hint="Клиент увидит его в подписке">
                <input
                  id={ids.name}
                  className="field"
                  value={draft.name}
                  onChange={(e) => set('name', e.target.value)}
                  maxLength={100}
                  aria-invalid={errors.name ? true : undefined}
                  aria-describedby={errors.name ? `${ids.name}-err` : `${ids.name}-hint`}
                  disabled={busy}
                />
              </Field>
              <fieldset className="pf-tariffs">
                <legend className="pf-label">Сквады</legend>
                {squads === null ? <span className="cap">Загружаем сквады…</span> : null}
                {squads !== null && squads.length === 0 ? <span className="cap">Сквады не загрузились: проверьте подключение к Remnawave.</span> : null}
                <div className="pf-chips">
                  {(squads ?? []).map((s) => (
                    <label key={s.uuid} className="pf-chip">
                      <input type="checkbox" checked={draft.squads.includes(s.uuid)} onChange={() => toggleSquad(s.uuid)} disabled={busy} />
                      <span>{s.name}</span>
                    </label>
                  ))}
                </div>
                {errors.squads ? <span className="err">{errors.squads}</span> : null}
              </fieldset>
              <div className="pf-grid pf-three">
                <NumberField id={ids.planDays} label="На сколько дней" value={draft.planDays} onChange={(v) => set('planDays', v)} error={errors.planDays} max={4} busy={busy} />
                <NumberField
                  id={ids.traffic}
                  label="Трафик, ГБ"
                  value={draft.traffic}
                  onChange={(v) => set('traffic', v)}
                  error={errors.traffic}
                  hint="Пусто — без лимита"
                  max={7}
                  busy={busy}
                />
                <NumberField
                  id={ids.devices}
                  label="Устройств"
                  value={draft.devices}
                  onChange={(v) => set('devices', v)}
                  error={errors.devices}
                  hint="0 — не ограничивать"
                  max={3}
                  busy={busy}
                />
              </div>
              {limited ? (
                <Field id={ids.reset} label="Сброс трафика">
                  <select id={ids.reset} className="field" value={draft.reset} onChange={(e) => set('reset', e.target.value as Draft['reset'])} disabled={busy}>
                    {GIFT_RESETS.map((r) => (
                      <option key={r.value} value={r.value}>
                        {r.label}
                      </option>
                    ))}
                  </select>
                </Field>
              ) : null}
            </>
          ) : null}

          <label className="pf-check">
            <input type="checkbox" checked={draft.skipPromo} onChange={(e) => set('skipPromo', e.target.checked)} disabled={busy} />
            <span>
              Не давать, если друг купил с промокодом или личной скидкой
              <span className="cap">За такого друга подарка не будет и потом</span>
            </span>
          </label>
        </>
      ) : null}

      {switching ? <p className="rf-terms">{switchNote(model)}</p> : null}

      {failure ? (
        <p className="err" role="alert">
          {failure}
        </p>
      ) : null}
      <div className="pf-actions">
        <button type="submit" className="btn-main btn" disabled={busy}>
          {busy ? 'Сохраняем…' : switching ? 'Включить' : 'Сохранить'}
        </button>
        <button type="button" className={phone ? 'pf-quiet press' : 'b40 hov'} onClick={onCancel} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}

type CardProps = { phone?: boolean; data: TermsState; percentText: string | null; currency: Currency | null };

export function TermsCard({ phone = false, data, percentText, currency }: CardProps) {
  const { terms, error } = data;
  const [editing, setEditing] = useState<Model | null>(null);
  const [done, setDone] = useState<string | null>(null);
  if (!terms) {
    return error ? (
      <p className={phone ? 'hp-quiet hp-card' : 'rf-lead'} role="alert">
        <span className="err">{error}</span>
      </p>
    ) : null;
  }
  const shown = editing ?? terms.model;
  const pick = (model: Model) => {
    setDone(null);
    setEditing(model === terms.model ? null : model);
  };
  const saved = (next: Terms) => {
    const switched = next.model !== terms.model;
    setDone(switched ? (next.model === 'gift' ? 'Подарок за друга включён.' : 'Проценты с оплат включены.') : 'Сохранено.');
    setEditing(null);
  };
  const details = giftDetails(terms.gift);
  const switcher = (
    <div role="group" aria-label="Что получает пригласивший" className={phone ? 'pf-psegs' : 'segs'}>
      {MODELS.map(([key, label]) => (
        <button key={key} type="button" aria-pressed={shown === key} onClick={() => pick(key)}>
          {label}
        </button>
      ))}
    </div>
  );
  const body = editing ? (
    <TermsForm key={editing} phone={phone} terms={terms} model={editing} data={data} onCancel={() => setEditing(null)} onSaved={saved} />
  ) : (
    <div className="rf-now">
      <div className="rf-now-text">
        {done ? (
          <p role="status">
            <b>{done}</b>
          </p>
        ) : null}
        {terms.model === 'gift' ? (
          <>
            <p>{giftTerms(terms)}</p>
            {details ? <p className="rf-terms">{details[0]?.toUpperCase() + details.slice(1)}</p> : null}
            {terms.tariff_missing ? <p className="err">Этого тарифа больше нет, выберите другой подарок.</p> : null}
          </>
        ) : percentText ? (
          <p>{percentText}</p>
        ) : null}
      </div>
      {terms.model === 'gift' ? (
        <button
          type="button"
          className={phone ? 'hp-pill' : 'b34 hov'}
          onClick={() => {
            setDone(null);
            setEditing('gift');
          }}
        >
          <span>Изменить</span>
        </button>
      ) : (
        <Link to="/admin/modules/referral" className={phone ? 'hp-pill rf-set' : 'b34 hov rf-set'}>
          <span>Изменить</span>
        </Link>
      )}
    </div>
  );
  const first = terms.model === 'percent' && !editing ? <FirstPaymentsForm phone={phone} terms={terms} data={data} /> : null;
  const friend = <FriendCard phone={phone} terms={terms} data={data} currency={currency} />;
  if (phone) {
    return (
      <>
        <section className="hp-group" aria-labelledby="rf-pm">
          <h2 id="rf-pm" className="hp-h2">
            Что получает пригласивший
          </h2>
          {switcher}
          <div className="hp-card rf-pcard">
            {body}
            {first}
          </div>
        </section>
        {friend}
      </>
    );
  }
  return (
    <>
      <section className="card pr-list" aria-labelledby="rf-m-h">
        <div className="pr-top">
          <h2 id="rf-m-h" className="section-title">
            Что получает пригласивший
          </h2>
          {switcher}
        </div>
        {body}
        {first}
      </section>
      {friend}
    </>
  );
}
