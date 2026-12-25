import { useEffect, useMemo, useSyncExternalStore } from 'react';
import { api } from './api';
import { EXT_MODULES, type ExtButton, type ModuleCard } from './extModules';
import { t } from './i18n';
import { readStored, writeStored } from './theme';

const FRESH = 60_000;
const RETRY = 30_000;
const PATIENCE = 2_000;
const PLAIN: ModuleCard = { visible: true, label: null, status: null, progress: null };

type Seen = { visible: boolean; label?: string; locale?: string };

export type CardsIo = {
  ask: (module: string) => Promise<ModuleCard>;
  read: () => string | null;
  write: (value: string) => void;
  now: () => number;
  later: (run: () => void, ms: number) => void;
};

function seenFrom(raw: string | null, client: number): Map<string, Seen> {
  try {
    const saved = JSON.parse(raw ?? 'null') as { client?: unknown; modules?: unknown } | null;
    if (saved?.client === client && Array.isArray(saved.modules)) {
      return new Map(saved.modules.filter((entry): entry is [string, Seen] => Array.isArray(entry) && typeof entry[0] === 'string' && typeof (entry[1] as Seen | null)?.visible === 'boolean'));
    }
  } catch {
    return new Map();
  }
  return new Map();
}

export function statusText(card: ModuleCard): string | undefined {
  return card.status ?? (card.progress ? t('{value} из {max}', { value: card.progress.value, max: card.progress.max }) : undefined);
}

export class ModuleCards {
  private readonly client: number;
  private readonly io: CardsIo;
  private readonly shown = new Map<string, boolean>();
  private readonly cards = new Map<string, { card: ModuleCard; until: number }>();
  private readonly flying = new Set<string>();
  private readonly hot = new WeakSet<ExtButton>();
  private readonly listeners = new Set<() => void>();
  private readonly seen: Map<string, Seen>;
  private turn = 0;

  constructor(client: number, io: CardsIo) {
    this.client = client;
    this.io = io;
    this.seen = seenFrom(io.read(), client);
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  version = (): number => this.turn;

  private tell() {
    this.turn += 1;
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  private keep(module: string, locale: string, card: ModuleCard) {
    this.cards.set(`${locale}:${module}`, { card, until: this.io.now() + FRESH });
    const next: Seen = { visible: card.visible, ...(card.label ? { label: card.label, locale } : {}) };
    if (JSON.stringify(this.seen.get(module)) !== JSON.stringify(next)) {
      this.seen.set(module, next);
      this.io.write(JSON.stringify({ client: this.client, modules: [...this.seen] }));
    }
  }

  private take(button: ExtButton, locale: string) {
    if (button.card && !this.hot.has(button)) {
      this.hot.add(button);
      this.keep(button.module, locale, button.card);
      if (!this.shown.has(button.module)) {
        this.shown.set(button.module, button.card.visible);
      }
    }
    const seen = this.seen.get(button.module);
    if (seen && !this.shown.has(button.module)) {
      this.shown.set(button.module, seen.visible);
    }
  }

  merge(buttons: ExtButton[], wanted: string[], locale: string): ExtButton[] {
    return buttons.flatMap((button): ExtButton[] => {
      if (!button.asks || !wanted.includes(button.module)) {
        return [button];
      }
      this.take(button, locale);
      const shown = this.shown.get(button.module);
      if (shown === undefined) {
        return [{ ...button, pending: true }];
      }
      if (!shown) {
        return [];
      }
      const card = this.cards.get(`${locale}:${button.module}`)?.card;
      const seen = this.seen.get(button.module);
      const label = card ? card.label : seen?.locale === locale ? seen.label : null;
      return [{ ...button, ...(label ? { button: label, named: true } : {}), value: card ? statusText(card) : undefined }];
    });
  }

  refresh(buttons: ExtButton[], wanted: string[], locale: string, unknownOnly = false) {
    for (const button of buttons) {
      const { module } = button;
      const key = `${locale}:${module}`;
      if (!button.asks || !wanted.includes(module)) {
        continue;
      }
      this.take(button, locale);
      if (this.flying.has(key) || (unknownOnly && this.shown.has(module)) || (this.cards.get(key)?.until ?? -Infinity) > this.io.now()) {
        continue;
      }
      this.flying.add(key);
      this.io
        .ask(module)
        .then(
          (card) => {
            this.keep(module, locale, card);
            return card.visible;
          },
          () => {
            this.cards.set(key, { card: PLAIN, until: this.io.now() + RETRY });
            return true;
          },
        )
        .then((visible) => {
          this.flying.delete(key);
          if (!this.shown.has(module)) {
            this.shown.set(module, visible);
          }
          this.tell();
        });
      if (!this.shown.has(module)) {
        this.io.later(() => {
          if (!this.shown.has(module)) {
            this.shown.set(module, true);
            this.tell();
          }
        }, PATIENCE);
      }
    }
  }

  stale() {
    for (const entry of this.cards.values()) {
      entry.until = -Infinity;
    }
  }
}

let current: { key: string; cards: ModuleCards } | null = null;

function cardsOf(place: string, client: number): ModuleCards {
  const key = `${place}:${client}`;
  if (current?.key !== key) {
    const stored = `sn.modules.${place}`;
    const cards = new ModuleCards(client, {
      ask: (module) => api<ModuleCard>(`${EXT_MODULES}/${encodeURIComponent(module)}/status`),
      read: () => readStored(stored),
      write: (value) => writeStored(stored, value),
      now: () => Date.now(),
      later: (run, ms) => void window.setTimeout(run, ms),
    });
    current = { key, cards };
  }
  return current.cards;
}

const quiet = () => () => undefined;
const still = () => 0;

export function useModuleCards(place: 'mini' | 'cabinet', buttons: ExtButton[], wanted: string[], who: { client: number; locale: string } | null, path: string): ExtButton[] {
  const asking = who !== null && buttons.some((button) => button.asks && wanted.includes(button.module));
  const cards = asking ? cardsOf(place, who.client) : null;
  const locale = who?.locale ?? '';
  const names = wanted.join();
  const turn = useSyncExternalStore(cards?.subscribe ?? quiet, cards?.version ?? still);
  useEffect(() => {
    if (!cards) {
      return;
    }
    const list = names.split(',');
    cards.refresh(buttons, list, locale, path.includes('/m/'));
    const back = (event: PageTransitionEvent) => {
      if (event.persisted) {
        cards.stale();
        cards.refresh(buttons, list, locale);
      }
    };
    window.addEventListener('pageshow', back);
    return () => window.removeEventListener('pageshow', back);
  }, [cards, buttons, names, locale, path]);
  return useMemo(() => (cards ? cards.merge(buttons, names.split(','), locale) : buttons), [cards, buttons, names, locale, turn]);
}
