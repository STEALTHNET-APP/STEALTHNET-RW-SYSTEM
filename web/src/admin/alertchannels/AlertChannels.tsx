import { useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { dayLabel, timeHM } from '../../lib/format';
import { Switch } from '../ui';
import { Reports } from './Reports';
import {
  blank,
  checkedText,
  draftProblem,
  foundText,
  fromChannel,
  groupId,
  groups,
  HOURS,
  hour,
  howTo,
  kindsLine,
  needsGroup,
  QUIET_DEFAULT,
  quietLine,
  quietNote,
  REPORTS_KIND,
  requestBody,
  stateLine,
  switchType,
  targetLine,
  topicsLine,
  TYPE_TITLES,
  TYPES,
  urlPlaceholder,
  type Channel,
  type Checked,
  type Draft,
  type GroupLink,
  type GroupSearch,
  type KindChoice,
  type Overview,
  type Quiet,
} from './model';
import '../form.css';
import '../pages/admins.css';
import '../webhooks/webhooks.css';
import './alertchannels.css';

const BASE = '/api/admin/alert-channels';
const LOOK_EVERY = 3000;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function when(iso: string): string {
  return `${dayLabel(iso).toLowerCase()} в ${timeHM(iso)}`;
}

function KindPicker({ kinds, chosen, onChange, busy }: { kinds: KindChoice[]; chosen: string[]; onChange: (next: string[]) => void; busy: boolean }) {
  const flip = (kind: string) => onChange(chosen.includes(kind) ? chosen.filter((k) => k !== kind) : [...chosen, kind]);
  return (
    <div className="wh-events">
      {groups(kinds).map((group) => (
        <div key={group.title} className="wh-group" role="group" aria-label={group.title}>
          <span className="wh-group-h">{group.title}</span>
          {group.items.map((kind) => (
            <label key={kind.kind} className="key-grant">
              <input type="checkbox" checked={chosen.includes(kind.kind)} onChange={() => flip(kind.kind)} disabled={busy} />
              <span>
                {kind.title}
                {kind.critical ? <span className="ac-night">и в тихие часы</span> : null}
                {kind.kind === REPORTS_KIND ? <span className="ac-night">в выбранные дни и время</span> : null}
              </span>
            </label>
          ))}
        </div>
      ))}
    </div>
  );
}

function QuietPicker({ quiet, offset, onChange, busy }: { quiet: Quiet | null; offset: string; onChange: (next: Quiet | null) => void; busy: boolean }) {
  const shown = quiet ?? QUIET_DEFAULT;
  return (
    <span className="ac-quiet">
      <span className="ac-quiet-line">
        <Switch on={quiet !== null} onToggle={() => onChange(quiet ? null : QUIET_DEFAULT)} label="Тихие часы" disabled={busy} />
        <span className="wh-label">Тихие часы</span>
        {quiet ? (
          <>
            <span className="muted">с</span>
            <select className="field ac-hour" value={shown.from} onChange={(e) => onChange({ ...shown, from: Number(e.target.value) })} aria-label="Начало тихих часов" disabled={busy}>
              {HOURS.map((h) => (
                <option key={h} value={h}>
                  {hour(h)}
                </option>
              ))}
            </select>
            <span className="muted">до</span>
            <select className="field ac-hour" value={shown.to} onChange={(e) => onChange({ ...shown, to: Number(e.target.value) })} aria-label="Конец тихих часов" disabled={busy}>
              {HOURS.map((h) => (
                <option key={h} value={h}>
                  {hour(h)}
                </option>
              ))}
            </select>
          </>
        ) : (
          <span className="muted">выключены: уведомления приходят круглые сутки</span>
        )}
      </span>
      {quiet ? <span className="cap">{quietNote(quiet, offset)}</span> : null}
    </span>
  );
}

function Target({ draft, data, onChange, busy, current }: { draft: Draft; data: Overview; onChange: (next: Draft) => void; busy: boolean; current?: string | null }) {
  if (draft.type === 'telegram') {
    return (
      <input
        className="field mono"
        placeholder={current === undefined ? 'Токен бота из @BotFather' : 'Новый токен — пусто, если не меняется'}
        value={draft.token}
        onChange={(e) => onChange({ ...draft, token: e.target.value })}
        aria-label="Токен бота"
        autoComplete="off"
        spellCheck={false}
        data-lpignore="true"
        disabled={busy}
      />
    );
  }
  if (draft.type === 'discord' || draft.type === 'slack') {
    return (
      <input
        className="field mono"
        placeholder={current ? 'Новый адрес — пусто, если не меняется' : urlPlaceholder(draft.type)}
        value={draft.url}
        onChange={(e) => onChange({ ...draft, url: e.target.value })}
        aria-label={`Адрес вебхука ${TYPE_TITLES[draft.type]}`}
        inputMode="url"
        autoComplete="off"
        data-lpignore="true"
        disabled={busy}
      />
    );
  }
  if (draft.type === 'email') {
    return (
      <input
        className="field"
        type="email"
        placeholder="ops@example.com"
        value={draft.email}
        onChange={(e) => onChange({ ...draft, email: e.target.value })}
        aria-label="Адрес почты"
        inputMode="email"
        autoComplete="off"
        data-lpignore="true"
        disabled={busy}
      />
    );
  }
  return (
    <select
      className="field"
      value={draft.endpoint ?? ''}
      onChange={(e) => onChange({ ...draft, endpoint: e.target.value ? Number(e.target.value) : null })}
      aria-label="Адрес из модуля «Вебхуки»"
      disabled={busy || data.webhooks.endpoints.length === 0}
    >
      <option value="">{data.webhooks.endpoints.length ? 'Выберите адрес' : 'Адресов в модуле «Вебхуки» нет'}</option>
      {data.webhooks.endpoints.map((e) => (
        <option key={e.id} value={e.id}>
          {e.name} · {e.host}
          {e.active ? '' : ' — выключен'}
        </option>
      ))}
    </select>
  );
}

function TopicsSwitch({ draft, onChange, busy }: { draft: Draft; onChange: (next: Draft) => void; busy: boolean }) {
  return (
    <span className="ac-quiet-line ac-topics">
      <Switch on={draft.byTopic} onToggle={() => onChange({ ...draft, byTopic: !draft.byTopic })} label="Раскладывать по темам" disabled={busy} />
      <span className="wh-label">Раскладывать по темам</span>
      <span className="muted">{draft.byTopic ? 'если в группе включены темы, бот создаст их сам' : 'выключено: всё приходит в общий чат'}</span>
    </span>
  );
}

function ConnectGroup({ channel, onLinked }: { channel: Channel; onLinked: (text: string, bad: boolean) => Promise<void> }) {
  const [link, setLink] = useState<GroupLink | null>(null);
  const [chat, setChat] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const round = useRef(0);

  useEffect(
    () => () => {
      round.current += 1;
    },
    [],
  );

  const look = async (mine: number, until: number) => {
    while (mine === round.current && Date.now() < until) {
      await new Promise((resolve) => window.setTimeout(resolve, LOOK_EVERY));
      if (mine !== round.current) {
        return;
      }
      if (document.hidden) {
        continue;
      }
      try {
        const seen = await api<GroupSearch>(`${BASE}/${channel.id}/find-group`, { method: 'POST' });
        if (mine !== round.current) {
          return;
        }
        if (seen.found) {
          await onLinked(foundText(seen), seen.problem !== null);
          return;
        }
        setError(seen.problem);
      } catch (err) {
        if (mine !== round.current) {
          return;
        }
        setError(failText(err, 'Панель не ответила, пробуем ещё раз'));
        if (err instanceof ApiError && err.status === 422) {
          setLink(null);
          return;
        }
      }
    }
    if (mine === round.current) {
      setLink(null);
      setError('Ссылка устарела: нажмите «Подключить группу» ещё раз');
    }
  };

  const connect = async () => {
    setBusy(true);
    setError(null);
    try {
      const next = await api<GroupLink>(`${BASE}/${channel.id}/group-link`, { method: 'POST' });
      const mine = (round.current += 1);
      setLink(next);
      window.open(next.link, '_blank', 'noopener');
      void look(mine, new Date(next.expires_at).getTime());
    } catch (err) {
      setError(failText(err, 'Ссылка для подключения не получена'));
    } finally {
      setBusy(false);
    }
  };

  const byId = async () => {
    const id = groupId(chat);
    if (id === null) {
      setError('ID группы — число с минусом, например -1001234567890');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await api(`${BASE}/${channel.id}`, { method: 'PUT', body: { ...requestBody(fromChannel(channel)), chat_id: id } });
      round.current += 1;
      const checked = await api<Checked>(`${BASE}/${channel.id}/test`, { method: 'POST' });
      await onLinked(checked.ok ? 'Группа подключена, пробное сообщение отправлено' : `Группа подключена, но пробное сообщение не дошло: ${checked.error ?? 'ошибка'}`, !checked.ok);
    } catch (err) {
      setError(failText(err, 'Группа не подключилась'));
    } finally {
      setBusy(false);
    }
  };

  const bot = channel.telegram?.bot;
  return (
    <div className="wh-edit">
      <ol className="alerts-steps">
        <li>Создайте группу в Telegram. Чтобы раскладывать уведомления по темам, включите в её настройках «Темы».</li>
        <li>Нажмите «Подключить группу» и выберите эту группу — Telegram добавит в неё бота{bot ? ` @${bot}` : ''}.</li>
        <li>Telegram предложит сделать бота администратором с правом «Управление темами» — оставьте его включённым, иначе бот не создаст темы.</li>
      </ol>
      <span>
        <button type="button" className="btn-main btn" onClick={() => void connect()} disabled={busy}>
          {link ? 'Получить новую ссылку' : 'Подключить группу'}
        </button>
      </span>
      {link ? (
        <span className="cap" role="status">
          Ждём, пока бота добавят в группу. Если Telegram не открылся,{' '}
          <a className="link" href={link.link} target="_blank" rel="noreferrer">
            откройте ссылку
          </a>
          . Она действует 30 минут.
        </span>
      ) : null}
      <span className="ac-byid">
        <span className="cap">Бот уже в группе? Впишите её ID:</span>
        <input
          className="field mono ac-chat"
          placeholder="-1001234567890"
          value={chat}
          onChange={(e) => setChat(e.target.value)}
          aria-label="ID группы"
          autoComplete="off"
          data-lpignore="true"
          disabled={busy}
        />
        <button type="button" className="b34" onClick={() => void byId()} disabled={busy || !chat.trim()}>
          Подключить по ID
        </button>
      </span>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function Hint({ draft, data }: { draft: Draft; data: Overview }) {
  if (draft.type === 'telegram') {
    return (
      <span className="cap">
        Создайте в @BotFather отдельного бота: клиентам он не отвечает, только пишет в группу менеджеров. Токен хранится зашифрованным и дальше нигде не показывается. Группу панель предложит подключить сразу после добавления.
      </span>
    );
  }
  if (draft.type === 'discord' || draft.type === 'slack') {
    return <span className="cap">{howTo(draft.type)}</span>;
  }
  if (draft.type === 'email') {
    return data.mail.ready ? (
      <span className="cap">Письма уходят с адреса модуля «Почта». Уведомления, собравшиеся за пару секунд, приходят одним письмом.</span>
    ) : (
      <span className="warn-line">
        Письма не уйдут: {data.mail.problem}. Настройте <Link to="/admin/modules/mail">модуль «Почта»</Link>.
      </span>
    );
  }
  return data.webhooks.enabled ? (
    <span className="cap">Уведомление уйдёт событием alert с той же подписью и повторами, что и события модуля «Вебхуки».</span>
  ) : (
    <span className="warn-line">
      Сначала включите <Link to="/admin/modules/webhooks">модуль «Вебхуки»</Link> и добавьте в нём адрес — здесь останется его выбрать.
    </span>
  );
}

function Editor({ channel, data, onSaved, onCancel }: { channel: Channel; data: Overview; onSaved: () => Promise<void>; onCancel: () => void }) {
  const [draft, setDraft] = useState<Draft>(fromChannel(channel));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const problem = draftProblem(draft);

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
      await api(`${BASE}/${channel.id}`, { method: 'PUT', body: requestBody(draft) });
      await onSaved();
    }, 'Канал не сохранился');

  const flip = () =>
    run(async () => {
      await api(`${BASE}/${channel.id}/${channel.active ? 'disable' : 'enable'}`, { method: 'POST' });
      await onSaved();
    }, 'Канал не переключился');

  const remove = () =>
    run(async () => {
      await api(`${BASE}/${channel.id}`, { method: 'DELETE' });
      await onSaved();
    }, 'Канал не удалился');

  return (
    <div className="wh-edit">
      <span className="wh-fields ac-fields">
        <input className="field" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} aria-label="Название" maxLength={80} disabled={busy} />
        <Target draft={draft} data={data} onChange={setDraft} busy={busy} current={channel.target} />
      </span>
      {draft.type === 'telegram' ? (
        <>
          <span className="ac-byid">
            <span className="wh-label">ID группы</span>
            <input
              className="field mono ac-chat"
              placeholder="-1001234567890"
              value={draft.chat}
              onChange={(e) => setDraft({ ...draft, chat: e.target.value })}
              aria-label="ID группы"
              autoComplete="off"
              data-lpignore="true"
              disabled={busy}
            />
            <span className="muted">чтобы сменить группу, впишите другой: бот должен быть в ней</span>
          </span>
          <TopicsSwitch draft={draft} onChange={setDraft} busy={busy} />
        </>
      ) : null}
      <KindPicker kinds={data.kinds} chosen={draft.kinds} onChange={(next) => setDraft({ ...draft, kinds: next })} busy={busy} />
      <QuietPicker quiet={draft.quiet} offset={data.utc_offset} onChange={(next) => setDraft({ ...draft, quiet: next })} busy={busy} />
      {error ?? problem ? (
        <p className="err" role="alert">
          {error ?? problem}
        </p>
      ) : null}
      {asking ? (
        <div className="row adm-ask wh-ask">
          <span className="cap">Удалить канал «{channel.name}»? Уведомления, которые ещё ждут отправки, не уйдут.</span>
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
          <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || problem !== null}>
            {busy ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <button type="button" className="b34" onClick={onCancel} disabled={busy}>
            Отмена
          </button>
          <span className="wh-spacer" />
          <button type="button" className="b34" onClick={() => void flip()} disabled={busy}>
            {channel.active ? 'Выключить' : 'Включить'}
          </button>
          <button type="button" className="b34 bad" onClick={() => setAsking(true)} disabled={busy}>
            Удалить
          </button>
        </span>
      )}
    </div>
  );
}

function Row({ channel, data, reload }: { channel: Channel; data: Overview; reload: () => Promise<void> }) {
  const [editing, setEditing] = useState(false);
  const [checked, setChecked] = useState<Checked | null>(null);
  const [linked, setLinked] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const state = stateLine(channel, when);
  const group = channel.telegram;
  const waiting = needsGroup(channel);
  const target = targetLine(channel);

  const act = async (action: () => Promise<void>, fallback: string) => {
    setBusy(true);
    setError(null);
    setChecked(null);
    setLinked(null);
    try {
      await action();
    } catch (err) {
      setError(failText(err, fallback));
    } finally {
      setBusy(false);
    }
  };

  const check = () =>
    act(async () => {
      setChecked(await api<Checked>(`${BASE}/${channel.id}/test`, { method: 'POST' }));
      await reload();
    }, 'Проверка не отправилась');

  const enable = () =>
    act(async () => {
      await api(`${BASE}/${channel.id}/enable`, { method: 'POST' });
      await reload();
    }, 'Канал не включился');

  return (
    <div className="adm-item">
      <div className="row adm-row">
        <span className="adm-who">
          <span className="adm-email">
            {channel.name} <span className="ac-type">· {TYPE_TITLES[channel.type]}</span>
          </span>
          {target ? <span className={group ? 'wh-url' : 'wh-url mono'}>{target}</span> : null}
          <span className="adm-status">{kindsLine(channel.kinds, data.kinds)}</span>
          <span className="adm-status">{quietLine(channel.quiet)}</span>
          {group && !waiting ? <span className={group.topics_problem ? 'adm-status warn' : 'adm-status'}>{topicsLine(group)}</span> : null}
          {group?.topics_problem ? (
            <span className="adm-under">
              <a className="b34 hov" href={`https://t.me/${group.bot}?startgroup&admin=manage_topics`} target="_blank" rel="noreferrer">
                Дать право в Telegram
              </a>
            </span>
          ) : null}
          <span className={state.tone === 'bad' ? 'adm-status bad' : state.tone === 'warn' ? 'adm-status warn' : 'adm-status'}>{state.text}</span>
          {linked ? (
            <span className={linked.bad ? 'adm-status bad' : 'adm-status wh-ok'} role="status">
              {linked.text}
            </span>
          ) : null}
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
          {channel.active && waiting ? null : channel.active ? (
            <button type="button" className="b34" onClick={() => void check()} disabled={busy}>
              {busy ? 'Проверяем…' : 'Проверить'}
            </button>
          ) : (
            <button type="button" className="b34" onClick={() => void enable()} disabled={busy}>
              Включить снова
            </button>
          )}
          <button type="button" className={editing ? 'b34 on-surface' : 'b34'} aria-expanded={editing} onClick={() => setEditing(!editing)}>
            Изменить
          </button>
        </span>
      </div>
      {waiting && channel.active && !editing ? (
        <ConnectGroup
          channel={channel}
          onLinked={async (text, bad) => {
            setLinked({ text, bad });
            await reload();
          }}
        />
      ) : null}
      {editing ? (
        <Editor
          channel={channel}
          data={data}
          onSaved={async () => {
            await reload();
            setEditing(false);
          }}
          onCancel={() => setEditing(false)}
        />
      ) : null}
    </div>
  );
}

function NewChannel({ data, onCreated }: { data: Overview; onCreated: () => Promise<void> }) {
  const [draft, setDraft] = useState<Draft>(() => blank(data.kinds));
  const problem = draftProblem(draft);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const full = data.channels.length >= data.rules.channels_max;

  const add = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(BASE, { method: 'POST', body: requestBody(draft) });
      setDraft(blank(data.kinds, draft.type));
      await onCreated();
    } catch (err) {
      setError(failText(err, 'Канал не добавился'));
    } finally {
      setBusy(false);
    }
  };

  if (full) {
    return (
      <div className="row">
        <span className="cap">Каналов уже {data.rules.channels_max} — это предел. Чтобы добавить новый, удалите ненужный.</span>
      </div>
    );
  }
  return (
    <div className="row">
      <span className="rc">
        <span className="wh-label">Новый канал</span>
        <div className="segs" role="group" aria-label="Куда присылать">
          {TYPES.map((type) => (
            <button key={type} type="button" aria-pressed={draft.type === type} onClick={() => setDraft(switchType(draft, type, data.kinds))} disabled={busy}>
              {TYPE_TITLES[type]}
            </button>
          ))}
        </div>
        <span className="wh-fields ac-fields">
          <input
            className="field"
            placeholder={draft.type === 'telegram' ? 'Название, например «Менеджеры»' : 'Название, например «Дежурные»'}
            value={draft.name}
            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
            aria-label="Название"
            maxLength={80}
            disabled={busy}
          />
          <Target draft={draft} data={data} onChange={setDraft} busy={busy} />
        </span>
        <Hint draft={draft} data={data} />
        {draft.type === 'telegram' ? <TopicsSwitch draft={draft} onChange={setDraft} busy={busy} /> : null}
        <KindPicker kinds={data.kinds} chosen={draft.kinds} onChange={(next) => setDraft({ ...draft, kinds: next })} busy={busy} />
        <QuietPicker quiet={draft.quiet} offset={data.utc_offset} onChange={(next) => setDraft({ ...draft, quiet: next })} busy={busy} />
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
        <span className="wh-foot">
          <button type="button" className="btn-main btn" onClick={() => void add()} disabled={busy || problem !== null}>
            {busy ? 'Добавляем…' : 'Добавить канал'}
          </button>
          <span className="cap">
            {draft.type === 'telegram' ? 'После добавления останется подключить группу.' : 'После добавления нажмите «Проверить» — в канал придёт пробное сообщение.'}
          </span>
        </span>
      </span>
    </div>
  );
}

export function AlertChannels() {
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [denied, setDenied] = useState(false);

  const load = useCallback(async () => {
    try {
      setData(await api<Overview>(BASE));
      setError(null);
    } catch (err) {
      if (err instanceof ApiError && err.status === 403) {
        setDenied(true);
        return;
      }
      setError(failText(err, 'Каналы не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  if (denied) {
    return (
      <section className="card card-pad">
        <p className="muted">Каналы уведомлений видны администраторам с правом «Настройки».</p>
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
    <>
      <Reports data={data} reload={load} />
      <section className="sec" aria-labelledby="ac-h">
        <div className="sec-head">
          <h2 id="ac-h" className="section-title">
            Каналы
          </h2>
          <span className="muted">
            Сюда приходят те же уведомления, что основной бот пишет в группу администраторов, но у каждого канала свой набор и свои тихие часы.{' '}
            {data.group.linked ? (
              <>
                Группа администраторов{data.group.title ? ` «${data.group.title}»` : ''} настраивается как раньше, в разделе{' '}
                <Link to="/admin/settings/alerts">«Уведомления в Telegram»</Link>.
              </>
            ) : (
              'Группа администраторов не подключена — каналы работают и без неё.'
            )}{' '}
            Недоставленное панель повторяет до {data.rules.attempts} раз, а то, что не ушло за {data.rules.stale_hours} часа, больше не отправляет.
          </span>
        </div>
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
        {data.channels.map((channel) => (
          <Row key={channel.id} channel={channel} data={data} reload={load} />
        ))}
        <NewChannel data={data} onCreated={load} />
      </section>
    </>
  );
}
