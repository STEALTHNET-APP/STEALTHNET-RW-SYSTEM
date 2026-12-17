import { dateLong, NBSP, timeHM } from './format';
import { t } from './i18n';

export type LeftoverNote = { bytes: number; burned: boolean; until: string };

export function momentText(iso: string): string {
  return `${dateLong(iso)}, ${timeHM(iso)}`;
}

export function pausedUntil(from: string | null | undefined, sameCategory: boolean | null, trial: boolean, now = Date.now()): string | null {
  return from && sameCategory === true && !trial && Date.parse(from) > now ? from : null;
}

export function leftoverText(note: LeftoverNote | null | undefined, size: (bytes: number) => string): string | null {
  if (!note) {
    return null;
  }
  const traffic = size(note.bytes).replace(' ', NBSP);
  return note.burned
    ? t('Подписка закончилась, поэтому остаток трафика {traffic} не перенесётся.', { traffic })
    : t('Оплатите до {date}, иначе остаток трафика {traffic} сгорит.', { date: momentText(note.until), traffic });
}
