import { useEffect, useId, useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { Dialog } from '../client/dialogs';
import { REPLIES, type Reply, type RepliesView } from './replyInsert';

type Row = Reply & { key: number };

export function useReplies() {
  const [view, setView] = useState<RepliesView | null>(null);
  useEffect(() => {
    let alive = true;
    api<RepliesView>(REPLIES)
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

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function RepliesEditor({ view, onClose, onSaved }: { view: RepliesView; onClose: () => void; onSaved: (next: RepliesView) => void }) {
  const seq = useRef(view.items.length);
  const [rows, setRows] = useState<Row[]>(() => view.items.map((item, key) => ({ ...item, key })));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const baseId = useId();
  const full = rows.length >= view.limits.count;

  const patch = (key: number, next: Partial<Reply>) => setRows((list) => list.map((row) => (row.key === key ? { ...row, ...next } : row)));
  const move = (index: number, shift: number) =>
    setRows((list) => {
      const here = list[index];
      const there = list[index + shift];
      if (!here || !there) {
        return list;
      }
      const copy = [...list];
      copy[index] = there;
      copy[index + shift] = here;
      return copy;
    });
  const add = () => {
    seq.current += 1;
    setRows((list) => [...list, { key: seq.current, title: '', text: '' }]);
  };
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      onSaved(
        await api<RepliesView>(REPLIES, {
          method: 'PUT',
          body: { version: view.version, items: rows.map(({ title, text }) => ({ title, text })) },
        }),
      );
    } catch (err) {
      setError(failText(err, 'Заготовки не сохранились'));
      setBusy(false);
    }
  };

  return (
    <Dialog title="Заготовки ответов" busy={busy} onClose={onClose} wide>
      <p className="muted">
        {view.builtin
          ? 'Сейчас в чате три готовые заготовки панели. Поправьте их, удалите или добавьте свои: после сохранения в чате будет ваш список.'
          : 'Список общий для всех, кто отвечает в поддержке. Нажатие на заготовку вставляет текст туда, где стоит курсор.'}
      </p>
      {rows.length === 0 ? <p className="muted">Заготовок нет. Добавьте первую.</p> : null}
      <ol className="sr-list">
        {rows.map((row, index) => (
          <li key={row.key} className="sr-row">
            <div className="sr-row-head">
              <label className="sr-only" htmlFor={`${baseId}-t${row.key}`}>
                Название
              </label>
              <input
                id={`${baseId}-t${row.key}`}
                className="field"
                placeholder="Название на кнопке"
                maxLength={view.limits.title}
                value={row.title}
                onChange={(e) => patch(row.key, { title: e.target.value })}
                disabled={busy}
              />
              <span className="sr-tools">
                <button type="button" className="sr-tool hov" aria-label="Выше" onClick={() => move(index, -1)} disabled={busy || index === 0}>
                  <Icon name="arrow-up" size={16} />
                </button>
                <button type="button" className="sr-tool hov" aria-label="Ниже" onClick={() => move(index, 1)} disabled={busy || index === rows.length - 1}>
                  <Icon name="arrow-down" size={16} />
                </button>
                <button
                  type="button"
                  className="sr-tool hov"
                  aria-label={`Удалить «${row.title || 'без названия'}»`}
                  onClick={() => setRows((list) => list.filter((x) => x.key !== row.key))}
                  disabled={busy}
                >
                  <Icon name="close" size={16} />
                </button>
              </span>
            </div>
            <label className="sr-only" htmlFor={`${baseId}-x${row.key}`}>
              Текст
            </label>
            <textarea
              id={`${baseId}-x${row.key}`}
              className="field"
              rows={3}
              placeholder="Текст, который встанет в ответ"
              maxLength={view.limits.text}
              value={row.text}
              onChange={(e) => patch(row.key, { text: e.target.value })}
              disabled={busy}
            />
          </li>
        ))}
      </ol>
      <div className="sr-add">
        <button type="button" className="b38 hov" onClick={add} disabled={busy || full}>
          Добавить заготовку
        </button>
        <span className="muted num">
          {rows.length} из {view.limits.count}
        </span>
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main" onClick={() => void save()} disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

export function ReplyChips({ view, onPick, onEdit, disabled }: { view: RepliesView; onPick: (text: string) => void; onEdit: () => void; disabled: boolean }) {
  return (
    <div role="group" aria-label="Заготовки ответов" className="sp-templates">
      {view.items.map((item) => (
        <button key={item.title} type="button" className="hov" title={item.text} onClick={() => onPick(item.text)} disabled={disabled}>
          {item.title}
        </button>
      ))}
      <button type="button" className="sp-tpl-edit hov" onClick={onEdit} disabled={disabled}>
        {view.items.length ? 'Изменить' : 'Добавить заготовки'}
      </button>
    </div>
  );
}
