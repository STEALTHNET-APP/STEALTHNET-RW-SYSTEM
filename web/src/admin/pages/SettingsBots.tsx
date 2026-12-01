import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { groupDigits, NBSP, plural } from '../../lib/format';
import '../form.css';
import { Switch } from '../ui';
import './admins.css';
import './bots.css';
import { BotTabs } from './BotTabs';
import { describeExtra, type BotStatus } from './botStatus';
import { SettingsLayout } from './SettingsLayout';

export type ExtraBot = {
  bot_id: number;
  name: string;
  username: string | null;
  enabled: boolean;
  status: BotStatus;
  clients: number;
  created_at: string;
};

type ExtraBots = { bots: ExtraBot[]; primary: { username: string | null } | null };

type Busy = number | 'new' | null;

const PATH = '/api/admin/multi-bots';
const FAST_MS = 2000;
const SLOW_MS = 15000;
const TOKEN_RE = /^\d+:[A-Za-z0-9_-]{20,}$/;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function clientsText(count: number): string {
  return count === 0 ? 'клиентов пока нет' : `${groupDigits(count)}${NBSP}${plural(count, 'клиент', 'клиента', 'клиентов')}`;
}

function useExtraBots() {
  const [data, setData] = useState<ExtraBots | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<Busy>(null);
  const [rowError, setRowError] = useState<{ id: Busy; text: string } | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await api<ExtraBots>(PATH));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Список ботов не загрузился'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const starting = data?.bots.some((bot) => bot.enabled && bot.status.state === 'starting') ?? false;
  useEffect(() => {
    if (!data) {
      return;
    }
    const timer = window.setTimeout(() => void load(), starting ? FAST_MS : SLOW_MS);
    return () => window.clearTimeout(timer);
  }, [data, starting, load]);

  const add = async (name: string, token: string): Promise<boolean> => {
    setBusy('new');
    setRowError(null);
    try {
      await api<ExtraBot>(PATH, { method: 'POST', body: { name, token } });
      await load();
      return true;
    } catch (err) {
      setRowError({ id: 'new', text: failText(err, 'Бота добавить не получилось') });
      return false;
    } finally {
      setBusy(null);
    }
  };

  const toggle = async (bot: ExtraBot) => {
    setBusy(bot.bot_id);
    setRowError(null);
    try {
      await api<ExtraBot>(`${PATH}/${bot.bot_id}`, { method: 'PATCH', body: { enabled: !bot.enabled } });
      await load();
    } catch (err) {
      setRowError({ id: bot.bot_id, text: failText(err, bot.enabled ? 'Выключить не получилось' : 'Включить не получилось') });
    } finally {
      setBusy(null);
    }
  };

  const takeOver = async (bot: ExtraBot): Promise<boolean> => {
    setBusy(bot.bot_id);
    setRowError(null);
    try {
      await api<ExtraBot>(`${PATH}/${bot.bot_id}/take-over`, { method: 'POST' });
      await load();
      return true;
    } catch (err) {
      setRowError({ id: bot.bot_id, text: failText(err, 'Забрать бота не получилось') });
      return false;
    } finally {
      setBusy(null);
    }
  };

  const remove = async (bot: ExtraBot): Promise<boolean> => {
    setBusy(bot.bot_id);
    setRowError(null);
    try {
      await api(`${PATH}/${bot.bot_id}`, { method: 'DELETE' });
      await load();
      return true;
    } catch (err) {
      setRowError({ id: bot.bot_id, text: failText(err, 'Удалить не получилось') });
      return false;
    } finally {
      setBusy(null);
    }
  };

  return { data, error, busy, rowError, add, toggle, takeOver, remove };
}

function AddForm({ busy, failed, onAdd }: { busy: Busy; failed: string | null; onAdd: (name: string, token: string) => Promise<boolean> }) {
  const [name, setName] = useState('');
  const [token, setToken] = useState('');
  const clean = token.trim();
  const tokenBad = clean !== '' && !TOKEN_RE.test(clean);
  const submit = async () => {
    if (!name.trim() || !clean || tokenBad) {
      return;
    }
    if (await onAdd(name.trim(), clean)) {
      setName('');
      setToken('');
    }
  };
  return (
    <form
      className="row adm-new"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <span className="rc">
        <span className="adm-new-fields">
          <input
            className="field xb-name"
            placeholder="Название, например «Резерв»"
            aria-label="Название бота"
            value={name}
            maxLength={60}
            onChange={(e) => setName(e.target.value)}
            disabled={busy !== null}
          />
          <input
            className="field mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder="Токен 123456789:AA…"
            aria-label="Токен бота"
            aria-invalid={tokenBad}
            value={token}
            onChange={(e) => setToken(e.target.value)}
            disabled={busy !== null}
          />
          <button type="submit" className="btn-main btn" disabled={busy !== null || !name.trim() || !clean || tokenBad}>
            {busy === 'new' ? 'Добавляем…' : 'Добавить бота'}
          </button>
        </span>
        <span className={tokenBad ? 'err' : 'cap'}>
          {tokenBad
            ? 'Токен выглядит как 123456789:AAH… — скопируйте его из @BotFather целиком'
            : 'Токен выдаёт @BotFather. После сохранения он нигде не показывается: чтобы заменить токен, удалите бота и добавьте его заново'}
        </span>
        {failed ? (
          <span className="err" role="alert">
            {failed}
          </span>
        ) : null}
      </span>
    </form>
  );
}

function DeleteAsk({ bot, busy, onYes, onNo }: { bot: ExtraBot; busy: Busy; onYes: () => void; onNo: () => void }) {
  return (
    <div className="row adm-ask">
      <span className="cap">
        Удалить бота «{bot.name}»? Клиенты, их баланс и подписки останутся в панели, но этот бот перестанет им отвечать. Токен сотрётся, вернуть бота можно, только добавив его заново.
      </span>
      <span className="adm-acts">
        <button type="button" className="btn-bad" disabled={busy !== null} onClick={onYes}>
          {busy === bot.bot_id ? 'Удаляем…' : 'Удалить'}
        </button>
        <button type="button" className="btn-line hov" disabled={busy !== null} onClick={onNo}>
          Отменить
        </button>
      </span>
    </div>
  );
}

function TakeOverAsk({ bot, detail, busy, onYes, onNo }: { bot: ExtraBot; detail: string | null; busy: Busy; onYes: () => void; onNo: () => void }) {
  return (
    <div className="row adm-ask">
      <span className="cap">
        Забрать бота «{bot.name}»{detail ? ` с ${detail}` : ''}? Старый бот перестанет получать сообщения, а этот начнёт отвечать клиентам.
      </span>
      <span className="adm-acts">
        <button type="button" className="btn-main btn" disabled={busy !== null} onClick={onYes}>
          {busy === bot.bot_id ? 'Забираем…' : 'Забрать бота'}
        </button>
        <button type="button" className="btn-line hov" disabled={busy !== null} onClick={onNo}>
          Отменить
        </button>
      </span>
    </div>
  );
}

export function SettingsBots() {
  const { data, error, busy, rowError, add, toggle, takeOver, remove } = useExtraBots();
  const [asking, setAsking] = useState<{ id: number; kind: 'delete' | 'take' } | null>(null);

  return (
    <SettingsLayout>
      <BotTabs />
      <section className="sec" aria-labelledby="xb-h">
        <div className="sec-head">
          <h2 id="xb-h" className="section-title">
            Дополнительные боты
          </h2>
          <span className="muted">Клиенты, баланс, подписки и оплаты у всех ботов общие. Дополнительный бот получает сообщения опросом, диалоги у него свои</span>
        </div>
        {error ? (
          <div className="row">
            <span className="err" role="alert">
              {error}
            </span>
          </div>
        ) : null}
        {data ? (
          <div className="row adm-row xb-primary">
            <span className="adm-who">
              <span className="adm-email">Основной бот{data.primary?.username ? ` @${data.primary.username}` : ''}</span>
              <span className="adm-status">
                Токен, вебхук и защита от флуда — в разделе <Link to="/admin/settings/bot">«Подключение»</Link>
              </span>
            </span>
          </div>
        ) : null}
        {data === null && !error ? (
          <div className="row">
            <span className="cap">Загружаем…</span>
          </div>
        ) : null}
        {data?.bots.map((bot) => {
          const shown = describeExtra(bot.status, bot.enabled);
          return (
            <div key={bot.bot_id} className="adm-item">
              <div className={bot.enabled ? 'row adm-row' : 'row adm-row off-row'}>
                <span className="adm-who">
                  <span className="adm-email">
                    {bot.name}
                    {bot.username ? (
                      <a className="muted xb-link" href={`https://t.me/${bot.username}`} target="_blank" rel="noreferrer">
                        {' '}
                        @{bot.username}
                      </a>
                    ) : null}
                  </span>
                  <span className={`adm-status ${shown.tone === 'bad' ? 'bad' : shown.tone === 'warn' ? 'warn' : ''}`}>
                    {shown.head}
                    {shown.meta && bot.enabled ? <span className="muted"> · {shown.meta.replace(/^@[^ ]+ · /, '')}</span> : null}
                    <span className="muted"> · {clientsText(bot.clients)}</span>
                  </span>
                  {shown.hint && shown.tone !== 'ok' ? <span className="adm-status">{shown.hint}</span> : null}
                </span>
                <span className="adm-acts">
                  {shown.takeOver && bot.enabled ? (
                    <button type="button" className="b34 hov" disabled={busy !== null} onClick={() => setAsking({ id: bot.bot_id, kind: 'take' })}>
                      Забрать бота сюда
                    </button>
                  ) : null}
                  <Switch on={bot.enabled} onToggle={() => void toggle(bot)} label={bot.enabled ? `Выключить ${bot.name}` : `Включить ${bot.name}`} disabled={busy !== null} />
                  <button type="button" className="b34 hov" disabled={busy !== null} onClick={() => setAsking({ id: bot.bot_id, kind: 'delete' })}>
                    Удалить
                  </button>
                </span>
              </div>
              {asking?.id === bot.bot_id && asking.kind === 'delete' ? (
                <DeleteAsk
                  bot={bot}
                  busy={busy}
                  onYes={() => void remove(bot).then((done) => done && setAsking(null))}
                  onNo={() => setAsking(null)}
                />
              ) : null}
              {asking?.id === bot.bot_id && asking.kind === 'take' ? (
                <TakeOverAsk
                  bot={bot}
                  detail={bot.status.state === 'failed' ? bot.status.detail : null}
                  busy={busy}
                  onYes={() => void takeOver(bot).then((done) => done && setAsking(null))}
                  onNo={() => setAsking(null)}
                />
              ) : null}
              {rowError?.id === bot.bot_id ? (
                <div className="row">
                  <span className="err" role="alert">
                    {rowError.text}
                  </span>
                </div>
              ) : null}
            </div>
          );
        })}
        {data ? <AddForm busy={busy} failed={rowError?.id === 'new' ? rowError.text : null} onAdd={add} /> : null}
      </section>
    </SettingsLayout>
  );
}
