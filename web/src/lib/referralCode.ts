export const REFERRAL_CODE_MIN = 4;
export const REFERRAL_CODE_MAX = 32;

const CODE = new RegExp(`^[A-Z0-9]{${REFERRAL_CODE_MIN},${REFERRAL_CODE_MAX}}$`);

export function cleanReferralCode(raw: unknown): string | null {
  if (typeof raw !== 'string') {
    return null;
  }
  const code = raw
    .trim()
    .replace(/[-_]/g, '')
    .replace(/[a-z]/g, (letter) => letter.toUpperCase());
  return CODE.test(code) ? code : null;
}
