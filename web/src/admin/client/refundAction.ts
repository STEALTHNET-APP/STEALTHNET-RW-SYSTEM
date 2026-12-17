export type Action = 'keep' | 'cut' | 'disable';

export function stopsByDefault(action: Action): boolean {
  return action !== 'keep';
}

export function stopField(offered: boolean, stop: boolean): { stop_autorenew?: boolean } {
  return offered ? { stop_autorenew: stop } : {};
}
