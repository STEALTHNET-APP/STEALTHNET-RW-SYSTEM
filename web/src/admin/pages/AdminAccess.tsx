import { Fragment } from 'react';
import type { ModulePages, Permission } from '../../lib/types';
import {
  ACCESS_GROUPS,
  PART_OF,
  count,
  pageChanges,
  pageRows,
  pageToggled,
  tagsOf,
  toggled,
  type Access,
  type ModulePage,
  type UtmLinkBrief,
  type UtmSource,
} from './accessModel';

type PagesProps = {
  value: ModulePages;
  onChange: (next: ModulePages) => void;
  pages: ModulePage[] | null;
  rights: Permission[];
  disabled?: boolean;
};

export function ModulePagesGroup({ value, onChange, pages, rights, disabled }: PagesProps) {
  const rows = pageRows(value, pages, rights);
  if (!rows.length) {
    return null;
  }
  return (
    <div className="acc-group">
      <span className="acc-title">Страницы модулей</span>
      <span className="acc">
        {rows.map((row) => (
          <Fragment key={row.id}>
            <label className="key-grant">
              <input type="checkbox" checked={row.access !== null} onChange={() => onChange(pageToggled(value, row.id))} disabled={disabled} />
              <span>
                {row.title}
                {row.note ? <span className="muted"> {row.note}</span> : null}
              </span>
            </label>
            {row.access && row.installed ? (
              <span className="acc-links">
                <label className="key-grant">
                  <input type="checkbox" checked={row.access === 'full'} onChange={() => onChange(pageChanges(value, row.id))} disabled={disabled} />
                  <span>Можно менять: начисления, призы и настройки модуля</span>
                </label>
              </span>
            ) : null}
          </Fragment>
        ))}
        <span className="cap">Отмеченная страница появится у сотрудника в меню, по умолчанию только для просмотра.</span>
      </span>
    </div>
  );
}

type EditorProps = {
  value: Access;
  onChange: (next: Access) => void;
  links: UtmLinkBrief[] | null;
  sources: UtmSource[] | null;
  pages: ModulePage[] | null;
  disabled?: boolean;
  idPrefix: string;
};

export function AccessEditor({ value, onChange, links, sources, pages, disabled, idPrefix }: EditorProps) {
  const utm = value.permissions.includes('utm');
  const bySource = value.utm_sources !== null;
  const only = !bySource && value.utm_links !== null;
  const pickSource = (name: string) => {
    const list = value.utm_sources ?? [];
    onChange({ ...value, utm_sources: list.includes(name) ? list.filter((x) => x !== name) : [...list, name] });
  };
  const lost = (value.utm_sources ?? []).filter((name) => sources !== null && !sources.some((s) => s.name === name));
  const pick = (id: number) => {
    const list = value.utm_links ?? [];
    onChange({ ...value, utm_links: list.includes(id) ? list.filter((x) => x !== id) : [...list, id] });
  };
  return (
    <div className="acc" role="group" aria-label="Что доступно">
      {ACCESS_GROUPS.map((group) => (
        <div key={group.title} className="acc-group">
          <span className="acc-title">{group.title}</span>
          <span className="acc-items">
            {group.items.map(([permission, label]) => {
              const [whole, why] = PART_OF[permission] ?? [];
              const included = whole !== undefined && value.permissions.includes(whole);
              return (
                <label key={permission} className="key-grant">
                  <input
                    type="checkbox"
                    checked={included || value.permissions.includes(permission)}
                    onChange={() => onChange(toggled(value, permission))}
                    disabled={disabled || included}
                  />
                  <span>
                    {label}
                    {included ? <span className="muted"> {why}</span> : null}
                  </span>
                </label>
              );
            })}
            {group.title === 'Клиенты' ? (
              <span className="cap">
                В карточке клиента можно смотреть платежи, начисления, балансы и активации подарков без доступа к разделу «Деньги».
                Устройства можно отключать по одному.
              </span>
            ) : null}
            {group.title === 'Маркетинг' && utm ? (
              <span className="acc-sub">
                <span className="acc-sub-head">UTM-метки</span>
                <label className="key-grant">
                  <input
                    type="radio"
                    name={`${idPrefix}-utm`}
                    checked={!only && !bySource}
                    onChange={() => onChange({ ...value, utm_links: null, utm_sources: null, utm_sums: false })}
                    disabled={disabled}
                  />
                  <span>Все ссылки, можно создавать и менять</span>
                </label>
                <label className="key-grant">
                  <input
                    type="radio"
                    name={`${idPrefix}-utm`}
                    checked={only}
                    onChange={() => onChange({ ...value, utm_links: value.utm_links ?? [], utm_sources: null })}
                    disabled={disabled}
                  />
                  <span>Только выбранные ссылки, только просмотр цифр</span>
                </label>
                <label className="key-grant">
                  <input
                    type="radio"
                    name={`${idPrefix}-utm`}
                    checked={bySource}
                    onChange={() => onChange({ ...value, utm_links: null, utm_sources: value.utm_sources ?? [] })}
                    disabled={disabled}
                  />
                  <span>Только выбранные источники, только просмотр цифр</span>
                </label>
                {bySource ? (
                  <span className="acc-links">
                    {sources === null ? <span className="cap">Загружаем источники…</span> : null}
                    {sources?.length === 0 && lost.length === 0 ? (
                      <span className="cap">Источников пока нет: они появятся, когда в «UTM-метках» заведут ссылку или кто-нибудь придёт по метке.</span>
                    ) : null}
                    {[...(sources ?? []), ...lost.map((name) => ({ name, links: 0 }))].map((source) => (
                      <label key={source.name} className="key-grant">
                        <input
                          type="checkbox"
                          checked={(value.utm_sources ?? []).includes(source.name)}
                          onChange={() => pickSource(source.name)}
                          disabled={disabled}
                        />
                        <span>
                          <span className="mono">{source.name}</span>{' '}
                          <span className="muted">{source.links ? count(source.links, 'ссылка', 'ссылки', 'ссылок') : 'ссылок нет, только переходы'}</span>
                        </span>
                      </label>
                    ))}
                    <label className="key-grant acc-sums">
                      <input type="checkbox" checked={value.utm_sums} onChange={() => onChange({ ...value, utm_sums: !value.utm_sums })} disabled={disabled} />
                      <span>
                        Суммы по выбранным источникам <span className="muted">выручка, бюджет и окупаемость без доступа к платежам</span>
                      </span>
                    </label>
                    <span className="cap">
                      Новые ссылки и метки этих источников откроются сами. Создавать и менять ссылки нельзя. Список клиентов — с правом «Клиенты: просмотр».
                    </span>
                  </span>
                ) : null}
                {only ? (
                  <span className="acc-links">
                    {links === null ? <span className="cap">Загружаем ссылки…</span> : null}
                    {links?.length === 0 ? <span className="cap">Ссылок пока нет: заведите их в разделе «UTM-метки».</span> : null}
                    {(links ?? []).map((link) => (
                      <label key={link.id} className="key-grant acc-link">
                        <input type="checkbox" checked={(value.utm_links ?? []).includes(link.id)} onChange={() => pick(link.id)} disabled={disabled} />
                        <span>
                          {link.title} <span className="muted mono">{tagsOf(link)}</span>
                          {link.archived ? <span className="muted"> · в архиве</span> : null}
                        </span>
                      </label>
                    ))}
                    <label className="key-grant acc-sums">
                      <input type="checkbox" checked={value.utm_sums} onChange={() => onChange({ ...value, utm_sums: !value.utm_sums })} disabled={disabled} />
                      <span>
                        Суммы по выбранным ссылкам <span className="muted">выручка, бюджет и окупаемость без доступа к платежам</span>
                      </span>
                    </label>
                    <span className="cap">Создавать и менять ссылки нельзя. Список клиентов — с правом «Клиенты: просмотр».</span>
                  </span>
                ) : null}
              </span>
            ) : null}
          </span>
        </div>
      ))}
      <ModulePagesGroup
        value={value.module_pages}
        onChange={(module_pages) => onChange({ ...value, module_pages })}
        pages={pages}
        rights={value.permissions}
        disabled={disabled}
      />
    </div>
  );
}
