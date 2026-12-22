import type { Answer } from '../../lib/api';
import type { ScreenDraft } from './screenDraft';

const MINUTE = 60_000;
const APP = {
  id: 'happ',
  name: 'Happ',
  icon: null,
  link: 'https://example.com/add',
  opens: true,
  install: [{ label: { ru: 'App Store', en: 'App Store' }, url: 'https://example.com/ios' }],
};
const PLATFORMS = ['ios', 'android', 'windows', 'macos', 'linux'];

function invoice(currency: string) {
  return {
    status: 'pending',
    provider: 'gram',
    amount: { minor: currency === 'RUB' ? 49_900 : 699, currency },
    expires_at: new Date(Date.now() + 24 * MINUTE).toISOString(),
    gram: {
      amount: '4.18',
      nano: '4180000000',
      address: 'UQ-example-address',
      comment: 'EXAMPLE-1',
      ton_link: 'https://example.com/pay/example-1',
      tonkeeper_link: 'https://example.com/pay/example-1',
    },
    back: { bot: null, cabinet: '/cabinet' },
    locale: 'ru',
  };
}

export function demoAnswer({ site, theme }: Pick<ScreenDraft, 'site' | 'theme'>): Answer {
  return async (path) => {
    if (path === '/api/public/site') {
      return { ...site, appearance: { ...site.appearance, client_theme: theme }, languages: { list: ['ru'], default: 'ru' } };
    }
    if (path === '/api/public/connect-link') {
      return { locale: 'ru', subscription_url: 'https://example.com/sub/demo', apps: Object.fromEntries(PLATFORMS.map((name) => [name, [APP]])) };
    }
    if (path.startsWith('/api/public/pay/')) {
      return invoice(site.currency);
    }
    throw new Error(path);
  };
}
