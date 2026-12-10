const LEAST = 6;
const SPARE = 3;

export function shortList<T>(items: T[], urgent: (item: T) => boolean, least = LEAST): T[] {
  const last = items.reduce((found, item, i) => (urgent(item) ? i + 1 : found), 0);
  const size = Math.max(least, last);
  return items.length - size > SPARE ? items.slice(0, size) : items;
}
