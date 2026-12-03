const TELEGRAM_MAX = 2 ** 52;
const DIGITS = /^\d{1,16}$/;

export type TelegramIds = { ids: number[]; bad: string | null };

export function telegramIds(text: string): TelegramIds {
  const ids: number[] = [];
  for (const part of text.split(/[\s,;]+/)) {
    if (part === '') {
      continue;
    }
    const id = DIGITS.test(part) ? Number(part) : NaN;
    if (!(id > 0 && id < TELEGRAM_MAX)) {
      const shown = [...part].length > 20 ? `${[...part].slice(0, 20).join('')}…` : part;
      return { ids, bad: `«${shown}» не подходит: Telegram ID — только цифры, например 123456789` };
    }
    if (!ids.includes(id)) {
      ids.push(id);
    }
  }
  return { ids, bad: null };
}

export function telegramText(ids: number[]): string {
  return ids.join(', ');
}

export function telegramProblem(text: string, max: number): string | null {
  const parsed = telegramIds(text);
  if (parsed.bad) {
    return parsed.bad;
  }
  return parsed.ids.length > max ? `Не больше ${max} Telegram ID, сейчас ${parsed.ids.length}` : null;
}

export function sameTelegram(a: string, b: string): boolean {
  const left = telegramIds(a);
  const right = telegramIds(b);
  if (left.bad || right.bad) {
    return a.trim() === b.trim();
  }
  return telegramText(left.ids) === telegramText(right.ids);
}
