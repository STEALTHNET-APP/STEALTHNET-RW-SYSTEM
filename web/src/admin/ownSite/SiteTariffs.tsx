import { useId } from 'react';
import { count } from '../../lib/format';
import { Link } from 'react-router';
import type { SiteBlock } from './fields';
import { cardsOf, withTariff } from './look';
import type { SiteFieldsState } from './useSiteFields';

export function tariffSummary(block: SiteBlock, site: SiteFieldsState): string | null {
  const id = block.tariffs[0];
  const shelf = site.shelf;
  if (id === undefined || !shelf) {
    return null;
  }
  const picked = site.look.tariffs[id];
  const cards = cardsOf(shelf, picked);
  if (!cards.length) {
    return 'Нет тарифов, блок скрыт';
  }
  if (picked === undefined && shelf.every) {
    return count(cards.length, 'тариф', 'тарифа', 'тарифов');
  }
  return `${cards[0]?.name ?? ''}, ${count(cards.length, 'срок', 'срока', 'сроков')}`;
}

export function TariffPick({ id, site, several }: { id: string; site: SiteFieldsState; several: boolean }) {
  const input = useId();
  const shelf = site.shelf;
  if (!shelf) {
    return null;
  }
  const picked = site.look.tariffs[id];
  const first = shelf.every ? undefined : shelf.tariffs[0]?.id;
  const value = picked ?? first;
  const lost = picked !== undefined && !shelf.tariffs.some((tariff) => tariff.id === picked);
  if (!shelf.tariffs.length) {
    return (
      <span className="cap">
        В каталоге нет тарифов для кабинета, блок на сайте скрыт. <Link to="/admin/tariffs">Открыть тарифы</Link>
      </span>
    );
  }
  return (
    <div className="lde-field">
      <label htmlFor={input} className="lde-label">
        Показывать{several ? ` (${id})` : ''}
      </label>
      <select
        id={input}
        className="field"
        value={value === undefined ? '' : String(value)}
        onChange={(e) => {
          const next = e.target.value ? Number(e.target.value) : undefined;
          site.setLook((look) => withTariff(look, id, next === undefined || next === first ? null : next));
        }}
      >
        {shelf.every ? <option value="">Все тарифы</option> : null}
        {lost ? <option value={String(picked)}>Тариф удалён или скрыт</option> : null}
        {shelf.tariffs.map((tariff) => (
          <option key={tariff.id} value={tariff.id}>
            {tariff.cards.length > 1 ? `Все сроки тарифа «${tariff.name}»` : `Тариф «${tariff.name}»`}
          </option>
        ))}
      </select>
      <span className="cap">{lost ? 'Этого тарифа в каталоге нет, поэтому блок на сайте скрыт. Выберите другой' : 'Название, цена и скидка меняются на сайте вместе с каталогом. Кнопка ведёт сразу к оплате выбранного срока'}</span>
    </div>
  );
}
