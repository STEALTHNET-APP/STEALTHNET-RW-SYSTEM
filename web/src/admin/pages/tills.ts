export type TillPlaces = { cabinet: boolean; bot: boolean; miniapp: boolean };

export type SecondTill<Check = unknown> = {
  number: number;
  enabled: boolean;
  configured: boolean;
  places: TillPlaces;
  settings: Record<string, unknown>;
  check?: Check | null;
  own_api_url?: string | null;
};

export type TillUsage = { invoices: number; refunds: number; renewals: number; cards: number };

export const PLACES: Array<[keyof TillPlaces, string]> = [
  ['bot', 'Бот'],
  ['miniapp', 'Мини-приложение'],
  ['cabinet', 'Кабинет и сайт'],
];

export const DEFAULT_PLACES: TillPlaces = { bot: true, miniapp: true, cabinet: false };

function low(text: string): string {
  return text.charAt(0).toLowerCase() + text.slice(1);
}

function names(places: TillPlaces, on: boolean): string[] {
  return PLACES.filter(([key]) => places[key] === on).map(([, label]) => label);
}

export function placesText(places: TillPlaces, on: boolean): string {
  const [first, ...rest] = names(places, on);
  return first ? [first, ...rest.map(low)].join(', ') : '';
}

export function noPlaces(places: TillPlaces): boolean {
  return names(places, true).length === 0;
}

export function isDraft(second: SecondTill): boolean {
  return !second.enabled && !second.configured;
}

export function tabNotes(second: SecondTill, places: TillPlaces): { first: string; second: string } {
  if (!second.enabled) {
    return { first: 'Все новые оплаты', second: isDraft(second) ? 'Не заполнена' : 'Отключена' };
  }
  return {
    first: placesText(places, false) || 'Новых оплат нет',
    second: placesText(places, true) || 'Места не выбраны',
  };
}

export function tillsLine(second: SecondTill | null | undefined): string | null {
  if (!second?.enabled) {
    return null;
  }
  const own = names(second.places, true).map(low).join(', ');
  const rest = names(second.places, false).map(low).join(', ');
  return `Кассы: ${[own && `${own} — вторая`, rest && `${rest} — первая`].filter(Boolean).join('; ')}`;
}

export function hookPath(provider: string, till: number, kind: string): string {
  return `/api/webhooks/pay/${provider}${till > 1 ? `/${till}` : ''}${kind ? `/${kind}` : ''}`;
}

export function usageText(usage: TillUsage): string {
  const left = [
    usage.invoices > 0 ? `неоплаченные счета: ${usage.invoices}` : '',
    usage.refunds > 0 ? `незавершённые возвраты: ${usage.refunds}` : '',
    usage.renewals > 0 ? `автосписания: ${usage.renewals}` : '',
    usage.cards > 0 ? `сохранённые карты: ${usage.cards}` : '',
  ].filter(Boolean);
  const tail = 'Возвраты по прошлым оплатам этой кассы придётся делать в кабинете платёжной системы. Вернуть ключи нельзя, только ввести заново.';
  return left.length > 0 ? `Во второй кассе остались ${left.join(', ')}. Без ключей панель не сможет их проверить, списать или отменить. ${tail}` : tail;
}
