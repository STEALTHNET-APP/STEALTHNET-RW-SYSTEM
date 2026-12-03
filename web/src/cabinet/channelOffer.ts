import { useState } from 'react';
import { api, ApiError } from '../lib/api';
import { moneyExact, type Money } from '../lib/format';
import { t } from '../lib/i18n';

export type ChannelBonusOffer = { amount: Money; name: string; url: string };

type Claim = { result: 'granted'; amount: Money } | { result: 'outside' | 'unknown' | 'received' | 'unavailable' };

export type BonusCard = {
  offer: ChannelBonusOffer;
  done: string | null;
  problem: string | null;
  busy: boolean;
  claim: () => void;
  hide: () => void;
};

export function bonusTitle(offer: ChannelBonusOffer): string {
  return t('{amount} за подписку на канал', { amount: moneyExact(offer.amount) });
}

export function bonusText(offer: ChannelBonusOffer): string {
  return t('Подпишитесь на наш канал «{name}» и нажмите «Получить» — начислим {amount} на баланс.', {
    name: offer.name,
    amount: moneyExact(offer.amount),
  });
}

export function claimLabel(offer: ChannelBonusOffer): string {
  return t('Получить {amount}', { amount: moneyExact(offer.amount) });
}

function unknownText(): string {
  return t('Сейчас не получается проверить подписку. Попробуйте ещё раз через несколько минут.');
}

function answerText(claim: Claim): { done: boolean; text: string } {
  switch (claim.result) {
    case 'granted':
      return { done: true, text: t('Подписка подтверждена, на баланс начислено {amount}.', { amount: moneyExact(claim.amount) }) };
    case 'received':
      return { done: true, text: t('Бонус за подписку уже начислен.') };
    case 'unavailable':
      return { done: true, text: t('Бонус за подписку сейчас не начисляется.') };
    case 'outside':
      return { done: false, text: t('Подписка пока не видна. Подпишитесь на канал и нажмите «Получить» ещё раз.') };
    default:
      return { done: false, text: unknownText() };
  }
}

export function useChannelBonus(current: ChannelBonusOffer | null | undefined, reload: () => unknown): BonusCard | null {
  const [kept, setKept] = useState<ChannelBonusOffer | null>(null);
  const [hidden, setHidden] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const offer = kept ?? current ?? null;
  if (!offer || hidden) {
    return null;
  }
  const claim = () => {
    if (busy) {
      return;
    }
    setBusy(true);
    setProblem(null);
    api<Claim>('/api/client/channel/bonus', { method: 'POST' })
      .then((answer) => {
        const { done: closed, text } = answerText(answer);
        if (!closed) {
          setProblem(text);
          return;
        }
        setKept(offer);
        setDone(text);
        void reload();
      })
      .catch((err: unknown) => setProblem(err instanceof ApiError ? err.message : unknownText()))
      .finally(() => setBusy(false));
  };
  const hide = () => {
    setHidden(true);
    if (kept) {
      return;
    }
    void api('/api/client/channel/bonus', { method: 'DELETE' })
      .catch(() => undefined)
      .then(() => reload());
  };
  return { offer, done, problem, busy, claim, hide };
}
