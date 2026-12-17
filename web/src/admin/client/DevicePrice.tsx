import { useId } from 'react';
import { money } from '../../lib/format';
import type { Subscription } from '../clients/types';
import { useSession } from '../session';
import { ownPrice, priceNotes } from './devicePriceModel';
import type { TariffBrief } from './types';

type FieldProps = {
  subscription: Subscription;
  tariff: TariffBrief | null;
  value: string;
  price: number | null | undefined;
  extra: number;
  busy: boolean;
  onChange: (value: string) => void;
};

export function DevicePriceField({ subscription, tariff, value, price, extra, busy, onChange }: FieldProps) {
  const { me } = useSession();
  const id = useId();
  const stale = subscription.device_price && !ownPrice(subscription, me.currency) ? subscription.device_price : null;
  const notes = priceNotes({ price, extra, tariff, currency: me.currency, options: (me.modules ?? []).includes('options'), stale });
  return (
    <div className="field-row">
      <label htmlFor={id}>Своя цена доп. устройства в месяц</label>
      <span className="unit-field">
        <input
          id={id}
          className="field num"
          inputMode="decimal"
          value={value}
          placeholder="как в тарифе"
          onChange={(event) => onChange(event.target.value)}
          aria-invalid={price === undefined || undefined}
          aria-describedby={`${id}-n`}
          disabled={busy}
        />
        <span className="muted">{me.currency === 'RUB' ? '₽' : '$'}</span>
      </span>
      <span id={`${id}-n`} className="cap">
        {notes.join(' ')}
      </span>
    </div>
  );
}

export function DevicePriceFact({ subscription, phone = false }: { subscription: Subscription; phone?: boolean }) {
  const { me } = useSession();
  const price = ownPrice(subscription, me.currency);
  if (!price) {
    return null;
  }
  const text = price.minor === 0 ? 'своя цена: бесплатно' : `своя цена, ${money(price)} в месяц`;
  return phone ? (
    <div className="pc-fact">
      <dt>Доп. устройство</dt>
      <dd>{text}</dd>
    </div>
  ) : (
    <div className="cc-fact">
      <span className="muted">Доп. устройство</span>
      <span className="cc-fact-v">{text}</span>
    </div>
  );
}
