import { useEffect, useState, type FormEvent } from 'react';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { inPeriod, manyYears, MARK_TEXT_MAX, type Mark } from './placing';
import { dayText, type TabReport } from './model';

const HIDDEN_KEY = 'sn.analytics.marks.hidden';
const FEW = 5;

export type Marks = {
  list: Mark[];
  canEdit: boolean;
  hidden: boolean;
  setHidden: (hidden: boolean) => void;
  reload: () => void;
};

type Range = TabReport['range'];
type Answer = { marks: Mark[]; can_edit: boolean };

function readHidden(): boolean {
  try {
    return window.localStorage.getItem(HIDDEN_KEY) === '1';
  } catch {
    return false;
  }
}

function saveHidden(hidden: boolean): void {
  try {
    if (hidden) {
      window.localStorage.setItem(HIDDEN_KEY, '1');
    } else {
      window.localStorage.removeItem(HIDDEN_KEY);
    }
  } catch {
    return;
  }
}

export function useMarks(range: Range | undefined): Marks {
  const from = range?.from;
  const to = range?.to;
  const [answer, setAnswer] = useState<Answer>({ marks: [], can_edit: false });
  const [hidden, setHidden] = useState(readHidden);
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (!from || !to) {
      return;
    }
    const abort = new AbortController();
    api<Answer>(`/api/admin/m/analytics/marks?from=${from}&to=${to}`, { signal: abort.signal })
      .then(setAnswer)
      .catch(() => undefined);
    return () => abort.abort();
  }, [from, to, round]);
  return {
    list: from && to ? inPeriod(answer.marks, from, to) : [],
    canEdit: answer.can_edit,
    hidden,
    setHidden: (next) => {
      setHidden(next);
      saveHidden(next);
    },
    reload: () => setRound((n) => n + 1),
  };
}

type Draft = { id: number | null; day: string; text: string };

type BlockProps = { marks: Marks; range: Range; day: string | null; compact?: boolean };

export function MarksBlock({ marks, range, day, compact = false }: BlockProps) {
  const [open, setOpen] = useState(!compact);
  const [all, setAll] = useState(false);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const { list, canEdit, hidden } = marks;
  if (!list.length && !canEdit) {
    return null;
  }
  const withYear = manyYears(range.from, range.to);
  const shown = all ? list : list.slice(0, FEW);
  const edit = (next: Draft) => {
    setNote(null);
    setDraft(next);
  };
  const done = (saved: string | null) => {
    setDraft(null);
    setAll(all || saved !== null);
    setNote(saved && (saved < range.from || saved > range.to) ? `Отметка сохранена на ${dayText(saved)} — этот день не входит в выбранный период.` : null);
    marks.reload();
  };
  const form = draft ? <MarkForm key={draft.id ?? 'new'} draft={draft} onDone={done} onCancel={() => setDraft(null)} /> : null;
  return (
    <div className="ax-break ax-marks">
      <div className="ax-bhead">
        <button type="button" className="ax-marks-head" aria-expanded={open} onClick={() => setOpen(!open)}>
          <h3 className="ax-h3">Что было за это время</h3>
          {list.length ? <span className="muted num">{list.length}</span> : null}
          <Icon name="chevron-down" size={18} stroke={2.2} />
        </button>
        {open ? (
          <div className="ax-marks-acts">
            {list.length ? (
              <button type="button" className="ax-marks-link" onClick={() => marks.setHidden(!hidden)}>
                {hidden ? 'Показать на графике' : 'Убрать с графика'}
              </button>
            ) : null}
            {canEdit ? (
              <button type="button" className="ax-marks-link" onClick={() => edit({ id: null, day: day ?? range.to, text: '' })}>
                Добавить отметку
              </button>
            ) : null}
          </div>
        ) : null}
      </div>
      {open ? (
        <>
          {draft && draft.id === null ? form : null}
          {note ? <p className="ax-note muted">{note}</p> : null}
          {list.length ? (
            <ul className={compact ? 'hp-card hp-list ax-marks-list' : 'ax-marks-list'}>
              {shown.map((m, i) =>
                draft && draft.id !== null && draft.id === m.id ? (
                  <li key={`own${m.id}`} className="editing">
                    {form}
                  </li>
                ) : (
                  <li key={m.id ? `own${m.id}` : `${m.day}${m.kind}${i}`}>
                    <span className="ax-mark-day">{dayText(m.day, withYear)}</span>
                    <span className="ax-mark-text">{m.text}</span>
                    {canEdit && m.id !== undefined ? (
                      <button type="button" className="ax-marks-link" aria-label={`Изменить отметку «${m.text}»`} onClick={() => edit({ id: m.id as number, day: m.day, text: m.text })}>
                        Изменить
                      </button>
                    ) : null}
                  </li>
                ),
              )}
            </ul>
          ) : draft ? null : (
            <p className="ax-note muted">За этот период ничего не отмечено.</p>
          )}
          {list.length > FEW ? (
            <button type="button" className="ax-marks-link ax-marks-more" onClick={() => setAll(!all)}>
              {all ? 'Свернуть' : `Показать ещё ${list.length - FEW}`}
            </button>
          ) : null}
        </>
      ) : null}
    </div>
  );
}

type FormProps = { draft: Draft; onDone: (saved: string | null) => void; onCancel: () => void };

function MarkForm({ draft, onDone, onCancel }: FormProps) {
  const [day, setDay] = useState(draft.day);
  const [text, setText] = useState(draft.text);
  const [busy, setBusy] = useState(false);
  const [sure, setSure] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const path = draft.id === null ? '/api/admin/m/analytics/marks' : `/api/admin/m/analytics/marks/${draft.id}`;
  const send = async (call: () => Promise<unknown>, saved: string | null) => {
    if (busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await call();
      onDone(saved);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Не получилось сохранить, попробуйте ещё раз');
      setBusy(false);
    }
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void send(() => api(path, { method: draft.id === null ? 'POST' : 'PUT', body: { day, text } }), day);
  };
  return (
    <form className="ax-mark-form" onSubmit={submit}>
      <input type="date" className="field" aria-label="День" value={day} required onChange={(e) => setDay(e.target.value)} />
      <input
        type="text"
        className="field"
        aria-label="Что произошло"
        placeholder="Например: реклама у блогера"
        value={text}
        maxLength={MARK_TEXT_MAX}
        autoFocus
        onChange={(e) => setText(e.target.value)}
      />
      <div className="ax-mark-btns">
        <button type="submit" className="b40 hov" disabled={busy || !day || !text.trim()}>
          Сохранить
        </button>
        <button type="button" className="b40 hov" disabled={busy} onClick={onCancel}>
          Отмена
        </button>
        {draft.id !== null ? (
          <button type="button" className="b40 hov ax-mark-del" disabled={busy} onClick={() => (sure ? void send(() => api(path, { method: 'DELETE' }), null) : setSure(true))}>
            {sure ? 'Точно удалить' : 'Удалить'}
          </button>
        ) : null}
      </div>
      {error ? (
        <p className="ax-menu-error" role="alert">
          {error}
        </p>
      ) : null}
    </form>
  );
}
