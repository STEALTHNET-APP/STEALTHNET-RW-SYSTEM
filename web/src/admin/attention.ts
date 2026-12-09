const MARK = /^\(\d+\+?\)\s+/;

export function attentionCount(badges: Array<number | undefined>): number {
  return badges.reduce<number>((sum, value) => sum + (value && value > 0 ? Math.trunc(value) : 0), 0);
}

export function countedTitle(title: string, count: number): string {
  const base = title.replace(MARK, '');
  if (count <= 0) {
    return base;
  }
  return `(${count > 99 ? '99+' : count}) ${base}`;
}
