import { t } from '../lib/i18n';
import { autopayKey, autopayOn } from './autopay';
import type { CheckoutMethod } from './model';
import './autopay.css';

type Props = {
  chosen: CheckoutMethod | null;
  agreed: string | null;
  onChange: (agreed: string | null) => void;
  disabled?: boolean;
  mini?: boolean;
};

export function AutopayTick({ chosen, agreed, onChange, disabled, mini }: Props) {
  const offer = chosen?.renewal;
  if (!offer) {
    return null;
  }
  const on = autopayOn(chosen, agreed);
  return (
    <label className={mini ? 'autopay mini' : 'autopay'}>
      <input type="checkbox" checked={on} disabled={disabled} onChange={(e) => onChange(e.target.checked ? autopayKey(chosen) : null)} />
      <span>
        <strong>{t('Автопродление по СБП')}</strong>
        <small>{offer.note}</small>
      </span>
    </label>
  );
}
