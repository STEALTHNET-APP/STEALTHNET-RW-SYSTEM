export type SavedCard = { id: number; provider: string; title: string };

export type CardsState = { items: SavedCard[]; ask: number | null; busy: boolean; error: string | null; done: boolean };

export type CardsEvent =
  | { kind: 'loaded'; items: SavedCard[] }
  | { kind: 'ask'; id: number | null }
  | { kind: 'start' }
  | { kind: 'unlinked'; id: number }
  | { kind: 'gone' }
  | { kind: 'failed'; error: string };

export const NO_CARDS: CardsState = { items: [], ask: null, busy: false, error: null, done: false };

export function cardsStep(state: CardsState, event: CardsEvent): CardsState {
  switch (event.kind) {
    case 'loaded':
      return { ...state, items: event.items, ask: event.items.some((item) => item.id === state.ask) ? state.ask : null };
    case 'ask':
      return { ...state, ask: event.id, error: null, done: false };
    case 'start':
      return { ...state, busy: true, error: null };
    case 'unlinked':
      return { ...state, items: state.items.filter((item) => item.id !== event.id), ask: null, busy: false, done: true };
    case 'gone':
      return { ...state, ask: null, busy: false };
    case 'failed':
      return { ...state, busy: false, error: event.error };
  }
}
