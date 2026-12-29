import { dateLong, money, timeHM, type Money } from '../../lib/format';
import { amountText, bought } from './history';
import type { Amount, OrderBrief } from './types';

export type Bonus = {
  at: string;
  level: number;
  amount: Money;
  granted: Money;
  reversed: Money;
  source: { percent: number; payment: { number: number; amount: Amount }; order: OrderBrief | null } | null;
};

export type BonusPage = { items: Bonus[]; next: number | null };

export const BONUS_PAGE = 20;

export function bonusLine(bonus: Bonus): { when: string; what: string; back: string } {
  const what = bonus.source ? `${bought(bonus.source.order)}, ${amountText(bonus.source.payment.amount)} · ${bonus.source.percent}%` : 'Начислено до переноса';
  return {
    when: `${dateLong(bonus.at)}, ${timeHM(bonus.at)}`,
    what: bonus.level > 1 ? `${what} · уровень ${bonus.level}` : what,
    back: bonus.reversed.minor > 0 ? `Начислено ${money(bonus.granted)}, снято из-за возврата ${money(bonus.reversed)}` : '',
  };
}
