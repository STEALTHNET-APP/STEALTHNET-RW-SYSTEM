import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, ApiError, upload } from '../../lib/api';
import { allFields, fieldProblem, sameValues, unsavedValues, withValue, type FieldsView, type SiteField, type Values } from './fields';

const FIELDS = '/api/admin/settings/own-site/fields';
const IMAGE = '/api/admin/settings/own-site/image';

export type SiteFieldsState = {
  view: FieldsView | null;
  draft: Values;
  touched: ReadonlySet<string>;
  dirty: boolean;
  busy: boolean;
  error: string | null;
  note: string;
  problems: string[];
  set: (field: SiteField, value: string | null) => void;
  save: () => Promise<void>;
  cancel: () => void;
  forgetLost: () => Promise<void>;
};

export async function sendSiteImage(file: File, max: number): Promise<{ value: string; url: string }> {
  if (file.size > max) {
    throw new ApiError(0, 'own_site.image', `Файл больше ${Math.floor(max / 1024 / 1024)}\u00a0МБ: уменьшите картинку`);
  }
  return upload<{ value: string; url: string }>(IMAGE, new Blob([file], { type: file.type }));
}

export function useSiteFields(version: string | null, template: boolean): SiteFieldsState {
  const [view, setView] = useState<FieldsView | null>(null);
  const [draft, setDraft] = useState<Values>({});
  const [touched, setTouched] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState('');
  const wanted = template ? version : null;
  const current = useRef(wanted);
  current.current = wanted;

  useEffect(() => {
    const unsaved = view ? unsavedValues(draft, view.values) : {};
    setView(null);
    setDraft({});
    setTouched(new Set());
    setError(null);
    setNote('');
    if (!wanted) {
      return;
    }
    let alive = true;
    api<FieldsView>(FIELDS)
      .then((next) => {
        if (alive) {
          setView(next);
          const known = new Set(allFields(next.blocks).map((field) => field.id));
          const kept = Object.fromEntries(Object.entries(unsaved).filter(([id]) => known.has(id)));
          setDraft({ ...next.values, ...kept });
          setTouched(new Set(Object.keys(kept)));
        }
      })
      .catch((err: unknown) => alive && setError(err instanceof ApiError ? err.message : 'Поля сайта не загрузились'));
    return () => {
      alive = false;
    };
  }, [wanted]);

  const problems = useMemo(
    () =>
      view
        ? view.blocks.flatMap((block) =>
            block.fields.flatMap((field) => {
              const problem = fieldProblem(field, draft, view.limits);
              return problem ? [`${block.name} → ${field.name}: ${problem.charAt(0).toLowerCase()}${problem.slice(1)}`] : [];
            }),
          )
        : [],
    [view, draft],
  );
  const dirty = !!view && !sameValues(draft, view.values);

  const set = useCallback((field: SiteField, value: string | null) => {
    setDraft((now) => withValue(now, field, value));
    setTouched((now) => (now.has(field.id) ? now : new Set(now).add(field.id)));
    setNote('');
    setError(null);
  }, []);

  const put = async (values: Values, forget: boolean, done: (next: FieldsView) => void, text: string) => {
    if (!view?.version) {
      return;
    }
    const version = view.version;
    setBusy(true);
    setError(null);
    setNote('');
    try {
      const next = await api<FieldsView>(FIELDS, { method: 'PUT', body: { version, values, forget_lost: forget } });
      if (current.current === version) {
        setView(next);
        done(next);
        setNote(text);
      }
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Не получилось сохранить');
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    if (!dirty || busy || problems.length) {
      return;
    }
    const known = new Set(allFields(view?.blocks ?? []).map((field) => field.id));
    await put(Object.fromEntries(Object.entries(draft).filter(([id]) => known.has(id))), false, (next) => setDraft(next.values), 'Сохранено, на сайте уже новая версия');
  };

  const cancel = () => {
    setDraft(view?.values ?? {});
    setNote('');
    setError(null);
  };

  const forgetLost = () => put(view?.values ?? {}, true, () => undefined, '');

  return { view, draft, touched, dirty, busy, error, note, problems, set, save, cancel, forgetLost };
}
