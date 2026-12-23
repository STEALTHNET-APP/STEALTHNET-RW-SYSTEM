import { useState } from 'react';
import type { Money } from './format';
import { groupDigits } from './format';
import { t } from './i18n';
import { Icon } from './icons';
import { aliasText, conversionText, detailText, filters, friendTitle, monthTitle, NAME_MAX, restLines, rewardText, statusText, type InvitedConsent, type InvitedCounts, type InvitedFilter, type InvitedPage, type InvitedSummary } from './invited';
import { useConsent } from './useInvited';

import './invited.css';

export function InvitedFigures({ summary }: { summary: InvitedSummary }) {
  const figures: Array<[string, string]> = [
    [t('Приглашено'), groupDigits(summary.invited)],
    [t('Оплатили'), groupDigits(summary.paid)],
    [t('Активны'), groupDigits(summary.active)],
    [t('Конверсия в оплату'), conversionText(summary)],
  ];
  return (
    <dl className="iv-figures">
      {figures.map(([label, value]) => (
        <div key={label}>
          <dt>{label}</dt>
          <dd className="num">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function InvitedFilters({ counts, chosen, onChoose }: { counts: InvitedCounts; chosen: InvitedFilter; onChoose: (next: InvitedFilter) => void }) {
  return (
    <div className="iv-filters" role="group" aria-label={t('Подписка')}>
      {filters(counts, chosen).map((item) => (
        <button key={item.key} type="button" aria-pressed={item.key === chosen} onClick={() => onChoose(item.key)}>
          {item.label} <span className="num">{groupDigits(item.count)}</span>
        </button>
      ))}
    </div>
  );
}

export function InvitedRows({ page, money }: { page: InvitedPage; money: (value: Money) => string }) {
  const [open, setOpen] = useState<number | null>(null);
  const months = [...new Set(page.items.map((friend) => friend.month))];
  return (
    <>
      {months.map((month) => (
        <section key={month} className="iv-month" aria-label={monthTitle(month)}>
          <h2>{monthTitle(month)}</h2>
          <ul>
            {page.items
              .filter((friend) => friend.month === month)
              .map((friend) => {
                const on = open === friend.alias;
                const reward = rewardText(friend, page.gifts, money);
                return (
                  <li key={friend.alias}>
                    <button type="button" aria-expanded={on} onClick={() => setOpen(on ? null : friend.alias)}>
                      <span className="iv-who">
                        <strong>{friendTitle(friend)}</strong>
                        <small>{statusText(friend.status)}</small>
                      </span>
                      <span className={friend.earned.minor > 0 || (friend.gift && !friend.gift.waiting) ? 'iv-sum num' : 'iv-sum num zero'}>{reward}</span>
                      <span className={on ? 'iv-arrow open' : 'iv-arrow'} aria-hidden="true">
                        <Icon name="chevron-right" size={16} />
                      </span>
                    </button>
                    {on ? <p>{detailText(friend, page.gifts, money)}</p> : null}
                  </li>
                );
              })}
          </ul>
        </section>
      ))}
    </>
  );
}

export function InvitedRest({ page, money }: { page: InvitedPage; money: (value: Money) => string }) {
  const lines = restLines(page, money);
  return lines.length ? (
    <ul className="iv-rest">
      {lines.map((line) => (
        <li key={line}>{line}</li>
      ))}
    </ul>
  ) : null;
}

export function ConsentForm({ first, switchClass, fieldClass, buttonClass, errorClass }: { first: InvitedConsent; switchClass: string; fieldClass: string; buttonClass: string; errorClass: string }) {
  const { consent, open, name, setName, busy, error, toggle, save } = useConsent(first);
  if (!consent) {
    return null;
  }
  const label = t('Показывать моё имя');
  return (
    <form
      className="iv-consent"
      onSubmit={(event) => {
        event.preventDefault();
        save();
      }}
    >
      <div className="iv-consent-top">
        <span className="iv-who">
          <strong>{label}</strong>
          <small aria-live="polite">{t('В списке у пригласившего вы сейчас «{name}»', { name: consent.name ?? aliasText(consent.alias) })}</small>
        </span>
        <button type="button" role="switch" className={switchClass} aria-checked={open} aria-label={label} onClick={toggle} disabled={busy}>
          <span />
        </button>
      </div>
      {open ? (
        <>
          <label className={fieldClass}>
            {t('Имя, которое будет видно')}
            <input value={name} onChange={(event) => setName(event.target.value)} maxLength={NAME_MAX} autoComplete="off" disabled={busy} />
          </label>
          {name.trim() && name.trim() !== consent.name ? (
            <button type="submit" className={buttonClass} disabled={busy}>
              {busy ? t('Сохраняем…') : t('Сохранить')}
            </button>
          ) : null}
        </>
      ) : null}
      {error ? (
        <p className={errorClass} role="alert">
          {error}
        </p>
      ) : null}
      <small>{t('В списке видны месяц регистрации, статус подписки, число оплат и начисленный бонус. Почты и Telegram там нет. Имя можно убрать в любой момент.')}</small>
    </form>
  );
}
