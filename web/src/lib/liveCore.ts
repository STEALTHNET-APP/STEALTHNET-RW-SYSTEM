export type LiveKind = 'new' | 'message' | 'status' | 'state' | 'deleted';

export type LiveChange = { id: number; kind: LiveKind };

export type LiveEvent = { type: 'changes'; changes: LiveChange[] } | { type: 'resync' };

export type LiveState = 'connecting' | 'live' | 'down';

export type SseFrame = { event: string; data: string };

const KINDS: readonly string[] = ['new', 'message', 'status', 'state', 'deleted'];

const DELAYS = [1_000, 3_000, 10_000, 30_000, 60_000];

export const REFUSED_DELAY = 60_000;

export function sseFrames(buffer: string): { frames: SseFrame[]; rest: string } {
  const text = buffer.replace(/\r\n/g, '\n');
  const frames: SseFrame[] = [];
  let start = 0;
  for (;;) {
    const end = text.indexOf('\n\n', start);
    if (end < 0) {
      break;
    }
    let event = '';
    const data: string[] = [];
    for (const line of text.slice(start, end).split('\n')) {
      if (line === '' || line.startsWith(':')) {
        continue;
      }
      const colon = line.indexOf(':');
      const field = colon < 0 ? line : line.slice(0, colon);
      const raw = colon < 0 ? '' : line.slice(colon + 1);
      const value = raw.startsWith(' ') ? raw.slice(1) : raw;
      if (field === 'event') {
        event = value;
      } else if (field === 'data') {
        data.push(value);
      }
    }
    if (event || data.length > 0) {
      frames.push({ event: event || 'message', data: data.join('\n') });
    }
    start = end + 2;
  }
  return { frames, rest: text.slice(start) };
}

export function parseChanges(data: string): LiveChange[] {
  let value: unknown;
  try {
    value = JSON.parse(data);
  } catch {
    return [];
  }
  if (!Array.isArray(value)) {
    return [];
  }
  return value.flatMap((item: unknown) => {
    if (!item || typeof item !== 'object') {
      return [];
    }
    const { id, kind } = item as { id?: unknown; kind?: unknown };
    return typeof id === 'number' && Number.isSafeInteger(id) && typeof kind === 'string' && KINDS.includes(kind) ? [{ id, kind: kind as LiveKind }] : [];
  });
}

export function retryDelay(failures: number, random: number): number {
  const base = DELAYS[Math.min(Math.max(failures, 0), DELAYS.length - 1)] ?? REFUSED_DELAY;
  return Math.round(base * (0.75 + Math.min(Math.max(random, 0), 1) / 2));
}

type Page = Pick<Document, 'visibilityState' | 'addEventListener' | 'removeEventListener'>;

export type Poke = { poke: () => void; cancel: () => void };

export function onSight(run: () => void, wait: number, page: Page): Poke {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let pending = false;
  let closed = false;
  const fire = () => {
    timer = null;
    if (!pending) {
      return;
    }
    if (page.visibilityState !== 'visible') {
      return;
    }
    pending = false;
    run();
  };
  const arm = () => {
    if (pending && !closed && timer === null && page.visibilityState === 'visible') {
      timer = setTimeout(fire, wait);
    }
  };
  page.addEventListener('visibilitychange', arm);
  return {
    poke: () => {
      pending = true;
      arm();
    },
    cancel: () => {
      closed = true;
      if (timer !== null) {
        clearTimeout(timer);
      }
      timer = null;
      pending = false;
      page.removeEventListener('visibilitychange', arm);
    },
  };
}

export function serial(run: () => Promise<unknown>): () => Promise<void> {
  let running = false;
  let again = false;
  return async () => {
    if (running) {
      again = true;
      return;
    }
    running = true;
    try {
      do {
        again = false;
        await run().catch(() => undefined);
      } while (again);
    } finally {
      running = false;
    }
  };
}
