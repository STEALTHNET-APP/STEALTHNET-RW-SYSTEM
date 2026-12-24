import { useCallback, useEffect, useRef, useState } from 'react';
import { api, ApiError, upload } from './api';
import { msg, t } from './i18n';

export const CARRYOVER = '/api/client/m/carryover';

export type CarryStatus = 'open' | 'approved' | 'rejected' | 'cancelled';

export type CarryRequest = {
  id: number;
  service: string;
  ends_on: string;
  message: string | null;
  status: CarryStatus;
  created_at: string;
  decided_at: string | null;
  days: number | null;
  answer: string | null;
  files: number;
};

export type CarryLimits = { max_files: number; max_bytes: number; service: number; message: number; max_ahead_days: number };

export type CarryState = { request: CarryRequest | null; allowed: boolean; limits: CarryLimits };

export function showEntry(state: CarryState | null): boolean {
  return !!state && (state.allowed || !!state.request);
}

export function openEntry(state: CarryState | null): boolean {
  return !!state && (state.allowed || state.request?.status === 'open');
}

export const SHOT_ACCEPT = 'image/jpeg,image/png,image/webp,.jpg,.jpeg,.png,.webp';

const SHOT_TYPES = new Set(['image/jpeg', 'image/png', 'image/webp']);
const SHOT_EXTENSIONS = /\.(jpe?g|png|webp)$/i;

export const STATUS_TEXT: Record<CarryStatus, { text: string; tone: string }> = {
  open: { text: msg('На рассмотрении'), tone: 'warn' },
  approved: { text: msg('Одобрена'), tone: 'ok' },
  rejected: { text: msg('Отклонена'), tone: 'bad' },
  cancelled: { text: msg('Отозвана'), tone: 'muted' },
};

const DAY = 86_400_000;

function localDay(date: Date): number {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate());
}

export function daysLeft(endsOn: string, today: Date = new Date()): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(endsOn);
  if (!match) {
    return null;
  }
  const end = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  return Math.round((end - localDay(today)) / DAY);
}

export function isoDay(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

export function dayBounds(limits: CarryLimits, today: Date = new Date()): { min: string; max: string } {
  const min = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  const max = new Date(today.getFullYear(), today.getMonth(), today.getDate() + limits.max_ahead_days);
  return { min: isoDay(min), max: isoDay(max) };
}

export function formProblem(service: string, endsOn: string, shots: number, limits: CarryLimits, today: Date = new Date()): string | null {
  if (!service.trim()) {
    return t('Укажите название сервиса');
  }
  const left = endsOn ? daysLeft(endsOn, today) : null;
  if (left === null) {
    return t('Укажите дату окончания подписки');
  }
  if (left < 1) {
    return t('Дата окончания должна быть в будущем');
  }
  if (left > limits.max_ahead_days) {
    return t('Дата окончания — не дальше чем через {days} дн.', { days: limits.max_ahead_days });
  }
  if (shots === 0) {
    return t('Приложите хотя бы один скриншот');
  }
  return null;
}

export function leftText(days: number): string {
  return t('Осталось {days} дн.', { days });
}

export function shotProblem(file: File, limits: CarryLimits): string | null {
  if (!SHOT_TYPES.has(file.type) && !SHOT_EXTENSIONS.test(file.name)) {
    return t('«{name}» не подойдёт: нужны изображения JPG, PNG или WebP', { name: file.name });
  }
  if (file.size === 0) {
    return t('«{name}» пустой', { name: file.name });
  }
  if (file.size > limits.max_bytes) {
    return t('«{name}» больше {size}', { name: file.name, size: t('{n} МБ', { n: Math.round(limits.max_bytes / (1024 * 1024)) }) });
  }
  return null;
}

export type Shot = { key: number; name: string; url: string; state: 'uploading' | 'ready' | 'failed'; id: number | null };

export function useShots(limits: CarryLimits | null) {
  const [shots, setShots] = useState<Shot[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const seq = useRef(0);
  const current = useRef<Shot[]>([]);
  current.current = shots;

  useEffect(
    () => () => {
      for (const shot of current.current) {
        URL.revokeObjectURL(shot.url);
      }
    },
    [],
  );

  const add = useCallback(
    (list: FileList | File[] | null) => {
      if (!list || !limits) {
        return;
      }
      const room = limits.max_files - current.current.length;
      const files = Array.from(list);
      const problems: string[] = [];
      if (files.length > room) {
        problems.push(t('Можно приложить не больше {n} изображений', { n: limits.max_files }));
      }
      for (const file of files.slice(0, Math.max(0, room))) {
        const bad = shotProblem(file, limits);
        if (bad) {
          problems.push(bad);
          continue;
        }
        seq.current += 1;
        const key = seq.current;
        const shot: Shot = { key, name: file.name, url: URL.createObjectURL(file), state: 'uploading', id: null };
        setShots((all) => [...all, shot]);
        upload<{ id: number }>(`${CARRYOVER}/files?name=${encodeURIComponent(file.name)}`, file).then(
          (done) => setShots((all) => all.map((s) => (s.key === key ? { ...s, state: 'ready', id: done.id } : s))),
          (err: unknown) => {
            setShots((all) => all.map((s) => (s.key === key ? { ...s, state: 'failed' } : s)));
            setProblem(err instanceof ApiError ? err.message : t('«{name}» не загрузился', { name: file.name }));
          },
        );
      }
      setProblem(problems[0] ?? null);
    },
    [limits],
  );

  const remove = useCallback((key: number) => {
    const shot = current.current.find((s) => s.key === key);
    if (!shot) {
      return;
    }
    URL.revokeObjectURL(shot.url);
    setShots((all) => all.filter((s) => s.key !== key));
    setProblem(null);
    if (shot.id !== null) {
      void api(`${CARRYOVER}/files/${shot.id}`, { method: 'DELETE' }).catch(() => undefined);
    }
  }, []);

  const reset = useCallback(() => {
    for (const shot of current.current) {
      URL.revokeObjectURL(shot.url);
    }
    setShots([]);
    setProblem(null);
  }, []);

  const ids = shots.filter((s) => s.state === 'ready' && s.id !== null).map((s) => s.id as number);
  return {
    shots,
    problem,
    add,
    remove,
    reset,
    ids,
    ready: shots.every((s) => s.state !== 'uploading'),
    full: !!limits && shots.length >= limits.max_files,
  };
}

export type Shots = ReturnType<typeof useShots>;

export function useCarryover(wanted = true) {
  const [state, setState] = useState<CarryState | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setState(await api<CarryState>(`${CARRYOVER}/state`));
      setOff(false);
      setError(null);
    } catch (err) {
      const disabled = err instanceof ApiError && (err.code === 'module.disabled' || err.status === 404);
      setOff(disabled);
      setError(disabled ? null : err instanceof ApiError ? err.message : t('Не загрузилось'));
    }
  }, []);

  useEffect(() => {
    if (wanted) {
      void load();
    }
  }, [wanted, load]);

  return { state, off, error, reload: load, setState };
}

export async function sendRequest(body: { service: string; ends_on: string; message: string; files: number[] }): Promise<CarryState> {
  return api<CarryState>(`${CARRYOVER}/requests`, { method: 'POST', body: { ...body, service: body.service.trim(), message: body.message.trim() || null } });
}

export async function cancelRequest(id: number): Promise<CarryState> {
  return api<CarryState>(`${CARRYOVER}/requests/${id}/cancel`, { method: 'POST', body: {} });
}
