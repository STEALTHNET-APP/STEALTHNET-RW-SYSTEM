import type { ClientCard } from './types';

const NAMED = new Set(['google', 'apple', 'clerk']);

export function personTitle(card: Pick<ClientCard, 'identities' | 'login_name'> & { client: { id: number } }, remna: string | null): string {
  const tg = card.identities.find((i) => i.kind === 'telegram');
  const full = [tg?.meta?.first_name, tg?.meta?.last_name]
    .map((part) => (part ?? '').trim())
    .filter(Boolean)
    .join(' ');
  if (full) {
    return full;
  }
  if (tg) {
    return `id ${tg.value}`;
  }
  const signed = card.identities.find((i) => NAMED.has(i.kind) && i.meta?.name?.trim())?.meta?.name?.trim();
  const email = card.identities.find((i) => i.kind === 'email')?.value.split('@')[0]?.trim();
  return signed || email || card.login_name?.trim() || remna || `Клиент ${card.client.id}`;
}
