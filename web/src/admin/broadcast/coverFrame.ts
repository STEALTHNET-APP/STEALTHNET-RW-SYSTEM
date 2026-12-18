import { clock } from './files';

export const COVER_WIDTH = 1280;

export const COVER_QUALITY = 0.86;

export function firstFrame(duration: number | null): number {
  const total = Math.max(0, duration ?? 0);
  return total >= 2 ? 1 : total / 2;
}

export function coverAt(at: number, duration: number | null): number {
  const total = Math.max(0, duration ?? 0);
  if (!Number.isFinite(at) || at < 0) {
    return 0;
  }
  return Math.min(at, total);
}

export function coverSize(width: number, height: number): { width: number; height: number } {
  if (width <= 0 || height <= 0) {
    return { width: 0, height: 0 };
  }
  const scale = Math.min(1, COVER_WIDTH / width);
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

export function coverLine(at: number | null, duration: number | null): string {
  return at === null ? 'Своя картинка' : `Кадр ${clock(at)} из ${clock(duration)}`;
}

export function savedAt(posterAt: number | null | undefined): number | null {
  return posterAt === null || posterAt === undefined ? null : posterAt / 1000;
}

export function atQuery(at: number | null): string {
  return at === null ? '' : `?at=${Math.max(0, Math.round(at * 1000))}`;
}
