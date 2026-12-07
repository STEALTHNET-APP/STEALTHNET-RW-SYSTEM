import { count } from './format';
import { t } from './i18n';

export const PASSWORD_MIN = 10;
export const PASSWORD_MAX = 256;

export type PasswordHint = { text: string; bad: boolean };

function chars(n: number): string {
  return count(n, 'символ', 'символа', 'символов');
}

export function passwordSize(value: string): number {
  return Array.from(value).length;
}

export function passwordFits(value: string): boolean {
  const size = passwordSize(value);
  return size >= PASSWORD_MIN && size <= PASSWORD_MAX;
}

export function passwordHint(value: string, current?: string): PasswordHint {
  const size = passwordSize(value);
  if (size > PASSWORD_MAX) {
    return { text: t('Максимум {count}', { count: chars(PASSWORD_MAX) }), bad: true };
  }
  if (current && value === current) {
    return { text: t('Новый пароль совпадает с текущим'), bad: true };
  }
  return { text: t('Минимум {count}', { count: chars(PASSWORD_MIN) }), bad: size > 0 && size < PASSWORD_MIN };
}
