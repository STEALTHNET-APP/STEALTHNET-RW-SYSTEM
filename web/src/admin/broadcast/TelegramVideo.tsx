import { useEffect, useRef, useState } from 'react';
import { useLocation } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { BASE, failText, type Image } from './model';
import { botName, readKept, stateLine, type Asked, type BotRef, type Kept, type RequestNote, type RequestState, type RequestView } from './remote';

const EVERY_MS = 2500;

type Open = Kept & { state: RequestState; note: RequestNote | null };

function keyOf(pathname: string): string {
  return `sn.broadcast.video:${pathname}`;
}

function recall(pathname: string): Open | null {
  try {
    const kept = readKept(window.sessionStorage.getItem(keyOf(pathname)), Date.now());
    return kept ? { ...kept, state: 'waiting', note: null } : null;
  } catch {
    return null;
  }
}

function remember(key: string, kept: Kept | null) {
  try {
    if (kept) {
      window.sessionStorage.setItem(key, JSON.stringify(kept));
    } else {
      window.sessionStorage.removeItem(key);
    }
  } catch {
    return;
  }
}

export function useRemoteVideo(onImage: (image: Image) => void, onActive: (active: boolean) => void) {
  const { pathname } = useLocation();
  const [open, setOpen] = useState<Open | null>(() => recall(pathname));
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const place = useRef(pathname);
  const handlers = useRef({ onImage, onActive });
  handlers.current = { onImage, onActive };
  const active = open !== null && open.state !== 'expired';
  const id = active ? open.asked.id : null;

  useEffect(() => {
    if (place.current !== pathname) {
      remember(keyOf(place.current), null);
      place.current = pathname;
    }
    remember(keyOf(pathname), open && { asked: open.asked, image: open.image });
  }, [pathname, open]);

  useEffect(() => {
    handlers.current.onActive(active);
  }, [active]);

  useEffect(() => {
    if (id === null) {
      return;
    }
    let alive = true;
    let timer = 0;
    const settle = (patch: Pick<Open, 'state' | 'note'>) =>
      setOpen((current) =>
        current === null || current.asked.id !== id || (current.state === patch.state && current.note === patch.note) ? current : { ...current, ...patch },
      );
    const look = async () => {
      window.clearTimeout(timer);
      if (document.visibilityState !== 'hidden') {
        try {
          const view = await api<RequestView>(`${BASE}/video/${id}`);
          if (!alive) {
            return;
          }
          if (view.state === 'done' && view.image) {
            setOpen(null);
            handlers.current.onImage(view.image);
            return;
          }
          settle({ state: view.state === 'done' ? 'expired' : view.state, note: view.note });
        } catch (err) {
          if (!alive) {
            return;
          }
          if (err instanceof ApiError && err.code === 'broadcast.video_link') {
            settle({ state: 'expired', note: null });
            return;
          }
        }
      }
      timer = window.setTimeout(() => void look(), EVERY_MS);
    };
    const back = () => {
      if (document.visibilityState !== 'hidden') {
        void look();
      }
    };
    void look();
    document.addEventListener('visibilitychange', back);
    return () => {
      alive = false;
      window.clearTimeout(timer);
      document.removeEventListener('visibilitychange', back);
    };
  }, [id]);

  const drop = (asked: Asked) => {
    void api(`${BASE}/video/${asked.id}`, { method: 'DELETE' }).catch(() => undefined);
  };

  const ask = async (bot: BotRef | null, image: number | null) => {
    const earlier = open;
    setAsking(true);
    setProblem(null);
    try {
      const asked = await api<Asked>(`${BASE}/video`, { method: 'POST', body: { bot_id: bot?.id ?? null, image_id: image } });
      if (earlier) {
        drop(earlier.asked);
      }
      setOpen({ asked, image, state: 'waiting', note: null });
    } catch (err) {
      setProblem(failText(err, 'Ссылка не получена'));
    } finally {
      setAsking(false);
    }
  };

  const cancel = () => {
    if (open) {
      drop(open.asked);
    }
    setOpen(null);
    setProblem(null);
  };

  return { open, asking, problem, ask, cancel };
}

export type RemoteVideo = ReturnType<typeof useRemoteVideo>;

export function RemotePanel({ remote, source }: { remote: RemoteVideo; source: BotRef | null }) {
  const [copied, setCopied] = useState(false);
  const [manual, setManual] = useState(false);
  const { open, asking, problem, ask, cancel } = remote;
  if (!open) {
    return null;
  }
  const { bot, link } = open.asked;
  const line = stateLine(open.state, open.note);
  const expired = open.state === 'expired';

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(link);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setManual(true);
    }
  };

  return (
    <div className="bc-remote">
      <span>
        {open.image === null ? (
          <>
            Пришлите ролик боту <b>{botName(bot)}</b>, до 2&nbsp;ГБ. Отправляйте как видео, а не файлом: панель подхватит его сама.
          </>
        ) : (
          <>
            Перешлите боту <b>{botName(bot)}</b> то же видео{source ? <> из чата с {botName(source)}</> : null}.
          </>
        )}
      </span>
      <span className="bc-remote-btns">
        {expired ? (
          <button type="button" className="btn-line hov" onClick={() => void ask(bot, open.image)} disabled={asking}>
            {asking ? 'Получаем…' : 'Получить новую ссылку'}
          </button>
        ) : (
          <>
            <a className="btn-line hov" href={link} target="_blank" rel="noreferrer">
              Открыть бота
            </a>
            <button type="button" className="btn-line hov" onClick={() => void copy()}>
              {copied ? 'Скопировано' : 'Скопировать ссылку'}
            </button>
          </>
        )}
        <button type="button" className="bc-link" onClick={cancel}>
          Отменить
        </button>
      </span>
      {manual && !expired ? <input className="field" readOnly value={link} aria-label="Ссылка на бота" onFocus={(event) => event.target.select()} /> : null}
      <span className={line.tone === 'bad' ? 'err' : 'cap'} role="status">
        {line.text}
      </span>
      {problem ? (
        <span className="err" role="alert">
          {problem}
        </span>
      ) : null}
    </div>
  );
}
