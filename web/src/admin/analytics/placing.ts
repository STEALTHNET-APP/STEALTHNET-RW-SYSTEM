import type { Point } from './model';

export type MarkKind = 'own' | 'broadcast' | 'price' | 'promotion' | 'payments' | 'nodes';
export type Mark = { day: string; kind: MarkKind; text: string; id?: number };

export const MARK_TEXT_MAX = 120;
const SHOWN = 4;
const TIP_GAP = 26;

export function inPeriod(marks: Mark[], from: string, to: string): Mark[] {
  return marks.filter((m) => m.day >= from && m.day <= to);
}

export function placeMarks(points: Point[], marks: Mark[]): Map<number, Mark[]> {
  const out = new Map<number, Mark[]>();
  if (!points.length) {
    return out;
  }
  for (const mark of [...marks].reverse()) {
    const after = points.findIndex((p) => p.at > mark.day);
    const index = after < 0 ? points.length - 1 : Math.max(0, after - 1);
    out.set(index, [...(out.get(index) ?? []), mark]);
  }
  return out;
}

export function shortList(marks: Mark[]): { shown: Mark[]; more: number } {
  return marks.length <= SHOWN + 1 ? { shown: marks, more: 0 } : { shown: marks.slice(0, SHOWN), more: marks.length - SHOWN };
}

export function tipLeft(center: number, tip: number, chart: number): number {
  const right = center + TIP_GAP;
  return right + tip <= chart ? right : Math.max(0, center - TIP_GAP - tip);
}

export function manyYears(from: string, to: string): boolean {
  return from.slice(0, 4) !== to.slice(0, 4);
}
