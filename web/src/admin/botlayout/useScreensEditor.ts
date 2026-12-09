import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import {
  addButton,
  addScreen,
  cleanSchema,
  copyScreen,
  firstFree,
  removeScreen,
  sameSchema,
  type Made,
  type PreviewView,
  type Schema,
  type ScreensView,
  type VariantId,
} from './screens';

type Status = { text: string; bad: boolean } | null;

const BASE = '/api/admin/bot/screens';

function reason(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function useScreensEditor() {
  const [view, setView] = useState<ScreensView | null>(null);
  const [schema, setSchema] = useState<Schema | null>(null);
  const [next, setNext] = useState(1);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>(null);
  const [variant, setVariant] = useState<VariantId>('one');
  const [locale, setLocale] = useState<'ru' | 'en'>('ru');
  const [preview, setPreview] = useState<PreviewView | null>(null);

  const load = useCallback(async (bot?: number) => {
    try {
      const data = await api<ScreensView>(bot === undefined ? BASE : `${BASE}?bot=${bot}`);
      setView(data);
      setSchema(data.draft.schema);
      setNext(firstFree(data.next_number, data.draft.schema));
      setPreview(null);
      setStatus(null);
      setError(null);
    } catch (err) {
      setError(reason(err, 'Свои экраны не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const botId = view?.bot_id ?? null;

  useEffect(() => {
    if (botId === null || !schema) {
      return;
    }
    const stop = new AbortController();
    const timer = window.setTimeout(() => {
      api<PreviewView>(`${BASE}/${botId}/preview`, { method: 'POST', body: { schema: cleanSchema(schema), variant, locale }, signal: stop.signal })
        .then((data) => setPreview(data))
        .catch(() => undefined);
    }, 250);
    return () => {
      window.clearTimeout(timer);
      stop.abort();
    };
  }, [botId, schema, variant, locale]);

  const dirty = view !== null && schema !== null && !sameSchema(schema, view.draft.schema);

  const edit = useCallback((change: (s: Schema) => Schema) => {
    setSchema((s) => (s ? change(s) : s));
    setStatus(null);
  }, []);

  const create = (made: Made | null): string | null => {
    if (!made) {
      return null;
    }
    setSchema(made.schema);
    setNext(made.next);
    setStatus(null);
    return made.id;
  };

  const newScreen = () => (schema ? create(addScreen(schema, next)) : null);
  const copy = (id: string) => (schema ? create(copyScreen(schema, id, next)) : null);
  const newButton = (screenId: string) => (schema ? create(addButton(schema, screenId, next)) : null);
  const remove = (id: string) => edit((s) => removeScreen(s, id));

  const storeDraft = async (base: ScreensView, sent: Schema): Promise<ScreensView> => {
    const data = await api<ScreensView>(`${BASE}/${base.bot_id}/draft`, {
      method: 'PUT',
      body: { version: base.draft.version, schema: cleanSchema(sent) },
    });
    setView(data);
    setSchema((now) => (now === sent ? data.draft.schema : now));
    setNext((n) => Math.max(n, data.next_number));
    return data;
  };

  const save = async () => {
    if (!view || !schema || busy || !dirty) {
      return;
    }
    setBusy(true);
    try {
      await storeDraft(view, schema);
      setStatus({ text: 'Черновик сохранён. Клиенты увидят его после публикации', bad: false });
    } catch (err) {
      setStatus({ text: reason(err, 'Черновик не сохранился'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const publish = async () => {
    if (!view || !schema || busy) {
      return;
    }
    setBusy(true);
    try {
      const base = dirty ? await storeDraft(view, schema) : view;
      const data = await api<ScreensView>(`${BASE}/${base.bot_id}/publish`, {
        method: 'POST',
        body: { version: base.draft.version, rev: base.live?.rev ?? 0 },
      });
      setView(data);
      setStatus({ text: `Опубликована версия ${data.live?.rev ?? ''}. Клиенты видят её сразу`, bad: false });
    } catch (err) {
      setStatus({ text: reason(err, 'Не получилось опубликовать'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const act = async (path: string, method: 'PUT' | 'POST', body: unknown, done: (data: ScreensView) => string, fallback: string) => {
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      const data = await api<ScreensView>(path, { method, body });
      setView(data);
      setStatus({ text: done(data), bad: false });
    } catch (err) {
      setStatus({ text: reason(err, fallback), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const rollback = () => {
    const past = view?.history[0];
    if (!view?.live || !past) {
      return Promise.resolve();
    }
    return act(
      `${BASE}/${view.bot_id}/rollback`,
      'POST',
      { rev: view.live.rev },
      () => `Вернули версию ${past.rev}. Черновик остался как был`,
      'Не получилось вернуть версию',
    );
  };

  const setEnabled = (enabled: boolean) => {
    if (!view) {
      return Promise.resolve();
    }
    return act(
      `${BASE}/${view.bot_id}/enabled`,
      'PUT',
      { enabled },
      () => (enabled ? 'Свои экраны снова видны клиентам' : 'Свои экраны выключены: клиенты видят обычного бота'),
      'Не получилось переключить',
    );
  };

  const setOff = (off: boolean) => {
    if (!view) {
      return Promise.resolve();
    }
    return act(
      `${BASE}/off`,
      'PUT',
      { off, bot: view.bot_id },
      () => (off ? 'Свои экраны выключены у всех ботов' : 'Свои экраны снова работают у всех ботов'),
      'Не получилось переключить',
    );
  };

  const switchBot = (bot: number) => {
    if (busy || dirty || view?.bot_id === bot) {
      return;
    }
    void load(bot);
  };

  const discard = () => {
    if (view) {
      setSchema(view.draft.schema);
      setStatus(null);
    }
  };

  return {
    view,
    schema,
    error,
    busy,
    status,
    dirty,
    variant,
    setVariant,
    locale,
    setLocale,
    preview,
    edit,
    newScreen,
    copy,
    newButton,
    remove,
    save,
    publish,
    rollback,
    setEnabled,
    setOff,
    switchBot,
    discard,
  };
}

export type ScreensEditor = ReturnType<typeof useScreensEditor>;
