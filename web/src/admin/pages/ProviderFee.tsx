import { money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { feeFixed, feePercent, type FeeForm } from './providerFees';

type Props = {
  id: string;
  title: string;
  currency: Currency;
  methods: Array<{ code: string; title: string }>;
  form: FeeForm;
  onChange: (form: FeeForm) => void;
  busy: boolean;
};

export function ProviderFeeFields({ id, title, currency, methods, form, onChange, busy }: Props) {
  const wrongPercent = [form.percent, ...Object.values(form.methods)].some((raw) => feePercent(raw) === 'wrong');
  const wrongFixed = feeFixed(form.fixed) === 'wrong';
  const listed = methods.filter((m) => methods.length > 1 || form.methods[m.code]);
  return (
    <div className="sf-field pay-bonus" role="group" aria-labelledby={`pay-f-${id}`}>
      <span className="sf-label" id={`pay-f-${id}`}>
        Комиссия
      </span>
      <span className="cap">Сколько {title} удерживает с оплаты. Панель вычтет её из прибыли в аналитике, для клиентов ничего не изменится.</span>
      <span className="pay-lrow">
        <label className="pay-bonus-field">
          <span className="cap">Процент</span>
          <input
            className="field num"
            inputMode="decimal"
            maxLength={5}
            placeholder="3,5"
            value={form.percent}
            onChange={(e) => onChange({ ...form, percent: e.target.value })}
            aria-invalid={feePercent(form.percent) === 'wrong' || undefined}
            disabled={busy}
            autoComplete="off"
            data-lpignore="true"
          />
        </label>
        <label className="pay-bonus-field wide">
          <span className="cap">Ещё с каждой оплаты, {currency === 'RUB' ? '₽' : '$'}</span>
          <input
            className="field num"
            inputMode="decimal"
            maxLength={8}
            placeholder="Если есть"
            value={form.fixed}
            onChange={(e) => onChange({ ...form, fixed: e.target.value })}
            aria-invalid={wrongFixed || undefined}
            disabled={busy}
            autoComplete="off"
            data-lpignore="true"
          />
        </label>
      </span>
      {listed.length ? (
        <details className="pay-more" open={Object.values(form.methods).some(Boolean) || undefined}>
          <summary>Свой процент для способов</summary>
          <span className="pay-lrow">
            {listed.map((m) => (
              <label key={m.code} className="pay-bonus-field pay-fee-method">
                <span className="cap">{m.title}</span>
                <input
                  className="field num"
                  inputMode="decimal"
                  maxLength={5}
                  placeholder={form.percent.trim() || 'Как общий'}
                  value={form.methods[m.code] ?? ''}
                  onChange={(e) => onChange({ ...form, methods: { ...form.methods, [m.code]: e.target.value } })}
                  aria-invalid={feePercent(form.methods[m.code] ?? '') === 'wrong' || undefined}
                  disabled={busy}
                  autoComplete="off"
                  data-lpignore="true"
                />
              </label>
            ))}
          </span>
        </details>
      ) : null}
      {wrongPercent ? <span className="err">Процент — число от 0 до 50, например 3,5</span> : null}
      {wrongFixed ? <span className="err">Сумма с оплаты — число до {money({ minor: 1_000_000, currency })}</span> : null}
    </div>
  );
}
