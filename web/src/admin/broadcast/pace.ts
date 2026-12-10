import { plural } from '../../lib/format';

const NBSP = ' ';

export function long(minutes: number): string {
  const whole = Math.max(1, Math.ceil(minutes));
  if (whole < 60) {
    return `${whole}${NBSP}${plural(whole, 'минуту', 'минуты', 'минут')}`;
  }
  const hours = Math.round(whole / 60);
  if (hours < 48) {
    return `${hours}${NBSP}${plural(hours, 'час', 'часа', 'часов')}`;
  }
  const days = Math.round(hours / 24);
  return `${days}${NBSP}${plural(days, 'день', 'дня', 'дней')}`;
}

export function pace(minutes: number, every: number): string {
  return minutes <= every ? `в ближайшие ${long(every)}` : `постепенно, примерно за ${long(minutes)}`;
}
