import { money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { fromRaw, toRaw } from '../tariffs/model';

export const AMOUNTS_MAX = 6;

export type AmountsForm = { own: boolean; amounts: string[] };

export function amountsForm(saved: number[] | undefined, currency: Currency): AmountsForm {
  const list = saved ?? [];
  return { own: list.length > 0, amounts: list.map((minor) => toRaw(minor, currency)) };
}

function filled(form: AmountsForm): string[] {
  return form.own ? form.amounts.map((raw) => raw.trim()).filter((raw) => raw !== '') : [];
}

export function amountsKey(form: AmountsForm): string {
  return filled(form).join('|');
}

export function amountsValue(form: AmountsForm, currency: Currency): number[] {
  return filled(form).map((raw) => fromRaw(raw, currency)).filter((minor): minor is number => typeof minor === 'number');
}

function fits(minor: number, min: number | null, max: number | null): boolean {
  return (min === null || minor >= min) && (max === null || minor <= max);
}

function listText(minors: number[], currency: Currency): string {
  const parts = minors.map((minor) => money({ minor, currency }));
  if (parts.length <= 1) {
    return parts.join('');
  }
  return `${parts.slice(0, -1).join(', ')} и ${parts[parts.length - 1]}`;
}

export function amountsProblem(form: AmountsForm, currency: Currency, min: number | null, max: number | null): string | null {
  if (!form.own) {
    return null;
  }
  const list = filled(form);
  if (list.length === 0) {
    return 'Добавьте хотя бы одну сумму или выберите «Автоматически»';
  }
  const seen = new Set<number>();
  for (const raw of list) {
    const minor = fromRaw(raw, currency);
    if (typeof minor !== 'number' || minor <= 0) {
      return currency === 'RUB' ? `«${raw}» — не сумма: нужно целое число рублей` : `«${raw}» — не сумма: нужно число, например 15 или 12.50`;
    }
    if (min !== null && minor < min) {
      return `${money({ minor, currency })} меньше минимума ${money({ minor: min, currency })}: такую кнопку клиент не сможет нажать`;
    }
    if (max !== null && minor > max) {
      return `${money({ minor, currency })} больше максимума ${money({ minor: max, currency })}: такую кнопку клиент не сможет нажать`;
    }
    if (seen.has(minor)) {
      return `${money({ minor, currency })} указана дважды`;
    }
    seen.add(minor);
  }
  return null;
}

function wrong(raw: string, currency: Currency, min: number | null, max: number | null): boolean {
  if (raw.trim() === '') {
    return false;
  }
  const minor = fromRaw(raw, currency);
  return typeof minor !== 'number' || minor <= 0 || !fits(minor, min, max);
}

type Props = {
  form: AmountsForm;
  steps: number[];
  currency: Currency;
  min: number | null;
  max: number | null;
  problem: string | null;
  busy: boolean;
  onChange: (next: AmountsForm) => void;
};

export function AmountsRow({ form, steps, currency, min, max, problem, busy, onChange }: Props) {
  const auto = steps.filter((minor) => fits(minor, min, max));
  const unit = currency === 'RUB' ? '₽' : '$';
  const fields = Array.from({ length: AMOUNTS_MAX }, (_, i) => form.amounts[i] ?? '');
  const setAt = (index: number, raw: string) => onChange({ ...form, amounts: fields.map((old, i) => (i === index ? raw : old)) });
  const ownOn = () => onChange({ own: true, amounts: filled({ ...form, own: true }).length > 0 ? form.amounts : auto.map((minor) => toRaw(minor, currency)) });
  return (
    <div className="row">
      <span className="rl">Кнопки сумм</span>
      <div className="rc">
        <span role="group" aria-label="Какие суммы показывать клиентам" className="segs" style={{ alignSelf: 'flex-start' }}>
          <button type="button" aria-pressed={!form.own} onClick={() => onChange({ ...form, own: false })} disabled={busy}>
            Автоматически
          </button>
          <button type="button" aria-pressed={form.own} onClick={ownOn} disabled={busy}>
            Свои суммы
          </button>
        </span>
        {form.own ? (
          <>
            <span className="tu-list">
              {fields.map((raw, i) => (
                <input
                  key={i}
                  className="fld num"
                  inputMode={currency === 'RUB' ? 'numeric' : 'decimal'}
                  value={raw}
                  aria-label={`Сумма ${i + 1}, ${unit}`}
                  aria-invalid={wrong(raw, currency, min, max)}
                  onChange={(e) => setAt(i, e.target.value)}
                  disabled={busy}
                />
              ))}
              <span className="muted">{unit}</span>
            </span>
            {problem ? <span className="err">{problem}</span> : null}
            <span className="cap">
              До {AMOUNTS_MAX} сумм в пределах пополнения, пустые поля не показываются. Клиент видит суммы в этом порядке, кнопка «Другая сумма» остаётся. Суммы — для валюты сервиса: у{' '}
              {currency === 'RUB' ? 'долларов' : 'рублей'} свой список, он пригодится, если сменить валюту
            </span>
          </>
        ) : (
          <span className="cap">
            {auto.length === steps.length
              ? `Панель показывает ${listText(auto, currency)}`
              : auto.length > 0
                ? `Панель показывает ${listText(auto, currency)}: остальные суммы из набора ${listText(steps, currency)} вне пределов`
                : `Ни одна сумма из набора ${listText(steps, currency)} не попадает в пределы: клиент вводит сумму сам`}
          </span>
        )}
      </div>
    </div>
  );
}
