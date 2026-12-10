import type { Currency } from '../../lib/types';

export type ProviderFee = { base?: { percent: number; fixed_minor?: number } | null; methods?: Record<string, number> };

export type ProviderFees = Partial<Record<Currency, ProviderFee>>;

export type FeeForm = { percent: string; fixed: string; methods: Record<string, string> };

export type FeeBody = { percent: number | null; fixed_minor: number | null; methods: Record<string, number> };

export const NO_FEE: FeeForm = { percent: '', fixed: '', methods: {} };

const MAX_PERCENT = 5_000;
const MAX_FIXED = 1_000_000;

function hundredths(raw: string, max: number): number | null | 'wrong' {
  const clean = raw.replace(/[\s%]/g, '').replace(',', '.');
  if (!clean) {
    return null;
  }
  if (!/^\d+(\.\d{0,2})?$/.test(clean)) {
    return 'wrong';
  }
  const value = Math.round(Number(clean) * 100);
  return value <= max ? value : 'wrong';
}

export function feePercent(raw: string): number | null | 'wrong' {
  return hundredths(raw, MAX_PERCENT);
}

export function feeFixed(raw: string): number | null | 'wrong' {
  return hundredths(raw, MAX_FIXED);
}

export function feeText(value: number): string {
  return String(value / 100).replace('.', ',');
}

export function feeForm(fee: ProviderFee | undefined): FeeForm {
  const base = fee?.base;
  const fixed = base?.fixed_minor ?? 0;
  return {
    percent: base && (base.percent > 0 || fixed === 0) ? feeText(base.percent) : '',
    fixed: fixed ? feeText(fixed) : '',
    methods: Object.fromEntries(Object.entries(fee?.methods ?? {}).map(([code, percent]) => [code, feeText(percent)])),
  };
}

export function feeBody(form: FeeForm, known: string[]): FeeBody | null {
  const percent = feePercent(form.percent);
  const fixed = feeFixed(form.fixed);
  if (percent === 'wrong' || fixed === 'wrong') {
    return null;
  }
  const methods: Record<string, number> = {};
  for (const [code, raw] of Object.entries(form.methods)) {
    const value = feePercent(raw);
    if (value === 'wrong') {
      return null;
    }
    if (value !== null && known.includes(code)) {
      methods[code] = value;
    }
  }
  return { percent, fixed_minor: fixed, methods };
}
