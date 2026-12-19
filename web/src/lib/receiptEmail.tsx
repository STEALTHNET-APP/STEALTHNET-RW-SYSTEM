import { useEffect, useRef, useState } from 'react';
import { ApiError } from './api';
import { t } from './i18n';
import { offersChoice, receiptStep, wantsEmail, type ReceiptAnswer, type ReceiptMethod as Needy, type ReceiptOwner as Owner } from './receiptStep';

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@.]+$/;

export type ReceiptAsk = { answer: ReceiptAnswer | null; pick: (answer: ReceiptAnswer) => void };

export function emailProblem(value: string): string | null {
  const v = value.trim();
  if (!v) {
    return t('Укажите почту: на неё придёт чек');
  }
  return EMAIL.test(v) ? null : t('Похоже, в почте опечатка: нужен адрес вида name@example.com');
}

export function emailRefused(err: unknown): boolean {
  return err instanceof ApiError && (err.code === 'payment.email_required' || err.code === 'receipt.email_invalid');
}

export function useReceiptEmail(me: Owner) {
  const [email, setEmail] = useState(me.receipt_email ?? '');
  const [forced, setForced] = useState(false);
  const [answer, setAnswer] = useState<ReceiptAnswer | null>(null);
  const [error, setError] = useState<string | null>(null);
  const step = (method: Needy) => receiptStep(method, me, forced, answer);
  return {
    email,
    error,
    change: (value: string) => {
      setEmail(value);
      setError(null);
    },
    asks: (method: Needy) => wantsEmail(method, me, forced),
    question: (method: Needy): ReceiptAsk | null =>
      offersChoice(method, me, forced)
        ? {
            answer,
            pick: (value: ReceiptAnswer) => {
              setAnswer(value);
              setError(null);
            },
          }
        : null,
    declined: (method: Needy): boolean => step(method) === 'declined',
    take: (method: Needy): string | null | false => {
      const now = step(method);
      if (now === 'none' || now === 'declined') {
        return null;
      }
      if (now === 'ask') {
        setError(t('Ответьте, нужен ли чек'));
        return false;
      }
      const problem = emailProblem(email);
      if (problem) {
        setError(problem);
        return false;
      }
      return email.trim();
    },
    refused: (err: unknown): boolean => {
      if (!emailRefused(err) || !(err instanceof ApiError)) {
        return false;
      }
      setForced(true);
      setError(err.code === 'receipt.email_invalid' ? err.message : t('Укажите почту: на неё придёт чек'));
      return true;
    },
  };
}

type Props = {
  value: string;
  onChange: (value: string) => void;
  error: string | null;
  disabled: boolean;
  mini?: boolean;
  ask?: ReceiptAsk | null;
};

export function ReceiptEmail({ ask, ...field }: Props) {
  if (!ask) {
    return <EmailField {...field} />;
  }
  const { mini, disabled, error } = field;
  const title = t('Хотите получить чек об оплате?');
  const answers: [ReceiptAnswer, string][] = [
    ['no', t('Нет, чек не нужен')],
    ['yes', t('Да')],
  ];
  return (
    <div className={mini ? 'mn-receipt mn-receipt-ask' : 'cb-receipt cb-receipt-ask'}>
      <span className={mini ? 'mn-receipt-label' : 'cb-receipt-label'}>{title}</span>
      <span className={mini ? 'mn-receipt-hint' : 'cb-small cb-muted'}>{t('Для этого необходимо будет указать ваш адрес электронной почты.')}</span>
      <div role="radiogroup" aria-label={title} className={mini ? 'mn-terms' : 'cb-method-grid cb-receipt-choice'}>
        {answers.map(([key, label]) => (
          <button
            key={key}
            type="button"
            role="radio"
            aria-checked={ask.answer === key}
            disabled={disabled}
            className={mini ? 'mn-term mn-method press' : 'cb-method'}
            onClick={() => ask.pick(key)}
          >
            <span className={mini ? 'mn-dot' : 'cb-radio'} aria-hidden="true" />
            <span className={mini ? 'mn-term-text' : 'cb-method-text'}>
              <strong className={mini ? 'mn-method-name' : undefined}>{label}</strong>
            </span>
          </button>
        ))}
      </div>
      {ask.answer === 'yes' ? (
        <EmailField {...field} reveal />
      ) : error ? (
        <p className={mini ? 'mn-error' : 'cb-error'} role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function EmailField({ value, onChange, error, disabled, mini, reveal }: Omit<Props, 'ask'> & { reveal?: boolean }) {
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const field = input.current;
    if (!reveal || !field) {
      return;
    }
    const calm = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    field.scrollIntoView({ block: 'nearest', behavior: calm ? 'auto' : 'smooth' });
    field.focus({ preventScroll: true });
  }, [reveal]);
  return (
    <label className={mini ? 'mn-receipt' : 'cb-receipt'}>
      <span className={mini ? 'mn-receipt-label' : 'cb-receipt-label'}>{t('Почта для чека')}</span>
      <input
        ref={input}
        type="email"
        inputMode="email"
        autoComplete="email"
        autoCapitalize="off"
        spellCheck={false}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="name@example.com"
        maxLength={254}
        disabled={disabled}
        aria-invalid={error ? true : undefined}
      />
      <span className={mini ? 'mn-receipt-hint' : 'cb-small cb-muted'}>{error ?? t('На неё придут чек и письма об оплате')}</span>
    </label>
  );
}
