import { useSyncExternalStore } from 'react';
import { readStored, writeStored } from '../theme';
import { servedVisits } from './address';

export type Answer = 'yes' | 'no' | null;
type State = { answer: Answer; asking: boolean };

const KEY = 'sn.visits';
const listeners = new Set<() => void>();

export const VISITS = typeof document === 'undefined' ? null : servedVisits(document);

function stored(): Answer {
  const value = readStored(KEY);
  return value === 'yes' || value === 'no' ? value : null;
}

let state: State = { answer: VISITS?.ask ? stored() : null, asking: false };

function put(next: State): void {
  state = next;
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useConsent(): State {
  return useSyncExternalStore(subscribe, () => state);
}

export function answerVisits(answer: 'yes' | 'no'): void {
  writeStored(KEY, answer);
  put({ answer, asking: false });
}

export function askAgain(): void {
  put({ ...state, asking: true });
}
