import { useEffect, useId, useState, type KeyboardEvent, type ReactNode } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateLong, timeHM } from '../../lib/format';
import { spanText } from '../home/model';
import { insertReply, type Reply } from './replyInsert';
import {
  adminName,
  claimWho,
  dayShift,
  slashMatches,
  slashToken,
  urgency,
  wholeMinutes,
  type QueueMark,
  type QueueRules,
  type SlashToken,
  type ThreadQueue,
  type Viewer,
} from './queueModel';

const BASE = '/api/admin/m/support_queue/tickets';
const BEAT = 20_000;
const TICK = 30_000;
const REPLY_MAX = 4000;

export function useNow(on: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!on) {
      return;
    }
    const timer = window.setInterval(() => setNow(Date.now()), TICK);
    return () => window.clearInterval(timer);
  }, [on]);
  return now;
}

function dueBy(iso: string, now: number): string {
  const shift = dayShift(iso, now);
  const time = timeHM(iso);
  return shift === 0 ? time : shift === 1 ? `${time} завтра` : `${time}, ${dateLong(iso)}`;
}

function dueWas(iso: string, now: number): string {
  const shift = dayShift(iso, now);
  const time = timeHM(iso);
  return shift === 0 ? `в ${time}` : shift === -1 ? `вчера в ${time}` : `${dateLong(iso)} в ${time}`;
}

export type RowQueue = { color: string | null; title: string | null; late: boolean; who: string | null };

export function rowQueue(mark: QueueMark, rules: QueueRules, me: number, now: number): RowQueue {
  const level = urgency(mark, rules.sla_minutes, now);
  const who = claimWho(mark.claimed_by, me);
  return {
    color: level === 'late' ? 'var(--bad)' : level === 'soon' ? 'var(--warn)' : level === 'calm' ? 'var(--muted)' : null,
    title: mark.due_at ? (level === 'late' ? `Срок ответа вышел ${dueWas(mark.due_at, now)}` : `Ответить до ${dueBy(mark.due_at, now)}`) : null,
    late: level === 'late',
    who: who ? `у ${who}` : null,
  };
}

function usePresence(ticket: number): Viewer[] {
  const [viewers, setViewers] = useState<Viewer[]>([]);
  useEffect(() => {
    let alive = true;
    const path = `${BASE}/${ticket}/presence`;
    const beat = () => {
      if (document.visibilityState !== 'visible') {
        return;
      }
      api<{ viewers: Viewer[] }>(path, { method: 'POST', body: {} })
        .then((out) => {
          if (alive) {
            setViewers(out.viewers);
          }
        })
        .catch(() => undefined);
    };
    const leave = () => {
      void api(path, { method: 'DELETE', keepalive: true }).catch(() => undefined);
    };
    const onVisible = () => {
      if (document.visibilityState === 'visible') {
        beat();
      } else {
        leave();
      }
    };
    beat();
    const timer = window.setInterval(beat, BEAT);
    document.addEventListener('visibilitychange', onVisible);
    window.addEventListener('pagehide', leave);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
      window.removeEventListener('pagehide', leave);
      leave();
    };
  }, [ticket]);
  return viewers;
}

type StripProps = {
  ticket: number;
  open: boolean;
  createdAt: string;
  queue: ThreadQueue;
  me: number;
  canClaim: boolean;
  onChanged: () => void;
};

export function QueueStrip({ ticket, open, createdAt, queue, me, canClaim, onChanged }: StripProps) {
  const viewers = usePresence(ticket);
  const now = useNow(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const who = claimWho(queue.claimed_by, me);
  const mine = queue.claimed_by?.id === me;
  const late = open && queue.due_at ? urgency(queue, queue.rules.sla_minutes, now) === 'late' : false;
  const due = open && queue.due_at ? Date.parse(queue.due_at) : NaN;
  const sla = Number.isNaN(due)
    ? null
    : late
      ? `Просрочено на ${spanText(Math.max(1, wholeMinutes(due, now)))}`
      : `Ответить до ${dueBy(queue.due_at ?? '', now)}, осталось ${spanText(Math.max(1, Math.ceil((due - now) / 60_000)))}`;
  const firstMinutes = queue.first_reply_at ? wholeMinutes(Date.parse(createdAt), Date.parse(queue.first_reply_at)) : null;
  const first = firstMinutes === null ? null : firstMinutes < 1 ? 'Первый ответ в первую минуту' : `Первый ответ через ${spanText(firstMinutes)}`;
  const seen = viewers.length ? `${viewers.length === 1 ? 'Сейчас смотрит' : 'Сейчас смотрят'} ${viewers.map((v) => adminName(v.email)).join(', ')}` : null;
  const action = !canClaim || !open ? null : !queue.claimed_by ? 'Взять себе' : mine ? 'Отпустить' : 'Перехватить';

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      if (mine) {
        await api(`${BASE}/${ticket}/release`, { method: 'POST', body: {} });
      } else {
        await api(`${BASE}/${ticket}/claim`, { method: 'POST', body: queue.claimed_by ? { takeover: true } : {} });
      }
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Не получилось');
    } finally {
      setBusy(false);
      onChanged();
    }
  };

  if (!sla && !first && !(open && who) && !seen && !action && !error) {
    return null;
  }
  return (
    <div className="sp-queue">
      {sla ? <span className={late ? 'sp-queue-due late' : 'sp-queue-due'}>{sla}</span> : null}
      {first ? <span>{first}</span> : null}
      {open && who ? <span>В работе у {who}</span> : null}
      {seen ? <span>{seen}</span> : null}
      {error ? (
        <span role="alert" className="sp-queue-err">
          {error}
        </span>
      ) : null}
      {action ? (
        <button type="button" className="b34 hov sp-queue-btn" onClick={() => void run()} disabled={busy}>
          {action}
        </button>
      ) : null}
    </div>
  );
}

export function useSlash(items: Reply[] | null, on: boolean, value: string, apply: (next: string, caret: number) => void) {
  const listId = useId();
  const [token, setToken] = useState<SlashToken | null>(null);
  const [active, setActive] = useState(0);
  const [shut, setShut] = useState<number | null>(null);
  const found = on && items && token && shut !== token.start ? slashMatches(items, token.query) : [];
  const open = found.length > 0;
  const current = open ? Math.min(active, found.length - 1) : 0;

  const track = (field: HTMLTextAreaElement) => {
    if (!on) {
      return;
    }
    const next = field.selectionStart === field.selectionEnd ? slashToken(field.value, field.selectionStart) : null;
    if (next?.start !== token?.start || next?.query !== token?.query) {
      setActive(0);
    }
    if (shut !== null && next?.start !== shut) {
      setShut(null);
    }
    setToken(next);
  };

  const choose = (index: number) => {
    const pick = found[index];
    if (!pick || !token) {
      return;
    }
    const out = insertReply(value, pick.text, token.start, token.end, REPLY_MAX);
    setToken(null);
    apply(out.value, out.caret);
  };

  const keyDown = (event: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!open || !token) {
      return false;
    }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const step = event.key === 'ArrowDown' ? 1 : -1;
      setActive((current + step + found.length) % found.length);
      return true;
    }
    if ((event.key === 'Enter' && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) || event.key === 'Tab') {
      event.preventDefault();
      choose(current);
      return true;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      setShut(token.start);
      return true;
    }
    return false;
  };

  const menu = open ? (
    <ul id={listId} role="listbox" className="sp-slash" aria-label="Быстрые ответы">
      {found.map((reply, index) => (
        <li
          key={`${index}-${reply.title}`}
          id={`${listId}-${index}`}
          role="option"
          aria-selected={index === current}
          className={index === current ? 'sp-slash-opt active' : 'sp-slash-opt'}
          onMouseDown={(event) => event.preventDefault()}
          onMouseEnter={() => setActive(index)}
          onClick={() => choose(index)}
        >
          <span className="sp-slash-title">{reply.title}</span>
          <span className="sp-slash-text">{reply.text}</span>
        </li>
      ))}
      <li className="sp-slash-hint" role="presentation">
        ↑ ↓ — выбрать, Enter — вставить, Esc — закрыть
      </li>
    </ul>
  ) : null;

  const aria = on
    ? {
        'aria-autocomplete': 'list' as const,
        'aria-controls': open ? listId : undefined,
        'aria-activedescendant': open ? `${listId}-${current}` : undefined,
      }
    : {};

  return { menu, keyDown, track, close: () => setToken(null), aria };
}

export function SlashWrap({ on, menu, children }: { on: boolean; menu: ReactNode; children: ReactNode }) {
  return on ? (
    <div className="sp-slash-wrap">
      {children}
      {menu}
    </div>
  ) : (
    children
  );
}
