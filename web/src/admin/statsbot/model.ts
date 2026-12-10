import { useCallback, useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { count, dateTime } from '../../lib/format';
import { describe, type BotStatus } from '../pages/botStatus';
import type { Source } from './people';

const ROOT = '/api/admin/m/stats_bot';
const RECHECK = 4000;

export type Person = {
  telegram_id: number;
  name: string;
  username: string | null;
  sources: string[];
  paused: boolean;
  last_at: string | null;
  last_request: string | null;
};

export type Waiting = { telegram_id: number; name: string; username: string | null; asked_at: string };

export type Page = {
  bot: { own: boolean; username: string | null; status: BotStatus | null; panel: string | null; can_change: boolean };
  zone: string;
  example: string;
  people: Person[];
  waiting: Waiting[];
  sources: Source[];
};

export function failText(err: unknown): string {
  return err instanceof ApiError ? err.message : 'Не получилось, попробуйте ещё раз';
}

type Method = 'POST' | 'PUT' | 'DELETE';

export type Data = {
  page: Page | null;
  error: string | null;
  busy: boolean;
  must: (method: Method, path: string, body?: unknown) => Promise<void>;
  send: (method: Method, path: string, body?: unknown) => Promise<string | null>;
};

function settled(page: Page): boolean {
  return !page.bot.own || page.bot.status?.state === 'running';
}

export function useStatsBot(allowed: boolean): Data {
  const [page, setPage] = useState<Page | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(async () => {
    try {
      setPage(await api<Page>(`${ROOT}/page`));
      setError(null);
    } catch (err) {
      setError(failText(err));
    }
  }, []);
  useEffect(() => {
    if (allowed) {
      void load();
    }
  }, [allowed, load]);
  useEffect(() => {
    if (!page || settled(page) || busy) {
      return;
    }
    const timer = window.setTimeout(() => void load(), RECHECK);
    return () => window.clearTimeout(timer);
  }, [page, busy, load]);
  const must: Data['must'] = async (method, path, body) => {
    setBusy(true);
    try {
      setPage(await api<Page>(`${ROOT}${path}`, { method, body: body ?? {} }));
    } finally {
      setBusy(false);
    }
  };
  const send: Data['send'] = async (method, path, body) => {
    try {
      await must(method, path, body);
      return null;
    } catch (err) {
      return failText(err);
    }
  };
  return { page, error, busy, must, send };
}

export function sourceNote(links: number | null): string {
  if (links === null) {
    return 'сейчас пусто';
  }
  return links ? count(links, 'ссылка', 'ссылки', 'ссылок') : 'ссылок нет, только переходы';
}

export function moment(iso: string): string {
  const text = dateTime(iso);
  return text.charAt(0).toLowerCase() + text.slice(1);
}

export function lastText(person: Person): string {
  if (person.paused) {
    return 'Доступ приостановлен';
  }
  return person.last_at ? `Запрос ${moment(person.last_at)}` : 'Запросов не было';
}

export type BotLine = { head: string; text: string; bad: boolean };

const ABOUT = 'Партнёр пишет боту период и источник и получает файл Excel. Магазина в этом боте нет.';

export function botLine(bot: Page['bot']): BotLine {
  const status = bot.status;
  if (!status || status.state === 'starting' || status.state === 'no_token') {
    return { head: 'Подключаем бота…', text: ABOUT, bad: false };
  }
  if (status.state === 'running') {
    return { head: bot.username ? `@${bot.username} отвечает` : 'Бот отвечает', text: ABOUT, bad: false };
  }
  const shown = describe(status);
  if (status.state === 'failed' && status.problem === 'bad_token') {
    return { head: shown.head, text: 'Скопируйте токен в @BotFather заново и нажмите «Сменить бота».', bad: true };
  }
  if (status.state === 'failed' && status.problem === 'conflict') {
    return { head: shown.head, text: 'Telegram отдаёт сообщения только одной программе. Остановите бота там или смените его здесь.', bad: true };
  }
  return { head: shown.head, text: shown.hint ?? ABOUT, bad: true };
}
