export type ReceiptAnswer = 'no' | 'yes';
export type ReceiptStep = 'none' | 'ask' | 'declined' | 'email';
export type ReceiptMethod = { needs_email?: boolean; receipt_optional?: boolean } | null | undefined;
export type ReceiptOwner = { email?: string | null; receipt_email?: string | null };

export function wantsEmail(method: ReceiptMethod, me: ReceiptOwner, forced: boolean): boolean {
  return !me.email && (forced || !!method?.needs_email);
}

export function offersChoice(method: ReceiptMethod, me: ReceiptOwner, forced: boolean): boolean {
  return !forced && !me.email && !me.receipt_email && !!method?.needs_email && !!method?.receipt_optional;
}

export function receiptStep(method: ReceiptMethod, me: ReceiptOwner, forced: boolean, answer: ReceiptAnswer | null): ReceiptStep {
  if (!wantsEmail(method, me, forced)) {
    return 'none';
  }
  if (!offersChoice(method, me, forced) || answer === 'yes') {
    return 'email';
  }
  return answer === 'no' ? 'declined' : 'ask';
}
