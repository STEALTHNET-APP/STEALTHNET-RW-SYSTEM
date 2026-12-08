import { useEffect, useRef, useState } from 'react';
import { api, ApiError } from '../lib/api';
import { moneyExact, type Money } from '../lib/format';
import { t } from '../lib/i18n';

export type ChannelBonusOffer = { amount: Money; name: string; url: string; member: boolean };

export type Claim = { result: 'granted'; amount: Money } | { result: 'outside' | 'unknown' | 'received' | 'unavailable' };

export type BonusState = { done: string | null; problem: string | null; busy: boolean; outside: boolean };

export type BonusEvent =
  | { kind: 'start'; quiet: boolean }
  | { kind: 'answer'; claim: Claim; quiet: boolean }
  | { kind: 'failed'; text: string; quiet: boolean };

export type Watch = 'off' | 'opened' | 'away';

export type WatchEvent = 'follow' | 'leave' | 'back';

export type ReturnWatch = (leave: () => void, back: () => void) => () => void;

export type BonusCard = {
  offer: ChannelBonusOffer;
  done: string | null;
  problem: string | null;
  busy: boolean;
  subscribe: boolean;
  claim: () => void;
  follow: () => void;
  hide: () => void;
};

export const BONUS_START: BonusState = { done: null, problem: null, busy: false, outside: false };

export function bonusTitle(offer: ChannelBonusOffer): string {
  return t('{amount} за подписку на канал', { amount: moneyExact(offer.amount) });
}

export function bonusText(offer: ChannelBonusOffer, subscribe: boolean): string {
  const params = { name: offer.name, amount: moneyExact(offer.amount) };
  if (subscribe) {
    return t('Подпишитесь на наш канал «{name}» и нажмите «Получить» — начислим {amount} на баланс.', params);
  }
  return t('Вы уже в нашем канале «{name}». Нажмите «Получить» — начислим {amount} на баланс.', params);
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

export function bonusStep(state: BonusState, event: BonusEvent): BonusState {
  switch (event.kind) {
    case 'start':
      return { ...state, busy: true, problem: event.quiet ? state.problem : null };
    case 'answer': {
      const { done, text } = answerText(event.claim);
      if (done) {
        return { ...state, busy: false, done: text, problem: null };
      }
      return {
        ...state,
        busy: false,
        outside: state.outside || event.claim.result === 'outside',
        problem: event.quiet ? state.problem : text,
      };
    }
    default:
      return { ...state, busy: false, problem: event.quiet ? state.problem : event.text };
  }
}

export function showsSubscribe(offer: ChannelBonusOffer, state: BonusState): boolean {
  return !offer.member || state.outside;
}

export function watchStep(watch: Watch, event: WatchEvent): { watch: Watch; check: boolean } {
  if (event === 'follow') {
    return { watch: 'opened', check: false };
  }
  if (watch === 'off') {
    return { watch, check: false };
  }
  if (event === 'leave') {
    return { watch: 'away', check: false };
  }
  return watch === 'away' ? { watch: 'off', check: true } : { watch, check: false };
}

export function pageReturn(leave: () => void, back: () => void): () => void {
  const seen = () => (document.visibilityState === 'hidden' ? leave() : back());
  window.addEventListener('blur', leave);
  window.addEventListener('focus', back);
  document.addEventListener('visibilitychange', seen);
  return () => {
    window.removeEventListener('blur', leave);
    window.removeEventListener('focus', back);
    document.removeEventListener('visibilitychange', seen);
  };
}

export function useChannelBonus(
  current: ChannelBonusOffer | null | undefined,
  reload: () => unknown,
  returns: ReturnWatch = pageReturn,
): BonusCard | null {
  const [kept, setKept] = useState<ChannelBonusOffer | null>(null);
  const [hidden, setHidden] = useState(false);
  const [state, setState] = useState(BONUS_START);
  const watch = useRef<Watch>('off');
  const offer = kept ?? current ?? null;
  const send = (quiet: boolean) => {
    if (!offer || hidden || state.busy || state.done) {
      return;
    }
    setState((now) => bonusStep(now, { kind: 'start', quiet }));
    api<Claim>('/api/client/channel/bonus', { method: 'POST' })
      .then((claim) => {
        setState((now) => bonusStep(now, { kind: 'answer', claim, quiet }));
        if (answerText(claim).done) {
          setKept(offer);
          void reload();
        }
      })
      .catch((err: unknown) => {
        const text = err instanceof ApiError ? err.message : unknownText();
        setState((now) => bonusStep(now, { kind: 'failed', text, quiet }));
      });
  };
  const ask = useRef(send);
  useEffect(() => {
    ask.current = send;
  });
  useEffect(() => {
    const step = (event: WatchEvent) => {
      const next = watchStep(watch.current, event);
      watch.current = next.watch;
      if (next.check) {
        ask.current(true);
      }
    };
    return returns(() => step('leave'), () => step('back'));
  }, [returns]);
  if (!offer || hidden) {
    return null;
  }
  const hide = () => {
    setHidden(true);
    if (kept) {
      return;
    }
    void api('/api/client/channel/bonus', { method: 'DELETE' })
      .catch(() => undefined)
      .then(() => reload());
  };
  return {
    offer,
    done: state.done,
    problem: state.problem,
    busy: state.busy,
    subscribe: showsSubscribe(offer, state),
    claim: () => send(false),
    follow: () => {
      watch.current = watchStep(watch.current, 'follow').watch;
    },
    hide,
  };
}
