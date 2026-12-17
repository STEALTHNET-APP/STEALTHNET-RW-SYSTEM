import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateTime, timeHM } from '../../lib/format';
import { QrCode } from '../../lib/qr';
import '../form.css';
import './admins.css';

type Linked = { telegram_id: number; name: string; username: string | null; linked_at: string };
type State = { enabled: boolean; bot: string | null; linked: Linked | null };
type Start = { link: string; expires_at: string };

const URL = '/api/admin/auth/bot';
const POLL_MS = 3000;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function who(linked: Linked): string {
  return [linked.name || null, linked.username ? `@${linked.username}` : null].filter(Boolean).join(' · ') || `Telegram ${linked.telegram_id}`;
}

function LinkForm({ onIssued, onCancel }: { onIssued: (start: Start) => void; onCancel: () => void }) {
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [needCode, setNeedCode] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ready = !busy && password.length > 0 && (!needCode || code.length === 6);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      onIssued(await api<Start>(`${URL}/link`, { method: 'POST', body: { password, code: needCode ? code : undefined } }));
    } catch (err) {
      if (err instanceof ApiError && err.code === 'auth.totp_required') {
        setNeedCode(true);
      } else {
        setError(failText(err, 'Ссылка не создалась'));
      }
      setBusy(false);
    }
  };

  return (
    <form className="row adm-ask" onSubmit={(e) => void submit(e)}>
      <span className="cap">Подтвердите, что это вы. Затем откройте одноразовую ссылку в том Telegram, где нужна админка.</span>
      <span className="adm-acts">
        <input
          className="field link-pass"
          type="password"
          autoComplete="current-password"
          placeholder="Ваш пароль"
          aria-label="Ваш пароль"
          value={password}
          onChange={(e) => setPassword(e.target.value)}
          disabled={busy}
          autoFocus
        />
        {needCode ? (
          <input
            className="field tf-code"
            inputMode="numeric"
            autoComplete="one-time-code"
            placeholder="Код из приложения"
            aria-label="Код из приложения"
            value={code}
            onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
            disabled={busy}
            autoFocus
          />
        ) : null}
        <button type="submit" className="btn-main btn" disabled={!ready}>
          {busy ? 'Создаём…' : 'Получить ссылку'}
        </button>
        <button type="button" className="btn-line hov" disabled={busy} onClick={onCancel}>
          Отменить
        </button>
      </span>
      {error ? (
        <span className="err" role="alert">
          {error}
        </span>
      ) : null}
    </form>
  );
}

function Issued({ start, onCancel }: { start: Start; onCancel: () => void }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(start.link);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return (
    <div className="row tf-setup">
      <QrCode text={start.link} size={168} label="QR-код со ссылкой на привязку Telegram" />
      <span className="rc">
        <span>Наведите камеру телефона на код или откройте ссылку здесь, затем нажмите в боте «Привязать».</span>
        <span className="adm-under">
          <a className="b34 hov" href={start.link} target="_blank" rel="noreferrer">
            Открыть в Telegram
          </a>
          <button type="button" className="b34 hov" onClick={() => void copy()}>
            {copied ? 'Скопировано' : 'Скопировать ссылку'}
          </button>
          <button type="button" className="b34 hov" onClick={onCancel}>
            Отменить
          </button>
        </span>
        <span className="cap" role="status">
          Ждём подтверждения в боте. Ссылка сработает один раз и действует до {timeHM(start.expires_at)}. Никому её не передавайте.
        </span>
      </span>
    </div>
  );
}

function statusText(state: State): string {
  if (state.linked) {
    const base = `Telegram ID ${state.linked.telegram_id} · ${dateTime(state.linked.linked_at)}`;
    return state.enabled ? base : `${base}. Сейчас «Админка в боте» выключена в настройках бота`;
  }
  return state.bot ? 'Привяжите Telegram, чтобы видеть админку в боте' : 'Бот не подключён, привязать Telegram пока нельзя';
}

export function AdminBotBlock({ onNotice }: { onNotice: (text: string) => void }) {
  const [state, setState] = useState<State | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [mode, setMode] = useState<'idle' | 'ask' | 'unlink'>('idle');
  const [start, setStart] = useState<Start | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const next = await api<State>(URL);
      setState(next);
      setError(null);
      return next;
    } catch (err) {
      setError(failText(err, 'Состояние привязки не загрузилось'));
      return null;
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!start) {
      return;
    }
    let alive = true;
    const timer = window.setInterval(async () => {
      const next = await load();
      if (!alive) {
        return;
      }
      if (next?.linked) {
        setStart(null);
        onNotice('Telegram привязан. Админка откроется кнопкой в главном меню бота.');
      } else if (Date.now() >= new Date(start.expires_at).getTime()) {
        setStart(null);
        setError('Срок ссылки вышел. Получите новую.');
      }
    }, POLL_MS);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [start, load, onNotice]);

  const cancel = async () => {
    setStart(null);
    try {
      setState(await api<State>(URL, { method: 'DELETE' }));
    } catch (err) {
      setError(failText(err, 'Ссылка не отменилась, она перестанет работать сама'));
    }
  };

  const unlink = async () => {
    setBusy(true);
    try {
      setState(await api<State>(URL, { method: 'DELETE' }));
      setError(null);
      setMode('idle');
      onNotice('Telegram отвязан. Админка в боте закрыта.');
    } catch (err) {
      setError(failText(err, 'Отвязать не получилось'));
    } finally {
      setBusy(false);
    }
  };

  if (!state ? !error : !state.enabled && !state.linked) {
    return null;
  }
  return (
    <section className="sec" aria-labelledby="ab-h">
      <div className="sec-head">
        <h2 id="ab-h" className="section-title">
          Админка в боте
        </h2>
        <span className="muted">Сводка, поиск клиентов и платежи в Telegram, в пределах вашего доступа</span>
      </div>
      {state ? (
        <div className="row adm-row">
          <span className="adm-who">
            <span className="adm-email">{state.linked ? who(state.linked) : 'Telegram не привязан'}</span>
            <span className="adm-status">{statusText(state)}</span>
          </span>
          {mode === 'idle' && !start && (state.linked || state.bot) ? (
            <span className="adm-acts">
              {state.linked ? (
                <button type="button" className="b34 bad hov" onClick={() => setMode('unlink')}>
                  Отвязать
                </button>
              ) : (
                <button type="button" className="b34 hov" onClick={() => setMode('ask')}>
                  Привязать
                </button>
              )}
            </span>
          ) : null}
        </div>
      ) : null}
      {mode === 'ask' ? (
        <LinkForm
          onIssued={(next) => {
            setMode('idle');
            setError(null);
            setStart(next);
          }}
          onCancel={() => setMode('idle')}
        />
      ) : null}
      {mode === 'unlink' ? (
        <div className="row adm-ask">
          <span className="cap">Админка в этом Telegram закроется сразу, в том числе по кнопкам в старых сообщениях.</span>
          <span className="adm-acts">
            <button type="button" className="btn-bad" disabled={busy} onClick={() => void unlink()}>
              {busy ? 'Отвязываем…' : 'Отвязать'}
            </button>
            <button type="button" className="btn-line hov" disabled={busy} onClick={() => setMode('idle')}>
              Отменить
            </button>
          </span>
        </div>
      ) : null}
      {start ? <Issued start={start} onCancel={() => void cancel()} /> : null}
      {error ? (
        <div className="row">
          <span className="err" role="alert">
            {error}
          </span>
        </div>
      ) : null}
    </section>
  );
}
