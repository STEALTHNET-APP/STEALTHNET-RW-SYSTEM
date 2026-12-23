export type PhoneMethod = { needs_phone?: boolean } | null | undefined;

export function wantsPhone(method: PhoneMethod): boolean {
  return !!method?.needs_phone;
}

export function phoneNumber(raw: string): string | null {
  const value = raw.trim();
  if (!/^\+?[\d\s().\-\u2010-\u2014]+$/.test(value)) {
    return null;
  }
  const digits = value.replace(/\D/g, '');
  const international = value.startsWith('+');
  const national = digits.length === 11 && (digits[0] === '7' || (digits[0] === '8' && !international)) ? digits.slice(1) : digits.length === 10 && !international ? digits : '';
  return national.startsWith('9') ? `+7${national}` : null;
}
