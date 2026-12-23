import { useSyncExternalStore } from 'react';

let holders = 0;
const listeners = new Set<() => void>();

function change(by: number): void {
  const before = holders > 0;
  holders += by;
  if (before !== holders > 0) {
    listeners.forEach((listener) => listener());
  }
}

export function highlightsOpen(): boolean {
  return holders > 0;
}

export function holdHighlights(): () => void {
  let held = true;
  change(1);
  return () => {
    if (held) {
      held = false;
      change(-1);
    }
  };
}

export function onHighlightsOpen(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useHighlightsOpen(): boolean {
  return useSyncExternalStore(onHighlightsOpen, highlightsOpen);
}
