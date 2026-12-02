export const PROMO_CODE_RULE = 'От 3 до 32 знаков: латинские или русские буквы, цифры, «-» и «_»';

const CODE = /^[A-Z0-9А-ЯЁ_-]{3,32}$/u;

export function cleanPromoCode(raw: string): string | null {
  const code = raw.trim().toUpperCase();
  return CODE.test(code) ? code : null;
}
