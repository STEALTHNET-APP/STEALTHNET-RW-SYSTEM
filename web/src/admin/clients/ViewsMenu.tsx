import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { api, ApiError, fetchBlob } from '../../lib/api';
import { groupDigits } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { Sheet, useDismiss } from './Conditions';
import { cleanViewName, exportFileName, exportPath, VIEW_NAME_MAX, type ClientView, type ExportFormat } from './viewQuery';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export type ViewsState = {
  views: ClientView[];
  save: (name: string, query: string) => Promise<ClientView>;
  update: (view: ClientView, query: string) => Promise<ClientView>;
  remove: (view: ClientView) => Promise<void>;
};

export function useViews(): ViewsState {
  const [views, setViews] = useState<ClientView[]>([]);

  useEffect(() => {
    let alive = true;
    api<{ items: ClientView[] }>('/api/admin/clients/views')
      .then((value) => {
        if (alive) {
          setViews(value.items);
        }
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  const save = useCallback(async (name: string, query: string) => {
    const created = await api<ClientView>('/api/admin/clients/views', { method: 'POST', body: { name, query } });
    setViews((list) => [...list, created]);
    return created;
  }, []);

  const update = useCallback(async (view: ClientView, query: string) => {
    const next = await api<ClientView>(`/api/admin/clients/views/${view.id}`, { method: 'PUT', body: { query } });
    setViews((list) => list.map((item) => (item.id === next.id ? next : item)));
    return next;
  }, []);

  const remove = useCallback(async (view: ClientView) => {
    await api(`/api/admin/clients/views/${view.id}`, { method: 'DELETE' });
    setViews((list) => list.filter((item) => item.id !== view.id));
  }, []);

  return { views, save, update, remove };
}

type ViewProps = {
  state: ViewsState;
  current: ClientView | null;
  base: ClientView | null;
  changed: boolean;
  query: string;
  phone: boolean;
  onApply: (view: ClientView) => void;
  onSaved: (view: ClientView) => void;
  onRemoved: (view: ClientView) => void;
};

function useNaming(props: ViewProps) {
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async (event?: FormEvent) => {
    event?.preventDefault();
    const clean = cleanViewName(name);
    if (!clean || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const view = await props.state.save(clean, props.query);
      setNaming(false);
      setName('');
      props.onSaved(view);
    } catch (err) {
      setError(failText(err, 'Набор не сохранился'));
    } finally {
      setBusy(false);
    }
  };
  const overwrite = async () => {
    if (!props.base || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      props.onSaved(await props.state.update(props.base, props.query));
    } catch (err) {
      setError(failText(err, 'Набор не сохранился'));
    } finally {
      setBusy(false);
    }
  };
  const drop = async (view: ClientView) => {
    setError(null);
    try {
      await props.state.remove(view);
      props.onRemoved(view);
    } catch (err) {
      setError(failText(err, 'Набор не удалился'));
    }
  };
  const start = () => {
    setError(null);
    setNaming(true);
  };
  const stop = () => {
    setNaming(false);
    setName('');
  };
  return { naming, name, setName, busy, error, submit, overwrite, drop, start, stop };
}

function NameForm({ form }: { form: ReturnType<typeof useNaming> }) {
  return (
    <form className="cl-view-form" onSubmit={(event) => void form.submit(event)}>
      <input
        className="field"
        autoFocus
        maxLength={VIEW_NAME_MAX}
        placeholder="Название, например «Истекают без автопродления»"
        aria-label="Название набора"
        value={form.name}
        onChange={(event) => form.setName(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Escape') {
            event.stopPropagation();
            form.stop();
          }
        }}
        disabled={form.busy}
      />
      <span className="flt-pop-acts">
        <button type="submit" className="btn-main btn flt-done" disabled={form.busy || !cleanViewName(form.name)}>
          {form.busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="b38" onClick={form.stop} disabled={form.busy}>
          Отмена
        </button>
      </span>
    </form>
  );
}

export function ViewsMenu(props: ViewProps) {
  const { state, current, base, changed, query, phone, onApply } = props;
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const form = useNaming(props);
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open && !phone, close, box);

  const pick = (view: ClientView) => {
    onApply(view);
    setOpen(false);
  };

  const body = (
    <div className="cl-views">
      {state.views.length ? (
        <ul aria-label="Сохранённые наборы" className="flt-menu-list cl-view-list">
          {state.views.map((view) => (
            <li key={view.id} className="cl-view-line">
              <button
                type="button"
                aria-current={current?.id === view.id ? 'true' : undefined}
                className="flt-menu-item hov"
                title={view.name}
                onClick={() => pick(view)}
              >
                {view.name}
              </button>
              <button type="button" className="flt-chip-x" aria-label={`Удалить набор «${view.name}»`} onClick={() => void form.drop(view)}>
                <Icon name="close" size={14} stroke={2.2} />
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="cl-views-note">Сохраните вкладку, условия, сортировку и поиск под своим названием — и открывайте этот отбор в один клик.</p>
      )}
      <div className="cl-views-foot">
        {changed && base ? (
          <button type="button" className="flt-menu-item hov" disabled={form.busy} onClick={() => void form.overwrite()}>
            Сохранить изменения в «{base.name}»
          </button>
        ) : null}
        {form.naming ? (
          <NameForm form={form} />
        ) : current ? null : (
          <button type="button" className="flt-menu-item hov" disabled={!query} onClick={form.start}>
            {query ? 'Сохранить текущий отбор' : 'Сохранить отбор: сначала выберите вкладку или условия'}
          </button>
        )}
        {form.error ? (
          <p className="cl-views-note bad" role="alert">
            {form.error}
          </p>
        ) : null}
      </div>
    </div>
  );

  return (
    <div className="flt-item" ref={box}>
      <button type="button" className={current ? 'flt-add on' : 'flt-add'} aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="cl-views-label">{current ? current.name : 'Наборы'}</span>
        <Icon name="chevron-down" size={15} stroke={2.3} />
      </button>
      {open && !phone ? <div className="flt-pop flt-menu cl-views-pop">{body}</div> : null}
      {open && phone ? (
        <Sheet title="Наборы" onClose={close}>
          {body}
        </Sheet>
      ) : null}
    </div>
  );
}

type ExportProps = {
  search: URLSearchParams;
  total: number | null;
  phone: boolean;
  onError: (text: string) => void;
};

export function ExportMenu({ search, total, phone, onError }: ExportProps) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState<ExportFormat | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open && !phone, close, box);

  const run = async (format: ExportFormat) => {
    setOpen(false);
    if (busy) {
      return;
    }
    setBusy(format);
    try {
      const blob = await fetchBlob(exportPath(format, search));
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = exportFileName(format, new Date());
      document.body.appendChild(link);
      link.click();
      link.remove();
      window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch (err) {
      onError(failText(err, 'Выгрузка не получилась, попробуйте ещё раз'));
    } finally {
      setBusy(null);
    }
  };

  const body = (
    <>
      <p className="cl-views-note">
        {total !== null ? `В файл попадут все клиенты по текущему отбору\u00a0—\u00a0${groupDigits(total)}` : 'В файл попадут все клиенты по текущему отбору'}
      </p>
      <div role="menu" aria-label="Формат файла" className="flt-menu-list">
        <button type="button" role="menuitem" className="flt-menu-item hov" onClick={() => void run('csv')}>
          CSV — для Excel и Google Таблиц
        </button>
        <button type="button" role="menuitem" className="flt-menu-item hov" onClick={() => void run('json')}>
          JSON — для своих программ
        </button>
      </div>
      <p className="cl-views-note">Каждая выгрузка записывается в журнал действий</p>
    </>
  );

  return (
    <div className="cl-export" ref={box}>
      <button type="button" className="cl-export-btn hov" aria-expanded={open} aria-haspopup="menu" disabled={busy !== null} onClick={() => setOpen(!open)}>
        <Icon name="arrow-down" size={17} stroke={2.2} />
        {busy ? 'Готовим файл…' : 'Выгрузить'}
      </button>
      {open && !phone ? <div className="flt-pop flt-menu cl-export-pop">{body}</div> : null}
      {open && phone ? (
        <Sheet title="Выгрузить" onClose={close}>
          {body}
        </Sheet>
      ) : null}
    </div>
  );
}
