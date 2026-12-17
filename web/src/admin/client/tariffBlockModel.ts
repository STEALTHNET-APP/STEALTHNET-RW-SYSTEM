import { count, dateLong } from '../../lib/format';

export const REASON_MAX = 300;

export type HeldTariff = { id: number; expire_at: string | null; autorenew: boolean; contract: string | null };

export type TariffBlock = {
  tariff_id: number;
  tariff: string;
  reason: string | null;
  admin: string | null;
  created_at: string;
  subscriptions: HeldTariff[];
  invoices: number;
};

export type BlocksView = {
  blocks: TariffBlock[];
  tariffs: Array<{ id: number; name: string; on_sale: boolean }>;
};

export function freeTariffs(view: BlocksView): BlocksView['tariffs'] {
  return view.tariffs.filter((tariff) => !view.blocks.some((block) => block.tariff_id === tariff.id));
}

export function reasonProblem(reason: string): string | null {
  return /[<>]/.test(reason) ? 'Уберите знаки < и >: клиент увидит причину как есть' : null;
}

export function madeText(block: TariffBlock): string {
  return [block.admin, dateLong(block.created_at)].filter(Boolean).join(', ');
}

export function contractText(held: HeldTariff): string | null {
  return held.contract ? `Подписку продлевает ${held.contract}: запрет списания не остановит. Чтобы клиент больше не платил, отмените автопродление.` : null;
}

export function blockNotes(block: TariffBlock): string[] {
  const notes: string[] = [];
  for (const held of block.subscriptions) {
    if (held.contract) {
      continue;
    }
    const until = held.expire_at ? ` до ${dateLong(held.expire_at)}` : '';
    notes.push(held.autorenew ? `Подписка на этом тарифе работает${until}, автопродление деньги не спишет.` : `Подписка на этом тарифе работает${until}, продлить её клиент не сможет.`);
  }
  if (block.invoices > 0) {
    notes.push(`${count(block.invoices, 'неоплаченный счёт', 'неоплаченных счёта', 'неоплаченных счетов')} на этот тариф: если клиент оплатит, подписка выдастся.`);
  }
  return notes;
}

export function blockedText(names: string[]): string {
  return names.length === 1 ? `Тариф «${names[0]}» запрещён клиенту` : `Запрещено клиенту: ${count(names.length, 'тариф', 'тарифа', 'тарифов')}`;
}
