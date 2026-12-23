import { useState } from 'react';
import { ApiError } from './api';
import { t } from './i18n';
import { phoneNumber, wantsPhone, type PhoneMethod } from './payerPhoneNumber';

export const PHONE_LABEL = 'Телефон для SberPay';
export const PHONE_HINT = 'Номер, к которому подключён СберБанк Онлайн. Нужен только для этой оплаты, мы его не сохраняем.';

const FIELD = 'payer-phone';

function showField() {
  window.setTimeout(() => {
    const field = document.getElementById(FIELD);
    field?.focus({ preventScroll: true });
    field?.scrollIntoView({ block: 'center' });
  }, 50);
}

export function usePayerPhone() {
  const [phone, setPhone] = useState('');
  const [error, setError] = useState<string | null>(null);
  const fail = (text: string) => {
    setError(text);
    showField();
  };
  return {
    phone,
    error,
    change: (value: string) => {
      setPhone(value);
      setError(null);
    },
    asks: wantsPhone,
    take: (method: PhoneMethod): string | null | false => {
      if (!wantsPhone(method)) {
        return null;
      }
      const number = phoneNumber(phone);
      if (!number) {
        fail(phone.trim() ? t('Похоже, в номере опечатка: нужен номер вида +7XXXXXXXXXX') : t('Укажите номер телефона'));
        return false;
      }
      return number;
    },
    refused: (err: unknown): boolean => {
      if (!(err instanceof ApiError) || (err.code !== 'payment.phone_required' && err.code !== 'payment.phone_invalid')) {
        return false;
      }
      fail(err.code === 'payment.phone_invalid' ? err.message : t('Укажите номер телефона'));
      return true;
    },
  };
}

type Props = { value: string; onChange: (value: string) => void; error: string | null; disabled: boolean; mini?: boolean };

export function PayerPhone({ value, onChange, error, disabled, mini }: Props) {
  return (
    <label className={mini ? 'mn-receipt' : 'cb-receipt'}>
      <span className={mini ? 'mn-receipt-label' : 'cb-receipt-label'}>{t(PHONE_LABEL)}</span>
      <input
        id={FIELD}
        type="tel"
        inputMode="tel"
        autoComplete="tel"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="+7 900 000-00-00"
        maxLength={32}
        disabled={disabled}
        aria-invalid={error ? true : undefined}
      />
      <span className={mini ? 'mn-receipt-hint' : 'cb-small cb-muted'} role={error ? 'alert' : undefined}>
        {error ?? t(PHONE_HINT)}
      </span>
    </label>
  );
}
