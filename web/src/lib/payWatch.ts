import type { PaymentProgress } from '../cabinet/payments';

export type PayStage = 'waiting' | 'paid' | 'late' | 'failed' | 'ready';

export type PayWatch = { id: string; stage: PayStage };

export type PayState = PayStage | 'review';

export type PayAnswer = Pick<PaymentProgress, 'status' | 'order_status' | 'subscription_id'>;

export type PaySource = {
  ask: (id: string) => Promise<PayAnswer>;
  settle: (subscriptionId: number | null) => Promise<void>;
  tell: (stage: PayStage) => void;
  page: Pick<Document, 'visibilityState' | 'addEventListener' | 'removeEventListener'>;
};

type Timer = ReturnType<typeof setTimeout> | undefined;

export const PAY_PACE: Record<Exclude<PayStage, 'ready'>, number> = { waiting: 4_000, paid: 700, late: 5_000, failed: 5_000 };

export const PAY_PATIENCE = 12_000;

export const PAY_WATCH_LIFE = 2 * 3_600_000;

export const PAY_WATCHES = 4;

export function firstStage(paid: boolean): 'waiting' | 'paid' {
  return paid ? 'paid' : 'waiting';
}

export function payAccepted(watch: PayWatch): boolean {
  return watch.stage === 'paid' || watch.stage === 'late';
}

export function payTaken(stage: PayStage | null): boolean {
  return stage === 'paid' || stage === 'late' || stage === 'ready';
}

export function stageOf(watches: PayWatch[], ids: string[]): PayStage | null {
  const stages = ids.flatMap((id) => watches.filter((watch) => watch.id === id).map((watch) => watch.stage));
  return (['ready', 'paid', 'late'] as const).find((stage) => stages.includes(stage)) ?? stages.at(-1) ?? null;
}

export function nextStage(stage: PayStage, answer: Pick<PayAnswer, 'status' | 'order_status'>): PayStage {
  switch (answer.order_status) {
    case 'fulfilled':
      return 'ready';
    case 'review':
      return 'late';
    case 'canceled':
    case 'refunded':
      return 'failed';
    default:
      return answer.status === 'paid' && stage !== 'late' ? 'paid' : stage;
  }
}

export function payState(answer: Pick<PayAnswer, 'status' | 'order_status'>, stage: PayStage | null): PayState {
  if (stage !== null && stage !== 'waiting') {
    return stage;
  }
  return answer.order_status === 'review' ? 'review' : nextStage('waiting', answer);
}

export function followPay(id: string, paid: boolean, source: PaySource): () => void {
  const { page } = source;
  const end = Date.now() + PAY_WATCH_LIFE;
  let stage: PayStage = firstStage(paid);
  let round = 0;
  let next: Timer;
  let patience: Timer;

  const hold = () => {
    clearTimeout(patience);
    if (stage === 'paid') {
      patience = setTimeout(() => turn('late'), PAY_PATIENCE);
    }
  };

  const turn = (to: PayStage) => {
    if (to !== stage) {
      stage = to;
      hold();
      source.tell(to);
    }
  };

  const check = async () => {
    clearTimeout(next);
    if (stage === 'ready' || (stage !== 'paid' && page.visibilityState !== 'visible')) {
      return;
    }
    const mine = ++round;
    const answer = await source.ask(id).catch(() => null);
    if (answer && mine === round) {
      const to = nextStage(stage, answer);
      if (to !== 'ready') {
        turn(to);
      } else {
        turn(stage === 'late' ? 'late' : 'paid');
        const shown = await source.settle(answer.subscription_id).then(
          () => true,
          () => false,
        );
        if (shown && mine === round) {
          turn('ready');
          return;
        }
      }
    }
    if (mine === round && Date.now() < end) {
      next = setTimeout(() => void check(), PAY_PACE[stage]);
    }
  };

  const seen = () => {
    if (page.visibilityState === 'visible') {
      hold();
      void check();
    }
  };

  hold();
  next = setTimeout(() => void check(), PAY_PACE[stage]);
  page.addEventListener('visibilitychange', seen);
  return () => {
    round += 1;
    clearTimeout(next);
    clearTimeout(patience);
    page.removeEventListener('visibilitychange', seen);
  };
}

export type PayFollow = { follow: (id: string, paid: boolean) => void; drop: (id: string) => void; close: () => void };

export function followPays(source: Omit<PaySource, 'tell'>, show: (watches: PayWatch[]) => void): PayFollow {
  const stops = new Map<string, () => void>();
  let watches: PayWatch[] = [];

  const put = (next: PayWatch[]) => {
    for (const [id, stop] of stops) {
      if (!next.some((watch) => watch.id === id)) {
        stop();
        stops.delete(id);
      }
    }
    watches = next;
    show(next);
  };

  return {
    follow: (id, paid) => {
      put([...watches.filter((watch) => watch.id !== id).slice(1 - PAY_WATCHES), { id, stage: firstStage(paid) }]);
      stops.get(id)?.();
      stops.set(
        id,
        followPay(id, paid, { ...source, tell: (stage) => put(watches.map((watch) => (watch.id === id ? { id, stage } : watch))) }),
      );
    },
    drop: (id) => put(watches.filter((watch) => watch.id !== id)),
    close: () => put([]),
  };
}
