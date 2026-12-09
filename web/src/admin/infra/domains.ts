import { count, dateNumeric, dateTime, plural } from '../../lib/format';

export type DomainState = 'new' | 'ok' | 'soon' | 'urgent' | 'expired' | 'invalid' | 'unknown' | 'failed' | 'skipped';
export type DomainOrigin = 'panel' | 'alias' | 'subscription' | 'remnawave' | 'host';
export type DomainSource = { origin: DomainOrigin; detail?: string };

export type DomainTarget = {
  name: string;
  shown: string;
  address: string | null;
  port: number;
  manual: boolean;
  tls: boolean;
  domain: string | null;
  sources: DomainSource[];
  checked_at: string | null;
  state: DomainState;
  not_after: string | null;
  issuer: string | null;
  names: string[];
  problem: string | null;
};

export type DomainRegistration = {
  domain: string;
  shown: string;
  checked_at: string | null;
  state: DomainState;
  expires_at: string | null;
  registrar: string | null;
  source: string | null;
  problem: string | null;
};

export type HiddenDomain = { name: string; shown: string; hidden_at: string };

export type DomainRound = {
  started_at: string | null;
  checked_at: string | null;
  requested_at: string | null;
  problem: string | null;
  running: boolean;
  waiting: boolean;
};

export type DomainsStatus = {
  now: string;
  soon: number;
  urgent: number;
  round: DomainRound;
  targets: DomainTarget[];
  registrations: DomainRegistration[];
  hidden: HiddenDomain[];
};

export type Tone = 'bad' | 'warn' | 'ok' | 'quiet';

const RANK: Record<DomainState, number> = {
  expired: 6,
  invalid: 6,
  urgent: 5,
  soon: 4,
  failed: 3,
  skipped: 2,
  unknown: 2,
  new: 1,
  ok: 0,
};

function rank(state: DomainState): number {
  return RANK[state];
}

export function needsCare(state: DomainState): boolean {
  return RANK[state] >= RANK.soon;
}

export function tone(state: DomainState): Tone {
  if (state === 'expired' || state === 'invalid' || state === 'urgent') {
    return 'bad';
  }
  if (state === 'soon' || state === 'failed') {
    return 'warn';
  }
  return state === 'ok' ? 'ok' : 'quiet';
}

const DAY = 86_400_000;

function left(iso: string | null, now: number): number | null {
  if (!iso) {
    return null;
  }
  const at = Date.parse(iso);
  return Number.isNaN(at) ? null : at - now;
}

export function leftText(iso: string | null, now: number): string {
  const ms = left(iso, now);
  if (ms === null) {
    return '';
  }
  const n = Math.trunc(ms / DAY);
  if (ms > 0) {
    return n === 0 ? 'меньше суток' : `ещё ${count(n, 'день', 'дня', 'дней')}`;
  }
  return n === 0 ? 'сегодня' : `${count(-n, 'день', 'дня', 'дней')} назад`;
}

function inDays(iso: string | null, now: number): string {
  const ms = left(iso, now);
  if (ms === null) {
    return 'скоро';
  }
  const n = Math.trunc(ms / DAY);
  return n < 1 ? 'меньше чем через сутки' : `через ${count(n, 'день', 'дня', 'дней')}`;
}

export function certificateText(target: Pick<DomainTarget, 'state' | 'not_after' | 'checked_at'>, now: number): string {
  switch (target.state) {
    case 'ok':
      return 'В порядке';
    case 'soon':
    case 'urgent':
      return `Закончится ${inDays(target.not_after, now)}`;
    case 'expired':
      return 'Истёк';
    case 'invalid':
      return 'Не проходит проверку';
    case 'failed':
      return 'Не удалось проверить';
    case 'skipped':
      return 'Не проверяется';
    default:
      return target.checked_at ? 'Ждёт проверки' : 'Ещё не проверялся';
  }
}

export function registrationText(item: Pick<DomainRegistration, 'state' | 'expires_at'>, now: number): string {
  switch (item.state) {
    case 'ok':
      return 'Оплачен';
    case 'soon':
    case 'urgent':
      return `Закончится ${inDays(item.expires_at, now)}`;
    case 'expired':
      return 'Регистрация истекла';
    case 'failed':
      return 'Реестр не ответил';
    case 'unknown':
      return 'Срок неизвестен';
    default:
      return 'Ждёт проверки';
  }
}

export function placeText(source: DomainSource): string {
  switch (source.origin) {
    case 'panel':
      return 'Панель, сайт и кабинет';
    case 'alias':
      return 'Дополнительный домен сайта';
    case 'subscription':
      return source.detail ? capital(source.detail) : 'Подписка';
    case 'remnawave':
      return 'Панель Remnawave';
    case 'host':
      return source.detail ? `Хост «${source.detail}»` : 'Хост Remnawave';
  }
}

function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function placesText(target: Pick<DomainTarget, 'sources' | 'manual'>): string {
  const places: string[] = [];
  for (const source of target.sources) {
    const text = placeText(source);
    if (!places.includes(text)) {
      places.push(text);
    }
  }
  if (target.manual) {
    places.push('Добавлен вручную');
  }
  if (places.length > 3) {
    return `${places.slice(0, 3).join(', ')} и ещё ${places.length - 3}`;
  }
  return places.join(', ');
}

export function addressText(target: Pick<DomainTarget, 'shown' | 'port'>): string {
  return target.port === 443 ? target.shown : `${target.shown}:${target.port}`;
}

export function untilText(iso: string | null): string {
  return iso ? dateNumeric(iso) : '—';
}

function byUrgency<T>(state: (item: T) => DomainState, until: (item: T) => string | null, name: (item: T) => string) {
  return (a: T, b: T): number => {
    const diff = rank(state(b)) - rank(state(a));
    if (diff !== 0) {
      return diff;
    }
    const ua = until(a);
    const ub = until(b);
    if (ua !== ub) {
      if (ua === null) {
        return 1;
      }
      if (ub === null) {
        return -1;
      }
      return ua < ub ? -1 : 1;
    }
    return name(a).localeCompare(name(b));
  };
}

export function certificates(status: DomainsStatus): DomainTarget[] {
  return status.targets
    .filter((t) => t.tls)
    .sort(
      byUrgency(
        (t) => t.state,
        (t) => t.not_after,
        (t) => `${t.name}:${t.port}:${t.address ?? ''}`,
      ),
    );
}

export function registrations(status: DomainsStatus): DomainRegistration[] {
  return [...status.registrations].sort(
    byUrgency(
      (r) => r.state,
      (r) => r.expires_at,
      (r) => r.domain,
    ),
  );
}

export function summaryText(status: DomainsStatus | null, error: string | null): string {
  if (!status) {
    return error ?? 'Загружаем…';
  }
  const certs = certificates(status);
  const regs = status.registrations;
  if (!status.targets.length) {
    return 'Доменов пока нет';
  }
  if (!status.round.checked_at && certs.every((c) => c.state === 'new')) {
    return 'Ещё не проверялось';
  }
  const care = certs.filter((c) => needsCare(c.state)).length + regs.filter((r) => needsCare(r.state)).length;
  const total = `${count(certs.length, 'сертификат', 'сертификата', 'сертификатов')} и ${count(regs.length, 'домен', 'домена', 'доменов')}`;
  if (care === 0) {
    return `Всё в порядке: ${total}`;
  }
  return `${care} ${plural(care, 'требует', 'требуют', 'требуют')} внимания · всего ${total}`;
}

export function roundText(round: DomainRound): string {
  if (round.running) {
    return 'Идёт проверка, обычно это меньше минуты';
  }
  if (round.waiting) {
    return 'Проверка начнётся в течение минуты';
  }
  if (!round.checked_at) {
    return 'Первая проверка начнётся в течение минуты';
  }
  return `Проверено: ${dateTime(round.checked_at).toLowerCase()}. Следующая проверка — через сутки`;
}
