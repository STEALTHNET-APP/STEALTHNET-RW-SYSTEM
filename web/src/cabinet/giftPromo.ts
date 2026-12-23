import { useCallback, useState } from 'react';
import { useLocation } from 'react-router';
import { ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { checkPromo, handedCode, promoFailText } from './promo';

export type GiftPromo = {
  code: string | null;
  input: string;
  error: string | null;
  busy: boolean;
  type: (value: string) => void;
  submit: (tariffId: number | null) => Promise<void>;
  refused: (err: unknown) => boolean;
};

export function promoRefusal(err: unknown): boolean {
  return err instanceof ApiError && err.code.startsWith('promo.');
}

export function useGiftPromo(allowed: boolean): GiftPromo {
  const location = useLocation();
  const [handed] = useState(() => (allowed ? handedCode(location.state) : null));
  const [code, setCode] = useState<string | null>(handed);
  const [input, setInput] = useState(handed ?? '');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const type = (value: string) => {
    setInput(value.toUpperCase());
    setError(null);
  };

  const submit = async (tariffId: number | null) => {
    if (code) {
      setCode(null);
      setInput('');
      setError(null);
      return;
    }
    const wanted = input.trim().toUpperCase();
    if (!wanted || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const found = await checkPromo(wanted, tariffId, true);
      if (found.type === 'days') {
        setError(t('Этот промокод не действует на подарки'));
        return;
      }
      setInput(found.code);
      setCode(found.code);
    } catch (err) {
      setError(promoFailText(err, true));
    } finally {
      setBusy(false);
    }
  };

  const refused = useCallback((err: unknown) => {
    if (!promoRefusal(err)) {
      return false;
    }
    setError(promoFailText(err, true));
    setCode(null);
    return true;
  }, []);

  return { code, input, error, busy, type, submit, refused };
}
