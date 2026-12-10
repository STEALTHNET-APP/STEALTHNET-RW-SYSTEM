export type Source = { name: string; links: number };

export type Form = { name: string; telegramId: string; sources: string[] };

export function choices(all: Source[], own: string[]): Array<{ name: string; links: number | null }> {
  const gone = own.filter((name) => !all.some((s) => s.name === name));
  return [...all, ...gone.map((name) => ({ name, links: null }))];
}

export function flipped(list: string[], name: string): string[] {
  return list.includes(name) ? list.filter((x) => x !== name) : [...list, name];
}

export function telegramId(raw: string): number | null {
  const text = raw.replace(/\s+/g, '');
  if (!/^[1-9]\d{0,15}$/.test(text)) {
    return null;
  }
  const id = Number(text);
  return Number.isSafeInteger(id) ? id : null;
}

export function ready(form: Form): boolean {
  return form.name.trim().length > 0 && form.sources.length > 0 && telegramId(form.telegramId) !== null;
}
