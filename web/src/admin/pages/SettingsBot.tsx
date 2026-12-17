import { useCallback, useEffect, useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import '../form.css';
import { BotAdminMenu, useBotAdminMenu } from './BotAdminMenu';
import { BotChannel, channelBody, channelChanged, channelForm, channelInvalid, type ChannelForm, type ChannelView } from './BotChannel';
import { BotFlood, floodChanged, floodForm, floodInvalid, floodSettings, type FloodForm, type FloodSettings, type FloodStats } from './BotFlood';
import { BotTabs } from './BotTabs';
import { describe, type BotStatus } from './botStatus';
import { BotUpdates, type Updates, type UpdatesMode } from './BotUpdates';
import { SettingsLayout } from './SettingsLayout';

type Bot = {
  token_set: boolean;
  token_from_env: boolean;
  username: string | null;
  status: BotStatus;
  updates: Updates;
  flood: { settings: FloodSettings; stats: FloodStats | null };
  channel: ChannelView;
};

const FAST_MS = 2000;
const SLOW_MS = 15000;
const FAST_FOR_MS = 20000;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function SettingsBot() {
  const [bot, setBot] = useState<Bot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [token, setToken] = useState('');
  const [replacing, setReplacing] = useState(false);
  const [username, setUsername] = useState('');
  const [mode, setMode] = useState<UpdatesMode>('polling');
  const [flood, setFlood] = useState<FloodForm | null>(null);
  const [channel, setChannel] = useState<ChannelForm | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [status, setStatus] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const [askTakeOver, setAskTakeOver] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [fastUntil, setFastUntil] = useState(0);
  const adminMenu = useBotAdminMenu();
  const touched = useRef(false);
  const modeTouched = useRef(false);
  const floodTouched = useRef(false);
  const channelTouched = useRef(false);

  const apply = useCallback((data: Bot) => {
    setBot(data);
    if (!touched.current) {
      setUsername(data.username ?? '');
    }
    if (!modeTouched.current) {
      setMode(data.updates.mode);
    }
    if (!floodTouched.current) {
      setFlood(floodForm(data.flood.settings));
    }
    if (!channelTouched.current) {
      setChannel(channelForm(data.channel));
    }
  }, []);

  const load = useCallback(async () => {
    try {
      const data = await api<Bot>('/api/admin/settings/bot');
      touched.current = false;
      modeTouched.current = false;
      floodTouched.current = false;
      channelTouched.current = false;
      apply(data);
      setToken('');
      setReplacing(false);
      setError(null);
    } catch (err) {
      setError(failText(err, 'Настройки бота не загрузились'));
    }
  }, [apply]);

  useEffect(() => {
    void load();
  }, [load]);

  const state = bot?.status.state;
  useEffect(() => {
    if (!state) {
      return;
    }
    const fast = state === 'starting' || Date.now() < fastUntil;
    const timer = window.setTimeout(
      async () => {
        try {
          apply(await api<Bot>('/api/admin/settings/bot'));
        } catch {
          setBot((prev) => (prev ? { ...prev } : prev));
        }
      },
      fast ? FAST_MS : SLOW_MS,
    );
    return () => window.clearTimeout(timer);
  }, [bot, state, fastUntil, apply]);

  if (!bot) {
    return (
      <SettingsLayout>
        <BotTabs />
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : (
          <p className="muted">Загружаем настройки бота…</p>
        )}
      </SettingsLayout>
    );
  }

  const clean = username.trim().replace(/^@/, '');
  const nameBad = clean !== '' && !/^[A-Za-z0-9_]{5,32}$/.test(clean);
  const tokenBad = token.trim() !== '' && !/^\d+:[A-Za-z0-9_-]{20,}$/.test(token.trim());
  const modeChanged = mode !== bot.updates.mode;
  const floodDirty = flood !== null && floodChanged(flood, bot.flood.settings);
  const floodBad = flood !== null && floodInvalid(flood);
  const channelDirty = channel !== null && channelChanged(channel, bot.channel);
  const channelBad = channel !== null && channelDirty && channelInvalid(channel, bot.channel);
  const botDirty = token.trim() !== '' || clean !== (bot.username ?? '') || modeChanged || floodDirty || channelDirty;
  const dirty = botDirty || adminMenu.dirty;
  const editingToken = !bot.token_set || replacing;
  const shown = describe(bot.status);

  const save = async () => {
    if (!dirty || busy) {
      return;
    }
    if (nameBad || tokenBad || floodBad || channelBad) {
      setStatus({ text: 'Исправьте поля, отмеченные красным', bad: true });
      return;
    }
    setBusy(true);
    setStatus(null);
    try {
      if (adminMenu.dirty) {
        await adminMenu.save();
      }
      if (!botDirty) {
        setStatus({ text: 'Сохранено', bad: false });
        return;
      }
      const body: Record<string, unknown> = {};
      if (token.trim()) {
        body.token = token.trim();
      }
      if (clean !== (bot.username ?? '')) {
        body.username = clean;
      }
      if (modeChanged) {
        body.updates = mode;
      }
      if (flood && floodDirty) {
        body.flood = floodSettings(flood);
      }
      if (channel && channelDirty) {
        body.channel = channelBody(channel, bot.channel.currency);
      }
      await api('/api/admin/settings/bot', { method: 'PUT', body });
      setFastUntil(Date.now() + FAST_FOR_MS);
      await load();
      const done = modeChanged
        ? mode === 'webhook'
          ? 'Сохранено, бот переходит на вебхук'
          : 'Сохранено, бот переходит на опрос'
        : body.token
          ? 'Сохранено, бот переподключается'
          : 'Сохранено';
      setStatus({ text: done, bad: false });
    } catch (err) {
      setStatus({ text: failText(err, 'Настройки бота не сохранились'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const dismiss = async () => {
    setBusy(true);
    setActionError(null);
    try {
      apply(await api<Bot>('/api/admin/settings/bot', { method: 'PUT', body: { updates: bot.updates.mode } }));
    } catch (err) {
      setActionError(failText(err, 'Не получилось убрать сообщение'));
    } finally {
      setBusy(false);
    }
  };

  const checkChannel = async () => {
    setChecking(true);
    setCheckError(null);
    try {
      apply(await api<Bot>('/api/admin/settings/bot/channel/check', { method: 'POST' }));
    } catch (err) {
      setCheckError(failText(err, 'Проверить канал не получилось'));
    } finally {
      setChecking(false);
    }
  };

  const restart = async (takeOver: boolean) => {
    setBusy(true);
    setActionError(null);
    try {
      apply(await api<Bot>('/api/admin/settings/bot/restart', { method: 'POST', body: { take_over: takeOver } }));
      setAskTakeOver(false);
      setFastUntil(Date.now() + FAST_FOR_MS);
    } catch (err) {
      setActionError(failText(err, takeOver ? 'Забрать бота не получилось' : 'Повторить не получилось'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SettingsLayout>
      <BotTabs />
      <section className="sec" aria-labelledby="bot-h">
        <div className="sec-head">
          <h2 id="bot-h" className="section-title">
            Telegram-бот
          </h2>
          <span className="muted">Через бота клиенты покупают и продлевают подписку, платят звёздами и пишут в поддержку</span>
        </div>
        <div className="row">
          <span className="rl">Состояние</span>
          <div className="rc">
            <span className="bot-state">
              <strong className={`bot-${shown.tone}`} aria-live="polite">
                {shown.head}
              </strong>
              {shown.meta ? <span className="muted">{shown.meta}</span> : null}
              {shown.link ? (
                <a className="b34 hov bot-open" href={shown.link} target="_blank" rel="noreferrer">
                  Открыть в Telegram
                </a>
              ) : null}
              {shown.retry ? (
                <button type="button" className="b34 hov" onClick={() => void restart(false)} disabled={busy}>
                  Повторить сейчас
                </button>
              ) : null}
              {shown.takeOver && !askTakeOver ? (
                <button type="button" className="b34 hov" onClick={() => setAskTakeOver(true)} disabled={busy}>
                  Забрать бота сюда
                </button>
              ) : null}
            </span>
            {shown.hint ? <span className="cap">{shown.hint}</span> : null}
            {shown.takeOver && askTakeOver ? (
              <div role="status" className="bot-ask">
                <span>
                  <strong>Забрать бота{bot.status.state === 'failed' && bot.status.detail ? ` с ${bot.status.detail}` : ''}?</strong> Старый бот перестанет получать сообщения, а этот начнёт отвечать клиентам.
                </span>
                <span className="bot-ask-btns">
                  <button type="button" className="b34 on-surface" onClick={() => void restart(true)} disabled={busy}>
                    {busy ? 'Забираем…' : 'Забрать бота'}
                  </button>
                  <button type="button" className="b34 on-surface" onClick={() => setAskTakeOver(false)} disabled={busy}>
                    Отменить
                  </button>
                </span>
              </div>
            ) : null}
            {actionError ? (
              <span className="err" role="alert">
                {actionError}
              </span>
            ) : null}
          </div>
        </div>
        <div className="row">
          <label htmlFor="bot-token" className="rl">
            Токен бота
          </label>
          <div className="rc">
            {editingToken ? (
              <input
                id="bot-token"
                className="field mono"
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={token}
                placeholder={bot.token_set ? 'Новый токен' : '123456789:AA…'}
                aria-invalid={tokenBad}
                aria-describedby="bot-token-hint"
                onChange={(e) => {
                  setToken(e.target.value);
                  setStatus(null);
                }}
                disabled={busy}
              />
            ) : (
              <span className="bot-state">
                <strong>{bot.token_from_env ? 'Задан в файле .env' : 'Сохранён'}</strong>
                <button type="button" className="b34 hov" onClick={() => setReplacing(true)} disabled={busy}>
                  Заменить
                </button>
              </span>
            )}
            {editingToken ? (
              <span id="bot-token-hint" className={tokenBad ? 'err' : 'cap'}>
                {tokenBad
                  ? 'Токен выглядит как 123456789:AAH… — скопируйте его из @BotFather целиком'
                  : bot.token_from_env
                    ? 'Токен из админки важнее файла .env: после сохранения бот переключится на него'
                    : 'Выдаёт @BotFather командой /newbot или /token. Бот переподключится сразу после сохранения'}
              </span>
            ) : bot.token_from_env ? (
              <span className="cap">Можно заменить здесь: токен из админки важнее файла</span>
            ) : null}
          </div>
        </div>
        <div className="row">
          <label htmlFor="bot-name" className="rl">
            Имя бота
          </label>
          <div className="rc">
            <input
              id="bot-name"
              className="field"
              value={username}
              placeholder="@stealthnet_bot"
              maxLength={33}
              aria-invalid={nameBad}
              aria-describedby="bot-name-hint"
              onChange={(e) => {
                touched.current = true;
                setUsername(e.target.value);
                setStatus(null);
              }}
              disabled={busy}
              style={{ maxWidth: 320 }}
            />
            <span id="bot-name-hint" className={nameBad ? 'err' : 'cap'}>
              {nameBad ? 'Латиница, цифры и _, от 5 до 32 символов' : 'Подставится само, когда бот подключится. Нужно для ссылок на бота в кабинете, на сайте и в приглашениях'}
            </span>
          </div>
        </div>
      </section>

      <BotUpdates
        updates={bot.updates}
        mode={mode}
        busy={busy}
        onMode={(next) => {
          modeTouched.current = true;
          setMode(next);
          setStatus(null);
        }}
        onDismiss={() => void dismiss()}
      />

      {flood ? (
        <BotFlood
          form={flood}
          stats={bot.flood.stats}
          busy={busy}
          onChange={(patch) => {
            floodTouched.current = true;
            setFlood((prev) => (prev ? { ...prev, ...patch } : prev));
            setStatus(null);
          }}
        />
      ) : null}

      {channel ? (
        <BotChannel
          view={bot.channel}
          form={channel}
          busy={busy}
          checking={checking}
          checkError={checkError}
          onChange={(patch) => {
            channelTouched.current = true;
            setChannel((prev) => (prev ? { ...prev, ...patch } : prev));
            setStatus(null);
          }}
          onCheck={() => void checkChannel()}
        />
      ) : null}

      <BotAdminMenu model={adminMenu} busy={busy} onChange={() => setStatus(null)} />

      <div className="save-row">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button
          type="button"
          className="btn-line hov"
          disabled={busy}
          onClick={() => {
            touched.current = false;
            modeTouched.current = false;
            floodTouched.current = false;
            channelTouched.current = false;
            setToken('');
            setReplacing(false);
            setUsername(bot.username ?? '');
            setMode(bot.updates.mode);
            setFlood(floodForm(bot.flood.settings));
            setChannel(channelForm(bot.channel));
            adminMenu.reset();
            setStatus(null);
          }}
        >
          Отменить
        </button>
        <span role="status" className={status?.bad ? 'bad' : undefined}>
          {status?.text ?? (dirty ? 'Есть несохранённые изменения' : '')}
        </span>
      </div>
    </SettingsLayout>
  );
}
