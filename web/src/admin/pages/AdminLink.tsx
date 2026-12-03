import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { Switch } from '../ui';
import '../form.css';
import './admins.css';

export type AdminLinkState = { enabled: boolean; since: string | null; by: string | null };

type Answer = AdminLinkState & { link?: string | null };

export type LinkAction = 'enable' | 'rotate' | 'disable';

const ASK: Record<LinkAction, { text: string; confirm: string; busy: string }> = {
  enable: {
    text: 'Админка будет открываться только по секретной ссылке. В этом браузере она откроется сразу, остальным администраторам ссылку нужно передать.',
    confirm: 'Включить',
    busy: 'Включаем…',
  },
  rotate: {
    text: 'Старая ссылка перестанет работать. Во всех браузерах, кроме этого, админка закроется, пока в них не откроют новую ссылку.',
    confirm: 'Сменить ссылку',
    busy: 'Меняем…',
  },
  disable: {
    text: 'Админка снова будет открываться по обычному адресу, без ссылки.',
    confirm: 'Выключить',
    busy: 'Выключаем…',
  },
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function statusText(state: AdminLinkState): string {
  if (!state.enabled) {
    return 'Выключено: админка открывается по обычному адресу';
  }
  return `Включено: ${dateTime(state.since)} · ${state.by ?? 'командой на сервере'}`;
}

function fullLink(path: string | null | undefined): string | null {
  return path ? `${window.location.origin}${path}` : null;
}

function useAdminLink() {
  const [state, setState] = useState<AdminLinkState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ask, setAsk] = useState<LinkAction | null>(null);
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [needCode, setNeedCode] = useState(false);
  const [busy, setBusy] = useState(false);
  const [askError, setAskError] = useState<string | null>(null);
  const [link, setLink] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setState(await api<AdminLinkState>('/api/admin/settings/admin-link'));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Настройка не загрузилась'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const open = (action: LinkAction | null) => {
    setAsk(action);
    setPassword('');
    setCode('');
    setNeedCode(false);
    setAskError(null);
  };

  const submit = async (event?: FormEvent) => {
    event?.preventDefault();
    if (!ask || busy) {
      return;
    }
    setBusy(true);
    setAskError(null);
    try {
      const answer = await api<Answer>(`/api/admin/settings/admin-link/${ask}`, {
        method: 'POST',
        body: { password, code: needCode ? code : undefined },
      });
      setState({ enabled: answer.enabled, since: answer.since, by: answer.by });
      setLink(fullLink(answer.link));
      open(null);
    } catch (err) {
      if (err instanceof ApiError && err.code === 'auth.totp_required') {
        setNeedCode(true);
        setAskError(null);
      } else {
        setAskError(failText(err, 'Не получилось'));
      }
    } finally {
      setBusy(false);
    }
  };

  return { state, error, ask, open, password, setPassword, code, setCode, needCode, busy, askError, submit, link, setLink };
}

type Model = ReturnType<typeof useAdminLink>;

function CodeField({ model }: { model: Model }) {
  if (!model.needCode) {
    return null;
  }
  return (
    <input
      className="field tf-code"
      inputMode="numeric"
      autoComplete="one-time-code"
      placeholder="Код из приложения"
      aria-label="Код из приложения"
      value={model.code}
      onChange={(e) => model.setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
      disabled={model.busy}
    />
  );
}

function ready(model: Model): boolean {
  return !model.busy && model.password.length > 0 && (!model.needCode || model.code.length === 6);
}

function ConfirmRow({ model }: { model: Model }) {
  if (!model.ask) {
    return null;
  }
  const ask = ASK[model.ask];
  return (
    <form className="row adm-ask" onSubmit={(e) => void model.submit(e)}>
      <span className="cap">{ask.text}</span>
      <span className="adm-acts">
        <input
          className="field link-pass"
          type="password"
          autoComplete="current-password"
          placeholder="Ваш пароль"
          aria-label="Ваш пароль"
          value={model.password}
          onChange={(e) => model.setPassword(e.target.value)}
          disabled={model.busy}
          autoFocus
        />
        <CodeField model={model} />
        <button type="submit" className={model.ask === 'disable' ? 'btn-bad' : 'btn-main btn'} disabled={!ready(model)}>
          {model.busy ? ask.busy : ask.confirm}
        </button>
        <button type="button" className="btn-line hov" disabled={model.busy} onClick={() => model.open(null)}>
          Отменить
        </button>
      </span>
      {model.askError ? (
        <span className="err" role="alert">
          {model.askError}
        </span>
      ) : null}
    </form>
  );
}

function useCopy(text: string | null) {
  const [copied, setCopied] = useState(false);
  useEffect(() => setCopied(false), [text]);
  const copy = async () => {
    if (!text) {
      return;
    }
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return { copied, copy };
}

function IssuedRow({ model }: { model: Model }) {
  const { copied, copy } = useCopy(model.link);
  if (!model.link) {
    return null;
  }
  return (
    <div className="row adm-issued" role="status">
      <span className="rc">
        <span>Ссылка на админку</span>
        <span className="adm-pass mono link-secret">{model.link}</span>
        <span className="cap">
          Сохраните её сейчас: больше не покажем. В этом браузере админка уже открыта. Другим администраторам передайте ссылку лично: браузер,
          открывший её, помнит доступ год.
        </span>
      </span>
      <span className="adm-acts">
        <button type="button" className="b34 hov" onClick={() => void copy()}>
          {copied ? 'Скопировано' : 'Скопировать'}
        </button>
        <button type="button" className="b34 hov" onClick={() => model.setLink(null)}>
          Готово
        </button>
      </span>
    </div>
  );
}

export function AdminLinkBlock() {
  const model = useAdminLink();
  const { state } = model;
  return (
    <section className="sec" aria-labelledby="link-h">
      <div className="sec-head">
        <h2 id="link-h" className="section-title">
          Вход по секретной ссылке
        </h2>
        <span className="muted">Без ссылки адрес админки отвечает как несуществующая страница: ни формы входа, ни API. Ключи API работают и без неё.</span>
      </div>
      {model.error ? (
        <div className="row">
          <span className="err" role="alert">
            {model.error}
          </span>
        </div>
      ) : null}
      {state ? (
        <div className="row adm-row">
          <span className="adm-who">
            <span className="adm-email">Открывать админку только по ссылке</span>
            <span className="adm-status">{statusText(state)}</span>
          </span>
          <span className="adm-acts">
            {state.enabled ? (
              <button
                type="button"
                className="b34 hov"
                aria-expanded={model.ask === 'rotate'}
                disabled={model.busy}
                onClick={() => model.open(model.ask === 'rotate' ? null : 'rotate')}
              >
                Сменить ссылку
              </button>
            ) : null}
            <Switch
              on={state.enabled}
              onToggle={() => model.open(model.ask ? null : state.enabled ? 'disable' : 'enable')}
              label="Открывать админку только по ссылке"
              disabled={model.busy}
            />
          </span>
        </div>
      ) : null}
      <ConfirmRow model={model} />
      <IssuedRow model={model} />
    </section>
  );
}
