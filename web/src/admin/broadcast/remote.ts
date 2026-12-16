import type { Image } from './model';

export type BotRef = { id: number; username: string | null; name: string | null; primary: boolean };

export type Asked = { id: string; bot: BotRef; link: string; expires_at: string };

export type RequestState = 'waiting' | 'opened' | 'done' | 'expired';

export type RequestNote = 'file' | 'gif' | 'other';

export type RequestView = { id: string; state: RequestState; note: RequestNote | null; image: Image | null; expires_at: string };

export type Kept = { asked: Asked; image: number | null };

export type Line = { text: string; tone: 'plain' | 'bad' };

const KEEP_MS = 12 * 3_600_000;

export const AWAITING = 'Видео ещё не пришло из Telegram. Дождитесь его или нажмите «Отменить» у видео';

export function botName(bot: BotRef): string {
  if (bot.username) {
    return `@${bot.username}`;
  }
  return bot.name ? `«${bot.name}»` : 'основной бот';
}

function ofBot(bot: BotRef): string {
  return !bot.username && !bot.name ? 'основного бота' : botName(bot);
}

export function lackingLine(without: BotRef[], automatic: boolean): string {
  const names = without.map(ofBot);
  const last = names.pop();
  const listed = names.length > 0 ? `${names.join(', ')} и ${last}` : last;
  const outcome = automatic ? `через ${names.length > 0 ? 'них' : 'него'} уйдёт только текст с кнопками` : 'рассылка не начнётся';
  return `Доступ к файлам у каждого бота свой. Пока видео нет у ${listed}, ${outcome}.`;
}

export function reachable(bots: BotRef[]): BotRef[] {
  return bots.filter((bot) => bot.username !== null);
}

export function lacking(image: Pick<Image, 'telegram' | 'bots'> | null, bots: BotRef[]): BotRef[] {
  return image?.telegram ? bots.filter((bot) => !image.bots.includes(bot.id)) : [];
}

export function holder(image: Pick<Image, 'telegram' | 'bots'> | null, bots: BotRef[]): BotRef | null {
  return image?.telegram ? (bots.find((bot) => image.bots.includes(bot.id)) ?? null) : null;
}

export function stateLine(state: RequestState, note: RequestNote | null): Line {
  if (state === 'expired') {
    return { text: 'Ссылка устарела, а видео так и не пришло', tone: 'bad' };
  }
  if (note === 'file') {
    return { text: 'Пришёл файл, а не видео. Отправьте ролик ещё раз как видео', tone: 'bad' };
  }
  if (note === 'gif') {
    return { text: 'Telegram сделал из ролика GIF: в нём нет звука. Отмените и загрузите его кнопкой «Загрузить файл»', tone: 'bad' };
  }
  if (note === 'other') {
    return { text: 'Пришёл другой ролик: не совпала длительность. Перешлите то же видео', tone: 'bad' };
  }
  return state === 'opened'
    ? { text: 'Бот ждёт ролик. Большое видео загружается несколько минут', tone: 'plain' }
    : { text: 'Ждём, когда вы откроете бота', tone: 'plain' };
}

function isBot(value: unknown): value is BotRef {
  return typeof value === 'object' && value !== null && typeof (value as BotRef).id === 'number';
}

export function readKept(raw: string | null, now: number): Kept | null {
  if (!raw) {
    return null;
  }
  try {
    const value = JSON.parse(raw) as Partial<Kept>;
    const asked = value.asked;
    const image = value.image ?? null;
    if (!asked || typeof asked.id !== 'string' || typeof asked.link !== 'string' || !isBot(asked.bot)) {
      return null;
    }
    if (!asked.link.startsWith('https://t.me/') || (image !== null && typeof image !== 'number')) {
      return null;
    }
    const until = Date.parse(asked.expires_at);
    return Number.isNaN(until) || until + KEEP_MS < now ? null : { asked, image };
  } catch {
    return null;
  }
}
