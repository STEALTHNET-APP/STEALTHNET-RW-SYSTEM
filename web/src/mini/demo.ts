import type { Money } from '../lib/format';
import type { Currency, Site } from '../lib/types';
import type { MiniDraft } from './config';
import type { Extras } from './sections';

export function demoExtras(draft: MiniDraft, site: Site, currency: Currency): Extras {
  const earned: Money = { minor: currency === 'RUB' ? 34_000 : 420, currency };
  return {
    referral: draft.off.includes('friends')
      ? null
      : {
          code: 'demo',
          bot_link: site.bot_username ? `https://t.me/${site.bot_username.replace(/^@/, '')}?start=demo` : null,
          invited: 2,
          earned,
          balance: { minor: 0, currency },
          levels: [draft.percent, ...(draft.levels ?? []).slice(1)],
          gift: draft.gift ? { ...draft.gift, received: 1, waiting: 0 } : null,
          first: draft.gift ? null : (draft.first ?? null),
          friend: draft.friend ?? null,
          withdrawals_enabled: false,
        },
    gifts: !draft.off.includes('gifts'),
    spins: draft.off.includes('roulette') ? null : 1,
    trial: !draft.off.includes('trial'),
    preparing: false,
    carryover: !draft.off.includes('carryover'),
    refreshTrial: async () => undefined,
  };
}
