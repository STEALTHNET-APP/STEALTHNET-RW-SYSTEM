import { money, type Money } from '../../lib/format';

export type FromMainRow = { label: string; now: string; after: string };

export type FromMainPlan = {
  ready: boolean;
  tooMuch: boolean;
  limit: string;
  rows: FromMainRow[];
};

export function fromMainPlan(main: Money, referral: Money, minor: number | null): FromMainPlan {
  const tooMuch = minor !== null && minor > main.minor;
  const shift = minor !== null && !tooMuch ? minor : null;
  const after = (value: Money, delta: number) => (shift === null ? '—' : money({ ...value, minor: value.minor + delta }));
  return {
    ready: shift !== null,
    tooMuch,
    limit: tooMuch
      ? `Больше, чем на основном балансе: можно до ${money(main)}`
      : main.minor > 0
        ? `Можно перевести до ${money(main)}`
        : 'На основном балансе нет денег',
    rows: [
      { label: 'Основной', now: money(main), after: after(main, -(shift ?? 0)) },
      { label: 'Реферальный', now: money(referral), after: after(referral, shift ?? 0) },
    ],
  };
}
