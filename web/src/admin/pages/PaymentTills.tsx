import { useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { ConfirmDialog } from '../client/dialogs';
import { changedConfig, initialValues, missingRequired, SchemaFields, type FieldValues, type SecretState, type SettingField } from '../SchemaFields';
import { DEFAULT_PLACES, isDraft, noPlaces, PLACES, tabNotes, usageText, type SecondTill, type TillPlaces, type TillUsage } from './tills';
import './tills.css';

export type TillTab = 'first' | 'second';

type Answer<P> = { provider: P; schema: SettingField[] };

type WithSecond<Check> = { id: string; title: string; second?: SecondTill<Check> | null };

const EMPTY: SecretState = { clear: [], replacing: [] };

const PLACE_NOTE = 'Кабинет и сайт — это личный кабинет, лендинг, покупка без регистрации, приложение и страница подписки.';

export function useSecondTill<Check, P extends WithSecond<Check>>(provider: P, schema: SettingField[] | null, onSaved: (provider: P) => void) {
  const second = provider.second ?? null;
  const start = (till: SecondTill<Check> | null) => (till && !(isDraft(till) && noPlaces(till.places)) ? till.places : DEFAULT_PLACES);
  const [edited, setEdited] = useState<FieldValues | null>(null);
  const [secrets, setSecrets] = useState<SecretState>(EMPTY);
  const [places, setPlaces] = useState<TillPlaces>(start(second));
  const config = second?.settings ?? {};
  const values = edited ?? (schema ? initialValues(schema, config) : {});
  const keysPending = schema !== null && second !== null && (Object.keys(changedConfig(schema, config, values)).length > 0 || secrets.clear.length > 0);
  const placesPending = second !== null && PLACES.some(([key]) => places[key] !== start(second)[key]);

  const accept = (next: P) => {
    setEdited(null);
    setSecrets(EMPTY);
    setPlaces(start(next.second ?? null));
    onSaved(next);
    return next.second ?? null;
  };

  const send = async (body: Record<string, unknown>) =>
    accept((await api<Answer<P>>(`/api/admin/payments/providers/${provider.id}/second`, { method: 'PATCH', body })).provider);

  return {
    second,
    values,
    setValues: setEdited,
    secrets,
    setSecrets,
    places,
    setPlaces,
    keysPending,
    pending: keysPending || placesPending,
    problem: (): string | null => {
      if (!schema || !second) {
        return null;
      }
      if (second.enabled || isDraft(second)) {
        const lacking = missingRequired(schema, config, values, secrets);
        if (lacking.length > 0) {
          return `Вторая касса, заполните: ${lacking.map((f) => f.label).join(', ')}`;
        }
        if (noPlaces(places)) {
          return 'Отметьте, где работает вторая касса';
        }
      }
      return null;
    },
    save: async () =>
      send({
        config: schema ? changedConfig(schema, config, values) : {},
        clear: secrets.clear,
        places,
        ...(second && isDraft(second) ? { enabled: true } : {}),
      }),
    add: () => send({ places: DEFAULT_PLACES }),
    enable: (enabled: boolean) => send({ enabled }),
    remove: async () => {
      accept((await api<Answer<P>>(`/api/admin/payments/providers/${provider.id}/second?confirm=true`, { method: 'DELETE' })).provider);
    },
  };
}

export type SecondTillForm = ReturnType<typeof useSecondTill<unknown, WithSecond<unknown>>>;

export function AddSecondTill({ title, busy, onAdd }: { title: string; busy: boolean; onAdd: () => void }) {
  return (
    <div className="sf-field till-wide">
      <span className="sf-label">Вторая касса</span>
      <span className="cap">Если {title} выдала отдельные кассы для бота и для сайта. Без второй все оплаты идут через эту.</span>
      <button type="button" className="b34 hov till-act" onClick={onAdd} disabled={busy}>
        Добавить вторую кассу
      </button>
    </div>
  );
}

export function TillTabs({ id, second, places, tab, onTab }: { id: string; second: SecondTill; places: TillPlaces; tab: TillTab; onTab: (tab: TillTab) => void }) {
  const notes = tabNotes(second, places);
  const tabs: Array<[TillTab, string, string]> = [
    ['first', 'Первая касса', notes.first],
    ['second', 'Вторая касса', notes.second],
  ];
  return (
    <div className="sf-field till-wide">
      <span className="sf-label" id={`pay-t-${id}`}>
        Кассы
      </span>
      <div className="till-tabs" role="group" aria-labelledby={`pay-t-${id}`}>
        {tabs.map(([key, title, note]) => (
          <button key={key} type="button" className="till-tab" aria-pressed={tab === key} onClick={() => onTab(key)}>
            <b>{title}</b>
            <span>{note}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

type FieldsProps = {
  id: string;
  schema: SettingField[];
  form: SecondTillForm;
  busy: boolean;
  locked: (field: SettingField) => string | null;
};

export function SecondTillFields({ id, schema, form, busy, locked }: FieldsProps) {
  const { second, places } = form;
  if (!second) {
    return null;
  }
  const state = second.enabled
    ? null
    : isDraft(second)
      ? 'Заполните ключи и сохраните: после этого отмеченные места начнут принимать оплату через вторую кассу. Пока всё идёт через первую.'
      : 'Вторая касса отключена, новые оплаты идут через первую. По прошлым оплатам, возвратам и автосписаниям панель по-прежнему обращается ко второй.';
  return (
    <>
      {state ? <p className="muted till-note">{state}</p> : null}
      {second.number > 2 ? <p className="muted till-note">В платежах и журнале она подписана «касса №{second.number}», чтобы не путать с удалённой.</p> : null}
      <div className="sf-field till-wide" role="group" aria-labelledby={`pay-p-${id}`}>
        <span className="sf-label" id={`pay-p-${id}`}>
          Где работает вторая касса
        </span>
        <span className="till-places">
          {PLACES.map(([key, label]) => (
            <label key={key} className="pay-check">
              <input type="checkbox" checked={places[key]} onChange={() => form.setPlaces({ ...places, [key]: !places[key] })} disabled={busy} />
              {label}
            </label>
          ))}
        </span>
        <span className="cap">Остальное принимает первая касса. {PLACE_NOTE}</span>
      </div>
      <SchemaFields
        schema={schema}
        config={second.settings}
        values={form.values}
        onChange={form.setValues}
        secrets={form.secrets}
        onSecrets={form.setSecrets}
        busy={busy}
        idPrefix={`pay-${id}-second`}
        locked={locked}
      />
    </>
  );
}

export function SecondTillActions({ id, title, form, busy, onError, onRemoved }: { id: string; title: string; form: SecondTillForm; busy: boolean; onError: (text: string) => void; onRemoved: () => void }) {
  const [working, setWorking] = useState(false);
  const [asking, setAsking] = useState<string | null>(null);
  const { second } = form;
  if (!second) {
    return null;
  }
  const run = async (action: () => Promise<unknown>) => {
    setWorking(true);
    try {
      await action();
    } catch (err) {
      onError(err instanceof ApiError ? err.message : 'Не получилось, попробуйте ещё раз');
    } finally {
      setWorking(false);
    }
  };
  const ask = async () => setAsking(usageText(await api<TillUsage>(`/api/admin/payments/providers/${id}/second`)));
  const off = busy || working;
  return (
    <div className="till-acts">
      {second.enabled ? (
        <button type="button" className="b34 hov" onClick={() => void run(() => form.enable(false))} disabled={off}>
          Отключить вторую кассу
        </button>
      ) : null}
      {!second.enabled && !isDraft(second) ? (
        <button type="button" className="b34 hov" onClick={() => void run(() => form.enable(true))} disabled={off || form.pending}>
          Включить вторую кассу
        </button>
      ) : null}
      {!second.enabled ? (
        <button type="button" className="b34 hov" onClick={() => void run(ask)} disabled={off}>
          {isDraft(second) ? 'Убрать вторую кассу' : 'Удалить ключи'}
        </button>
      ) : null}
      {asking ? (
        <ConfirmDialog
          title={`Удалить вторую кассу ${title}?`}
          text={asking}
          confirm="Удалить"
          run={async () => {
            await form.remove();
            setAsking(null);
            onRemoved();
          }}
          onClose={() => setAsking(null)}
        />
      ) : null}
    </div>
  );
}
