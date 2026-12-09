import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { dayLabel, timeHM } from '../../lib/format';
import {
  checkedText,
  eventTitles,
  groups,
  resultLine,
  retryPlan,
  stateLine,
  type Checked,
  type Created,
  type DeliveryDetails,
  type Endpoint,
  type EventChoice,
  type Journal as JournalData,
  type Overview,
} from './model';
import '../form.css';
import '../pages/admins.css';
import './webhooks.css';

const BASE = '/api/admin/outgoing-webhooks';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function when(iso: string): string {
  return `${dayLabel(iso).toLowerCase()} в ${timeHM(iso)}`;
}

type Draft = { name: string; url: string; events: string[] };

const EMPTY: Draft = { name: '', url: '', events: [] };

function EventPicker({ events, chosen, onChange, busy }: { events: EventChoice[]; chosen: string[]; onChange: (next: string[]) => void; busy: boolean }) {
  const flip = (kind: string) => onChange(chosen.includes(kind) ? chosen.filter((k) => k !== kind) : [...chosen, kind]);
  return (
    <div className="wh-events">
      {groups(events).map((group) => (
        <div key={group.title} className="wh-group" role="group" aria-label={group.title}>
          <span className="wh-group-h">{group.title}</span>
          {group.items.map((event) => (
            <label key={event.kind} className="key-grant" title={event.allowed ? event.about : `Нужно право «${event.permission}»`}>
              <input type="checkbox" checked={chosen.includes(event.kind)} onChange={() => flip(event.kind)} disabled={busy || !event.allowed} />
              <span>{event.title}</span>
            </label>
          ))}
        </div>
      ))}
    </div>
  );
}

function NewKey({ title, secret, onDone }: { title: string; secret: string; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(secret);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return (
    <div className="row adm-issued" role="status">
      <span className="rc">
        <span>{title}</span>
        <span className="adm-pass mono wh-secret">{secret}</span>
        <span className="cap">Сохраните его сейчас: больше ключ не покажем. Им проверяют подпись в заголовке webhook-signature.</span>
      </span>
      <span className="adm-acts">
        <button type="button" className="b34 hov" onClick={() => void copy()}>
          {copied ? 'Скопировано' : 'Скопировать'}
        </button>
        <button type="button" className="b34 hov" onClick={onDone}>
          Готово
        </button>
      </span>
    </div>
  );
}

function Details({ hook, delivery }: { hook: number; delivery: number }) {
  const [data, setData] = useState<DeliveryDetails | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    api<DeliveryDetails>(`${BASE}/${hook}/deliveries/${delivery}`)
      .then((next) => {
        if (alive) {
          setData(next);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(failText(err, 'Подробности не загрузились'));
        }
      });
    return () => {
      alive = false;
    };
  }, [hook, delivery]);

  if (error) {
    return (
      <div className="wh-details">
        <p className="err" role="alert">
          {error}
        </p>
      </div>
    );
  }
  if (!data) {
    return (
      <div className="wh-details">
        <p className="muted">Загружаем…</p>
      </div>
    );
  }
  return (
    <div className="wh-details">
      {data.attempts.length ? (
        <ul className="wh-attempts">
          {data.attempts.map((a) => (
            <li key={a.attempt}>
              <span className="wh-time">
                Попытка {a.attempt}, {when(a.at)}
              </span>
              <span className={a.error ? 'wh-bad' : 'wh-ok'}>{a.error ?? `ответ ${a.http_status ?? ''} за ${a.duration_ms} мс`}</span>
              {a.response ? <span className="wh-sub mono">{a.response}</span> : null}
            </li>
          ))}
        </ul>
      ) : (
        <p className="muted">Попыток отправки ещё не было.</p>
      )}
      {data.hidden ? <p className="muted">{data.hidden}</p> : null}
      {data.body ? <pre className="wh-body">{JSON.stringify(data.body, null, 2)}</pre> : null}
    </div>
  );
}

function Journal({ hook, keep, active }: { hook: number; keep: number; active: boolean }) {
  const [failed, setFailed] = useState(false);
  const [data, setData] = useState<JournalData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [busy, setBusy] = useState<number | 'more' | null>(null);

  const load = useCallback(
    async (before?: number) => {
      const query = new URLSearchParams();
      if (failed) {
        query.set('failed', 'true');
      }
      if (before) {
        query.set('before', String(before));
      }
      const next = await api<JournalData>(`${BASE}/${hook}/deliveries${query.size ? `?${query}` : ''}`);
      setData((prev) => (before && prev ? { items: [...prev.items, ...next.items], more: next.more } : next));
      setError(null);
    },
    [hook, failed],
  );

  useEffect(() => {
    setData(null);
    load().catch((err: unknown) => setError(failText(err, 'Журнал не загрузился')));
  }, [load]);

  const more = async () => {
    const last = data?.items.at(-1);
    if (!last) {
      return;
    }
    setBusy('more');
    try {
      await load(last.id);
    } catch (err) {
      setError(failText(err, 'Журнал не загрузился'));
    } finally {
      setBusy(null);
    }
  };

  const retry = async (id: number) => {
    setBusy(id);
    try {
      await api(`${BASE}/${hook}/deliveries/${id}/retry`, { method: 'POST' });
      await load();
    } catch (err) {
      setError(failText(err, 'Доставка не повторилась'));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="wh-journal">
      <div className="wh-jhead">
        <div className="segs" role="group" aria-label="Какие доставки показать">
          <button type="button" aria-pressed={!failed} onClick={() => setFailed(false)}>
            Все
          </button>
          <button type="button" aria-pressed={failed} onClick={() => setFailed(true)}>
            Ошибки
          </button>
        </div>
        <span className="cap">Журнал хранится {keep} дней</span>
      </div>
      {error ? (
        <p className="err wh-pad" role="alert">
          {error}
        </p>
      ) : null}
      {data && data.items.length === 0 ? <p className="muted wh-pad">{failed ? 'Ошибок доставки нет.' : 'Доставок пока не было.'}</p> : null}
      {data && data.items.length > 0 ? (
        <div className="wh-jrow wh-th" aria-hidden="true">
          <span>Время</span>
          <span>Событие</span>
          <span>Ответ адреса</span>
          <span />
        </div>
      ) : null}
      {data?.items.map((item) => {
        const line = resultLine(item, when);
        const shown = open === item.id;
        return (
          <div key={item.id} className="wh-jitem">
            <div className="wh-jrow">
              <span className="wh-time">{when(item.last_attempt_at ?? item.occurred_at)}</span>
              <span className="wh-cell">
                <span>{item.title}</span>
                <span className="wh-sub mono">evt_{item.event_id}</span>
              </span>
              <span className="wh-cell">
                <span className={line.tone === 'bad' ? 'wh-bad' : line.tone === 'ok' ? 'wh-ok' : ''}>{line.main}</span>
                {line.sub ? <span className="wh-sub">{line.sub}</span> : null}
              </span>
              <span className="wh-acts">
                {line.retry && active ? (
                  <button type="button" className="b34" onClick={() => void retry(item.id)} disabled={busy !== null}>
                    {busy === item.id ? 'Ставим…' : 'Повторить'}
                  </button>
                ) : null}
                <button type="button" className="b34" aria-expanded={shown} onClick={() => setOpen(shown ? null : item.id)}>
                  {shown ? 'Скрыть' : 'Подробнее'}
                </button>
              </span>
            </div>
            {shown ? <Details hook={hook} delivery={item.id} /> : null}
          </div>
        );
      })}
      {data?.more ? (
        <div className="wh-pad">
          <button type="button" className="b34" onClick={() => void more()} disabled={busy !== null}>
            {busy === 'more' ? 'Загружаем…' : 'Показать ещё'}
          </button>
        </div>
      ) : null}
    </div>
  );
}

function Editor({
  hook,
  events,
  onSaved,
  onCancel,
  onKey,
}: {
  hook: Endpoint;
  events: EventChoice[];
  onSaved: () => Promise<void>;
  onCancel: () => void;
  onKey: (secret: string) => void;
}) {
  const [draft, setDraft] = useState<Draft>({ name: hook.name, url: hook.url, events: hook.events });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);

  const run = async (action: () => Promise<void>, fallback: string) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(failText(err, fallback));
    } finally {
      setBusy(false);
    }
  };

  const save = () =>
    run(async () => {
      await api(`${BASE}/${hook.id}`, { method: 'PUT', body: draft });
      await onSaved();
    }, 'Адрес не сохранился');

  const switchOff = () =>
    run(async () => {
      await api(`${BASE}/${hook.id}/${hook.active ? 'disable' : 'enable'}`, { method: 'POST' });
      await onSaved();
    }, 'Адрес не переключился');

  const rotate = () =>
    run(async () => {
      const issued = await api<{ secret: string }>(`${BASE}/${hook.id}/secret`, { method: 'POST' });
      onKey(issued.secret);
      await onSaved();
    }, 'Новый ключ не выпущен');

  const remove = () =>
    run(async () => {
      await api(`${BASE}/${hook.id}`, { method: 'DELETE' });
      await onSaved();
    }, 'Адрес не удалился');

  return (
    <div className="wh-edit">
      <span className="wh-fields">
        <input className="field" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} aria-label="Название" maxLength={80} disabled={busy} />
        <input className="field mono" value={draft.url} onChange={(e) => setDraft({ ...draft, url: e.target.value })} aria-label="Адрес" disabled={busy} />
      </span>
      <EventPicker events={events} chosen={draft.events} onChange={(next) => setDraft({ ...draft, events: next })} busy={busy} />
      <span className="wh-key">
        <span className="wh-label">Ключ подписи</span>
        <code>{hook.key_hint ?? 'не прочитан — выпустите новый'}</code>
        <button type="button" className="b34" onClick={() => void rotate()} disabled={busy}>
          Выпустить новый
        </button>
      </span>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {asking ? (
        <div className="row adm-ask wh-ask">
          <span className="cap">Удалить адрес «{hook.name}»? Журнал его доставок удалится вместе с ним.</span>
          <span className="adm-acts">
            <button type="button" className="b34 bad" onClick={() => void remove()} disabled={busy}>
              Удалить
            </button>
            <button type="button" className="b34" onClick={() => setAsking(false)} disabled={busy}>
              Отмена
            </button>
          </span>
        </div>
      ) : (
        <span className="wh-foot">
          <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
            {busy ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <button type="button" className="b34" onClick={onCancel} disabled={busy}>
            Отмена
          </button>
          <span className="wh-spacer" />
          <button type="button" className="b34" onClick={() => void switchOff()} disabled={busy}>
            {hook.active ? 'Выключить' : 'Включить'}
          </button>
          <button type="button" className="b34 bad" onClick={() => setAsking(true)} disabled={busy}>
            Удалить
          </button>
        </span>
      )}
    </div>
  );
}

function Hook({ hook, data, reload, onKey }: { hook: Endpoint; data: Overview; reload: () => Promise<void>; onKey: (title: string, secret: string) => void }) {
  const [journal, setJournal] = useState(false);
  const [editing, setEditing] = useState(false);
  const [checked, setChecked] = useState<Checked | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const state = stateLine(hook, when);

  const check = async () => {
    setBusy(true);
    setError(null);
    setChecked(null);
    try {
      setChecked(await api<Checked>(`${BASE}/${hook.id}/test`, { method: 'POST' }));
    } catch (err) {
      setError(failText(err, 'Проверка не отправилась'));
    } finally {
      setBusy(false);
    }
  };

  const enable = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`${BASE}/${hook.id}/enable`, { method: 'POST' });
      await reload();
    } catch (err) {
      setError(failText(err, 'Адрес не включился'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="adm-item">
      <div className="row adm-row">
        <span className="adm-who">
          <span className="adm-email">{hook.name}</span>
          <span className="wh-url mono">{hook.url}</span>
          <span className="adm-status">{eventTitles(hook.events, data.events)}</span>
          <span className={state.tone === 'bad' ? 'adm-status bad' : 'adm-status'}>{state.text}</span>
          {checked ? (
            <span className={checked.ok ? 'adm-status wh-ok' : 'adm-status bad'} role="status">
              {checkedText(checked)}
            </span>
          ) : null}
          {error ? (
            <span className="adm-status bad" role="alert">
              {error}
            </span>
          ) : null}
        </span>
        <span className="adm-acts">
          {hook.active ? (
            <button type="button" className="b34" onClick={() => void check()} disabled={busy}>
              {busy ? 'Проверяем…' : 'Проверить'}
            </button>
          ) : (
            <button type="button" className="b34" onClick={() => void enable()} disabled={busy}>
              Включить снова
            </button>
          )}
          <button type="button" className={journal ? 'b34 on-surface' : 'b34'} aria-expanded={journal} onClick={() => setJournal(!journal)}>
            Журнал
          </button>
          <button type="button" className={editing ? 'b34 on-surface' : 'b34'} aria-expanded={editing} onClick={() => setEditing(!editing)}>
            Изменить
          </button>
        </span>
      </div>
      {editing ? (
        <Editor
          hook={hook}
          events={data.events}
          onSaved={async () => {
            await reload();
            setEditing(false);
          }}
          onCancel={() => setEditing(false)}
          onKey={(secret) => onKey(`Новый ключ подписи для «${hook.name}»`, secret)}
        />
      ) : null}
      {journal ? <Journal hook={hook.id} keep={data.rules.keep_days} active={hook.active} /> : null}
    </div>
  );
}

function NewHook({ data, onCreated }: { data: Overview; onCreated: (created: Created) => Promise<void> }) {
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const full = data.endpoints.length >= data.rules.endpoints_max;

  const add = async () => {
    setBusy(true);
    setError(null);
    try {
      const created = await api<Created>(BASE, { method: 'POST', body: draft });
      setDraft(EMPTY);
      await onCreated(created);
    } catch (err) {
      setError(failText(err, 'Адрес не добавился'));
    } finally {
      setBusy(false);
    }
  };

  if (full) {
    return (
      <div className="row">
        <span className="cap">Адресов уже {data.rules.endpoints_max} — это предел. Чтобы добавить новый, удалите ненужный.</span>
      </div>
    );
  }
  return (
    <div className="row">
      <span className="rc">
        <span className="wh-label">Новый адрес</span>
        <span className="wh-fields">
          <input className="field" placeholder="Название, например «CRM»" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} aria-label="Название" maxLength={80} disabled={busy} />
          <input className="field mono" placeholder="https://" value={draft.url} onChange={(e) => setDraft({ ...draft, url: e.target.value })} aria-label="Адрес" inputMode="url" disabled={busy} />
        </span>
        <EventPicker events={data.events} chosen={draft.events} onChange={(next) => setDraft({ ...draft, events: next })} busy={busy} />
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
        <span className="wh-foot">
          <button type="button" className="btn-main btn" onClick={() => void add()} disabled={busy}>
            {busy ? 'Добавляем…' : 'Добавить адрес'}
          </button>
          <span className="cap">Ключ подписи покажем один раз, сразу после добавления. Адреса внутренних сетей не принимаются.</span>
        </span>
      </span>
    </div>
  );
}

export function Webhooks() {
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [denied, setDenied] = useState(false);
  const [key, setKey] = useState<{ title: string; secret: string } | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<Overview>(BASE));
      setError(null);
    } catch (err) {
      if (err instanceof ApiError && err.status === 403) {
        setDenied(true);
        return;
      }
      setError(failText(err, 'Адреса не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  if (denied) {
    return (
      <section className="card card-pad">
        <p className="muted">Адреса вебхуков видны администраторам с правом «Настройки».</p>
      </section>
    );
  }
  if (!data) {
    return error ? (
      <p className="err" role="alert">
        {error}
      </p>
    ) : null;
  }
  return (
    <section className="sec" aria-labelledby="wh-h">
      <div className="sec-head">
        <h2 id="wh-h" className="section-title">
          Адреса
        </h2>
        <span className="muted">
          Каждое событие уходит отдельным запросом POST в JSON, с подписью в заголовках webhook-id, webhook-timestamp и webhook-signature. Доставленным
          считается ответ 2xx, иначе панель повторит запрос: всего до {data.rules.attempts} попыток, через {retryPlan(data.rules)}. Адрес, который не
          принимает события сутки и дал {data.rules.auto_off_streak} ошибок подряд, выключается сам.
        </span>
      </div>
      {key ? <NewKey title={key.title} secret={key.secret} onDone={() => setKey(null)} /> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {data.endpoints.map((hook) => (
        <Hook key={hook.id} hook={hook} data={data} reload={load} onKey={(title, secret) => setKey({ title, secret })} />
      ))}
      <NewHook
        data={data}
        onCreated={async (created) => {
          setKey({ title: `Ключ подписи для «${created.endpoint.name}»`, secret: created.secret });
          await load();
        }}
      />
    </section>
  );
}
