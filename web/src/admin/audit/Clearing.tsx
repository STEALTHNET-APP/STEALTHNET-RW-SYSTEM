import { useEffect, useId, useState } from 'react';
import { api } from '../../lib/api';
import { count, dateNumeric, days } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { Dialog } from '../client/dialogs';
import { AUDIT, type AuditItem, type AuditPage, type MetaArea } from './model';
import { failText } from './useJournal';

type Retention = { days: number | null; choices: number[]; can_manage: boolean; totp_required: boolean };
type AreaCount = { id: string; title: string; count: number };
type Preview = { removed: number; spared: number; first: string | null; last: string | null; before: string; areas: AreaCount[] };
type Done = { removed: number; spared: number; first: string | null; last: string | null; record: number };
type Confirm = { password: string; code: string };
type Open = 'keep' | 'clear' | 'menu' | null;

const AGES: Array<[number | null, string]> = [
  [null, 'Все записи'],
  [30, 'Старше 30 дней'],
  [90, 'Старше 90 дней'],
  [180, 'Старше 180 дней'],
  [365, 'Старше года'],
];

const HISTORY = ['audit.cleared', 'audit.expired', 'audit.retention'];

function keptText(value: number | null): string {
  return value === null ? 'всегда' : days(value);
}

function records(n: number): string {
  return count(n, 'запись', 'записи', 'записей');
}

function useRetention() {
  const [view, setView] = useState<Retention | null>(null);
  useEffect(() => {
    let alive = true;
    api<Retention>(`${AUDIT}/retention`)
      .then((value) => {
        if (alive) {
          setView(value);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);
  return [view, setView] as const;
}

function ConfirmFields({ totp, value, onChange, busy }: { totp: boolean; value: Confirm; onChange: (next: Confirm) => void; busy: boolean }) {
  const passId = useId();
  const codeId = useId();
  return (
    <>
      <div className="field-row">
        <label htmlFor={passId}>Ваш пароль</label>
        <input
          id={passId}
          className="field"
          type="password"
          autoComplete="current-password"
          data-lpignore="true"
          value={value.password}
          onChange={(e) => onChange({ ...value, password: e.target.value })}
          disabled={busy}
        />
      </div>
      {totp ? (
        <div className="field-row">
          <label htmlFor={codeId}>Код из приложения</label>
          <input
            id={codeId}
            className="field num"
            inputMode="numeric"
            autoComplete="one-time-code"
            value={value.code}
            onChange={(e) => onChange({ ...value, code: e.target.value.replace(/\D/g, '').slice(0, 6) })}
            disabled={busy}
          />
        </div>
      ) : null}
    </>
  );
}

function scopeOf(age: number | null, picked: string[] | null): Record<string, unknown> {
  return { ...(age !== null ? { older_than_days: age } : {}), ...(picked ? { areas: picked } : {}) };
}

function confirmBody(value: Confirm, totp: boolean) {
  return { password: value.password, code: totp ? value.code : undefined };
}

function ready(value: Confirm, totp: boolean): boolean {
  return value.password !== '' && (!totp || value.code.length === 6);
}

function Summary({ preview, empty }: { preview: Preview | null; empty: boolean }) {
  if (empty) {
    return <p className="err">Отметьте хотя бы один раздел.</p>;
  }
  if (!preview) {
    return <p className="muted">Считаем записи…</p>;
  }
  if (preview.removed === 0) {
    return <p className="muted">Под эти условия записей нет: удалять нечего.</p>;
  }
  const span =
    preview.first && preview.last
      ? dateNumeric(preview.first) === dateNumeric(preview.last)
        ? ` за ${dateNumeric(preview.first)}`
        : ` с ${dateNumeric(preview.first)} по ${dateNumeric(preview.last)}`
      : '';
  return (
    <div className="au-sum">
      <p>
        <b>
          Удалим {records(preview.removed)}
          {span}.
        </b>
      </p>
      {preview.spared > 0 ? (
        <p className="muted">
          Оставим {records(preview.spared)}: добавленные дни, блокировки, возвраты и оплаты серверов. Без них панель не работает.
        </p>
      ) : null}
      <p className="muted">Запись об очистке сохранится в журнале, удалить её нельзя.</p>
    </div>
  );
}

function ClearDialog({ view, areas, onClose, onDone }: { view: Retention; areas: MetaArea[]; onClose: () => void; onDone: (done: Done) => void }) {
  const [age, setAge] = useState<number | null>(null);
  const [off, setOff] = useState<string[]>([]);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [confirm, setConfirm] = useState<Confirm>({ password: '', code: '' });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ageId = useId();
  const picked = areas.filter((area) => !off.includes(area.id)).map((area) => area.id);
  const empty = areas.length > 0 && picked.length === 0;
  const limited = off.length > 0;
  const pickedKey = limited ? picked.join(',') : '';

  useEffect(() => {
    if (empty) {
      return;
    }
    let alive = true;
    setPreview(null);
    api<Preview>(`${AUDIT}/clear/preview`, { method: 'POST', body: scopeOf(age, limited ? pickedKey.split(',') : null) })
      .then((value) => {
        if (alive) {
          setPreview(value);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failText(err, 'Не получилось посчитать записи'));
        }
      });
    return () => {
      alive = false;
    };
  }, [age, limited, pickedKey, empty]);

  const flip = (id: string) => setOff((list) => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]));
  const amount = (id: string) => preview?.areas.find((area) => area.id === id)?.count ?? null;

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      onDone(
        await api<Done>(`${AUDIT}/clear`, {
          method: 'POST',
          body: { ...scopeOf(age, limited ? picked : null), confirm: confirmBody(confirm, view.totp_required) },
        }),
      );
    } catch (err) {
      setError(failText(err, 'Журнал не очистился'));
      setBusy(false);
    }
  };

  return (
    <Dialog title="Очистить журнал" busy={busy} onClose={onClose} wide>
      <div className="field-row">
        <label htmlFor={ageId}>Какие записи</label>
        <select id={ageId} className="field" value={age ?? ''} onChange={(e) => setAge(e.target.value ? Number(e.target.value) : null)} disabled={busy}>
          {AGES.map(([value, label]) => (
            <option key={label} value={value ?? ''}>
              {label}
            </option>
          ))}
        </select>
      </div>
      <fieldset className="au-areas" disabled={busy}>
        <legend>
          Разделы
          <button type="button" className="au-link" onClick={() => setOff(off.length ? [] : areas.map((area) => area.id))}>
            {off.length ? 'Отметить все' : 'Снять все'}
          </button>
        </legend>
        {areas.map((area) => {
          const n = amount(area.id);
          return (
            <label key={area.id} className="tf-check au-area">
              <input type="checkbox" checked={!off.includes(area.id)} onChange={() => flip(area.id)} />
              <span>{area.title}</span>
              <span className="muted num">{n === null ? '' : n.toLocaleString('ru-RU')}</span>
            </label>
          );
        })}
      </fieldset>
      <Summary preview={preview} empty={empty} />
      <ConfirmFields totp={view.totp_required} value={confirm} onChange={setConfirm} busy={busy} />
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button
          type="button"
          className="btn-bad"
          onClick={() => void run()}
          disabled={busy || empty || !preview || preview.removed === 0 || !ready(confirm, view.totp_required)}
        >
          {busy ? 'Удаляем…' : preview && preview.removed > 0 ? `Удалить ${records(preview.removed)}` : 'Удалить'}
        </button>
        <button type="button" className="btn-line" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

function RetentionDialog({ view, onClose, onSaved }: { view: Retention; onClose: () => void; onSaved: (next: Retention) => void }) {
  const [value, setValue] = useState<number | null>(view.days);
  const [confirm, setConfirm] = useState<Confirm>({ password: '', code: '' });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      onSaved(
        await api<Retention>(`${AUDIT}/retention`, {
          method: 'PUT',
          body: { days: value, confirm: confirmBody(confirm, view.totp_required) },
        }),
      );
    } catch (err) {
      setError(failText(err, 'Срок не сохранился'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Срок хранения журнала" busy={busy} onClose={onClose}>
      <div className="field-row">
        <label htmlFor={id}>Хранить записи</label>
        <select id={id} className="field" value={value ?? ''} onChange={(e) => setValue(e.target.value ? Number(e.target.value) : null)} disabled={busy}>
          <option value="">Всегда</option>
          {view.choices.map((choice) => (
            <option key={choice} value={choice}>
              {days(choice)}
            </option>
          ))}
        </select>
      </div>
      <p className="muted">
        {value === null
          ? 'Записи не удаляются сами. Убрать старые можно кнопкой «Очистить».'
          : `Раз в сутки панель удаляет записи старше ${count(value, 'дня', 'дней', 'дней')}. Записи, без которых панель не работает, остаются.`}
      </p>
      <ConfirmFields totp={view.totp_required} value={confirm} onChange={setConfirm} busy={busy} />
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main" onClick={() => void save()} disabled={busy || value === view.days || !ready(confirm, view.totp_required)}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

function historyLine(item: AuditItem): string {
  const field = (key: string) => item.fields.find((f) => f.key === key)?.value ?? null;
  if (item.action === 'audit.retention') {
    return `срок хранения: ${item.changes[0]?.after ?? '—'}`;
  }
  const removed = Number(field('count'));
  return removed > 0 ? `удалено ${records(removed)}` : item.title;
}

function useHistory() {
  const [items, setItems] = useState<AuditItem[] | null>(null);
  useEffect(() => {
    let alive = true;
    Promise.all(HISTORY.map((action) => api<AuditPage>(`${AUDIT}?action=${action}`)))
      .then((pages) => {
        if (alive) {
          setItems(
            pages
              .flatMap((page) => page.items)
              .sort((a, b) => b.id - a.id)
              .slice(0, 5),
          );
        }
      })
      .catch(() => {
        if (alive) {
          setItems([]);
        }
      });
    return () => {
      alive = false;
    };
  }, []);
  return items;
}

function KeepingDialog({ view, onClose, onKeep, onClear }: { view: Retention; onClose: () => void; onKeep: () => void; onClear: () => void }) {
  const history = useHistory();
  return (
    <Dialog title="Хранение журнала" onClose={onClose} wide>
      <div className="au-keep-row">
        <span>
          <b>Хранить записи: {keptText(view.days)}</b>
          <span className="muted">{view.days === null ? 'Сами записи не удаляются.' : 'Раз в сутки панель удаляет записи старше срока.'}</span>
        </span>
        <button type="button" className="b38 hov" onClick={onKeep}>
          Изменить
        </button>
      </div>
      <div className="au-keep-row">
        <span>
          <b>Очистить вручную</b>
          <span className="muted">Все записи или старше срока, по разделам.</span>
        </span>
        <button type="button" className="b38 hov" onClick={onClear}>
          Очистить…
        </button>
      </div>
      <div className="au-keep-past">
        <b>Последние изменения</b>
        {history === null ? <p className="muted">Загружаем…</p> : null}
        {history !== null && history.length === 0 ? <p className="muted">Журнал ещё не очищали.</p> : null}
        {history && history.length ? (
          <ul>
            {history.map((item) => (
              <li key={item.id}>
                <span className="num">{dateNumeric(item.at)}</span>
                <span>{item.actor.kind === 'admin' ? (item.actor.email ?? 'администратор') : 'панель по сроку'}</span>
                <span className="muted">{historyLine(item)}</span>
              </li>
            ))}
          </ul>
        ) : null}
      </div>
      <p className="muted">Запись об очистке и смене срока остаётся в журнале. Если подключена группа уведомлений, туда придёт сообщение.</p>
      <div className="dialog-actions">
        <button type="button" className="btn-line" onClick={onClose}>
          Закрыть
        </button>
      </div>
    </Dialog>
  );
}

export function ClearingActions({ areas, phone, onCleared }: { areas: MetaArea[]; phone?: boolean; onCleared: () => void }) {
  const [view, setView] = useRetention();
  const [open, setOpen] = useState<Open>(null);
  if (!view || !view.can_manage) {
    return null;
  }
  const close = () => setOpen(null);
  const dialogs = (
    <>
      {open === 'menu' ? <KeepingDialog view={view} onClose={close} onKeep={() => setOpen('keep')} onClear={() => setOpen('clear')} /> : null}
      {open === 'keep' ? (
        <RetentionDialog
          view={view}
          onClose={close}
          onSaved={(next) => {
            setView(next);
            close();
          }}
        />
      ) : null}
      {open === 'clear' ? (
        <ClearDialog
          view={view}
          areas={areas}
          onClose={close}
          onDone={() => {
            close();
            onCleared();
          }}
        />
      ) : null}
    </>
  );
  if (phone) {
    return (
      <>
        <button type="button" className="ph-circ press" aria-label="Хранение журнала" onClick={() => setOpen('menu')}>
          <span className="ph-dot">
            <Icon name="sliders" size={19} />
          </span>
        </button>
        {dialogs}
      </>
    );
  }
  return (
    <div className="pr-head-acts">
      <button type="button" className="b40 hov" onClick={() => setOpen('menu')}>
        Хранение журнала
      </button>
      {dialogs}
    </div>
  );
}
