import { useCallback, useEffect, useRef, useState } from 'react';
import { openStream } from './api';
import { onSight, parseChanges, REFUSED_DELAY, retryDelay, serial, sseFrames, type LiveEvent, type LiveState, type Poke } from './liveCore';

export type { LiveChange, LiveEvent, LiveKind, LiveState } from './liveCore';

export const ADMIN_LIVE = '/api/admin/support/events';
export const CLIENT_LIVE = '/api/client/support/events';

const READY_WAIT = 10_000;
const SILENCE = 50_000;
const HEALTHY = 60_000;
const GRACE = 2_000;

type Listener = (event: LiveEvent) => void;
type Outcome = 'healthy' | 'short' | 'failed' | 'refused' | 'buffered';

class Feed {
  state: LiveState = 'connecting';
  private readonly listeners = new Set<Listener>();
  private readonly watchers = new Set<(state: LiveState) => void>();
  private controller: AbortController | null = null;
  private active = false;
  private round = 0;
  private failures = 0;
  private closing = 0;
  private wake: (() => void) | null = null;

  constructor(private readonly url: string) {}

  subscribe(listener: Listener): () => void {
    window.clearTimeout(this.closing);
    this.listeners.add(listener);
    if (!this.active) {
      this.active = true;
      this.round += 1;
      void this.loop(this.round);
    }
    return () => {
      this.listeners.delete(listener);
      if (this.listeners.size === 0) {
        window.clearTimeout(this.closing);
        this.closing = window.setTimeout(() => this.stop(), GRACE);
      }
    };
  }

  watch(watcher: (state: LiveState) => void): () => void {
    this.watchers.add(watcher);
    return () => {
      this.watchers.delete(watcher);
    };
  }

  private stop() {
    if (this.listeners.size > 0) {
      return;
    }
    this.active = false;
    this.round += 1;
    this.failures = 0;
    this.controller?.abort();
    this.wake?.();
    this.set('connecting');
  }

  private set(state: LiveState) {
    if (this.state === state) {
      return;
    }
    this.state = state;
    for (const watcher of [...this.watchers]) {
      watcher(state);
    }
  }

  private emit(event: LiveEvent) {
    for (const listener of [...this.listeners]) {
      listener(event);
    }
  }

  private async loop(round: number) {
    while (this.round === round) {
      if (document.visibilityState !== 'visible') {
        await this.pause(null);
        continue;
      }
      const outcome = await this.connect(round);
      if (this.round !== round) {
        return;
      }
      this.failures = outcome === 'healthy' ? 0 : this.failures + 1;
      const refused = outcome === 'refused' || outcome === 'buffered';
      if (refused || this.failures >= 2) {
        this.set('down');
      } else if (this.state === 'live') {
        this.set('connecting');
      }
      await this.pause(refused ? Math.round(REFUSED_DELAY * (0.75 + Math.random() / 2)) : retryDelay(this.failures, Math.random()));
    }
  }

  private pause(ms: number | null): Promise<void> {
    return new Promise((resolve) => {
      let timer = 0;
      const done = () => {
        window.clearTimeout(timer);
        document.removeEventListener('visibilitychange', seen);
        window.removeEventListener('online', done);
        if (this.wake === done) {
          this.wake = null;
        }
        resolve();
      };
      const seen = () => {
        if (document.visibilityState === 'visible') {
          done();
        }
      };
      this.wake = done;
      document.addEventListener('visibilitychange', seen);
      window.addEventListener('online', done);
      if (ms !== null) {
        timer = window.setTimeout(done, ms);
      }
    });
  }

  private async connect(round: number): Promise<Outcome> {
    const controller = new AbortController();
    this.controller = controller;
    const opened = Date.now();
    let ready = false;
    let buffered = false;
    let silence = 0;
    const late = window.setTimeout(() => {
      buffered = true;
      controller.abort();
    }, READY_WAIT);
    const hush = () => {
      window.clearTimeout(silence);
      silence = window.setTimeout(() => controller.abort(), SILENCE);
    };
    try {
      const response = await openStream(this.url, controller.signal);
      if (!response || !response.ok || !response.body) {
        void response?.body?.cancel().catch(() => undefined);
        return 'refused';
      }
      hush();
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let text = '';
      while (this.round === round) {
        const { value, done } = await reader.read();
        if (done) {
          break;
        }
        hush();
        const parsed = sseFrames(text + decoder.decode(value, { stream: true }));
        text = parsed.rest;
        for (const frame of parsed.frames) {
          if (frame.event === 'ready') {
            ready = true;
            window.clearTimeout(late);
            this.set('live');
            this.emit({ type: 'resync' });
          } else if (frame.event === 'resync') {
            this.emit({ type: 'resync' });
          } else if (frame.event === 'tickets') {
            const changes = parseChanges(frame.data);
            if (changes.length > 0) {
              this.emit({ type: 'changes', changes });
            }
          }
        }
      }
      void reader.cancel().catch(() => undefined);
    } catch {
      controller.abort();
    } finally {
      window.clearTimeout(late);
      window.clearTimeout(silence);
      if (this.controller === controller) {
        this.controller = null;
      }
    }
    if (!ready) {
      return buffered ? 'buffered' : 'failed';
    }
    return Date.now() - opened >= HEALTHY ? 'healthy' : 'short';
  }
}

const feeds = new Map<string, Feed>();

function feedFor(url: string): Feed {
  let feed = feeds.get(url);
  if (!feed) {
    feed = new Feed(url);
    feeds.set(url, feed);
  }
  return feed;
}

export function useLive(url: string | null, onEvent: (event: LiveEvent) => void): LiveState {
  const handler = useRef(onEvent);
  const [state, setState] = useState<LiveState>(() => (url ? feedFor(url).state : 'down'));
  useEffect(() => {
    handler.current = onEvent;
  });
  useEffect(() => {
    if (!url) {
      return undefined;
    }
    const feed = feedFor(url);
    setState(feed.state);
    const unwatch = feed.watch(setState);
    const unsubscribe = feed.subscribe((event) => handler.current(event));
    return () => {
      unwatch();
      unsubscribe();
    };
  }, [url]);
  return url ? state : 'down';
}

export function usePoke(run: () => void, wait = 250): () => void {
  const latest = useRef(run);
  const handle = useRef<Poke | null>(null);
  useEffect(() => {
    latest.current = run;
  });
  useEffect(() => {
    const poke = onSight(() => latest.current(), wait, document);
    handle.current = poke;
    return () => {
      poke.cancel();
      if (handle.current === poke) {
        handle.current = null;
      }
    };
  }, [wait]);
  return useCallback(() => handle.current?.poke(), []);
}

export function useSerial(run: () => Promise<unknown>): () => Promise<void> {
  const latest = useRef(run);
  useEffect(() => {
    latest.current = run;
  });
  const [go] = useState(() => serial(() => latest.current()));
  return go;
}

export function useEvery(on: boolean, every: number, run: () => void): void {
  const latest = useRef(run);
  useEffect(() => {
    latest.current = run;
  });
  useEffect(() => {
    if (!on) {
      return undefined;
    }
    const tick = () => {
      if (document.visibilityState === 'visible') {
        latest.current();
      }
    };
    const timer = window.setInterval(tick, every);
    document.addEventListener('visibilitychange', tick);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', tick);
    };
  }, [on, every]);
}
