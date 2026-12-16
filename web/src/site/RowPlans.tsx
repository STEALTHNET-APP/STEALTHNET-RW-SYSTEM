import { Link } from 'react-router';
import { money } from '../lib/format';
import { t } from '../lib/i18n';
import { SHORT_PERIOD_DAYS, type OfferPick } from '../lib/offers';
import { promoCut, promoOf, promoTitle } from '../lib/promo';
import { TariffNote, TgSpan, TgText } from '../lib/TgText';
import { Places } from './Places';
import { afterNote, everywhereOf, plansNote, rowCards, rowSpec, termName, termNote, text, type Offer, type ShownBlock } from './landingModel';

type Plans = Extract<ShownBlock, { kind: 'plans' }>;
type Period = Offer['periods'][number];

type Props = {
  block: Plans;
  row: Offer[];
  phone: boolean;
  title: string;
  chosen: { offer: Offer; period: Period } | null;
  onPick: (next: OfferPick) => void;
};

function perMonth(p: Period): string {
  return p.days >= SHORT_PERIOD_DAYS ? t('{price} в месяц', { price: money(p.per_month) }) : '';
}

function payLink(offer: Offer, period: Period): string {
  return `/cabinet/pay?tariff=${offer.tariff.id}&period=${period.period_id}`;
}

export function RowPlans({ block, row, phone, title, chosen, onPick }: Props) {
  const { cards: shown, marked } = rowCards(row, block.featured);
  const tag = text(block.featured_label, '').trim();
  const spec = rowSpec(row);
  const head = row[0];
  const description = head ? plansNote(row, head) : '';
  const common = everywhereOf(spec.common);
  const plansText = text(block.text, '');
  const salePromo = promoOf(shown.map((c) => c.period));
  const specOf = (offer: Offer) => (spec.own.get(offer.tariff.id) ?? []).join(' · ');

  return (
    <section key="plans" id="plans" aria-labelledby="plans-h" className="ld-sec ld-plans" data-block="plans">
      <div className="ld-plans-head">
        <div>
          <h2 id="plans-h">{title}</h2>
          {plansText ? <p className="ld-ink2 ld-plans-text">{plansText}</p> : null}
          {!phone && description ? <TariffNote html={description} className="ld-ink2 ld-desc" toggleClass="ld-more" /> : null}
        </div>
      </div>
      {phone && description.includes('\n') ? <TariffNote html={description} className="ld-ink2 ld-desc" toggleClass="ld-more" /> : null}
      {common || (phone && description && !description.includes('\n')) ? (
        <p className={phone ? 'ld-ink2' : 'ld-strong'}>
          {phone && description && !description.includes('\n') ? (
            <>
              <TgText html={description} className="tgh-inline" />
              {common ? afterNote(description) : null}
            </>
          ) : null}
          <Places text={common} countries={head?.countries ?? []} flags={block.flags} />
        </p>
      ) : null}
      {salePromo ? <p className="ld-sale">{promoTitle(salePromo)}</p> : null}
      {phone ? (
        <>
          <div role="radiogroup" aria-label={t('Тариф')} className="ld-terms">
            {shown.map(({ offer: o, period: p }, i) => {
              const note = termNote(row, o);
              const own = specOf(o);
              const classes = ['ld-term'];
              if (i === marked) {
                classes.push('featured');
              }
              if (note) {
                classes.push('noted');
              }
              if (own) {
                classes.push('specced');
              }
              return (
                <button
                  key={`${o.tariff.id}:${p.period_id}`}
                  type="button"
                  role="radio"
                  aria-checked={chosen?.offer.tariff.id === o.tariff.id && chosen.period.period_id === p.period_id}
                  className={classes.join(' ')}
                  onClick={() => onPick({ tariffId: o.tariff.id, periodId: p.period_id, devices: o.tariff.devices.included })}
                >
                  <span className="ld-dot" aria-hidden="true" />
                  <span className="ld-term-name">
                    {o.tariff.name}
                    {i === marked && tag ? <span className="ld-term-tag">{tag}</span> : null}
                  </span>
                  <span className={p.promotion ? 'ld-term-price num sale' : 'ld-term-price num'}>
                    {p.promotion ? <s className="ld-old">{money(p.promotion.full_price)}</s> : null}
                    {money(p.price)}
                  </span>
                  <span className="ld-term-sub">
                    {[termName(p.months, p.days), perMonth(p)].filter(Boolean).join(' · ')}
                    {p.promotion ? <span className="ld-save"> · {promoCut(p.promotion.percent)}</span> : null}
                    {p.savings_percent && !p.promotion ? <span className="ld-save"> · {t('выгоднее на {n}%', { n: p.savings_percent })}</span> : null}
                  </span>
                  {own ? (
                    <span className="ld-term-spec">
                      <Places text={own} countries={o.countries} flags={block.flags} />
                    </span>
                  ) : null}
                  {note ? <TgSpan html={note} className="ld-term-note" /> : null}
                </button>
              );
            })}
          </div>
          {chosen ? (
            <Link to={payLink(chosen.offer, chosen.period)} className="ld-btn big full">
              {t('Купить за {price}', { price: money(chosen.period.price) })}
            </Link>
          ) : null}
        </>
      ) : (
        <div className={shown.length > 2 ? 'ld-grid cards' : 'ld-grid cards few'}>
          {shown.map(({ offer: o, period: p }, i) => {
            const note = termNote(row, o);
            const own = specOf(o);
            const month = perMonth(p);
            return (
              <div key={`${o.tariff.id}:${p.period_id}`} className={i === marked ? 'ld-card featured' : 'ld-card'}>
                <span className="ld-card-name">
                  {o.tariff.name}
                  {i === marked && tag ? <span className="ld-card-tag">{tag}</span> : null}
                </span>
                <span className="ld-card-term">{termName(p.months, p.days)}</span>
                {p.promotion ? (
                  <span className="ld-card-old">
                    <s className="ld-old">{money(p.promotion.full_price)}</s> <strong>{promoCut(p.promotion.percent)}</strong>
                  </span>
                ) : null}
                <span className="ld-card-price">{money(p.price)}</span>
                {month ? (
                  <span className="ld-muted">
                    {month}
                    {p.savings_percent && !p.promotion ? <span className="ld-save"> · {t('выгоднее на {n}%', { n: p.savings_percent })}</span> : null}
                  </span>
                ) : null}
                {own ? (
                  <span className="ld-card-spec">
                    <Places text={own} countries={o.countries} flags={block.flags} />
                  </span>
                ) : null}
                {note ? <TariffNote html={note} className="ld-card-note" toggleClass="ld-more" /> : null}
                <Link
                  to={payLink(o, p)}
                  className={i === marked ? 'ld-btn mid' : 'ld-btn2 mid'}
                  aria-label={t('Выбрать: {plan}, {period}', { plan: o.tariff.name, period: termName(p.months, p.days) })}
                >
                  {t('Выбрать')}
                </Link>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
