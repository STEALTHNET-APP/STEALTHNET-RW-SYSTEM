import { useCallback, useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { Dialog } from '../client/dialogs';
import { useSession } from '../session';
import { failText } from './model';
import { personalText, PRIVACY, revealText, rowText, viewShort, VIEWS, type GeneralView, type InvitedView, type PersonalView, type Reveal } from './viewModel';

import './viewCard.css';

type Choice = InvitedView | 'general';

function Options({ name, chosen, general, disabled, onChoose }: { name: string; chosen: Choice; general?: InvitedView; disabled: boolean; onChoose: (next: Choice) => void }) {
  const items: Array<{ key: Choice; title: string; text: string }> = [
    ...(general ? [{ key: 'general' as Choice, title: 'Как у всех', text: `Сейчас у всех: ${viewShort(general)}` }] : []),
    ...VIEWS,
  ];
  return (
    <div className="rf-views" role="radiogroup" aria-label="Что видно о приглашённых">
      {items.map((item) => (
        <label key={item.key}>
          <input type="radio" name={name} checked={chosen === item.key} onChange={() => onChoose(item.key)} disabled={disabled} />
          <span>
            <span className="rf-view-title">{item.title}</span>
            <span className="cap">{item.text}</span>
          </span>
        </label>
      ))}
    </div>
  );
}

function Notes({ reveals }: { reveals: Reveal[] }) {
  const warning = revealText(reveals);
  return (
    <>
      <p className="cap rf-view-note">{PRIVACY}</p>
      {warning ? <p className="cap rf-view-note warn">{warning}</p> : null}
    </>
  );
}

export function InvitedViewCard({ phone = false }: { phone?: boolean }) {
  const { can } = useSession();
  const allowed = can('money');
  const [data, setData] = useState<GeneralView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!allowed) {
      return;
    }
    let alive = true;
    api<GeneralView>('/api/admin/m/referral/invited-view')
      .then((found) => {
        if (alive) {
          setData(found);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(failText(err, 'Настройка списка приглашённых не загрузилась'));
        }
      });
    return () => {
      alive = false;
    };
  }, [allowed]);

  const choose = async (next: Choice) => {
    if (next === 'general' || !data) {
      return;
    }
    const before = data.general;
    setBusy(true);
    setError(null);
    setData({ ...data, general: next });
    try {
      await api('/api/admin/modules/referral/config', { method: 'PUT', body: { config: { invited_view: next }, clear: [] } });
    } catch (err) {
      setData({ ...data, general: before });
      setError(failText(err, 'Настройка не сохранилась'));
    } finally {
      setBusy(false);
    }
  };

  const title = 'Что пригласившие видят о приглашённых';
  const failed = error ? (
    <p className="err rf-view-note" role="alert">
      {error}
    </p>
  ) : null;
  const body = data ? (
    <>
      <Options name="rf-view-general" chosen={data.general} disabled={busy || !can('modules')} onChoose={(next) => void choose(next)} />
      <p className="cap rf-view-note">
        {personalText(data.personal_count)}
        {can('modules') ? '' : ' Менять общую настройку можно с правом «Модули».'}
      </p>
      <Notes reveals={data.reveals} />
      {failed}
    </>
  ) : (
    failed
  );
  if (!body) {
    return null;
  }
  return phone ? (
    <section className="hp-group" aria-labelledby="rf-pv">
      <h2 id="rf-pv" className="hp-h2">
        {title}
      </h2>
      <div className="hp-card rf-view-card">{body}</div>
    </section>
  ) : (
    <section className="card pr-list" aria-labelledby="rf-v-h">
      <div className="pr-top">
        <h2 id="rf-v-h" className="section-title">
          {title}
        </h2>
      </div>
      <div className="rf-view-card">{body}</div>
    </section>
  );
}

function PersonalDialog({ clientId, data, onClose, onSaved }: { clientId: number; data: PersonalView; onClose: () => void; onSaved: (next: PersonalView) => void }) {
  const [chosen, setChosen] = useState<Choice>(data.personal ?? 'general');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      onSaved(await api<PersonalView>(`/api/admin/m/referral/clients/${clientId}/invited-view`, { method: 'PUT', body: { view: chosen === 'general' ? null : chosen } }));
    } catch (err) {
      setError(failText(err, 'Настройка не сохранилась'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Что видит о приглашённых" busy={busy} onClose={onClose}>
      <Options name="rf-view-personal" chosen={chosen} general={data.general} disabled={busy} onChoose={setChosen} />
      <Notes reveals={data.reveals} />
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" disabled={busy || chosen === (data.personal ?? 'general')} onClick={() => void save()}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

export function InvitedViewRow({ clientId, phone, onChanged }: { clientId: number; phone: boolean; onChanged?: () => void }) {
  const [data, setData] = useState<PersonalView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);

  const load = useCallback(async () => {
    try {
      setData(await api<PersonalView>(`/api/admin/m/referral/clients/${clientId}/invited-view`));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Настройка не загрузилась'));
    }
  }, [clientId]);

  useEffect(() => {
    setData(null);
    setOpen(false);
    void load();
  }, [load]);

  const small = phone ? 'pc-small pc-muted' : 'cc-small muted';
  if (!data) {
    return error ? <p className={`${small} cc-rf-warn`}>{error}</p> : null;
  }
  const text = rowText(data);
  return (
    <>
      <h3 className={phone ? 'pc-rf-cap' : 'cc-rf-cap'}>Что видит о приглашённых</h3>
      <div className={phone ? 'pc-rf-row' : 'cc-rf-row'}>
        <span className={phone ? 'pc-rf-who' : 'cc-rf-who'}>
          <span className="rf-view-title">{text.title}</span>
          <span className={small}>{text.note}</span>
        </span>
        <button type="button" className={phone ? 'pc-text press' : 'b34 hov'} aria-haspopup="dialog" aria-label="Изменить, что клиент видит о приглашённых" onClick={() => setOpen(true)}>
          Изменить
        </button>
      </div>
      {open ? (
        <PersonalDialog
          clientId={clientId}
          data={data}
          onClose={() => setOpen(false)}
          onSaved={(next) => {
            setData(next);
            setOpen(false);
            onChanged?.();
          }}
        />
      ) : null}
    </>
  );
}
