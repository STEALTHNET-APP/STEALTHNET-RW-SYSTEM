export type ReachState = 'unknown' | 'open' | 'blocked' | 'skipped';

export type ReachNode = {
  uuid: string;
  name: string;
  state: ReachState;
  since: string;
  checked_at: string | null;
  blocked_at: string | null;
  fails: number;
  problem: string | null;
  target: string | null;
};

export type ReachPoint = {
  checked_at: string | null;
  passed_at: string | null;
  problem: string | null;
  since: string | null;
  fails: number;
};

export type ReachStatusData = {
  via: 'proxy' | 'direct';
  proxy: string | null;
  every: number;
  fails_to_block: number;
  point: ReachPoint;
  nodes: ReachNode[];
};

export function reachStateText(node: Pick<ReachNode, 'state' | 'fails' | 'checked_at'>, limit: number): string {
  if (node.state === 'blocked') {
    return 'Недоступна из России';
  }
  if (node.state === 'skipped') {
    return 'Не проверяется';
  }
  if (node.fails > 0) {
    return `Не открылась ${node.fails} из ${limit} раз подряд`;
  }
  if (node.state === 'open') {
    return 'Открывается';
  }
  return node.checked_at ? 'Ждёт проверки' : 'Ещё не проверялась';
}
