import type { CardBot, CardBots } from './types';

export function botTitle(bot: CardBot): string {
  const name = bot.username ? `${bot.name} (@${bot.username.replace(/^@/, '')})` : bot.name;
  return bot.removed ? `${name}, удалён из панели` : name;
}

export function cameFrom(bots: CardBots, source: string): string | null {
  if (bots.first) {
    return botTitle(bots.first);
  }
  return source === 'bot' || source === 'miniapp' ? 'не записан' : null;
}
