import type { Permission } from '../../lib/types';

export type UtmLinkBrief = { id: number; title: string; source: string; medium: string | null; campaign: string | null; archived?: boolean };

export type Access = { permissions: Permission[]; utm_links: number[] | null; utm_sums: boolean };

export const ACCESS_GROUPS: Array<{ title: string; items: Array<[Permission, string]> }> = [
  {
    title: 'Клиенты',
    items: [
      ['clients_read', 'Просмотр'],
      ['clients_write', 'Изменения'],
      ['clients_delete', 'Удаление клиентов и подписок'],
      ['clients_login', 'Вход за клиента'],
      ['clients_export', 'Выгрузка в CSV и JSON'],
    ],
  },
  { title: 'Поддержка', items: [['support', 'Обращения клиентов']] },
  {
    title: 'Деньги',
    items: [
      ['money', 'Платежи, суммы, аналитика, рефералы'],
      ['refunds', 'Возвраты'],
    ],
  },
  {
    title: 'Тарифы и серверы',
    items: [
      ['tariffs', 'Тарифы'],
      ['infrastructure', 'Инфраструктура'],
    ],
  },
  {
    title: 'Маркетинг',
    items: [
      ['broadcast', 'Рассылки'],
      ['promo', 'Промокоды'],
      ['promolinks', 'Промо-ссылки'],
      ['gifts', 'Подарки'],
      ['contests', 'Конкурсы'],
      ['roulette', 'Рулетка'],
      ['utm', 'UTM-метки'],
    ],
  },
  {
    title: 'Система',
    items: [
      ['modules', 'Модули'],
      ['settings', 'Настройки'],
      ['audit_log', 'Журнал действий'],
      ['backups', 'Резервные копии'],
      ['remna_sync', 'Синхронизация с Remnawave'],
      ['bot_management', 'Дополнительные боты'],
    ],
  },
];

const NEEDS: Partial<Record<Permission, Permission[]>> = {
  clients_write: ['clients_read'],
  clients_login: ['clients_read'],
  clients_export: ['clients_read'],
  clients_delete: ['clients_read', 'clients_write'],
};

export function toggled(access: Access, permission: Permission): Access {
  const on = access.permissions.includes(permission);
  const permissions = on
    ? access.permissions.filter((p) => p !== permission && !NEEDS[p]?.includes(permission))
    : [...new Set([...access.permissions, permission, ...(NEEDS[permission] ?? [])])];
  const utm_links = permissions.includes('utm') ? access.utm_links : null;
  return { permissions, utm_links, utm_sums: utm_links !== null && access.utm_sums };
}

function tagsOf(link: UtmLinkBrief): string {
  return [link.source, link.medium, link.campaign].filter(Boolean).join(' · ');
}

function count(n: number, one: string, few: string, many: string): string {
  const mod10 = n % 10;
  const mod100 = n % 100;
  const word = mod10 === 1 && mod100 !== 11 ? one : mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14) ? few : many;
  return `${n} ${word}`;
}

export function accessReady(access: Access): boolean {
  return access.permissions.length > 0 && (access.utm_links === null || access.utm_links.length > 0);
}

export function accessSummary(access: Access): string {
  const names: string[] = [];
  for (const group of ACCESS_GROUPS) {
    const on = group.items.filter(([p]) => access.permissions.includes(p));
    if (!on.length) {
      continue;
    }
    if (group.title === 'Маркетинг' || group.title === 'Система' || group.title === 'Тарифы и серверы') {
      for (const [p, label] of on) {
        names.push(p === 'utm' && access.utm_links ? `${label} (${count(access.utm_links.length, 'ссылка', 'ссылки', 'ссылок')}${access.utm_sums ? ', с суммами' : ''})` : label);
      }
    } else {
      names.push(`${group.title}: ${on.map(([, label]) => label.toLowerCase()).join(', ')}`);
    }
  }
  return names.length ? names.join(' · ') : 'Пока ничего не отмечено';
}

type EditorProps = {
  value: Access;
  onChange: (next: Access) => void;
  links: UtmLinkBrief[] | null;
  disabled?: boolean;
  idPrefix: string;
};

export function AccessEditor({ value, onChange, links, disabled, idPrefix }: EditorProps) {
  const utm = value.permissions.includes('utm');
  const only = value.utm_links !== null;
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
            {group.items.map(([permission, label]) => (
              <label key={permission} className="key-grant">
                <input
                  type="checkbox"
                  checked={value.permissions.includes(permission)}
                  onChange={() => onChange(toggled(value, permission))}
                  disabled={disabled}
                />
                <span>{label}</span>
              </label>
            ))}
            {group.title === 'Маркетинг' && utm ? (
              <span className="acc-sub">
                <span className="acc-sub-head">UTM-метки</span>
                <label className="key-grant">
                  <input
                    type="radio"
                    name={`${idPrefix}-utm`}
                    checked={!only}
                    onChange={() => onChange({ ...value, utm_links: null, utm_sums: false })}
                    disabled={disabled}
                  />
                  <span>Все ссылки, можно создавать и менять</span>
                </label>
                <label className="key-grant">
                  <input
                    type="radio"
                    name={`${idPrefix}-utm`}
                    checked={only}
                    onChange={() => onChange({ ...value, utm_links: value.utm_links ?? [] })}
                    disabled={disabled}
                  />
                  <span>Только выбранные ссылки, только просмотр цифр</span>
                </label>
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
    </div>
  );
}
