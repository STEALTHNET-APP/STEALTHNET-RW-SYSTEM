import { useCallback, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { useEvery } from '../lib/live';
import { NEWS, newsDesk, type News } from './newsDesk';

const EVERY = 60_000;

export type DropNews = (id: number, how: 'close' | 'click') => void;

async function state(): Promise<News | null> {
  try {
    return await api<News>(`${NEWS}/state`);
  } catch (err) {
    if (err instanceof ApiError && err.status === 404) {
      return null;
    }
    throw err;
  }
}

export function useNews(on: boolean): [News | null, (news: News | null) => void, DropNews] {
  const [news, show] = useState<News | null>(null);
  const [desk] = useState(() => newsDesk(show));
  useEvery(on && news !== null, EVERY, () => void desk.ask(state));
  const drop = useCallback<DropNews>((id, how) => void desk.drop(id, () => api<{ unread: number }>(`${NEWS}/${id}/${how}`, { method: 'POST', body: {} })), [desk]);
  return [news, desk.put, drop];
}
