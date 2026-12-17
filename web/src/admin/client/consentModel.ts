import { browserName, systemName } from '../report/text';

export type ConsentRecord = {
  at: string;
  channel: string;
  current: boolean;
  documents: Array<{ title: string; url: string | null }>;
  ip: string | null;
  user_agent: string | null;
};

export const CONSENTS_SHOWN = 2;

const PLACES: Record<string, string> = { site: 'на сайте', miniapp: 'в мини-приложении', bot: 'в боте' };

export function consentPlace(channel: string): string {
  return PLACES[channel] ?? 'в другом месте';
}

export function consentDevice(record: ConsentRecord): string | null {
  const browser = record.user_agent ? `${browserName(record.user_agent)}, ${systemName(record.user_agent)}` : null;
  const parts = [record.ip ? `IP ${record.ip}` : null, browser].filter(Boolean);
  return parts.length ? parts.join(' · ') : null;
}
