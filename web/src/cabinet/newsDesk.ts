import type { IconName } from '../lib/icons';
import { cutTg, dropTg, parseTg, tgPlain, tgToHtml } from '../lib/tgMarkup';

export const NEWS = '/api/client/m/broadcast/news';

export const NEWS_PATH = '/cabinet/news';

export type NewsButton = { text: string; url?: string; path?: string };

export type NewsItem = {
  id: number;
  at: string;
  text: string;
  image: { url: string; width: number; height: number } | null;
  video?: NewsVideo | null;
  buttons: NewsButton[];
  unread: boolean;
  notice?: NewsNotice | null;
};

export type NewsNotice = { kind: string; icon: IconName };

export type NewsVideo = { url: string; poster: string | null; width: number; height: number; duration: number; missing?: boolean };

export function clockOf(seconds: number): string {
  const whole = Math.max(0, Math.round(seconds));
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor((whole % 3600) / 60);
  const rest = String(whole % 60).padStart(2, '0');
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, '0')}:${rest}` : `${minutes}:${rest}`;
}

export type News = { unread: number; card: NewsItem | null };

export type NewsFeed = { items: NewsItem[]; next: string | null; now: string };

const TITLE_MAX = 120;
const ALONE_MAX = 60;

export function splitNews(html: string): { title: string | null; body: string | null } {
  const { nodes } = parseTg(html);
  const plain = tgPlain(html);
  const start = plain.length - plain.trimStart().length;
  const text = plain.slice(start).trimEnd();
  if (!text) {
    return { title: null, body: null };
  }
  const line = text.indexOf('\n');
  const head = (line < 0 ? text : text.slice(0, line)).trimEnd();
  if (head.length > (line < 0 ? ALONE_MAX : TITLE_MAX)) {
    return { title: null, body: html.trim() };
  }
  const title = tgToHtml(dropTg(cutTg(nodes, start + head.length), start));
  if (line < 0) {
    return { title, body: null };
  }
  const gap = text.slice(line).length - text.slice(line).trimStart().length;
  const end = start + text.length;
  return { title, body: tgToHtml(dropTg(cutTg(nodes, end), start + line + gap)) };
}

const QUIET = ['/cabinet/pay', '/cabinet/topup', '/cabinet/addons', NEWS_PATH];

export function cardFits(pathname: string): boolean {
  const path = pathname.replace(/\/+$/, '');
  return !QUIET.includes(path) && !/^\/cabinet\/help\/\d+$/.test(path);
}

export function bellCount(unread: number): string | null {
  if (unread <= 0) {
    return null;
  }
  return unread > 9 ? '9+' : String(unread);
}

export type NewsDesk = {
  put: (news: News | null) => void;
  ask: (request: () => Promise<News | null>) => Promise<void>;
  drop: (id: number, send: () => Promise<{ unread: number }>) => Promise<void>;
};

export function newsDesk(show: (news: News | null) => void): NewsDesk {
  const gone = new Set<number>();
  let turn = 0;
  let current: News | null = null;
  const set = (news: News | null) => {
    current = news?.card && gone.has(news.card.id) ? { ...news, card: null } : news;
    show(current);
  };
  return {
    put: (news) => {
      turn += 1;
      set(news);
    },
    ask: async (request) => {
      const asked = turn;
      try {
        const news = await request();
        if (asked === turn) {
          set(news);
        }
      } catch {
        return;
      }
    },
    drop: async (id, send) => {
      turn += 1;
      gone.add(id);
      if (current?.card?.id === id) {
        set({ unread: Math.max(current.unread - 1, 0), card: null });
      }
      const asked = turn;
      try {
        const left = await send();
        if (asked === turn && current) {
          set({ ...current, unread: left.unread });
        }
      } catch {
        return;
      }
    },
  };
}
