import { useState } from 'react';
import { ApiError } from '../lib/api';
import type { CaptchaWidget } from '../lib/captcha';
import type { Site } from '../lib/types';

const HUMAN_CODES = ['antibot.captcha', 'antibot.failed', 'antibot.unavailable'];

export function useHuman(site: Site) {
  const [asked, setAsked] = useState(false);
  const [token, setToken] = useState<string | null>(null);
  const [round, setRound] = useState(0);
  const source = site.captcha_spare ?? site.captcha;
  const widget: CaptchaWidget | null = asked && source ? { provider: source.provider, site_key: source.site_key, action: 'signup' } : null;
  return {
    widget,
    round,
    ready: !widget || token !== null,
    body: widget && token ? { captcha: token } : {},
    setToken,
    refused: (err: unknown): boolean => {
      if (!(err instanceof ApiError) || !source || !HUMAN_CODES.includes(err.code)) {
        return false;
      }
      const first = !asked;
      setAsked(true);
      setToken(null);
      setRound((n) => n + 1);
      return first;
    },
  };
}
